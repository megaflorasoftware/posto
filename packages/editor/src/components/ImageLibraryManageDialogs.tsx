import { useEffect, useMemo, useRef, useState } from "react";
import { Alert, Button, Group, List, Loader, Stack, Text, TextInput } from "@mantine/core";
import { Image as ImageIcon, Trash2 } from "lucide-react";
import type { ImageLibraryAsset } from "@posto/core/project/mediaLibrary";
import type { LoadedProject } from "@posto/core/project/project";
import type { MediaLibrary, SiteConfig } from "@posto/core/site/config";
import type { ValuePath } from "@posto/core/site/frontmatter";
import { validateForm } from "@posto/core/site/validate";
import type { CdnSource } from "@posto/core/media/sources";
import {
  createFileMediaDirectory,
  invoke,
  saveMediaCredential,
  validateLibraryImages,
  type FileGroup,
  type LibraryValidation,
  type MediaCredential,
} from "@posto/ipc";
import { editValueAtPath, imageLibraryMetadataFields, valueAtPath } from "../imageLibraryMetadata";
import type { RunChange } from "../fileChanges";
import {
  deleteLibraryImages,
  libraryValidationNeeds,
  moveLibraryImages,
  saveLibraryImage,
  type ChosenImages,
} from "../mediaChanges";
import { CdnCredentialForm } from "./CdnCredentialForm";
import { CachedImage } from "./CachedImage";
import { Dialog } from "./Dialog";
import { FieldEditor, type FieldContext } from "./FieldEditor";
import { ImageLibraryBrowser } from "./ImageLibraryBrowser";
import { MediaChangeNotice, useMediaChange } from "./MediaChange";

export function CreateImageLibraryFolderDialog(props: {
  libraryRoot: string;
  repositoryRoot?: string;
  currentDirectory: string;
  onClose: () => void;
  onCreated: () => void;
}) {
  const [name, setName] = useState("");
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const trimmed = name.trim();
  const invalid =
    !trimmed ||
    trimmed === "." ||
    trimmed === ".." ||
    /[\\/]/.test(trimmed) ||
    trimmed.startsWith(".");

  const create = async () => {
    if (invalid) return;
    setPending(true);
    setError(null);
    const directoryPath = [props.libraryRoot, props.currentDirectory, trimmed]
      .filter(Boolean)
      .join("/");
    const publicDirectory = [props.currentDirectory, trimmed].filter(Boolean).join("/");
    try {
      if (props.repositoryRoot) {
        await createFileMediaDirectory({
          repositoryRoot: props.repositoryRoot,
          mediaRoot: props.libraryRoot,
          directory: publicDirectory,
        });
      } else {
        await invoke("create_image_library_directory", {
          libraryRoot: props.libraryRoot,
          directoryPath,
        });
      }
      props.onCreated();
      props.onClose();
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setPending(false);
    }
  };

  return (
    <Dialog opened onClose={props.onClose} title="New folder" size="sm">
      <Stack gap="sm">
        {error && <Alert color="red">{error}</Alert>}
        <TextInput
          autoFocus
          label="Folder name"
          value={name}
          error={
            name.length > 0 && invalid ? "Enter a visible folder name without slashes." : undefined
          }
          onChange={(event) => setName(event.currentTarget.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") void create();
          }}
        />
        <Group justify="flex-end">
          <Button variant="default" onClick={props.onClose}>
            Cancel
          </Button>
          <Button loading={pending} disabled={invalid} onClick={() => void create()}>
            Create folder
          </Button>
        </Group>
      </Stack>
    </Dialog>
  );
}

export function MoveImageLibraryAssetsDialog(props: {
  root: string;
  library: MediaLibrary;
  project: LoadedProject;
  libraryRoot: string;
  directories: string[];
  assets: ImageLibraryAsset[];
  movingAssets: ImageLibraryAsset[];
  movingDirectories?: string[];
  onClose: () => void;
  onChange: RunChange;
  onRefresh: () => void;
  onMoved: () => void;
}) {
  const [currentDirectory, setCurrentDirectory] = useState("");
  const movingDirectories = props.movingDirectories ?? [];
  const count = props.movingAssets.length + movingDirectories.length;
  const moving = useMediaChange({
    change: (agreed) => {
      const change = {
        library: props.library.collection,
        entries: props.movingAssets.map((asset) => asset.metadataPath),
        folders: movingDirectories,
        destination: [props.libraryRoot, currentDirectory].filter(Boolean).join("/"),
        agreed,
      };
      return props.onChange(() => moveLibraryImages(props.root, props.project, change));
    },
    onDone: () => {
      props.onMoved();
      props.onClose();
    },
    onFailed: props.onRefresh,
  });

  return (
    <Dialog
      opened
      onClose={props.onClose}
      title={count === 1 ? "Move item" : `Move ${count} items`}
      size="xl"
    >
      <MediaChangeNotice error={moving.error} question={moving.question} />
      <Text size="sm" c="dimmed" mb="sm">
        Choose a destination folder.
      </Text>
      <ImageLibraryBrowser
        rootDirectory={props.libraryRoot}
        currentDirectory={currentDirectory}
        directories={props.directories}
        assets={props.assets}
        onDirectoryChange={(directory) => {
          moving.forget();
          setCurrentDirectory(directory);
        }}
      />
      <Button fullWidth mt="md" loading={moving.pending} onClick={() => void moving.run()}>
        {moving.question ? "Move anyway" : "Move here"}
      </Button>
    </Dialog>
  );
}

export function ImageLibraryEditDialog(props: {
  root: string;
  library: MediaLibrary;
  project: LoadedProject;
  groups: FileGroup[];
  asset: ImageLibraryAsset;
  onChange: RunChange;
  onClose: () => void;
  onChanged: (options?: { silent?: boolean }) => void;
}) {
  const [metadata, setMetadata] = useState<Record<string, unknown>>(() =>
    structuredClone(props.asset.metadata),
  );
  const imageReference = props.asset.imagePath ?? props.asset.imageUrl;
  const originalFilename =
    props.asset.imagePath?.split("/").pop() ?? props.asset.entryId.split("/").pop() ?? "";
  const [filename, setFilename] = useState(originalFilename);
  const fields = useMemo(() => imageLibraryMetadataFields(props.library), [props.library]);
  const errors = validateForm(fields, metadata);
  const saving = useMediaChange({
    change: (agreed) => {
      const { asset, library } = props;
      const change = {
        library: library.collection,
        asset,
        metadata,
        filename: asset.imagePath ? filename : null,
        agreed,
      };
      return props.onChange(() => saveLibraryImage(props.root, props.project, change));
    },
    onDone: () => {
      props.onChanged();
      props.onClose();
    },
  });
  const update = (path: ValuePath, value: unknown) => {
    saving.forget();
    setMetadata((current) => editValueAtPath(current, path, value));
  };
  const fieldCtx: FieldContext = {
    config: props.project.config,
    root: props.root,
    entry: null,
    groups: props.groups,
    errors: () => errors,
    templateValues: () => metadata,
    value: (path) => valueAtPath(metadata, path),
    edit: update,
    listAppend: (path, value) => {
      const list = valueAtPath(metadata, path);
      update(path, [...(Array.isArray(list) ? list : []), value]);
    },
    listRemove: (path, index) => {
      const list = valueAtPath(metadata, path);
      if (Array.isArray(list))
        update(
          path,
          list.filter((_item, itemIndex) => itemIndex !== index),
        );
    },
    listMove: (path, from, to) => {
      const list = valueAtPath(metadata, path);
      if (!Array.isArray(list)) return;
      const moved = [...list];
      const [item] = moved.splice(from, 1);
      moved.splice(to, 0, item);
      update(path, moved);
    },
  };

  const originalExtension = originalFilename.slice(originalFilename.lastIndexOf(".") + 1);
  const candidateExtension = filename.slice(filename.lastIndexOf(".") + 1);
  const filenameError =
    !props.asset.imageUrl &&
    (!filename ||
      filename === "." ||
      filename === ".." ||
      filename.startsWith(".") ||
      /[\\/]/.test(filename) ||
      candidateExtension.toLowerCase() !== originalExtension.toLowerCase())
      ? `Use a visible filename ending in .${originalExtension}`
      : null;
  const deleting = useMediaChange({
    change: (agreed) => {
      const entries = [props.asset.metadataPath];
      const change = { library: props.library.collection, entries, folders: [], agreed };
      return props.onChange(() => deleteLibraryImages(props.root, props.project.config, change));
    },
    onDone: () => {
      props.onChanged({ silent: true });
      props.onClose();
    },
  });
  return (
    <Dialog opened onClose={props.onClose} title={`Edit ${filename}`} size="xl">
      <MediaChangeNotice error={deleting.error ?? saving.error} question={saving.question} />
      <div className="image-library-import-details">
        <div className="image-library-import-preview">
          <CachedImage path={imageReference} alt="" fallback={<ImageIcon size={28} />} />
        </div>
        <div className="image-library-import-form">
          {props.asset.imageUrl ? (
            <TextInput size="xs" label="CDN URL" value={props.asset.imageUrl} readOnly />
          ) : (
            <TextInput
              size="xs"
              label="Filename"
              value={filename}
              error={filenameError}
              onChange={(event) => {
                saving.forget();
                setFilename(event.currentTarget.value);
              }}
            />
          )}
          <div className="form-fields image-library-metadata-fields">
            {fields.map((field) => (
              <FieldEditor key={field.name} field={field} path={[field.name]} ctx={fieldCtx} />
            ))}
          </div>
          <Group justify="space-between" mt="md">
            <Button
              color="red"
              variant="subtle"
              leftSection={<Trash2 size={16} />}
              loading={deleting.pending}
              disabled={saving.pending}
              onClick={() => void deleting.run()}
            >
              Delete image
            </Button>
            <Button
              loading={saving.pending}
              disabled={errors.size > 0 || !!filenameError || deleting.pending}
              onClick={() => void saving.run()}
            >
              {saving.question ? "Save anyway" : "Save changes"}
            </Button>
          </Group>
        </div>
      </div>
    </Dialog>
  );
}

function count(value: number, one: string, many: string): string {
  return `${value} ${value === 1 ? one : many}`;
}

/** Updates the chosen entries' image-derived fields from their images, and
 * reports what changed. */
export function ValidateImageLibraryAssetsDialog(props: {
  root: string;
  config: SiteConfig;
  chosen: ChosenImages;
  onChange: RunChange;
  onClose: () => void;
  onValidated: () => void;
}) {
  const [notApplicable, setNotApplicable] = useState<string | null>(null);
  const [progress, setProgress] = useState<{ done: number; total: number } | null>(null);
  const [result, setResult] = useState<LibraryValidation | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [credential, setCredential] = useState<{
    source: CdnSource;
    error: string | null;
  } | null>(null);
  const answer = useRef<((credential: MediaCredential | null) => void) | null>(null);
  const started = useRef(false);

  /** Asks for a source's password until it's accepted. False if cancelled. */
  async function ensureCredential(source: CdnSource): Promise<boolean> {
    if (await invoke<boolean>("media_credential_exists", { source })) return true;
    let refusal: string | null = null;
    for (;;) {
      setCredential({ source, error: refusal });
      const entered = await new Promise<MediaCredential | null>((resolve) => {
        answer.current = resolve;
      });
      if (!entered) return false;
      try {
        await saveMediaCredential(source, entered, source.prefix ?? "");
        return true;
      } catch (caught) {
        refusal = caught instanceof Error ? caught.message : String(caught);
      }
    }
  }

  async function run() {
    const { root, config, chosen } = props;
    const needs = await libraryValidationNeeds(root, config, chosen);
    setNotApplicable(needs.notApplicable);
    if (needs.notApplicable) return;
    // Images already on a CDN get their sizes by uploading them there.
    for (const source of needs.sources) {
      if (!(await ensureCredential(source))) {
        setCredential(null);
        throw new Error(
          `Validating these items needs the storage password for ${source.label ?? source.name}.`,
        );
      }
    }
    setCredential(null);
    const validation = await props.onChange(async () => ({
      ...(await validateLibraryImages({ root, config, ...chosen }, setProgress)),
      moved: [],
      removed: [],
    }));
    setResult(validation);
    if (validation.updated.length > 0) props.onValidated();
  }

  useEffect(() => {
    if (started.current) return;
    started.current = true;
    void run().catch((caught) =>
      setError(caught instanceof Error ? caught.message : String(caught)),
    );
    // Runs once for the entries chosen when the dialog opened.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  return (
    <Dialog opened onClose={props.onClose} title="Validate items" size="sm">
      <Stack gap="sm">
        {notApplicable ? (
          <Text size="sm">{notApplicable}</Text>
        ) : error ? (
          <Alert color="red">{error}</Alert>
        ) : credential ? (
          <CdnCredentialForm
            key={credential.source.name + (credential.error ?? "")}
            source={credential.source}
            error={credential.error}
            purpose="upload"
            onSubmit={(entered) => answer.current?.(entered)}
          />
        ) : !result ? (
          <Group gap="xs">
            <Loader size="xs" />
            <Text size="sm">
              {progress
                ? `Checking ${progress.done} of ${count(progress.total, "item", "items")}…`
                : "Checking…"}
            </Text>
          </Group>
        ) : (
          <>
            <Text size="sm">
              {result.updated.length > 0
                ? `Updated ${count(result.updated.length, "item", "items")}.`
                : "Nothing needed updating."}{" "}
              {result.unchanged > 0 &&
                `${count(result.unchanged, "item was", "items were")} already correct.`}
            </Text>
            {result.failed.length > 0 && (
              <Alert color="red" title={`${count(result.failed.length, "item", "items")} failed`}>
                <List size="sm">
                  {result.failed.map((failure) => (
                    <List.Item key={failure.entryId}>
                      {failure.entryId}: {failure.message}
                    </List.Item>
                  ))}
                </List>
              </Alert>
            )}
          </>
        )}
        <Group justify="flex-end">
          <Button
            variant="default"
            disabled={!notApplicable && !result && !error}
            onClick={props.onClose}
          >
            Close
          </Button>
        </Group>
      </Stack>
    </Dialog>
  );
}
