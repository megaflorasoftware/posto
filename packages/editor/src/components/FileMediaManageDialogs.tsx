import type { SiteConfig } from "@posto/core/site/config";
import { useReducer, useState } from "react";
import { Alert, Button, Group, Stack, Text, TextInput } from "@mantine/core";
import { Trash2 } from "lucide-react";
import { deleteFileMediaDirectory, deleteFileMediaItem, type FileEntry } from "@posto/ipc";
import { normalizeFilePath } from "../filePaths";
import { moveMedia, renameMedia } from "../mediaChanges";
import { Dialog } from "./Dialog";
import { MediaChangeNotice, useMediaChange } from "./MediaChange";
import { FileMediaBrowser, FileMediaPreview } from "./PublicMediaBrowser";

export function FileMediaEditDialog(props: {
  root: string;
  config: SiteConfig;
  mediaRoot: string;
  file: FileEntry;
  onBeforeChange: () => Promise<void>;
  onClose: () => void;
  onChanged: (options?: { silent?: boolean }) => void;
}) {
  const [filename, setFilename] = useReducer(
    (_current: string, next: string) => next,
    props.file.name,
  );
  const [deleting, setDeleting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const originalExtension = props.file.name.slice(props.file.name.lastIndexOf(".") + 1);
  const candidateExtension = filename.slice(filename.lastIndexOf(".") + 1);
  const filenameError =
    !filename ||
    filename === "." ||
    filename === ".." ||
    filename.startsWith(".") ||
    /[\\/]/.test(filename) ||
    candidateExtension.toLowerCase() !== originalExtension.toLowerCase()
      ? `Use a visible filename ending in .${originalExtension}`
      : null;

  const renaming = useMediaChange({
    change: async (agreed) => {
      await props.onBeforeChange();
      return renameMedia(props.root, props.config, {
        mediaRoot: props.mediaRoot,
        path: normalizeFilePath(props.file.path),
        filename,
        agreed,
      });
    },
    onDone: () => {
      props.onChanged();
      props.onClose();
    },
  });
  const save = () => {
    if (filenameError) return;
    if (filename === props.file.name) props.onClose();
    else void renaming.run();
  };

  const remove = async () => {
    setDeleting(true);
    setError(null);
    try {
      await deleteFileMediaItem({ mediaRoot: props.mediaRoot, path: props.file.path });
      props.onChanged({ silent: true });
      props.onClose();
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setDeleting(false);
    }
  };
  return (
    <Dialog opened onClose={props.onClose} title={`Edit ${props.file.name}`} size="xl">
      <MediaChangeNotice error={error ?? renaming.error} question={renaming.question} />
      <div className="image-library-import-details">
        <div className="image-library-import-preview">
          <FileMediaPreview file={props.file} />
        </div>
        <div className="image-library-import-form">
          <TextInput
            size="xs"
            label="Filename"
            value={filename}
            error={filenameError}
            onChange={(event) => {
              renaming.forget();
              setFilename(event.currentTarget.value);
            }}
          />
          <Group justify="space-between" mt="md">
            <Button
              color="red"
              variant="subtle"
              leftSection={<Trash2 size={16} />}
              loading={deleting}
              disabled={renaming.pending}
              onClick={() => void remove()}
            >
              Delete file
            </Button>
            <Button
              loading={renaming.pending}
              disabled={!!filenameError || deleting}
              onClick={save}
            >
              {renaming.question ? "Rename anyway" : "Save changes"}
            </Button>
          </Group>
        </div>
      </div>
    </Dialog>
  );
}

export function DeleteFileMediaItemsDialog(props: {
  mediaRoot: string;
  files: FileEntry[];
  directories: string[];
  onClose: () => void;
  onDeleted: () => void;
}) {
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const count = props.files.length + props.directories.length;

  const remove = async () => {
    setPending(true);
    setError(null);
    let deletedAny = false;
    try {
      for (const file of props.files) {
        await deleteFileMediaItem({ mediaRoot: props.mediaRoot, path: file.path });
        deletedAny = true;
      }
      for (const directoryPath of props.directories) {
        await deleteFileMediaDirectory({
          mediaRoot: props.mediaRoot,
          path: directoryPath,
        });
        deletedAny = true;
      }
      props.onClose();
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      if (deletedAny) props.onDeleted();
      setPending(false);
    }
  };

  return (
    <Dialog
      opened
      onClose={props.onClose}
      title={count === 1 ? "Delete item?" : `Delete ${count} items?`}
      size="sm"
    >
      <Stack gap="sm">
        {error && <Alert color="red">{error}</Alert>}
        <Text size="sm">
          This deletes the selected {count === 1 ? "item" : "items"} and everything inside selected
          folders from the project. This cannot be undone in Posto.
        </Text>
        <Group justify="flex-end">
          <Button variant="default" onClick={props.onClose}>
            Cancel
          </Button>
          <Button
            color="red"
            leftSection={<Trash2 size={16} />}
            loading={pending}
            onClick={() => void remove()}
          >
            {count === 1 ? "Delete item" : "Delete items"}
          </Button>
        </Group>
      </Stack>
    </Dialog>
  );
}

export function MoveFileMediaItemsDialog(props: {
  root: string;
  config: SiteConfig;
  mediaRoot: string;
  directories: string[];
  files: FileEntry[];
  movingFiles: FileEntry[];
  movingDirectories: string[];
  onBeforeChange: () => Promise<void>;
  onClose: () => void;
  onRefresh: () => void;
  onMoved: () => void;
}) {
  const [currentDirectory, setCurrentDirectory] = useState("");
  const count = props.movingFiles.length + props.movingDirectories.length;
  const moving = useMediaChange({
    change: async (agreed) => {
      await props.onBeforeChange();
      const { mediaRoot } = props;
      const root = normalizeFilePath(mediaRoot).replace(/\/+$/, "");
      return moveMedia(props.root, props.config, {
        mediaRoot,
        files: props.movingFiles.map((file) => file.path),
        folders: props.movingDirectories,
        destination: [root, currentDirectory].filter(Boolean).join("/"),
        agreed,
      });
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
      <FileMediaBrowser
        rootDirectory={props.mediaRoot}
        currentDirectory={currentDirectory}
        directories={props.directories}
        files={props.files}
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
