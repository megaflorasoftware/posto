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
  DeleteFileMediaItemsDialog,
  DeleteImageLibraryAssetsDialog,
  FileMediaEditDialog,
  ImageLibraryBrowser,
  ImageLibraryEditDialog,
  MediaLibraryTabs,
  MoveFileMediaItemsDialog,
  MoveImageLibraryAssetsDialog,
  ValidateImageLibraryAssetsDialog,
  allItemsSelected,
  selectAllItems,
  selectedLibraryAssets,
  visibleLibraryItems,
  PUBLIC_MEDIA_TAB,
  SOURCE_MEDIA_TAB,
  staticFolderTab,
  PublicMediaBrowser,
  chooseAndImportPublicMedia,
  useImageLibraryAssets,
  usePublicMediaFiles,
  useSourceImageFiles,
} from "@posto/editor";

function SourceMediaPane(props: { root: string; folder: string; tabs: ReactNode }) {
  const state = useSourceImageFiles(props.root, props.folder);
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
          rootDirectory={state.sourceRoot}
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
  onBeforeChange: () => Promise<void>;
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
          onBeforeChange={props.onBeforeChange}
          onClose={() => setEditing(null)}
          onChanged={(options) => {
            void libraryState.refresh();
            props.onChanged(library, options);
          }}
        />
      )}
      {deleting && (
        <DeleteImageLibraryAssetsDialog
          libraryRoot={libraryRoot}
          assets={libraryState.assets.filter((asset) => selected.has(asset.metadataPath))}
          libraryAssets={libraryState.assets}
          cdn={{ root: props.root, sources: props.project.config.cdnSources ?? [] }}
          directories={[...selectedDirectories]}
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
          library={library}
          sources={props.project.config.cdnSources ?? []}
          assets={selectedLibraryAssets(libraryState.assets, selected, selectedDirectories)}
          onBeforeChange={props.onBeforeChange}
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
          onBeforeMove={props.onBeforeChange}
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
  onBeforeChange: () => Promise<void>;
  onChanged: (options?: { silent?: boolean }) => void;
}) {
  const state = usePublicMediaFiles(props.root, props.folder);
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
    let importedAny = false;
    try {
      await chooseAndImportPublicMedia(props.root, state.publicRoot, currentDirectory, {
        onImported: () => {
          importedAny = true;
        },
      });
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      try {
        if (importedAny) {
          await state.refresh();
          props.onChanged();
        }
      } catch (caught) {
        setError(caught instanceof Error ? caught.message : String(caught));
      } finally {
        setImporting(false);
      }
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
          rootDirectory={state.publicRoot}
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
          libraryRoot={state.publicRoot}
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
        <DeleteFileMediaItemsDialog
          mediaRoot={state.publicRoot}
          files={state.files.filter((file) => selected.has(file.path))}
          directories={[...selectedDirectories]}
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
          mediaRoot={state.publicRoot}
          file={editing}
          onBeforeChange={props.onBeforeChange}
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
          mediaRoot={state.publicRoot}
          directories={state.directories}
          files={state.files}
          movingFiles={state.files.filter((file) => selected.has(file.path))}
          movingDirectories={[...selectedDirectories]}
          onBeforeChange={props.onBeforeChange}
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
  onBeforeChange: () => Promise<void>;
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
      onBeforeChange={props.onBeforeChange}
      onChanged={(changedLibrary, options) => props.onChanged(changedLibrary, options)}
    />
  ) : effectiveSelected === SOURCE_MEDIA_TAB && source !== null ? (
    <SourceMediaPane key={SOURCE_MEDIA_TAB} root={props.root} folder={source} tabs={tabs} />
  ) : (
    <PublicMediaPane
      key={effectiveSelected}
      root={props.root}
      config={config}
      folder={(folder ?? layout.staticFolders[0]).path}
      tabs={tabs}
      onBeforeChange={props.onBeforeChange}
      onChanged={(options) => props.onChanged(null, options)}
    />
  );
}
