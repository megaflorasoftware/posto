/**
 * One open repository: the selected project directory, its schemas and
 * files, the open document, git state and branches. A headless port of the
 * mobile RepoHome's orchestration; Swift renders `view()` and calls methods.
 */
import type { FileEntry, FileGroup } from "@posto/ipc";
import type { ContentEntry, PagesConfig } from "@posto/core/pagescms/config";
import {
  EMPTY_PROJECT,
  routesEqual,
  type LoadedProject,
  type ProjectCandidate,
  type RepositoryProjects,
} from "@posto/core/project/project";
import {
  createDataDocumentEntry,
  deleteDataDocumentEntry,
} from "../../../../packages/editor/src/dataEntries";
import {
  canCreateFileInGroup,
  sidebarFileLabel,
} from "../../../../packages/editor/src/fileTreeModel";
import {
  affectedBy,
  collectionNamed,
  collectionOf,
  fileRoutes,
  loadProject,
  planNewFile,
  renameTarget,
  repositoryProjects,
} from "../../../../packages/editor/src/project";
import {
  orderableCollections,
  sidebarDisplayTree,
  type DisplayGroupNode,
} from "../../../../packages/editor/src/sidebarTree";
import { DocumentSession, type DocumentHost, type DocumentView } from "./document";
import { FileGroups } from "./files";
import { Branches, GitSync } from "./git";
import { errorMessage, invoke, notify, onBackendEvent } from "./host";

const TRANSIENT_NOTICE_MS = 5_000;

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
  status: { id: number; message: string; severity: "progress" | "success" | "error" } | null;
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

function fileView(file: FileEntry, collection: ContentEntry | null): TreeFileView {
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
      groups: () => this.files.groups,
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

  /** Progress and success notices clear themselves; errors stay until
   * dismissed or replaced, as the Tauri app's error toasts do. */
  setStatus(message: string, severity: "progress" | "success" | "error" = "success"): void {
    clearTimeout(this.statusTimer);
    this.status = { id: this.nextStatusId++, message, severity };
    if (severity !== "error") {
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

  get config(): PagesConfig {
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
    if (!document || document.dataEntry) return;
    const listed = this.files.find(document.key)?.file.collection;
    const { path } = document;
    const collection =
      listed !== undefined
        ? listed
        : await collectionOf(this.root, this.config, path).catch(() => document.collection);
    if (document.path === path) document.collection = collection;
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
    void this.refreshAffected(path);
    void this.renameForTemplate(path, content);
    // No filesystem watcher here (the desktop app has one): keep Publish's
    // state current as saves land, since iPad shows it beside the editor.
    void this.git.refreshLocalChanges(this.root);
    this.changed();
  }

  /** Reads again what a saved file has a part in. */
  private async refreshAffected(path: string): Promise<void> {
    const scopes = await affectedBy(this.root, this.project, [path]).catch(() => new Set<string>());
    if (scopes.has("siteUrl")) notify("site-url-changed", {});
    if (scopes.has("componentSchemas")) notify("component-schemas-changed", {});
    if (scopes.has("projectType") || scopes.has("derivedConfig")) await this.refreshContent();
    else if (scopes.has("dataDocuments")) await this.listFiles();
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

  /** The sidebar key of the file a route in the preview belongs to (the
   * desktop preview's reverse sync). */
  async fileForRoute(route: string): Promise<string | null> {
    const files = this.files.groups.flatMap((group) => group.files);
    const routes = await fileRoutes(
      this.root,
      this.project.project.type,
      files.map(({ path }) => ({ path })),
    );
    const index = routes.findIndex((found) => found && routesEqual(found.route, route));
    return index < 0 ? null : (files[index].key ?? files[index].path);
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
    if (this.document?.key === key) return this.document.view();
    await this.closeDocument();
    const found = this.files.find(key);
    const file: FileEntry = found?.file ?? { name: key.slice(key.lastIndexOf("/") + 1), path: key };
    this.document = await DocumentSession.open(this.documentHost(), file);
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
    ) ?? { label: groupPath.slice(this.root.length + 1), path: groupPath, files: [] };
    if (dataCollection) {
      const collection = collectionNamed(this.config, dataCollection);
      if (!collection) throw new Error(`Unknown collection ${dataCollection}`);
      const id = await createDataDocumentEntry(group, collection);
      await this.listFiles();
      const created = this.files.groups
        .find((candidate) => candidate.dataCollection === dataCollection)
        ?.files.find((file) => file.dataEntry?.id === id);
      if (!created) throw new Error("The new entry could not be found");
      return this.openFile(created.key ?? created.path);
    }
    const created = await planNewFile(this.root, this.config, group as FileGroup);
    await invoke("create_text_file", { ...created });
    await this.listFiles();
    void this.git.refreshLocalChanges(this.root);
    return this.openFile(created.path);
  }

  deleteOpenFile(): Promise<void> {
    return this.deleteFile(this.requireDocument().key);
  }

  /** Deletes a sidebar file or data-document entry: closes it when it's the
   * open one, and reloads the open entry when it shares the deleted entry's
   * data file (as the desktop app's deleteFile does). */
  deleteFile(key: string): Promise<void> {
    return this.inDocumentQueue(() => this.deleteFileNow(key));
  }

  private async deleteFileNow(key: string): Promise<void> {
    const document = this.document;
    const isOpen = document?.key === key;
    const file: FileEntry | undefined =
      this.files.find(key)?.file ??
      (document && isOpen
        ? { name: document.name, path: document.path, key, dataEntry: document.dataEntry }
        : undefined);
    if (!file) throw new Error("That file no longer exists.");
    const sharesOpenDocument = !isOpen && Boolean(file.dataEntry) && document?.path === file.path;
    if (document && isOpen) {
      // A pending autosave would write the file back; one already running
      // finishes first.
      document.clearPendingSave();
      await document.flushPendingSave();
    } else if (document && sharesOpenDocument) {
      // The open entry saves its whole data file, deleted entry included.
      await document.flushPendingSave();
    }
    if (file.dataEntry) await deleteDataDocumentEntry(file);
    else await invoke("delete_file", { path: file.path });
    if (document && isOpen) {
      document.closed = true;
      if (this.document === document) this.document = null;
    } else if (document && sharesOpenDocument && (await document.reloadFromDisk())) {
      this.documentChanged();
    }
    await this.listFiles();
    void this.git.refreshLocalChanges(this.root);
    this.changed();
  }

  /** Keeps a template-derived filename in step with its frontmatter. */
  private async renameForTemplate(path: string, content: string): Promise<void> {
    const document = this.document;
    if (!document || document.path !== path) return;
    const target = await renameTarget(this.root, this.config, path, content).catch(() => null);
    if (!target || document.path !== path) return;
    if (this.files.hasPath(target)) {
      this.setStatus(
        `A file named ${target.slice(target.lastIndexOf("/") + 1)} already exists.`,
        "error",
      );
      return;
    }
    if (!(await document.renameOpenFile(path, target))) return;
    await this.listFiles();
    void this.git.refreshLocalChanges(this.root);
    this.changed();
    this.documentChanged();
  }

  /** Renames the open file; resolves to an error message or null. */
  async renameOpenFile(filename: string): Promise<string | null> {
    const document = this.requireDocument();
    const from = document.path;
    if (filename.includes("/")) return "A filename can't contain “/”.";
    const target = from.slice(0, from.lastIndexOf("/") + 1) + filename;
    if (target === from) return null;
    if (this.files.hasPath(target)) return `A file named ${filename} already exists.`;
    if (!(await document.renameOpenFile(from, target)))
      return `Could not rename the file to ${filename}.`;
    await this.listFiles();
    void this.git.refreshLocalChanges(this.root);
    this.changed();
    this.documentChanged();
    return null;
  }

  async refreshFilename(): Promise<string | null> {
    const document = this.requireDocument();
    const template = document.view().filename.refreshTemplate;
    if (!template) return null;
    const next = document.templatedFilename(template);
    return next ? this.renameOpenFile(next) : null;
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
        canCreate: canCreateFileInGroup(this.root, node.group),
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
      showSourceMedia: config.media.some((media) => media.relative && media.input === "src"),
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
