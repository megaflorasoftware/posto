/**
 * One open repository: the selected project directory, its schemas and
 * files, the open document, git state and branches. A headless port of the
 * mobile RepoHome's orchestration; Swift renders `view()` and calls methods.
 */
import type { FileEntry, FileGroup } from "@posto/ipc";
import { layoutOf, sourceFolder } from "@posto/core/media/layout";
import type { Collection, SiteConfig } from "@posto/core/site/config";
import {
  EMPTY_PROJECT,
  type EntryDeletion,
  type LoadedProject,
  type ProjectCandidate,
  type RenamedEntry,
  type RepositoryProjects,
} from "@posto/core/project/project";
import {
  canCreateFileInGroup,
  sidebarFileLabel,
} from "../../../../packages/editor/src/fileTreeModel";
import {
  affectedBy,
  createFile,
  deleteEntry,
  entryDeletion,
  fileOfPage,
  followFilenameTemplate,
  loadProject,
  placeOf,
  regenerateFilename,
  renameEntry,
  repositoryProjects,
} from "../../../../packages/editor/src/project";
import {
  orderableCollections,
  sidebarDisplayTree,
  type DisplayGroupNode,
} from "../../../../packages/editor/src/sidebarTree";
import type { FileChanges } from "../../../../packages/editor/src/fileChanges";
import { DocumentSession, type DocumentHost, type DocumentView } from "./document";
import { FileGroups } from "./files";
import { Branches, GitSync } from "./git";
import { errorMessage, invoke, notify, onBackendEvent } from "./host";

const TRANSIENT_NOTICE_MS = 5_000;

export type StatusSeverity = "progress" | "success" | "warning" | "error";

export interface RepoIdentity {
  owner: string;
  name: string;
  cloneUrl: string;
  defaultBranch: string;
}

export interface TreeFileView {
  key: string;
  path: string;
  name: string;
  label: string;
  pinned: boolean;
}

export interface TreeNodeView {
  id: string;
  label: string;
  path: string;
  kind: string | null;
  canCreate: boolean;
  /** Developer mode: the collection whose settings this folder opens. */
  collection: { name: string; label: string } | null;
  defaultOpen: boolean;
  files: TreeFileView[];
  children: TreeNodeView[];
}

export interface WorkspaceCandidateView {
  dir: string;
  label: string;
  type: string;
}

export interface RepoView {
  repoRoot: string;
  root: string;
  repo: RepoIdentity | null;
  loading: boolean;
  projectDirectory: string;
  canSwitchProject: boolean;
  workspaceCandidates: WorkspaceCandidateView[] | null;
  /** The chooser can go back to the open project (it was opened over one,
   * rather than because none is selected yet). */
  canCancelWorkspaceChooser: boolean;
  projectDiagnostic: string | null;
  projectType: string;
  error: string | null;
  repairError: string | null;
  status: { id: number; message: string; severity: StatusSeverity } | null;
  looseFiles: TreeFileView[];
  tree: TreeNodeView[];
  fileCount: number;
  mediaLibraryCount: number;
  hasMediaLibraries: boolean;
  showSourceMedia: boolean;
  orderableCollections: Array<{ name: string; label: string }>;
  diagnostics: Array<{ feature: string; collection: string | null; code: string; message: string }>;
  git: {
    behindUpstream: boolean;
    pulling: boolean;
    publishing: boolean;
    canPublish: boolean;
    checkingChanges: boolean;
  };
  branch: string | null;
  branchSwitching: boolean;
  branchConflict: { branch: string; files: string[] } | null;
  documentKey: string | null;
}

function relativeLabel(repoRoot: string, dir: string): string {
  return dir === repoRoot ? "Repository root" : dir.slice(repoRoot.length + 1);
}

function fileView(file: FileEntry, collection: Collection | null): TreeFileView {
  return {
    key: file.key ?? file.path,
    path: file.path,
    name: file.name,
    label: sidebarFileLabel(file, collection),
    pinned: collection?.pinned?.includes(file.name) ?? false,
  };
}

export class RepoSession {
  root: string;
  /** Null until one is chosen and read. */
  private loaded: LoadedProject | null = null;
  private projectCount = 0;
  readonly files = new FileGroups();
  readonly git: GitSync;
  readonly branches: Branches;
  document: DocumentSession | null = null;
  loading = true;
  error: string | null = null;
  repairError: string | null = null;
  workspaceCandidates: ProjectCandidate[] | null = null;
  private status: RepoView["status"] = null;
  private statusTimer: ReturnType<typeof setTimeout> | undefined;
  private nextStatusId = 1;
  checkingChanges = false;
  private generation = 0;
  developerMode = false;
  closed = false;
  /** Local folders: changed paths waiting out the watcher's burst. */
  private externalPaths = new Set<string>();
  private externalTimer: ReturnType<typeof setTimeout> | undefined;
  private stopWatching: (() => void) | undefined;

  constructor(
    readonly repoRoot: string,
    readonly repo: RepoIdentity | null,
    /** A folder the user opened (the macOS app), not a managed clone. */
    readonly local = false,
  ) {
    this.root = repoRoot;
    this.git = new GitSync({
      root: () => this.root,
      config: () => this.config,
      beforeSync: () => this.document?.flushPendingSave() ?? Promise.resolve(),
      afterPull: (dir) => this.refreshAfterPull(dir),
      refreshMediaLibraries: () => notify("media-changed", {}),
      status: (message, severity) => this.setStatus(message, severity),
      changed: () => this.changed(),
    });
    this.branches = new Branches(
      () => this.root,
      async (dir) => {
        await this.refreshAfterPull(dir);
        void this.git.refreshLocalChanges(dir);
        void this.git.checkUpstream();
      },
      () => this.changed(),
    );
  }

  changed(): void {
    if (!this.closed) notify("repo", this.view());
  }

  documentChanged(): void {
    if (!this.closed && this.document) notify("document", this.document.view());
  }

  /** Progress and success notices clear themselves; warnings and errors stay
   * until dismissed or replaced, as the Tauri app's toasts do. */
  setStatus(message: string, severity: StatusSeverity = "success"): void {
    clearTimeout(this.statusTimer);
    this.status = { id: this.nextStatusId++, message, severity };
    if (severity === "progress" || severity === "success") {
      this.statusTimer = setTimeout(() => {
        this.status = null;
        this.changed();
      }, TRANSIENT_NOTICE_MS);
    }
    this.changed();
  }

  /** Clears the notice with this id (a newer one stays). */
  dismissStatus(id: number): void {
    if (this.status?.id !== id) return;
    clearTimeout(this.statusTimer);
    this.status = null;
    this.changed();
  }

  get project(): LoadedProject {
    return this.loaded ?? EMPTY_PROJECT;
  }

  get config(): SiteConfig {
    return this.project.config;
  }

  // --- Opening -----------------------------------------------------------

  private async scanRepository(): Promise<RepositoryProjects> {
    const found = await repositoryProjects(this.repoRoot);
    this.projectCount = found.projects.length;
    return found;
  }

  /** Whether the open (or workspace switch) numbered `generation` is still
   * the latest, and the session hasn't closed: closing bumps the number, so
   * the steps of an open still in flight stop. */
  private isCurrent(generation: number): boolean {
    return !this.closed && generation === this.generation;
  }

  /** Checks the clone, then picks (or asks for) the project directory. */
  async open(): Promise<void> {
    if (this.closed) return;
    const generation = ++this.generation;
    this.loading = true;
    this.changed();
    try {
      if (this.repo && !this.local) {
        try {
          await invoke<string>("doctor_repo", {
            root: this.repoRoot,
            expectedUrl: this.repo.cloneUrl,
          });
        } catch (error) {
          if (this.isCurrent(generation)) this.repairError = errorMessage(error);
          return;
        }
        if (!this.isCurrent(generation)) return;
      }
      const { decision } = await this.scanRepository();
      if (!this.isCurrent(generation)) return;
      if (decision.kind === "choose") {
        this.workspaceCandidates = decision.candidates;
        return;
      }
      const remembered = await invoke<string | null>("get_work_dir", { root: this.repoRoot });
      if (!this.isCurrent(generation)) return;
      await this.activate(remembered ?? decision.workDir, generation);
    } catch (error) {
      if (this.isCurrent(generation)) {
        this.error = `Could not inspect project: ${errorMessage(error)}`;
      }
    } finally {
      if (generation === this.generation) this.loading = false;
      this.changed();
    }
  }

  /** Resolves true when `dir` became the open project, false when a later
   * open, switch or close overtook it first. */
  private async activate(dir: string, generation: number): Promise<boolean> {
    const loaded = await loadProject(dir);
    if (!this.isCurrent(generation)) return false;
    this.loaded = loaded;
    this.root = dir;
    await this.listFiles();
    if (!this.isCurrent(generation)) return false;
    void this.git.refreshLocalChanges(dir);
    void this.branches.loadCurrent();
    this.git.start();
    if (this.local) this.watch(dir);
    return true;
  }

  /** Local folders: watches the project as the desktop app does (its
   * framework's ignore rules, and the workspace files above a subproject), so
   * edits from other apps, git and the dev server reach the sidebar and the
   * open document. */
  private watch(dir: string): void {
    this.stopWatching ??= onBackendEvent<string[]>("fs-changed", (paths) => {
      if (this.closed) return;
      for (const path of paths) this.externalPaths.add(path);
      clearTimeout(this.externalTimer);
      this.externalTimer = setTimeout(() => {
        const changed = [...this.externalPaths];
        this.externalPaths.clear();
        void this.externalChanges(changed);
      }, 300);
    });
    const extraPaths =
      dir === this.repoRoot
        ? []
        : this.project.watch.workspace.map((path) => `${this.repoRoot}/${path}`);
    void invoke("watch_root", {
      root: dir,
      ignoreRules: this.project.watch.ignore,
      extraPaths,
      workspaceRoot: this.repoRoot,
    }).catch(() => {});
  }

  /** Files changed outside the app: content and local changes (no fetch),
   * and the open document when it's among them (unless an edit is pending,
   * which then saves over it, as on desktop). Our own saves echo here too
   * and resolve to no-ops. */
  async externalChanges(paths: string[]): Promise<void> {
    if (this.closed || !this.loaded) return;
    await this.refreshContent(this.root);
    void this.git.refreshLocalChanges(this.root);
    const document = this.document;
    if (document && paths.includes(document.path) && (await document.reloadFromDisk())) {
      this.documentChanged();
    }
    if (paths.some((path) => !/\.(md|mdx|markdoc|mdoc|ya?ml|json|toml)$/i.test(path))) {
      notify("media-changed", {});
    }
  }

  async chooseWorkspace(dir: string | null): Promise<void> {
    if (this.closed) return;
    const generation = ++this.generation;
    const selected = dir ?? this.repoRoot;
    await this.closeDocument();
    try {
      if (!(await this.activate(selected, generation))) return;
      this.workspaceCandidates = null;
      void invoke("set_last_root", { root: this.repoRoot, workDir: selected });
    } catch (error) {
      if (this.isCurrent(generation)) {
        this.error = `Could not inspect project: ${errorMessage(error)}`;
      }
    }
    this.changed();
  }

  async showWorkspaceChooser(): Promise<void> {
    this.workspaceCandidates = (await this.scanRepository()).projects;
    this.changed();
  }

  /** The repository's projects, for a chooser that leaves the open project
   * in place until one is picked (iOS opens it from Settings). */
  async listWorkspaceCandidates(): Promise<WorkspaceCandidateView[]> {
    const { projects } = await this.scanRepository();
    return projects.map((candidate) => this.candidateView(candidate));
  }

  private candidateView(candidate: ProjectCandidate): WorkspaceCandidateView {
    return {
      dir: candidate.dir,
      label: relativeLabel(this.repoRoot, candidate.dir),
      type: candidate.type,
    };
  }

  cancelWorkspaceChooser(): void {
    if (!this.loaded) return;
    this.workspaceCandidates = null;
    this.changed();
  }

  // --- Content -----------------------------------------------------------

  /** Lists the files again with the schemas as they are. */
  private async listFiles(): Promise<void> {
    this.error = null;
    try {
      await this.files.refresh(this.root, this.config);
    } catch (error) {
      this.error = errorMessage(error);
    }
    await this.matchDocument();
    this.changed();
  }

  /** Reads the schemas and the files again. */
  async refreshContent(dir: string = this.root): Promise<void> {
    const generation = this.generation;
    let failure: string | null = null;
    try {
      const loaded = await loadProject(dir, this.loaded ?? undefined);
      if (generation !== this.generation || dir !== this.root) return;
      this.loaded = loaded;
    } catch (error) {
      failure = errorMessage(error);
    }
    await this.listFiles();
    if (failure) {
      this.error = failure;
      this.changed();
    }
  }

  /** The open file may belong to another collection now. */
  private async matchDocument(): Promise<void> {
    const { document } = this;
    if (!document) return;
    if (!document.dataEntry) await this.placeDocument(document);
    if (await document.followSchema()) this.documentChanged();
  }

  private async placeDocument(document: DocumentSession): Promise<void> {
    const { path } = document;
    const place =
      this.files.find(document.key)?.file ??
      (await placeOf(this.root, this.config, path).catch(() => document));
    if (document.path !== path) return;
    document.collection = place.collection ?? null;
    document.folder = place.folder ?? null;
  }

  /** Pull-to-refresh: upstream, local changes and content together. */
  async refresh(): Promise<void> {
    await Promise.all([
      this.git.checkUpstream(),
      this.git.refreshLocalChanges(this.root),
      this.refreshContent(this.root),
    ]);
  }

  private async refreshAfterPull(dir: string): Promise<void> {
    const generation = this.generation;
    try {
      const { projects: candidates } = await this.scanRepository();
      if (generation !== this.generation) return;
      if (!(await invoke<boolean>("path_exists", { path: dir, kind: "directory" }))) {
        this.document?.clearPendingSave();
        this.document = null;
        this.loaded = null;
        this.workspaceCandidates = candidates;
        this.changed();
        return;
      }
      if (this.workspaceCandidates) this.workspaceCandidates = candidates;
      await this.refreshContent(dir);
      if (await this.document?.reloadFromDisk()) this.documentChanged();
      notify("site-url-changed", {});
    } catch (error) {
      this.error = `Could not refresh workspace: ${errorMessage(error)}`;
      this.changed();
    }
  }

  /** After each save: sidebar titles, invalidated schemas, template renames. */
  private afterSave(path: string, content: string): void {
    this.files.updateTitle(path, content);
    // The entries of a data file are listed as they were in it.
    const isData = Boolean(this.document?.dataEntry && this.document.path === path);
    void this.refreshAffected([path], isData);
    void this.renameForTemplate(path, content);
    // No filesystem watcher here (the desktop app has one): keep Publish's
    // state current as saves land, since iPad shows it beside the editor.
    void this.git.refreshLocalChanges(this.root);
    this.changed();
  }

  /** Reads again what these files have a part in. */
  private async refreshAffected(paths: string[], filesChanged = false): Promise<void> {
    const scopes = await affectedBy(this.root, this.project, paths).catch(() => new Set<string>());
    if (scopes.has("siteUrl")) notify("site-url-changed", {});
    if (scopes.has("componentSchemas")) notify("component-schemas-changed", {});
    if (scopes.has("projectType") || scopes.has("derivedConfig")) await this.refreshContent();
    else if (filesChanged || scopes.has("dataDocuments")) await this.listFiles();
  }

  /** The same once files were made, renamed or deleted. */
  private async refreshMoved(...paths: string[]): Promise<void> {
    void this.git.refreshLocalChanges(this.root);
    await this.refreshAffected(paths, true);
  }

  /** Runs a change to media between the open document's saves. */
  async changeMedia<T extends FileChanges>(work: () => Promise<T>): Promise<T> {
    const { document } = this;
    const changes = await (document ? document.changeFiles(work) : work());
    if (document?.removed && this.document === document) this.document = null;
    const paths = [...changes.moved.flat(), ...changes.removed];
    if (paths.length > 0) void this.refreshMoved(...paths);
    this.documentChanged();
    this.changed();
    return changes;
  }

  // --- Documents ---------------------------------------------------------

  private documentHost(): DocumentHost {
    return {
      root: this.root,
      project: () => this.project,
      groups: () => this.files.groups,
      developerMode: () => this.developerMode,
      afterSave: (path, content) => this.afterSave(path, content),
      changed: () => this.documentChanged(),
    };
  }

  /** The sidebar key of the file a route in the preview belongs to. */
  fileForRoute(route: string): Promise<string | null> {
    return fileOfPage(this.root, this.project, route);
  }

  /** Opens and closes run one at a time (calls aren't serialized), so the
   * document the engine edits is the one the last open asked for. */
  private documentQueue: Promise<unknown> = Promise.resolve();

  inDocumentQueue<T>(work: () => Promise<T>): Promise<T> {
    const next = this.documentQueue.then(work);
    this.documentQueue = next.catch(() => {});
    return next;
  }

  openFile(key: string): Promise<DocumentView> {
    return this.inDocumentQueue(() => this.openFileNow(key));
  }

  private async openFileNow(key: string): Promise<DocumentView> {
    const listed = this.files.find(key)?.file;
    const { document } = this;
    if (document && (listed ? document.isOf(listed) : document.key === key)) return document.view();
    await this.closeDocument();
    const file: FileEntry = listed ?? { name: key.slice(key.lastIndexOf("/") + 1), path: key };
    try {
      this.document = await DocumentSession.open(this.documentHost(), file);
    } catch (error) {
      // An entry can have been changed or removed since it was listed.
      if (file.dataEntry) void this.listFiles();
      throw error;
    }
    this.changed();
    return this.document.view();
  }

  async closeDocument(): Promise<void> {
    const document = this.document;
    if (!document) return;
    this.document = null;
    this.checkingChanges = true;
    this.changed();
    try {
      await document.close();
      await this.git.refreshLocalChanges(this.root);
    } finally {
      this.checkingChanges = false;
      this.changed();
    }
  }

  requireDocument(): DocumentSession {
    if (!this.document) throw new Error("No file is open");
    return this.document;
  }

  /** "New file" creates an Untitled entry with the collection's defaults and
   * opens it; the filename follows its template as the user edits. */
  async createFile(groupPath: string, dataCollection: string | null): Promise<DocumentView> {
    const group = this.files.groups.find((candidate) =>
      dataCollection ? candidate.dataCollection === dataCollection : candidate.path === groupPath,
    ) ?? {
      label: groupPath.slice(this.root.length + 1),
      path: groupPath,
      files: [],
      ...(dataCollection ? { dataCollection } : {}),
    };
    const created = await createFile(this.root, this.project, group as FileGroup);
    this.warn(created.notices);
    await this.refreshMoved(created.path);
    const listed = this.files.findEntry(created);
    if (created.dataEntry && !listed) {
      throw new Error("The new entry changed right away. Open it from the list.");
    }
    return this.openFile(listed?.key ?? created.path);
  }

  /** What came up while making an entry, such as what its template asks for. */
  warn(notices: string[]): void {
    if (notices.length > 0) this.setStatus(notices.join("\n"), "warning");
  }

  /** What deleting a sidebar file takes with it. */
  async deletion(key: string): Promise<EntryDeletion> {
    const file = this.fileOf(key);
    if (file.dataEntry) return { folder: null, question: null };
    return entryDeletion(this.root, this.config, file);
  }

  /** A listed file, or the open one. */
  private fileOf(key: string): FileEntry {
    const { document } = this;
    const listed = this.files.find(key)?.file;
    const { name, path, dataEntry } = document ?? {};
    // The open one knows best where it is by now.
    if (document && listed?.dataEntry && document.isOf(listed)) return { ...listed, dataEntry };
    if (listed) return listed;
    if (!name || !path || document?.key !== key) throw new Error("That file no longer exists.");
    return { name, path, key, dataEntry };
  }

  /** Deletes a sidebar file or data-document entry: closes it when it's the
   * open one, and reloads the open entry when it shares the deleted entry's
   * data file (as the desktop app's deleteFile does). `folder` is what
   * `deletion` said goes with it. */
  deleteFile(key: string, folder: string | null): Promise<void> {
    return this.inDocumentQueue(() => this.deleteFileNow(key, folder));
  }

  private async deleteFileNow(key: string, folder: string | null): Promise<void> {
    const document = this.document;
    const listed = this.fileOf(key);
    const isNamed =
      document?.key === key ? !listed.dataEntry || document.isOf(listed) : document?.isOf(listed);
    // Another file of the folder goes as well.
    const isOpen = isNamed || (folder !== null && document?.path.startsWith(`${folder}/`));
    const sharesOpenDocument =
      !isOpen && Boolean(listed.dataEntry) && document?.path === listed.path;
    if (document && isOpen) {
      // A pending autosave would write the file back; one already running
      // finishes first.
      document.clearPendingSave();
      await document.flushPendingSave();
    } else if (document && sharesOpenDocument) {
      // The open entry saves its whole data file, deleted entry included.
      await document.flushPendingSave();
    }
    // It can have been renamed just now, after its template, or saved.
    const file =
      document && isNamed
        ? { ...listed, path: document.path, dataEntry: document.dataEntry }
        : listed;
    try {
      await deleteEntry(file, folder);
    } catch (error) {
      if (file.dataEntry) {
        if (isOpen) document?.keepEdits();
        else if (await document?.reloadFromDisk()) this.documentChanged();
        void this.listFiles();
      }
      throw error;
    }
    if (document && isOpen) {
      document.closed = true;
      if (this.document === document) this.document = null;
    } else if (document && sharesOpenDocument && (await document.reloadFromDisk())) {
      this.documentChanged();
    }
    await this.refreshMoved(file.path);
    this.changed();
  }

  /** Keeps a template-derived filename in step with its frontmatter. */
  private async renameForTemplate(path: string, content: string): Promise<void> {
    const document = this.document;
    if (!document || document.path !== path) return;
    const problem = await this.rename(document, (from) =>
      // Another file is open by now, or this one has another name.
      from === path && this.document === document
        ? followFilenameTemplate(this.root, this.config, path, content)
        : Promise.resolve({ collection: null, folder: null, path: from, problem: null }),
    );
    if (problem) this.setStatus(problem, "error");
  }

  /** Resolves to what went wrong, or null. */
  private async rename(
    document: DocumentSession,
    rename: (path: string) => Promise<RenamedEntry>,
  ): Promise<string | null> {
    const from = document.path;
    const { path, problem } = await document.renameOpenFile(rename);
    if (path !== from) {
      await this.refreshMoved(from, path);
      this.changed();
      this.documentChanged();
    }
    return problem;
  }

  /** Renames the open file; resolves to an error message or null. */
  renameOpenFile(filename: string): Promise<string | null> {
    return this.rename(this.requireDocument(), (path) =>
      renameEntry(this.root, this.project, path, filename),
    );
  }

  async refreshFilename(): Promise<string | null> {
    const document = this.requireDocument();
    const template = document.view().filename.refreshTemplate;
    if (!template) return null;
    const { content } = document;
    return this.rename(document, (path) =>
      regenerateFilename(this.root, this.project, { path, content, template }),
    );
  }

  // --- View --------------------------------------------------------------

  private treeView(nodes: DisplayGroupNode[]): TreeNodeView[] {
    return nodes
      .filter((node) => node.group.label)
      .map((node) => ({
        id: `directory:${node.group.kind ?? ""}:${node.group.path}${node.group.dataCollection ? `#${node.group.dataCollection}` : ""}`,
        label: node.group.label,
        path: node.group.path,
        kind: node.group.kind ?? null,
        canCreate: canCreateFileInGroup(this.root, layoutOf(this.project.config), node.group),
        collection:
          this.developerMode && node.collection && node.exact
            ? { name: node.collection.name, label: node.collection.label ?? node.collection.name }
            : null,
        defaultOpen: node.defaultOpen,
        files: node.group.files.map((file) => fileView(file, node.collection)),
        children: this.treeView(node.children),
      }));
  }

  view(): RepoView {
    const config = this.config;
    const nodes = sidebarDisplayTree(this.files.groups, config, this.root, this.project.folders);
    const loose = nodes
      .filter((node) => !node.group.label)
      .flatMap((node) => node.group.files.map((file) => fileView(file, node.collection)));
    return {
      repoRoot: this.repoRoot,
      root: this.root,
      repo: this.repo,
      loading: this.loading,
      projectDirectory: relativeLabel(this.repoRoot, this.root),
      canSwitchProject: this.projectCount > 1,
      workspaceCandidates:
        this.workspaceCandidates?.map((candidate) => this.candidateView(candidate)) ?? null,
      canCancelWorkspaceChooser: this.workspaceCandidates !== null && this.loaded !== null,
      projectDiagnostic: this.project.project.diagnostic ?? null,
      projectType: this.project.project.type,
      error: this.error,
      repairError: this.repairError,
      status: this.status,
      looseFiles: loose,
      tree: this.treeView(nodes),
      fileCount: this.files.fileCount,
      mediaLibraryCount: config.mediaLibraries?.length ?? 0,
      hasMediaLibraries: (config.mediaLibraries?.length ?? 0) > 0,
      showSourceMedia: sourceFolder(layoutOf(this.project.config)) !== null,
      orderableCollections: orderableCollections(config).map((entry) => ({
        name: entry.name,
        label: entry.label ?? entry.name,
      })),
      diagnostics: (config.diagnostics ?? []).map((diagnostic) => ({
        feature: diagnostic.feature,
        collection: diagnostic.collection ?? null,
        code: diagnostic.code,
        message: diagnostic.message,
      })),
      git: {
        behindUpstream: this.git.behindUpstream,
        pulling: this.git.pulling,
        publishing: this.git.publishing,
        canPublish: this.git.canPublish,
        checkingChanges: this.checkingChanges,
      },
      branch: this.branches.branch,
      branchSwitching: this.branches.switching,
      branchConflict: this.branches.conflict,
      documentKey: this.document?.key ?? null,
    };
  }

  /** Stops everything at once, including an open still in flight (it
   * would otherwise start fetching every 30 seconds after the close), then
   * writes the open document's pending save. */
  async close(): Promise<void> {
    this.closed = true;
    this.generation += 1;
    this.git.stop();
    clearTimeout(this.statusTimer);
    clearTimeout(this.externalTimer);
    this.stopWatching?.();
    this.stopWatching = undefined;
    const document = this.document;
    this.document = null;
    await document?.close();
  }
}
