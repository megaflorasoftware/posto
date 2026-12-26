import type { SiteConfig } from "@posto/core/site/config";
import { useReducer, useState } from "react";
import { Button, Group, Text, TextInput } from "@mantine/core";
import { Trash2 } from "lucide-react";
import { siteFolder } from "@posto/core/media/layout";
import type { FileEntry } from "@posto/ipc";
import type { RunChange } from "../fileChanges";
import { deleteMedia, moveMedia, renameMedia } from "../mediaChanges";
import { Dialog } from "./Dialog";
import { MediaChangeNotice, useMediaChange } from "./MediaChange";
import { FileMediaBrowser, FileMediaPreview } from "./PublicMediaBrowser";

export function FileMediaEditDialog(props: {
  root: string;
  config: SiteConfig;
  /** The folder of static files it's in, relative to the site. */
  folder: string;
  file: FileEntry;
  onChange: RunChange;
  onClose: () => void;
  onChanged: (options?: { silent?: boolean }) => void;
}) {
  const [filename, setFilename] = useReducer(
    (_current: string, next: string) => next,
    props.file.name,
  );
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
    change: (agreed) => {
      const { folder, file } = props;
      const change = { folder, path: file.path, filename, agreed };
      return props.onChange(() => renameMedia(props.root, props.config, change));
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

  const deleting = useMediaChange({
    change: (agreed) => {
      const change = { folder: props.folder, files: [props.file.path], folders: [], agreed };
      return props.onChange(() => deleteMedia(props.root, props.config, change));
    },
    onDone: () => {
      props.onChanged({ silent: true });
      props.onClose();
    },
  });
  return (
    <Dialog opened onClose={props.onClose} title={`Edit ${props.file.name}`} size="xl">
      <MediaChangeNotice error={deleting.error ?? renaming.error} question={renaming.question} />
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
              loading={deleting.pending}
              disabled={renaming.pending}
              onClick={() => void deleting.run()}
            >
              Delete file
            </Button>
            <Button
              loading={renaming.pending}
              disabled={!!filenameError || deleting.pending}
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

export function MoveFileMediaItemsDialog(props: {
  root: string;
  config: SiteConfig;
  /** The folder of static files they're in, relative to the site. */
  folder: string;
  directories: string[];
  files: FileEntry[];
  movingFiles: FileEntry[];
  movingDirectories: string[];
  onChange: RunChange;
  onClose: () => void;
  onRefresh: () => void;
  onMoved: () => void;
}) {
  const [currentDirectory, setCurrentDirectory] = useState("");
  const count = props.movingFiles.length + props.movingDirectories.length;
  const mediaRoot = siteFolder(props.root, props.folder);
  const moving = useMediaChange({
    change: (agreed) => {
      const change = {
        folder: props.folder,
        files: props.movingFiles.map((file) => file.path),
        folders: props.movingDirectories,
        destination: [mediaRoot, currentDirectory].filter(Boolean).join("/"),
        agreed,
      };
      return props.onChange(() => moveMedia(props.root, props.config, change));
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
        rootDirectory={mediaRoot}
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
