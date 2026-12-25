import { layoutOf } from "@posto/core/media/layout";
import {
  Alert,
  Button,
  Center,
  Group,
  Loader,
  Modal,
  ScrollArea,
  Stack,
  Text,
} from "@mantine/core";
import { notifications } from "@mantine/notifications";
import {
  BranchConflictDialog,
  CollectionOrderDialog,
  CollectionSettingsDialog,
  DirectoryBrowser,
  EditorPane,
  ImageLibraryImportDialog,
  PublishModal,
  createDataDocumentEntry,
  defaultEditorTabForFile,
  deleteDataDocumentEntry,
  editorTabsForFile,
  orderableCollections,
  refreshImageLibraryAssets,
  resolveEditorTab,
  SchemaDiagnostics,
  sidebarDisplayTree,
  useBranches,
  useCurrentFile,
  useGitSync,
  useProject,
  affectedBy,
  collectionNamed,
  collectionOf,
  planNewFile,
  renameTarget,
  repositoryProjects,
  WorkspaceChooser,
  FileTree,
  type EditorTab,
} from "@posto/editor";
import { renamedFilename, type MediaLibrary, type ContentEntry } from "@posto/core/pagescms/config";
import { parseFile } from "@posto/core/pagescms/frontmatter";
import type { ProjectCandidate, RepositoryProjects } from "@posto/core/project/project";
import { invoke } from "@posto/ipc";
import type {
  ChangedFile,
  FileEntry,
  FileGroup,
  GitHubRepo,
  ImageLibraryImportResult,
} from "@posto/ipc";
import {
  CloudDownload,
  GitCommitHorizontal,
  RefreshCw,
  SlidersHorizontal,
  TriangleAlert,
} from "lucide-react";
import { DeploymentStatus } from "./DeploymentStatus";
import { MediaLibraryPane } from "./MediaLibraryPane";
import { BranchDrawer } from "./components/BranchDrawer";
import { RepoHeader } from "./components/RepoHeader";
import { RepoSettings } from "./components/RepoSettings";
import { usePullRefresh } from "./hooks/usePullRefresh";
import { useEffect, useEffectEvent, useMemo, useRef, useState } from "react";

const TRANSIENT_NOTICE_MS = 5_000;

type Props = {
  root: string;
  repo: GitHubRepo | null;
  developerMode: boolean;
  onChangeRepo: () => void;
  onRedownloadRepo: () => Promise<void>;
  onRemoveRepo: () => Promise<void>;
};

function message(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function notifyError(notification: string) {
  notifications.show({
    message: notification,
    color: "red",
    autoClose: false,
    withCloseButton: true,
  });
}

export default function RepoHome({
  root: repoRoot,
  repo,
  developerMode,
  onChangeRepo,
  onRedownloadRepo,
  onRemoveRepo,
}: Props) {
  const [root, setWorkDir] = useState(repoRoot);
  const [workspaceCandidates, setWorkspaceCandidates] = useState<ProjectCandidate[] | null>(null);
  const workspaceChooserFromSettings = useRef(false);
  const [browsingWorkspace, setBrowsingWorkspace] = useState(false);
  const [loading, setLoading] = useState(true);
  const selectionGenerationRef = useRef(0);
  const [hasMultipleProjects, setHasMultipleProjects] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [status, setStatus] = useState<string | null>(null);
  const [publishOpen, setPublishOpen] = useState(false);
  const [repairError, setRepairError] = useState<string | null>(null);
  const [redownloading, setRedownloading] = useState(false);
  const [confirmingRemoveRepo, setConfirmingRemoveRepo] = useState(false);
  const [removingRepo, setRemovingRepo] = useState(false);
  const [showEditor, setShowEditor] = useState(false);
  const [showSettings, setShowSettings] = useState(false);
  const [branchDrawerOpen, setBranchDrawerOpen] = useState(false);
  const [showDeployments, setShowDeployments] = useState(false);
  const [showMedia, setShowMedia] = useState(false);
  const [checkingChanges, setCheckingChanges] = useState(false);
  // `.posto` settings dialogs: one per collection, one for workspace order.
  const [settingsFor, setSettingsFor] = useState<{
    collection: ContentEntry;
    files: FileEntry[];
  } | null>(null);
  const [orderOpen, setOrderOpen] = useState(false);
  const [componentSchemaVersion, setComponentSchemaVersion] = useState(0);
  const [siteUrlVersion, setSiteUrlVersion] = useState(0);
  const [importLibrary, setImportLibrary] = useState<MediaLibrary | null>(null);
  const [editorTab, setEditorTab] = useState<EditorTab>("content");
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const site = useProject(setError);
  /** The collection of an open file that isn't among the listed ones: it was
   * just renamed, or the list doesn't show its type. */
  const [unlisted, setUnlisted] = useState<{ path: string; collection: string | null } | null>(
    null,
  );

  useEffect(() => {
    if (developerMode) return;
    setEditorTab("content");
    setSettingsFor(null);
    setOrderOpen(false);
  }, [developerMode]);

  async function scanRepository(): Promise<RepositoryProjects> {
    const found = await repositoryProjects(repoRoot);
    setHasMultipleProjects(found.projects.length > 1);
    return found;
  }

  async function reloadProject(dir: string) {
    try {
      await site.load(dir);
    } catch (loadError) {
      setError(`Could not inspect project: ${message(loadError)}`);
    }
  }

  async function refreshAfterPull(dir: string) {
    const generation = selectionGenerationRef.current;
    try {
      const { projects: candidates } = await scanRepository();
      if (generation !== selectionGenerationRef.current) return;
      if (!(await invoke<boolean>("path_exists", { path: dir, kind: "directory" }))) {
        currentFile.clearPendingSave();
        currentFile.closeFile();
        site.clear();
        setShowEditor(false);
        workspaceChooserFromSettings.current = false;
        setBrowsingWorkspace(false);
        setWorkspaceCandidates(candidates);
        return;
      }
      setWorkspaceCandidates((current) => (current ? candidates : current));
      await reloadProject(dir);
      if (generation !== selectionGenerationRef.current) return;
      setSiteUrlVersion((version) => version + 1);
    } catch (refreshError) {
      setError(`Could not refresh workspace: ${message(refreshError)}`);
    }
  }

  /** Reads again what a saved file has a part in. */
  async function refreshAffected(path: string) {
    const scopes = await affectedBy(root, site.current(), [path]).catch(() => new Set<string>());
    if (scopes.has("siteUrl")) setSiteUrlVersion((version) => version + 1);
    if (scopes.has("componentSchemas")) setComponentSchemaVersion((version) => version + 1);
    if (scopes.has("projectType") || scopes.has("derivedConfig")) await reloadProject(root);
    else if (scopes.has("dataDocuments")) await site.refreshFiles(root);
  }

  const currentFile = useCurrentFile({
    onAfterSave(path, content) {
      site.updateSidebarTitle(path, content);
      void refreshAffected(path);
      // Frontmatter drives template-derived filenames; each (already
      // debounced) save is the moment to bring the name back in line.
      void renameForTemplate(path, content);
    },
    onOpened(path, _content, file) {
      setEditorTab(defaultEditorTabForFile(path, file?.dataEntry));
    },
    onOpenError: setError,
  });
  const git = useGitSync(root, {
    onStatus: (message) => setStatus(message),
    beforeSync: () => currentFile.flushPendingSave(),
    afterPull: refreshAfterPull,
    // Publish progress lives on the Publish button; only failures surface.
    onPublishError: setStatus,
    media: {
      config: () => site.current().config,
      groups: () => site.groupsRef.current,
    },
  });
  const branches = useBranches(root, {
    onError: notifyError,
    async onSwitched(dir) {
      // The checkout rewrote the working tree; mobile has no dev server, so a
      // switch just reloads content and the git indicators.
      await refreshAfterPull(dir);
      void git.refreshLocalChanges(dir);
      void git.checkUpstream();
    },
  });
  const initializeRepository = useEffectEvent(
    async (generation: number, isActive: () => boolean) => {
      if (repo) {
        try {
          await invoke<string>("doctor_repo", { root: repoRoot, expectedUrl: repo.clone_url });
        } catch (checkError) {
          if (isActive()) setRepairError(message(checkError));
          if (isActive()) setLoading(false);
          return;
        }
      }
      try {
        const { decision } = await scanRepository();
        if (!isActive() || generation !== selectionGenerationRef.current) return;
        if (decision.kind === "choose") {
          workspaceChooserFromSettings.current = false;
          setWorkspaceCandidates(decision.candidates);
          return;
        }
        const remembered = await invoke<string | null>("get_work_dir", { root: repoRoot });
        const selectedRoot = remembered ?? decision.workDir;
        if (!(await site.load(selectedRoot))) return;
        if (isActive() && generation === selectionGenerationRef.current) {
          setWorkDir(selectedRoot);
          void git.refreshLocalChanges(selectedRoot);
        }
      } catch (checkError) {
        if (isActive()) setError(`Could not inspect project: ${message(checkError)}`);
      } finally {
        if (isActive()) setLoading(false);
      }
    },
  );

  useEffect(() => {
    const generation = ++selectionGenerationRef.current;
    let active = true;
    setLoading(true);
    setError(null);
    setRepairError(null);
    void initializeRepository(generation, () => active);
    return () => {
      active = false;
    };
    // The selected root is the only value that should restart initial loading.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [repoRoot]);

  async function chooseWorkspace(candidate: Pick<ProjectCandidate, "dir"> | null) {
    const generation = ++selectionGenerationRef.current;
    try {
      const selectedRoot = candidate?.dir ?? repoRoot;
      if (!(await site.load(selectedRoot))) return;
      if (generation !== selectionGenerationRef.current) return;
      setWorkDir(selectedRoot);
      setWorkspaceCandidates(null);
      workspaceChooserFromSettings.current = false;
      setBrowsingWorkspace(false);
      void invoke("set_last_root", { root: repoRoot, workDir: selectedRoot });
      void git.refreshLocalChanges(selectedRoot);
    } catch (chooseError) {
      setError(`Could not inspect project: ${message(chooseError)}`);
    }
  }

  async function openWorkspaceChooser() {
    try {
      const { projects } = await scanRepository();
      workspaceChooserFromSettings.current = true;
      setWorkspaceCandidates(projects);
      setShowSettings(false);
    } catch (workspaceError) {
      setError(`Could not inspect project: ${message(workspaceError)}`);
    }
  }

  async function browseWorkspace() {
    setBrowsingWorkspace(true);
  }

  async function chooseBrowsedWorkspace(dir: string) {
    try {
      await chooseWorkspace({ dir });
    } catch (workspaceError) {
      setError(`Could not inspect project: ${message(workspaceError)}`);
    }
  }

  const fileCount = useMemo(
    () => site.groups.reduce((total, group) => total + group.files.length, 0),
    [site.groups],
  );

  const config = site.loaded?.config ?? null;
  const { folders } = site.project;
  // Same ordering, labels, and `.posto` collection preferences as the
  // desktop sidebar.
  const displayTree = useMemo(
    () => sidebarDisplayTree(site.groups, config, root, folders),
    [site.groups, config, root, folders],
  );

  useEffect(() => {
    if (!status) return;
    const timer = window.setTimeout(() => setStatus(null), TRANSIENT_NOTICE_MS);
    return () => window.clearTimeout(timer);
  }, [status]);

  async function openPublish() {
    await currentFile.flushPendingSave();
    setPublishOpen(true);
    await git.loadChanges(root);
  }

  async function revert(file: ChangedFile) {
    if (!(await git.revertChange(root, file))) return;
    void reloadProject(root);
  }

  async function redownloadRepository() {
    setRedownloading(true);
    try {
      await onRedownloadRepo();
    } catch (removeError) {
      setRepairError(`Could not remove the damaged repository: ${message(removeError)}`);
    } finally {
      setRedownloading(false);
    }
  }

  async function removeRepository() {
    setRemovingRepo(true);
    try {
      currentFile.clearPendingSave();
      currentFile.closeFile();
      await onRemoveRepo();
    } catch (removeError) {
      setStatus(`Could not remove the repository: ${message(removeError)}`);
      setRemovingRepo(false);
      setConfirmingRemoveRepo(false);
    }
  }

  async function openFile(file: string | FileEntry) {
    setConfirmingDelete(false);
    await currentFile.openFile(file);
    const path = typeof file === "string" ? file : file.path;
    if (currentFile.filePathRef.current === path) setShowEditor(true);
  }

  // "New file" creates immediately — an "Untitled" entry with the
  // collection's defaults — and opens it; no dialog. The filename follows
  // the title (or whatever fields the template names) as the user edits.
  async function createNewFile(group: FileGroup) {
    if (group.dataCollection) {
      const collection = collectionNamed(site.current().config, group.dataCollection);
      if (!collection) return;
      try {
        const id = await createDataDocumentEntry(group, collection);
        await site.refreshFiles(root);
        const created = site.groupsRef.current
          .find((candidate) => candidate.dataCollection === group.dataCollection)
          ?.files.find((file) => file.dataEntry?.id === id);
        if (created) await openFile(created);
      } catch (createError) {
        setStatus(`Create failed: ${message(createError)}`);
      }
      return;
    }
    let path: string;
    try {
      const created = await planNewFile(root, site.current().config, group);
      await invoke("create_text_file", { ...created });
      path = created.path;
    } catch (createError) {
      setStatus(`Create failed: ${message(createError)}`);
      return;
    }
    await site.refreshFiles(root);
    await openFile(path);
  }

  // Keeps a template-derived filename in step with the frontmatter it's
  // derived from, riding the (debounced) autosave: rename on disk, retarget
  // the editor, refresh the file list.
  async function renameForTemplate(path: string, content: string) {
    if (currentFile.filePathRef.current !== path) return;
    const target = await renameTarget(root, site.current().config, path, content).catch(() => null);
    if (!target || currentFile.filePathRef.current !== path) return;
    // Another entry already owns the name; keep ours until the fields change.
    if (site.groupsRef.current.some((g) => g.files.some((f) => f.path === target))) {
      notifyError(`A file named ${target.slice(target.lastIndexOf("/") + 1)} already exists.`);
      return;
    }
    if (!(await moveOpenFile(path, target))) return;
    void site.refreshFiles(root);
    void git.refreshLocalChanges(root);
  }

  /** Renames the open file and finds its collection first, so its form stays
   * as it is. */
  async function moveOpenFile(from: string, to: string): Promise<boolean> {
    const collection = await collectionOf(root, site.current().config, to).catch(() => null);
    setUnlisted({ path: to, collection });
    return currentFile.renameOpenFile(from, to);
  }

  async function renameOpenFilename(filename: string): Promise<boolean> {
    const from = currentFile.filePathRef.current;
    if (!from || filename.includes("/")) return false;
    const target = from.slice(0, from.lastIndexOf("/") + 1) + filename;
    if (target === from) return true;
    if (site.groupsRef.current.some((group) => group.files.some((file) => file.path === target))) {
      notifyError(`A file named ${filename} already exists.`);
      return false;
    }
    if (!(await moveOpenFile(from, target))) {
      notifyError(`Could not rename the file to ${filename}.`);
      return false;
    }
    void site.refreshFiles(root);
    void git.refreshLocalChanges(root);
    return true;
  }

  function refreshFilenameTemplate(template: string) {
    const path = currentFile.filePathRef.current;
    if (!path || !entry) return;
    const parsed = parseFile(currentFile.fileContentRef.current);
    const raw = parsed.doc.toJSON() as unknown;
    if (parsed.error || !raw || typeof raw !== "object" || Array.isArray(raw)) {
      notifyError("Fix the file's frontmatter before refreshing its filename.");
      return;
    }
    const currentName = path.slice(path.lastIndexOf("/") + 1);
    const next = renamedFilename(template, entry, raw as Record<string, unknown>, currentName);
    if (next) void renameOpenFilename(next);
  }

  useEffect(() => {
    if (!confirmingRemoveRepo) return;
    const timer = setTimeout(() => setConfirmingRemoveRepo(false), 4000);
    return () => clearTimeout(timer);
  }, [confirmingRemoveRepo]);

  async function deleteOpenFile() {
    const path = currentFile.filePathRef.current;
    if (!path) return;
    setConfirmingDelete(false);
    // A pending autosave would recreate the file right after the delete.
    currentFile.clearPendingSave();
    try {
      const selected = site.groupsRef.current
        .flatMap((group) => group.files)
        .find((file) => (file.key ?? file.path) === currentFile.activeKey);
      if (selected?.dataEntry) await deleteDataDocumentEntry(selected);
      else await invoke("delete_file", { path });
    } catch (deleteError) {
      // The repo home screen is the only surface that shows status messages.
      setStatus(`Delete failed: ${message(deleteError)}`);
      setShowEditor(false);
      return;
    }
    currentFile.closeFile();
    setShowEditor(false);
    void site.refreshFiles(root);
    void git.refreshLocalChanges(root);
  }

  const pullRefresh = usePullRefresh(async () => {
    await Promise.all([git.checkUpstream(), git.refreshLocalChanges(root), reloadProject(root)]);
  });

  function closeEditor() {
    const pendingSave = currentFile.flushPendingSave();
    setShowEditor(false);
    setConfirmingDelete(false);
    currentFile.closeFile();
    setCheckingChanges(true);
    void pendingSave
      .then(() => git.refreshLocalChanges(root))
      .finally(() => setCheckingChanges(false));
  }

  function closeSecondaryView() {
    // Deployments and Media are pages reached from Settings, so back returns there.
    if (showDeployments) setShowDeployments(false);
    else if (showMedia) setShowMedia(false);
    else if (showEditor) closeEditor();
    else {
      setConfirmingRemoveRepo(false);
      setShowSettings(false);
    }
  }

  function leaveRepository() {
    void currentFile.flushPendingSave();
    currentFile.closeFile();
    setShowDeployments(false);
    setShowMedia(false);
    setShowSettings(false);
    onChangeRepo();
  }

  function navigateBack() {
    if (workspaceCandidates && browsingWorkspace) {
      setBrowsingWorkspace(false);
    } else if (workspaceCandidates && workspaceChooserFromSettings.current) {
      setWorkspaceCandidates(null);
      workspaceChooserFromSettings.current = false;
      setShowSettings(true);
    } else if (showEditor || showSettings || showDeployments || showMedia) {
      closeSecondaryView();
    } else {
      leaveRepository();
    }
  }

  function closeMediaImport() {
    setImportLibrary(null);
  }

  function importIntoLibrary(library: MediaLibrary) {
    setImportLibrary(library);
  }

  function imageImported(_result: ImageLibraryImportResult, library: MediaLibrary) {
    setStatus("Image imported. Publish when you are ready.");
    void git.refreshLocalChanges(root);
    void refreshImageLibraryAssets(root, library);
  }

  function publicMediaImported() {
    setStatus("Media imported. Publish when you are ready.");
    void git.refreshLocalChanges(root);
  }

  const { filePath, dataEntry } = currentFile;
  const listed = useMemo(
    () => site.groups.flatMap((group) => group.files).find((file) => file.path === filePath),
    [site.groups, filePath],
  );
  useEffect(() => {
    if (!filePath || dataEntry || listed || !config || unlisted?.path === filePath) return;
    let active = true;
    void collectionOf(root, config, filePath)
      .catch(() => null)
      .then((collection) => {
        if (active) setUnlisted({ path: filePath, collection });
      });
    return () => {
      active = false;
    };
  }, [root, config, filePath, dataEntry, listed, unlisted]);
  const entry = collectionNamed(
    config,
    dataEntry?.collection ??
      (listed ? listed.collection : unlisted?.path === filePath ? unlisted?.collection : null),
  );
  const openFileName =
    currentFile.dataEntry?.id ?? currentFile.filePath?.split("/").pop() ?? "File";
  const mobileEditorTabs = editorTabsForFile({
    filePath: currentFile.filePath,
    fileContent: currentFile.fileContent,
    entry,
    dataEntry: currentFile.dataEntry,
    developerMode,
  });
  const mobileActiveTab = resolveEditorTab(mobileEditorTabs, editorTab);

  return (
    <>
      <RepoHeader
        repoName={repo?.name ?? "Repository"}
        showEditor={showEditor}
        showSettings={showSettings}
        showDeployments={showDeployments}
        showMedia={showMedia}
        choosingWorkspace={workspaceCandidates !== null}
        editorTabs={mobileEditorTabs}
        activeTab={mobileActiveTab}
        openFileName={openFileName}
        onBack={navigateBack}
        onTabChange={setEditorTab}
        onOpenSettings={() => setShowSettings(true)}
        onRequestDelete={() => setConfirmingDelete(true)}
      />
      <Modal
        opened={confirmingDelete && showEditor}
        onClose={() => setConfirmingDelete(false)}
        title={`Delete ${openFileName}?`}
        centered
      >
        <Text size="sm">This file will be permanently deleted.</Text>
        <Group justify="flex-end" mt="lg">
          <Button variant="default" onClick={() => setConfirmingDelete(false)}>
            Cancel
          </Button>
          <Button color="red" onClick={() => void deleteOpenFile()}>
            Delete file
          </Button>
        </Group>
      </Modal>
      {workspaceCandidates ? (
        <main className="mobile-settings-screen">
          {browsingWorkspace ? (
            <DirectoryBrowser
              key={repoRoot}
              repoRoot={repoRoot}
              onChoose={(dir) => void chooseBrowsedWorkspace(dir)}
              onCancel={() => setBrowsingWorkspace(false)}
            />
          ) : (
            <WorkspaceChooser
              repoRoot={repoRoot}
              candidates={workspaceCandidates}
              onChoose={(candidate) => void chooseWorkspace(candidate)}
              onBrowse={() => void browseWorkspace()}
            />
          )}
        </main>
      ) : showEditor ? (
        <main className="mobile-editor-screen">
          <EditorPane
            root={root}
            filePath={currentFile.filePath}
            fileContent={currentFile.fileContent}
            saveState={currentFile.saveState}
            entry={entry}
            dataEntry={currentFile.dataEntry}
            project={site.project}
            componentSchemaVersion={componentSchemaVersion}
            groups={site.groups}
            editorTab={editorTab}
            onTabChange={setEditorTab}
            onEdit={currentFile.onEdit}
            onFormEdit={currentFile.onFormEdit}
            onRenameFile={renameOpenFilename}
            onRefreshFilename={refreshFilenameTemplate}
            onPostoSaved={() => void reloadProject(root)}
            onReferenceCreated={async () => {
              await site.refreshFiles(root);
              void git.refreshLocalChanges(root);
            }}
            onBeforeMediaChange={currentFile.flushPendingSave}
            onMediaChanged={(options) => {
              if (!options?.silent) setStatus("Media updated. Publish when you are ready.");
              void git.refreshLocalChanges(root);
              void currentFile.reloadFromDisk();
            }}
            developerMode={developerMode}
            filenamePlacement="fields"
          />
        </main>
      ) : showDeployments ? (
        repo ? (
          <DeploymentStatus
            owner={repo.owner}
            name={repo.name}
            branch={branches.branch ?? repo.default_branch}
            root={root}
            project={site.project.project.type}
            siteUrlVersion={siteUrlVersion}
          />
        ) : (
          <main className="mobile-settings-screen">
            <Text c="dimmed" size="sm">
              No repository is connected.
            </Text>
          </main>
        )
      ) : showMedia ? (
        <main className="mobile-media-screen">
          <MediaLibraryPane
            root={root}
            config={config!}
            groups={site.groups}
            libraries={config?.mediaLibraries ?? []}
            onImport={importIntoLibrary}
            onBeforeChange={currentFile.flushPendingSave}
            onChanged={(library, options) => {
              if (!options?.silent) setStatus("Media updated. Publish when you are ready.");
              void git.refreshLocalChanges(root);
              if (library) void refreshImageLibraryAssets(root, library);
              void currentFile.reloadFromDisk();
            }}
          />
        </main>
      ) : showSettings ? (
        <RepoSettings
          hasRepository={repo !== null}
          mediaLibraryCount={config?.mediaLibraries?.length ?? 0}
          projectDirectory={root === repoRoot ? "Repository root" : root.slice(repoRoot.length + 1)}
          canSwitchProject={hasMultipleProjects}
          branchName={branches.branch}
          removing={removingRepo}
          confirmingRemove={confirmingRemoveRepo}
          onOpenDeployments={() => setShowDeployments(true)}
          onOpenMedia={() => setShowMedia(true)}
          onOpenProjects={() => void openWorkspaceChooser()}
          onOpenBranches={() => {
            void branches.loadBranches();
            setBranchDrawerOpen(true);
          }}
          onRemove={() =>
            confirmingRemoveRepo ? void removeRepository() : setConfirmingRemoveRepo(true)
          }
        />
      ) : (
        <main className="repo-home">
          <Stack gap="sm" className="repo-home-notices">
            {repairError && (
              <Alert
                color="red"
                variant="light"
                icon={<TriangleAlert size={19} />}
                title="This repository needs to be downloaded again"
              >
                <Stack gap="sm">
                  <Text size="sm">{repairError}</Text>
                  <Text size="sm">
                    Remove the damaged local copy and download a clean copy from GitHub. Files that
                    have not been published may be lost.
                  </Text>
                  <Button
                    color="red"
                    variant="light"
                    loading={redownloading}
                    onClick={() => void redownloadRepository()}
                  >
                    Remove and redownload
                  </Button>
                </Stack>
              </Alert>
            )}
            {git.behindUpstream && (
              <Alert
                color="blue"
                variant="light"
                icon={<CloudDownload size={18} />}
                title="Updates are available"
                className="sync-alert"
              >
                <Group justify="space-between" align="center" wrap="nowrap">
                  <Text size="sm">Pull the latest changes before editing.</Text>
                  <Button
                    size="sm"
                    variant="light"
                    loading={git.pulling}
                    onClick={() => void git.fetchChanges()}
                  >
                    Pull
                  </Button>
                </Group>
              </Alert>
            )}

            {status && (
              <Alert
                key={status}
                className="mobile-transient-notice"
                color={status.includes("failed") ? "red" : "blue"}
                variant="light"
              >
                {status}
              </Alert>
            )}

            {site.project.project.diagnostic && (
              <Alert color="yellow" variant="light" title="Limited support">
                {site.project.project.diagnostic}
              </Alert>
            )}

            {error && (
              <Alert color="red" variant="light" title="Files could not be loaded">
                <Stack gap="sm">
                  <Text size="sm">{error}</Text>
                  <Button
                    variant="light"
                    color="red"
                    size="sm"
                    leftSection={<RefreshCw size={14} />}
                    onClick={() => void site.refreshFiles(root)}
                  >
                    Try again
                  </Button>
                </Stack>
              </Alert>
            )}
          </Stack>

          <div
            className="repo-files"
            onTouchStart={pullRefresh.onTouchStart}
            onTouchMove={pullRefresh.onTouchMove}
            onTouchEnd={pullRefresh.onTouchEnd}
            onTouchCancel={pullRefresh.onTouchEnd}
          >
            <div
              className="mobile-refresh-indicator"
              // The indicator tracks the finger directly while dragging; the height
              // transition only smooths the settle after release.
              style={{
                height: pullRefresh.refreshing ? 44 : pullRefresh.pullDistance,
                transition: pullRefresh.pullDistance > 0 ? "none" : undefined,
              }}
              aria-hidden={!pullRefresh.refreshing && pullRefresh.pullDistance === 0}
            >
              {pullRefresh.refreshing ? (
                <Loader size="sm" />
              ) : (
                <RefreshCw size={18} style={{ opacity: pullRefresh.progress }} />
              )}
            </div>
            <ScrollArea
              className="repo-files-scroll"
              type="auto"
              viewportRef={pullRefresh.viewportRef}
            >
              {loading ? null : fileCount === 0 && !error ? (
                <Center className="repo-files-state">
                  <Stack align="center" gap="xs">
                    <Text fw={600}>No editable files found</Text>
                    <Text size="sm" c="dimmed" ta="center">
                      Markdown, MDX, text, and stylesheet files will appear here.
                    </Text>
                  </Stack>
                </Center>
              ) : (
                <div className="mobile-document-list">
                  <FileTree
                    root={root}
                    layout={layoutOf(site.project.config)}
                    nodes={displayTree}
                    activeKey={currentFile.activeKey}
                    variant="mobile"
                    developerMode={developerMode}
                    onOpen={(file) => void openFile(file)}
                    onNewFile={(group) => void createNewFile(group)}
                    onSettings={(collection, groupFiles) =>
                      setSettingsFor({ collection, files: groupFiles })
                    }
                  />
                  {developerMode && orderableCollections(config).length > 1 && (
                    <button
                      type="button"
                      className="mobile-collections-settings"
                      onClick={() => setOrderOpen(true)}
                    >
                      <SlidersHorizontal size={16} />
                      Collection settings
                    </button>
                  )}
                  {developerMode && <SchemaDiagnostics config={config} />}
                </div>
              )}
            </ScrollArea>
          </div>

          <div className="repo-home-actions">
            <Button
              fullWidth
              size="sm"
              leftSection={<GitCommitHorizontal size={19} />}
              disabled={!git.canPublish}
              loading={checkingChanges || git.publishing}
              onClick={() => void openPublish()}
            >
              {git.publishing
                ? "Publishing…"
                : checkingChanges
                  ? "Checking changes…"
                  : git.canPublish
                    ? "Publish…"
                    : "Up to date"}
            </Button>
          </div>

          {developerMode && settingsFor && (
            <CollectionSettingsDialog
              root={root}
              collection={settingsFor.collection}
              files={settingsFor.files}
              onClose={() => setSettingsFor(null)}
              onSaved={() => void reloadProject(root)}
            />
          )}

          {developerMode && orderOpen && (
            <CollectionOrderDialog
              root={root}
              collections={orderableCollections(config)}
              onClose={() => setOrderOpen(false)}
              onSaved={() => void reloadProject(root)}
            />
          )}

          <PublishModal
            opened={publishOpen}
            changes={git.changes}
            error={git.changesError}
            scopeLabel={root !== repoRoot ? root.slice(repoRoot.length + 1) : undefined}
            publishing={git.publishing}
            media={git.mediaPublish}
            onClose={() => setPublishOpen(false)}
            onRevert={(file) => void revert(file)}
            onPublish={(message) => {
              // The sheet stays open, blocking edits, until the publish ends.
              void git.publish(message).then((published) => {
                if (published) setPublishOpen(false);
              });
            }}
          />
        </main>
      )}

      <BranchDrawer
        key={branchDrawerOpen ? "opened" : "closed"}
        opened={branchDrawerOpen}
        branches={branches.branches}
        onClose={() => setBranchDrawerOpen(false)}
        onSelect={(name, create) => {
          void (async () => {
            // Pending edits must hit disk first so the safe checkout can
            // account for (and protect) them.
            await currentFile.flushPendingSave();
            await branches.switchTo(name, { create });
          })();
        }}
      />
      <BranchConflictDialog
        conflict={branches.conflict}
        switching={branches.switching}
        onCancel={branches.clearConflict}
        onDiscard={() => void branches.forceSwitch()}
      />

      {importLibrary && config && (
        <ImageLibraryImportDialog
          root={root}
          library={importLibrary}
          libraries={config.mediaLibraries ?? [importLibrary]}
          config={config}
          groups={site.groups}
          autoChooseSource
          onClose={closeMediaImport}
          onImported={imageImported}
          onPublicImported={publicMediaImported}
        />
      )}
    </>
  );
}
