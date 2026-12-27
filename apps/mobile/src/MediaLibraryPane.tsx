import { layoutOf, sourceFolder } from "@posto/core/media/layout";
import { useState, type ReactNode } from "react";
import { Alert, Button, Text } from "@mantine/core";
import { FolderPlus, MousePointer2, Upload } from "lucide-react";
import type { LoadedProject } from "@posto/core/project/project";
import type { MediaLibrary, SiteConfig } from "@posto/core/site/config";
import type { ImageLibraryAsset } from "@posto/core/project/mediaLibrary";
import type { FileEntry, FileGroup } from "@posto/ipc";
import {
  CreateImageLibraryFolderDialog,
  DeleteMediaDialog,
  FileMediaEditDialog,
  ImageLibraryBrowser,
  ImageLibraryEditDialog,
  MediaLibraryTabs,
  MoveFileMediaItemsDialog,
  MoveImageLibraryAssetsDialog,
  ValidateImageLibraryAssetsDialog,
  allItemsSelected,
  selectAllItems,
  visibleLibraryItems,
  PUBLIC_MEDIA_TAB,
  SOURCE_MEDIA_TAB,
  staticFolderTab,
  PublicMediaBrowser,
  chooseAndImportMedia,
  deleteLibraryImages,
  deleteMedia,
  useImageLibraryAssets,
  useMediaFolder,
  type RunChange,
} from "@posto/editor";

function SourceMediaPane(props: {
  root: string;
  config: SiteConfig;
  folder: string;
  tabs: ReactNode;
}) {
  const state = useMediaFolder(props.root, props.config, props.folder);
  const [currentDirectory, setCurrentDirectory] = useState("");
  return (
    <div className="mobile-media-pane">
      <div className="mobile-media-pane-scroll">
        {state.error && (
          <Alert color="red" m="xs">
            Could not read source images: {state.error}
          </Alert>
        )}
        <PublicMediaBrowser
          rootDirectory={state.directoryRoot}
          currentDirectory={currentDirectory}
          directories={state.directories}
          files={state.files}
          toolbar={props.tabs}
          onDirectoryChange={setCurrentDirectory}
        />
      </div>
    </div>
  );
}

/** Mobile image-library browser with the shared grid and sticky actions. */
function LibraryMediaPane(props: {
  root: string;
  project: LoadedProject;
  groups: FileGroup[];
  library: MediaLibrary;
  tabs: ReactNode;
  onImport: (library: MediaLibrary) => void;
  onChange: RunChange;
  onChanged: (library: MediaLibrary, options?: { silent?: boolean }) => void;
}) {
  const [currentDirectory, setCurrentDirectory] = useState("");
  const [creatingFolder, setCreatingFolder] = useState(false);
  const [editing, setEditing] = useState<ImageLibraryAsset | null>(null);
  const [selectionMode, setSelectionMode] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [selectedDirectories, setSelectedDirectories] = useState<Set<string>>(() => new Set());
  const [deleting, setDeleting] = useState(false);
  const [moving, setMoving] = useState(false);
  const [validating, setValidating] = useState(false);
  const library = props.library;
  const libraryState = useImageLibraryAssets(props.root, library);
  const libraryRoot = `${props.root}/${library.base}`;
  const visible = visibleLibraryItems(
    libraryRoot,
    currentDirectory,
    libraryState.directories,
    libraryState.assets,
  );
  const chosen = {
    library: library.collection,
    entries: [...selected],
    folders: [...selectedDirectories],
  };
  const everythingSelected = allItemsSelected(visible, selected, selectedDirectories);
  const toggleAll = () => {
    if (everythingSelected) {
      setSelected(new Set());
      setSelectedDirectories(new Set());
      return;
    }
    const next = selectAllItems(visible, selected, selectedDirectories);
    setSelected(next.selected);
    setSelectedDirectories(next.selectedDirectories);
  };
  const selectAllButton = (
    <Button
      fullWidth
      variant="subtle"
      disabled={visible.assetIds.length + visible.folders.length === 0}
      onClick={toggleAll}
    >
      {everythingSelected ? "Deselect all items" : "Select all items"}
    </Button>
  );

  return (
    <div className="mobile-media-pane">
      <div className="mobile-media-pane-scroll">
        {libraryState.error && (
          <Text c="red" size="sm">
            Could not read image library: {libraryState.error}
          </Text>
        )}
        <ImageLibraryBrowser
          rootDirectory={libraryRoot}
          currentDirectory={currentDirectory}
          directories={libraryState.directories}
          assets={libraryState.assets}
          toolbar={props.tabs}
          onDirectoryChange={setCurrentDirectory}
          onEdit={setEditing}
          selectionMode={selectionMode}
          selectedAssetIds={selected}
          selectedDirectoryPaths={selectedDirectories}
          onToggleSelection={(asset) =>
            setSelected((current) => {
              const next = new Set(current);
              if (next.has(asset.metadataPath)) next.delete(asset.metadataPath);
              else next.add(asset.metadataPath);
              return next;
            })
          }
          onToggleDirectorySelection={(directory) => {
            setSelectedDirectories((current) => {
              const next = new Set(current);
              if (next.has(directory)) next.delete(directory);
              else {
                for (const selectedDirectory of next) {
                  if (selectedDirectory.startsWith(`${directory}/`)) next.delete(selectedDirectory);
                }
                next.add(directory);
              }
              return next;
            });
            setSelected(
              (current) =>
                new Set(
                  [...current].filter((metadataPath) => !metadataPath.startsWith(`${directory}/`)),
                ),
            );
          }}
        />
      </div>
      <div className="mobile-media-pane-footer">
        {selected.size + selectedDirectories.size > 0 ? (
          <div className="media-selection-actions">
            {selectAllButton}
            <div className="media-secondary-actions">
              <Button fullWidth variant="default" onClick={() => setValidating(true)}>
                Validate items
              </Button>
              <Button fullWidth variant="default" onClick={() => setMoving(true)}>
                Move items
              </Button>
            </div>
            <Button fullWidth color="red" onClick={() => setDeleting(true)}>
              Delete items
            </Button>
          </div>
        ) : (
          <div className="media-primary-actions">
            {selectionMode && selectAllButton}
            <div className="media-secondary-actions">
              <Button
                fullWidth
                variant={selectionMode ? "light" : "default"}
                leftSection={<MousePointer2 size={18} />}
                onClick={() => {
                  setSelected(new Set());
                  setSelectedDirectories(new Set());
                  setSelectionMode((current) => !current);
                }}
              >
                Select
              </Button>
              <Button
                fullWidth
                variant="default"
                leftSection={<FolderPlus size={18} />}
                onClick={() => setCreatingFolder(true)}
              >
                New folder
              </Button>
            </div>
            <Button
              fullWidth
              leftSection={<Upload size={18} />}
              onClick={() => props.onImport(library)}
            >
              Import images
            </Button>
          </div>
        )}
      </div>
      {creatingFolder && (
        <CreateImageLibraryFolderDialog
          libraryRoot={libraryRoot}
          currentDirectory={currentDirectory}
          onClose={() => setCreatingFolder(false)}
          onCreated={() => void libraryState.refresh()}
        />
      )}
      {editing && (
        <ImageLibraryEditDialog
          root={props.root}
          library={library}
          project={props.project}
          groups={props.groups}
          asset={editing}
          onChange={props.onChange}
          onClose={() => setEditing(null)}
          onChanged={(options) => {
            void libraryState.refresh();
            props.onChanged(library, options);
          }}
        />
      )}
      {deleting && (
        <DeleteMediaDialog
          count={selected.size + selectedDirectories.size}
          onDelete={(agreed) => {
            const change = { ...chosen, agreed };
            return props.onChange(() =>
              deleteLibraryImages(props.root, props.project.config, change),
            );
          }}
          onClose={() => setDeleting(false)}
          onDeleted={() => {
            setSelected(new Set());
            setSelectedDirectories(new Set());
            setSelectionMode(false);
            void libraryState.refresh();
            props.onChanged(library, { silent: true });
          }}
        />
      )}
      {validating && (
        <ValidateImageLibraryAssetsDialog
          root={props.root}
          config={props.project.config}
          chosen={chosen}
          onChange={props.onChange}
          onClose={() => setValidating(false)}
          onValidated={() => {
            void libraryState.refresh();
            props.onChanged(library);
          }}
        />
      )}
      {moving && (
        <MoveImageLibraryAssetsDialog
          root={props.root}
          library={library}
          project={props.project}
          libraryRoot={libraryRoot}
          directories={libraryState.directories}
          assets={libraryState.assets}
          movingAssets={libraryState.assets.filter((asset) => selected.has(asset.metadataPath))}
          movingDirectories={[...selectedDirectories]}
          onClose={() => setMoving(false)}
          onChange={props.onChange}
          onRefresh={() => void libraryState.refresh()}
          onMoved={() => {
            setSelected(new Set());
            setSelectedDirectories(new Set());
            setSelectionMode(false);
            void libraryState.refresh();
            props.onChanged(library);
          }}
        />
      )}
    </div>
  );
}

function PublicMediaPane(props: {
  root: string;
  config: SiteConfig;
  /** The static folder it shows, relative to the site. */
  folder: string;
  tabs: ReactNode;
  onChange: RunChange;
  onChanged: (options?: { silent?: boolean }) => void;
}) {
  const state = useMediaFolder(props.root, props.config, props.folder);
  const [currentDirectory, setCurrentDirectory] = useState("");
  const [creatingFolder, setCreatingFolder] = useState(false);
  const [importing, setImporting] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [selectionMode, setSelectionMode] = useState(false);
  const [selected, setSelected] = useState<Set<string>>(() => new Set());
  const [selectedDirectories, setSelectedDirectories] = useState<Set<string>>(() => new Set());
  const [deleting, setDeleting] = useState(false);
  const [moving, setMoving] = useState(false);
  const [editing, setEditing] = useState<FileEntry | null>(null);

  const importFiles = async () => {
    setImporting(true);
    setError(null);
    try {
      const { folder } = props;
      const input = { folder, directory: currentDirectory };
      const imported = await chooseAndImportMedia(props.root, props.config, input);
      if (imported.length > 0) props.onChanged();
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      // Some can be there when others failed.
      await state.refresh();
      setImporting(false);
    }
  };

  return (
    <div className="mobile-media-pane">
      <div className="mobile-media-pane-scroll">
        {(error || state.error) && (
          <Alert color="red" m="xs">
            {error ?? `Could not read the site's media: ${state.error}`}
          </Alert>
        )}
        <PublicMediaBrowser
          rootDirectory={state.directoryRoot}
          currentDirectory={currentDirectory}
          directories={state.directories}
          files={state.files}
          toolbar={props.tabs}
          onDirectoryChange={setCurrentDirectory}
          onEdit={setEditing}
          selectionMode={selectionMode}
          selectedFilePaths={selected}
          selectedDirectoryPaths={selectedDirectories}
          onToggleFileSelection={(file) =>
            setSelected((current) => {
              const next = new Set(current);
              if (next.has(file.path)) next.delete(file.path);
              else next.add(file.path);
              return next;
            })
          }
          onToggleDirectorySelection={(directory) => {
            setSelectedDirectories((current) => {
              const next = new Set(current);
              if (next.has(directory)) next.delete(directory);
              else {
                for (const selectedDirectory of next) {
                  if (selectedDirectory.startsWith(`${directory}/`)) next.delete(selectedDirectory);
                }
                next.add(directory);
              }
              return next;
            });
            setSelected(
              (current) =>
                new Set([...current].filter((path) => !path.startsWith(`${directory}/`))),
            );
          }}
        />
      </div>
      <div className="mobile-media-pane-footer">
        {selected.size + selectedDirectories.size > 0 ? (
          <div className="media-selection-actions">
            <Button fullWidth variant="default" onClick={() => setMoving(true)}>
              Move items
            </Button>
            <Button fullWidth color="red" onClick={() => setDeleting(true)}>
              Delete items
            </Button>
          </div>
        ) : (
          <div className="media-primary-actions">
            <div className="media-secondary-actions">
              <Button
                fullWidth
                variant={selectionMode ? "light" : "default"}
                leftSection={<MousePointer2 size={18} />}
                onClick={() => {
                  setSelected(new Set());
                  setSelectedDirectories(new Set());
                  setSelectionMode((current) => !current);
                }}
              >
                Select
              </Button>
              <Button
                fullWidth
                variant="default"
                leftSection={<FolderPlus size={18} />}
                onClick={() => setCreatingFolder(true)}
              >
                New folder
              </Button>
            </div>
            <Button
              fullWidth
              leftSection={<Upload size={18} />}
              loading={importing}
              onClick={() => void importFiles()}
            >
              Import files
            </Button>
          </div>
        )}
      </div>
      {creatingFolder && (
        <CreateImageLibraryFolderDialog
          libraryRoot={state.directoryRoot}
          repositoryRoot={props.root}
          currentDirectory={currentDirectory}
          onClose={() => setCreatingFolder(false)}
          onCreated={() => {
            void state.refresh();
            props.onChanged();
          }}
        />
      )}
      {deleting && (
        <DeleteMediaDialog
          count={selected.size + selectedDirectories.size}
          onDelete={(agreed) => {
            const change = {
              folder: props.folder,
              files: [...selected],
              folders: [...selectedDirectories],
              agreed,
            };
            return props.onChange(() => deleteMedia(props.root, props.config, change));
          }}
          onClose={() => setDeleting(false)}
          onDeleted={() => {
            setSelected(new Set());
            setSelectedDirectories(new Set());
            setSelectionMode(false);
            void state.refresh();
            props.onChanged({ silent: true });
          }}
        />
      )}
      {editing && (
        <FileMediaEditDialog
          root={props.root}
          config={props.config}
          folder={props.folder}
          file={editing}
          onChange={props.onChange}
          onClose={() => setEditing(null)}
          onChanged={(options) => {
            void state.refresh();
            props.onChanged(options);
          }}
        />
      )}
      {moving && (
        <MoveFileMediaItemsDialog
          root={props.root}
          config={props.config}
          folder={props.folder}
          directories={state.directories}
          files={state.files}
          movingFiles={state.files.filter((file) => selected.has(file.path))}
          movingDirectories={[...selectedDirectories]}
          onChange={props.onChange}
          onClose={() => setMoving(false)}
          onRefresh={() => void state.refresh()}
          onMoved={() => {
            setSelected(new Set());
            setSelectedDirectories(new Set());
            setSelectionMode(false);
            void state.refresh();
            props.onChanged();
          }}
        />
      )}
    </div>
  );
}

export function MediaLibraryPane(props: {
  root: string;
  project: LoadedProject;
  groups: FileGroup[];
  onImport: (library: MediaLibrary) => void;
  onChange: RunChange;
  onChanged: (library: MediaLibrary | null, options?: { silent?: boolean }) => void;
}) {
  const { config, staticFolders } = props.project;
  const libraries = config.mediaLibraries ?? [];
  const layout = layoutOf(config);
  const source = sourceFolder(layout);
  const showSource = source !== null;
  const [selected, setSelected] = useState(
    libraries[0]?.collection ?? (showSource ? SOURCE_MEDIA_TAB : PUBLIC_MEDIA_TAB),
  );
  const library = libraries.find((candidate) => candidate.collection === selected);
  const folder = staticFolders.slice(1).find(({ path }) => staticFolderTab(path) === selected);
  const effectiveSelected =
    library || folder
      ? selected
      : selected === SOURCE_MEDIA_TAB && showSource
        ? SOURCE_MEDIA_TAB
        : PUBLIC_MEDIA_TAB;
  const tabs = (
    <MediaLibraryTabs
      layout={layout}
      libraries={libraries}
      showSource={showSource}
      staticFolders={staticFolders}
      selected={effectiveSelected}
      onSelect={setSelected}
    />
  );
  return library ? (
    <LibraryMediaPane
      key={library.collection}
      root={props.root}
      project={props.project}
      groups={props.groups}
      library={library}
      tabs={tabs}
      onImport={props.onImport}
      onChange={props.onChange}
      onChanged={(changedLibrary, options) => props.onChanged(changedLibrary, options)}
    />
  ) : effectiveSelected === SOURCE_MEDIA_TAB && source !== null ? (
    <SourceMediaPane
      key={SOURCE_MEDIA_TAB}
      root={props.root}
      config={config}
      folder={source}
      tabs={tabs}
    />
  ) : (
    <PublicMediaPane
      key={effectiveSelected}
      root={props.root}
      config={config}
      folder={(folder ?? layout.staticFolders[0]).path}
      tabs={tabs}
      onChange={props.onChange}
      onChanged={(options) => props.onChanged(null, options)}
    />
  );
}
