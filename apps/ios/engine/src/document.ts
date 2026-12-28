/**
 * The open file. A headless port of useCurrentFile (load, debounced
 * autosave, a save/rename queue, save state) joined with EditorPane's tab and
 * filename rules and BodyEditor's managed MDX imports. Swift renders
 * `view()` and sends edits; every edit runs through the shared form model.
 */
import type { FileEntry, FileGroup } from "@posto/ipc";
import { dataDocumentFormat } from "@posto/core/project/dataDocument";
import { fileAtAddress, layoutOf } from "@posto/core/media/layout";
import { isRemoteMediaUrl, type CdnSource } from "@posto/core/media/sources";
import {
  mediaInputPath,
  mediaOutputPath,
  resolveMedia,
  resolveMediaForValue,
  relativeMediaPath,
  resolveRelativeMediaPath,
  type Collection,
  type Field,
  type MediaEntry,
  type MediaLibrary,
  type SiteConfig,
} from "@posto/core/site/config";
import type { ValuePath } from "@posto/core/site/frontmatter";
import { importInfo, splitLeadingImports } from "@posto/core/mdx/mdx";
import type {
  DataEntryRef,
  EditedFile,
  FormFields,
  ImportedComponent,
  RenamedEntry,
} from "@posto/core/project/project";
import { AUTOSAVE_DELAY_MS } from "../../../../packages/editor/src/autosave";
import {
  markdownMediaHtml,
  markdownMediaKind,
  markdownMediaOutputPath,
  staticOutputPath,
  type MarkdownMediaKind,
} from "../../../../packages/editor/src/markdownMedia";
import {
  defaultEditorTabForFile,
  editorTabsForFile,
  resolveEditorTab,
  type EditorTab,
} from "../../../../packages/editor/src/editorTabs";
import { entryFilename, filenameRules } from "../../../../packages/editor/src/entryNames";
import { fieldFor, type SelectValue } from "../../../../packages/editor/src/formModel";
import {
  DataEntryForm,
  FrontmatterForm,
  type FormEmit,
} from "../../../../packages/editor/src/forms";
import {
  collectionNamed,
  formFields,
  importedComponents,
  placeOf,
  referenceChoices,
  formatSavedFile,
  saveFormattedFile,
  type LoadedProject,
} from "../../../../packages/editor/src/project";
import {
  isRemoved,
  pathAfter,
  type FileChanges,
} from "../../../../packages/editor/src/fileChanges";
import { OpenEntry, type EditedEntry } from "../../../../packages/editor/src/openEntry";
import { scanBodyEmbeds, type BodyEmbed } from "./bodyEmbeds";
import { dateControls, type DateControl } from "./dates";
import { fieldViews, inheritedNotes, shownValues, type FieldView } from "./fieldViews";
import { errorMessage, invoke } from "./host";

export type SaveState = "saved" | "saving" | "error" | "invalid";

/** What image fields resolve against, as FieldEditor's context: the
 * collection entry (its media and templates), the document relative image
 * values are relative to, and the values templated media folders expand
 * from. The open document is one; a referenced entry being created is
 * another (its collection, at a provisional path). */
export interface FieldScope {
  readonly entry: Collection | null;
  readonly documentPath: string | undefined;
  templateValues(): Record<string, unknown>;
}

/** What the document needs from the repository it belongs to. */
export interface DocumentHost {
  readonly root: string;
  project(): LoadedProject;
  groups(): FileGroup[];
  developerMode(): boolean;
  /** Runs after every successful write (sidebar titles, invalidations,
   * template-driven renames). */
  afterSave(path: string, content: string): void;
  /** The file has another layout now. */
  afterFormat(): void;
  /** The document's visible state changed. */
  changed(): void;
}

/** An import statement managed outside the editable body. */
interface ManagedImport {
  statement: string;
  names: string[];
  pinned: boolean;
}

function bodyComponentNames(markdown: string): Set<string> {
  return new Set([...markdown.matchAll(/<([A-Z][\w.]*)[\s/>]/g)].map((m) => m[1].split(".")[0]));
}

const IMAGE_EXTENSIONS = ["png", "jpg", "jpeg", "gif", "webp", "svg", "avif", "ico"];
const MARKDOWN = /\.(md|mdx|markdown)$/i;

export interface DocumentView {
  /** This open document, across renames (the key follows the path). */
  session: number;
  key: string;
  path: string;
  name: string;
  isData: boolean;
  tabs: EditorTab[];
  tab: EditorTab;
  saveState: SaveState;
  /** Bumped whenever the form is rebuilt from content (external changes). */
  revision: number;
  /** The revision whose text this one was made from. */
  textRevision: number;
  collectionLabel: string | null;
  filename: {
    value: string;
    readOnly: boolean;
    /** Set when a manual filename template can regenerate the name. */
    refreshTemplate: string | null;
    /** The filename template itself, for developer mode. */
    template: string | null;
    controlled: boolean;
  };
  configError: string | null;
  form: {
    parseError: string | null;
    /** Why the fields can be seen but not edited. */
    readOnly: string | null;
    missing: boolean;
    fields: FieldView[];
    values: unknown;
    errors: Record<string, string>;
    dates: Record<string, DateControl>;
    /** What the file inherits for its fields, by path. */
    inherited: Record<string, string>;
  } | null;
  body: { kind: "markdown" | "mdx" | "plain"; text: string; componentBlocks: boolean } | null;
  /** The whole file, only while the raw tab is showing. */
  raw: string | null;
}

/** How much text is kept, in characters, to tell what an edit of an older one changed. */
const REPLACED_SIZE = 8_000_000;

let nextSession = 1;

export class DocumentSession {
  /** Identifies this open document even when a filename template renames
   * it (which changes `key`), so edits typed meanwhile still land. */
  readonly session = nextSession++;
  path: string;
  key: string;
  /** The entry of a data file that this is. */
  private openEntry: OpenEntry | null = null;
  content: string;
  /** The text that `content` was made from, and what the file has for it. An entry of a
   * data file has its own. */
  private saved: EditedFile;
  /** The collection it belongs to, by name. */
  collection: string | null;
  /** The folder that is all of the entry. */
  folder: string | null;
  /** The schema that the form's fields are from. */
  private schema = "";
  private state: SaveState = "saved";
  /** The form shows values that aren't in `content`. */
  private incomplete = false;
  tab: EditorTab;
  private form: FrontmatterForm | DataEntryForm | null = null;
  private imports: ManagedImport[] = [];
  private revision = 0;
  private bodyText = "";
  /** The last revision whose text the editor's was made from. Text that's typed can come
   * after others were put in its place. */
  private textRevision = 0;
  /** What texts were made from that others took the place of, by their revision. */
  private readonly replaced = new Map<number, EditedFile>();
  private saveTimer: ReturnType<typeof setTimeout> | undefined;
  private activeSave: Promise<void> | null = null;
  /** A save that hasn't begun. It takes the newest text then. */
  private queuedSave: Promise<void> | null = null;
  private formatting: Promise<void> | null = null;
  private unformatted = false;
  closed = false;
  /** Its file was deleted, which a save would bring back. */
  removed = false;

  private constructor(
    private readonly host: DocumentHost,
    file: FileEntry,
    content: string,
  ) {
    this.path = file.path;
    this.key = file.key ?? file.path;
    this.collection = file.dataEntry?.collection ?? file.collection ?? null;
    this.folder = file.folder ?? null;
    this.content = content;
    this.saved = { text: content, disk: content };
    this.tab = defaultEditorTabForFile(this.path, file.dataEntry);
  }

  static async open(host: DocumentHost, file: FileEntry): Promise<DocumentSession> {
    const [content, place] = await Promise.all([
      invoke<string>("read_text_file", { path: file.path }),
      file.collection !== undefined ? {} : placeOf(host.root, host.project().config, file.path),
    ]);
    const document = new DocumentSession(host, { ...file, ...place }, content);
    if (file.dataEntry) {
      document.openEntry = await OpenEntry.open(file.path, file.dataEntry, content);
      document.followEntry();
    }
    await document.rebuild();
    return document;
  }

  /** "invalid" while the form shows a value the file can't have. Everything
   * else is saved all the same. */
  get saveState(): SaveState {
    return this.incomplete ? "invalid" : this.state;
  }

  /** What edits are made to. */
  private get made(): EditedFile {
    return this.openEntry?.made ?? this.saved;
  }

  private set made(made: EditedFile) {
    if (this.openEntry) this.openEntry.made = made as EditedEntry;
    else this.saved = made;
  }

  get dataEntry(): FileEntry["dataEntry"] {
    return this.openEntry?.ref;
  }

  /** Whether a listed file is this one, or for a data file this entry of it. */
  isOf(file: FileEntry): boolean {
    if (!this.openEntry) return this.key === (file.key ?? file.path);
    return this.path === file.path && this.openEntry.is(file);
  }

  /** The key says where the entry is in its file. One that's gone has none that
   * a listed file could have. */
  private followEntry(): void {
    const { openEntry, path } = this;
    if (openEntry) this.key = openEntry.missing === null ? openEntry.key(path) : `${path}#`;
  }

  private get config(): SiteConfig {
    return this.host.project().config;
  }

  get entry(): Collection | null {
    return collectionNamed(this.config, this.collection);
  }

  get name(): string {
    return entryFilename(this);
  }

  private get isMdx(): boolean {
    return /\.mdx$/i.test(this.path);
  }

  tabs(): EditorTab[] {
    return editorTabsForFile({
      filePath: this.path,
      fileContent: this.content,
      entry: this.entry,
      dataEntry: this.dataEntry,
      developerMode: this.host.developerMode(),
      // Or there would be no way back from it.
      needsRaw: this.tab === "raw" || this.form?.needsRaw,
    });
  }

  /** What the fields of the form come from, apart from the file. */
  private currentSchema(): string {
    const entry = this.entry as (Collection & { inherited?: unknown }) | null;
    return JSON.stringify([entry?.fields, entry?.inherited]);
  }

  /** The form for `content`, from Rust. `found` is where the entry of a data file
   * is in it, if that's known. */
  private fieldsFor(content: string, found?: DataEntryRef | null): Promise<FormFields> {
    const { entry: collection, path } = this;
    const dataEntry = found
      ? { entry: found, text: content, edited: false }
      : this.openEntry?.in(content);
    return formFields({ root: this.host.root, collection, path, content, dataEntry });
  }

  /** Builds the form for `content` as it is once Rust has answered. */
  private async rebuild(): Promise<void> {
    for (;;) {
      const { content } = this;
      const missing = this.openEntry?.missing;
      if (missing) return this.lose(missing);
      const schema = this.currentSchema();
      const fields = await this.fieldsFor(content);
      if (content !== this.content || schema !== this.currentSchema()) continue;
      this.build(fields);
      return;
    }
  }

  /** The entry can't be found any more. Its form stays, to be read. */
  private lose(message: string): void {
    this.revision += 1;
    if (this.form instanceof DataEntryForm) this.form.lose(message, this.content);
  }

  /** Has the form follow the schema, with all that the user has put in it.
   * Resolves true when it changed. */
  async followSchema(): Promise<boolean> {
    const { form } = this;
    const schema = this.currentSchema();
    if (schema === this.schema || this.openEntry?.missing) return false;
    const { fields } = await this.fieldsFor(this.content);
    if (form !== this.form || schema !== this.currentSchema()) return false;
    // A file that had no form can have one now.
    if (!form) await this.rebuild();
    form?.setFields(fields);
    this.schema = schema;
    return true;
  }

  private build(fields: FormFields): void {
    this.textRevision = this.revision += 1;
    this.incomplete = false;
    this.schema = this.currentSchema();
    const entry = this.entry;
    if (this.dataEntry && entry) {
      const { format } = this.dataEntry;
      this.form = new DataEntryForm(this.content, fields, format, () => this.entry);
      this.bodyText = "";
      return;
    }
    const format = entry && dataDocumentFormat(this.path);
    if (format) {
      this.form = new DataEntryForm(this.content, fields, format, () => this.entry);
      this.bodyText = "";
      return;
    }
    if (!entry && !MARKDOWN.test(this.path)) {
      this.form = null;
      return;
    }
    const form = new FrontmatterForm(this.content, fields, () => this.entry);
    this.form = form;
    const body = form.body();
    if (this.isMdx) {
      const split = splitLeadingImports(body);
      const used = bodyComponentNames(split.body);
      this.imports = split.imports.map((statement) => {
        const { names } = importInfo(statement);
        return { statement, names, pinned: !names.some((name) => used.has(name)) };
      });
      this.bodyText = split.body;
    } else {
      this.imports = [];
      this.bodyText = body;
    }
  }

  /** Managed imports (filtered to what the body still uses) above the body. */
  private composeBody(body: string): string {
    if (!this.isMdx) return body;
    const used = bodyComponentNames(body);
    this.imports = this.imports.filter((imp) => {
      if (imp.names.length === 0) return true;
      if (imp.names.some((name) => used.has(name))) {
        imp.pinned = false;
        return true;
      }
      return imp.pinned;
    });
    if (this.imports.length === 0) return body;
    return this.imports.map((imp) => imp.statement).join("\n") + "\n\n" + body;
  }

  /** Adds an import for a component inserted into the body. */
  addImport(statement: string): void {
    if (this.imports.some((imp) => imp.statement === statement)) return;
    const { names } = importInfo(statement);
    if (names.some((name) => this.imports.some((imp) => imp.names.includes(name)))) return;
    this.imports.push({ statement, names, pinned: false });
  }

  hasImportFor(name: string): boolean {
    return this.imports.some((imp) => imp.names.includes(name));
  }

  /** The component a name in the body stands for, when its import says. */
  async importedComponent(name: string): Promise<ImportedComponent | null> {
    const statement = this.imports.find((imp) => imp.names.includes(name))?.statement;
    if (statement === undefined) return null;
    const imported = await importedComponents(this.host.root, this.host.project(), this.path, [
      statement,
    ]);
    return imported[name] ?? null;
  }

  view(): DocumentView {
    const entry = this.entry;
    const tabs = this.tabs();
    const tab = resolveEditorTab(tabs, this.tab);
    const { schema, readOnly, regenerate } = filenameRules(entry, this.dataEntry, this.name);
    const project = this.host.project();
    const form = this.form;
    const markdown = MARKDOWN.test(this.path);
    return {
      session: this.session,
      key: this.key,
      path: this.path,
      name: this.name,
      isData: Boolean(this.dataEntry),
      tabs,
      tab,
      saveState: this.saveState,
      revision: this.revision,
      textRevision: this.textRevision,
      collectionLabel: entry ? (entry.label ?? entry.name) : null,
      filename: {
        value: this.name,
        readOnly,
        refreshTemplate: regenerate,
        template: schema?.template ?? null,
        controlled: schema?.editBehavior === "controlled",
      },
      configError: project.error
        ? `Schema configuration issue${project.hasDerived ? " (using the last available schemas)" : ""} — ${project.error}`
        : null,
      form:
        form && tab === "content"
          ? {
              parseError: form.parseError,
              readOnly: form.readOnly,
              missing: false,
              fields: fieldViews(form.fields, entry, project.config, project.capabilities.entryIds),
              values: shownValues(form.fields, form.values()),
              errors: Object.fromEntries(form.errors()),
              dates: dateControls(form.fields, shownValues(form.fields, form.values())),
              inherited: inheritedNotes(form.fields, form.values()),
            }
          : null,
      body:
        form instanceof FrontmatterForm && tab === "content" && !form.parseError
          ? {
              kind: markdown ? (this.isMdx ? "mdx" : "markdown") : "plain",
              text: this.bodyText,
              componentBlocks: this.isMdx && project.capabilities.componentBlocks,
            }
          : null,
      raw: tab === "raw" ? this.content : null,
    };
  }

  async setTab(tab: EditorTab): Promise<void> {
    if (tab === this.tab) return;
    if (tab === "content") await this.rebuild();
    this.tab = tab;
  }

  // --- Edits -------------------------------------------------------------

  private onEdit(content: string) {
    this.content = content;
    this.state = "saving";
    clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => {
      this.saveTimer = undefined;
      void this.save();
    }, AUTOSAVE_DELAY_MS);
  }

  /** What a form emits can always be saved. A value it can't have stays in the
   * form, with its error. */
  private onFormEdit({ content, valid }: FormEmit) {
    this.incomplete = !valid;
    if (content !== this.content) this.onEdit(content);
  }

  private requireForm(): FrontmatterForm | DataEntryForm {
    if (!this.form) throw new Error("This file has no form");
    return this.form;
  }

  edit(path: ValuePath, value: unknown): void {
    this.onFormEdit(this.requireForm().edit(path, value === null ? undefined : value));
  }

  listAppend(path: ValuePath, value: unknown): void {
    this.onFormEdit(this.requireForm().listAppend(path, value));
  }

  listRemove(path: ValuePath, index: number): void {
    this.onFormEdit(this.requireForm().listRemove(path, index));
  }

  listMove(path: ValuePath, from: number, to: number): void {
    this.onFormEdit(this.requireForm().listMove(path, from, to));
  }

  /** Text that was typed in another than the one that's here now is an edit of that one.
   * Its save brings in what the other had. */
  private takeUp(revision: number | undefined): void {
    const base = revision === undefined ? undefined : this.replaced.get(revision);
    if (base === undefined || revision === undefined) return;
    // The editor can still get the text that's here now.
    this.replaced.delete(revision);
    this.replaced.set(this.textRevision, this.made);
    this.made = base;
    this.textRevision = revision;
    // Views from before this are out of date.
    this.revision += 1;
  }

  /** Before another text takes the place of the one that's edited. The text view can keep
   * the old one for as long as someone is in it, whatever happens to the file. */
  private leave(made = this.made): void {
    this.replaced.set(this.textRevision, made);
    this.textRevision = this.revision += 1;
    let size = 0;
    for (const [at, [revision, { text }]] of [...this.replaced].reverse().entries()) {
      size += text.length;
      if (at >= 4 && size > REPLACED_SIZE) this.replaced.delete(revision);
    }
  }

  /** `revision` is that of the text it was typed in. */
  setBody(text: string, revision?: number): void {
    const form = this.form;
    if (!(form instanceof FrontmatterForm)) throw new Error("This file has no body");
    this.takeUp(revision);
    this.bodyText = text;
    this.onFormEdit(form.setBody(this.composeBody(text)));
  }

  setRaw(content: string, revision?: number): void {
    this.takeUp(revision);
    this.onEdit(content);
  }

  // --- Saving ------------------------------------------------------------

  /** Writes the text as it is once the saves before it are done. */
  private save(): Promise<void> {
    this.state = "saving";
    this.host.changed();
    if (this.queuedSave) return this.queuedSave;
    // The path is that of when it's written: a rename queued ahead may have moved the
    // file, and writing the old path would resurrect it.
    let path = this.path;
    const task = (this.activeSave ?? Promise.resolve())
      .then(() => {
        this.queuedSave = null;
        if (this.removed) throw new Error("The file was deleted.");
        path = this.path;
        const { openEntry, content } = this;
        return openEntry
          ? this.saveEntry(openEntry, path, content).then(() => content)
          : this.saveText(path, content);
      })
      .then((saved) => {
        if (this.saveTimer === undefined && !this.queuedSave) this.state = "saved";
        this.host.afterSave(path, saved);
        this.format();
      })
      .catch((error) => {
        console.error("Save failed", errorMessage(error));
        this.state = "error";
      })
      .finally(() => {
        if (this.activeSave === task) this.activeSave = null;
        this.host.changed();
      });
    this.activeSave = this.queuedSave = task;
    return task;
  }

  /** Formats the file as the site has them. It can take a while, and nothing that's typed
   * waits for it. How it's formatted stays out of the editor, where the cursor is somewhere
   * in the text. */
  private format(): void {
    this.unformatted = true;
    this.formatting ??= (async () => {
      while (this.unformatted) {
        this.unformatted = false;
        const { path } = this;
        const file = this.made;
        const { disk } = file;
        const text = await formatSavedFile(path, disk).catch(() => null);
        if (text === null) {
          // It was renamed meanwhile.
          this.unformatted ||= path !== this.path && !this.closed;
          continue;
        }
        if (file.disk === disk) file.disk = text;
        this.host.afterFormat();
      }
      this.formatting = null;
    })();
  }

  /** The file can have more than the edit afterwards, such as links that
   * followed a rename. */
  private async saveText(path: string, content: string): Promise<string> {
    const base = this.saved;
    const saved = await saveFormattedFile(path, base, content);
    // What's edited now was made from another text.
    if (this.saved !== base) return saved.content;
    // Later edits don't have the rest yet, so their save adds it again.
    this.saved = { text: content, disk: saved.disk };
    if (saved.content !== content) await this.show(saved.content, content);
    return saved.content;
  }

  /** Shows a text in the place of `content`, unless that was edited meanwhile. */
  private async show(text: string, content: string): Promise<void> {
    for (;;) {
      const schema = this.currentSchema();
      const fields = await this.fieldsFor(text);
      if (this.content !== content || this.incomplete || this.closed) return;
      if (schema !== this.currentSchema()) continue;
      this.leave();
      this.content = text;
      this.saved = { text, disk: text };
      this.build(fields);
      return;
    }
  }

  /** The file can have more than the edit afterwards. */
  private async saveEntry(entry: OpenEntry, path: string, content: string): Promise<void> {
    const saved = await entry.save(path, content);
    if (saved.content !== content && this.content === content) {
      const { dataEntry } = saved;
      const fields = dataEntry && (await this.fieldsFor(saved.content, dataEntry));
      // An edit that was made meanwhile isn't one of that text.
      if (this.content !== content) return this.followEntry();
      this.leave();
      entry.accept(saved);
      this.content = saved.content;
      if (fields && entry.missing === null && !this.closed) this.build(fields);
    }
    if (entry.missing !== null) this.lose(entry.missing);
    this.followEntry();
  }

  /** Edits that a failed delete left in the form are saved after all. */
  keepEdits(): void {
    if (this.openEntry && this.content !== this.openEntry.base) this.onEdit(this.content);
  }

  /** Deletes its file, once the saves before that are done. What's typed meanwhile isn't
   * saved, as that would write the file back. */
  async delete(work: () => Promise<void>): Promise<void> {
    this.clearPendingSave();
    await this.flushPendingSave();
    await this.inSaveQueue(async () => {
      await work();
      this.clearPendingSave();
      this.closed = this.removed = true;
    });
  }

  /** Runs work after the saves that are waiting, and before later ones. */
  private inSaveQueue<T>(work: () => Promise<T>): Promise<T> {
    const result = (this.activeSave ?? Promise.resolve()).then(work);
    const settled = () => {
      if (this.activeSave === task) this.activeSave = null;
    };
    const task = result.then(settled, settled);
    this.activeSave = task;
    return result;
  }

  /** The file is at `path` now, and can have other text: links to itself, or
   * addresses of media. Values that can't be saved stay in the form, whose next
   * save adds that text. */
  private async followFile(path: string): Promise<void> {
    if (path !== this.path) this.path = this.key = path;
    this.followEntry();
    if (!this.incomplete) await this.readFromDisk();
  }

  /** Renames the open file. */
  renameOpenFile(rename: (path: string) => Promise<RenamedEntry>): Promise<RenamedEntry> {
    return this.inSaveQueue(async () => {
      const { path: from, collection, folder } = this;
      try {
        const renamed = await rename(from);
        if (renamed.path !== from) {
          this.collection = renamed.collection;
          this.folder = renamed.folder;
          await this.followFile(renamed.path);
        }
        return renamed;
      } catch (error) {
        return { path: this.path, collection, folder, problem: errorMessage(error) };
      }
    });
  }

  /** Runs work that can move, rewrite or delete files, between saves: edits are
   * saved before it, and later ones wait. The document follows its file, and has
   * what that was left with. */
  changeFiles<T extends FileChanges>(work: () => Promise<T>): Promise<T> {
    void this.flushPendingSave();
    return this.inSaveQueue(async () => {
      await this.formatting;
      const changes = await work();
      if (isRemoved(this.path, changes)) {
        this.clearPendingSave();
        this.closed = this.removed = true;
      } else await this.followFile(pathAfter(this.path, changes));
      return changes;
    });
  }

  /** Saves what's pending, and waits until the file is formatted, too. */
  async flushPendingSave(): Promise<void> {
    if (this.saveTimer !== undefined) {
      this.clearPendingSave();
      void this.save();
    }
    await this.activeSave;
    await this.formatting;
  }

  clearPendingSave(): void {
    clearTimeout(this.saveTimer);
    this.saveTimer = undefined;
  }

  get hasPendingSave(): boolean {
    return this.saveTimer !== undefined;
  }

  /** Re-reads the file after an external change, unless an edit is pending or
   * couldn't be saved. */
  async reloadFromDisk(discardUnsaved = false): Promise<boolean> {
    await this.activeSave;
    await this.formatting;
    return this.readFromDisk(discardUnsaved);
  }

  private async readFromDisk(discardUnsaved = false): Promise<boolean> {
    if (this.saveTimer !== undefined) return false;
    const { path, openEntry, made, content: before } = this;
    const { disk } = made;
    const isUnsaved = before !== made.text;
    if (isUnsaved && !discardUnsaved) return false;
    let content: string;
    try {
      content = await invoke<string>("read_text_file", { path });
    } catch {
      return false;
    }
    const isSame = () =>
      this.path === path &&
      this.saveTimer === undefined &&
      this.queuedSave === null &&
      this.content === before;
    // The file has `disk` for what's shown, if it was formatted.
    if (!isSame() || content === before || (content === disk && !discardUnsaved)) return false;
    const found = await openEntry?.found(path, content);
    // The form and what it's for change at once, so no edit is of the old text.
    const fields = found?.missing ? null : await this.fieldsFor(content, found?.dataEntry);
    // Where someone types on in what they had, only that is an edit.
    const shown = isUnsaved && openEntry ? (await this.fieldsFor(before)).dataEntry : null;
    if (!isSame()) return false;
    const left = { ...made, ...(shown && { ref: shown }), text: before, disk: before };
    this.leave(isUnsaved ? left : this.made);
    if (found) openEntry?.reloaded(content, found);
    else this.saved = { text: content, disk: content };
    this.content = content;
    this.followEntry();
    this.state = "saved";
    if (fields && !openEntry?.missing) this.build(fields);
    else this.lose(openEntry?.missing ?? "");
    return true;
  }

  // --- Field helpers -----------------------------------------------------

  /** The schema fields the form edits (none without a form). */
  get formFields(): Field[] {
    return this.form?.fields ?? [];
  }

  private fieldAtPath(path: ValuePath): Field | null {
    return this.form ? fieldFor(this.form.fields, this.form.values(), path) : null;
  }

  get formValues(): Record<string, unknown> {
    return this.form?.values() ?? {};
  }

  private documentPath(): string | undefined {
    return this.dataEntry ? undefined : this.path;
  }

  /** This document as the scope its own fields (and a component's props)
   * resolve against. */
  private ownScope(): FieldScope {
    return {
      entry: this.entry,
      documentPath: this.documentPath(),
      templateValues: () => this.formValues,
    };
  }

  /** The body's cards and pills (see bodyEmbeds.ts), with where each image
   * can be previewed. */
  bodyEmbeds(
    text: string,
  ): Array<BodyEmbed & { image?: { path: string | null; url: string | null } }> {
    return scanBodyEmbeds(text, this.isMdx).map((embed) =>
      embed.kind === "image" && embed.src !== undefined
        ? { ...embed, image: this.bodyImagePreview(embed.src) }
        : embed,
    );
  }

  /** Where a body image can be previewed, resolved as the desktop body
   * editor does: document-relative paths, then the entry's media folder and
   * the image libraries, then the site's static files. */
  bodyImagePreview(src: string): { path: string | null; url: string | null } {
    if (!src) return { path: null, url: null };
    if (isRemoteMediaUrl(src)) return { path: null, url: src };
    // Previews read only inside the site: a `../../` source can't reach the
    // rest of the disk (the macOS app isn't sandboxed).
    const inside = (path: string | null) => {
      const normal = path === null ? null : normalizeAbsolute(path);
      return normal !== null && normal.startsWith(`${this.host.root}/`) ? normal : null;
    };
    if (!src.startsWith("/")) {
      const documentPath = this.documentPath();
      return {
        path: documentPath ? inside(resolveRelativeMediaPath(documentPath, src)) : null,
        url: null,
      };
    }
    let decoded = src;
    try {
      decoded = decodeURIComponent(src);
    } catch {
      // Keep malformed escapes resolvable as their literal filename.
    }
    const libraryMedia = (this.config.mediaLibraries ?? []).map(defaultLibraryMedia);
    const resolved = libraryMedia
      .map((candidate) => mediaInputPath(this.host.root, candidate, decoded))
      .find((candidate): candidate is string => candidate !== null);
    return { path: inside(resolved ?? this.servedFile(decoded)), url: null };
  }

  /** The static file at an address of the site. */
  private servedFile(address: string): string | null {
    const file = fileAtAddress(layoutOf(this.host.project().config), address);
    return file && `${this.host.root}/${file}`;
  }

  /** The first of these files inside the site that's there, else where the
   * first would be. */
  private async firstExisting(candidates: string[]): Promise<string | null> {
    const inside = candidates.flatMap((path) => {
      const normal = normalizeAbsolute(path);
      return normal !== null && normal.startsWith(`${this.host.root}/`) ? [normal] : [];
    });
    if (inside.length < 2) return inside[0] ?? null;
    const there = await Promise.all(
      inside.map((path) =>
        invoke<boolean>("path_exists", { path, kind: "file" }).catch(() => false),
      ),
    );
    return inside[Math.max(there.indexOf(true), 0)];
  }

  /** Where an image value can be previewed: a local absolute path or URL.
   * `field` is the field at `path` in another form (a component's props),
   * resolved against this document's entry as on desktop. */
  async imagePreview(
    path: ValuePath,
    value: string,
    field: Field | null = this.fieldAtPath(path),
    scope: FieldScope = this.ownScope(),
  ): Promise<{ path: string | null; url: string | null }> {
    if (!value) return { path: null, url: null };
    if (isRemoteMediaUrl(value)) return { path: null, url: value };
    const config = this.config;
    const values = scope.templateValues();
    const media = field ? resolveMedia(config, field, values) : null;
    const valueMedia = field ? resolveMediaForValue(config, field, value, values) : null;
    const libraryMedia: MediaEntry[] = (config.mediaLibraries ?? []).map((library) => {
      const input = library.base.replace(/^\.\//, "").replace(/^\/+|\/+$/g, "");
      return { name: `library:${library.collection}`, input, output: `/${input}` };
    });
    let decoded = value;
    try {
      decoded = decodeURIComponent(value);
    } catch {
      // Keep malformed escapes resolvable as their literal filename.
    }
    const { documentPath } = scope;
    const beside = documentPath ? resolveRelativeMediaPath(documentPath, value) : null;
    const isOfPage = value.startsWith(".") || layoutOf(this.host.project().config).pageFiles;
    const candidates = [
      isOfPage ? beside : null,
      ...[valueMedia, media, ...config.media, ...libraryMedia].map((candidate) =>
        candidate ? mediaInputPath(this.host.root, candidate, value, documentPath) : null,
      ),
      this.servedFile(`/${decoded.replace(/^\/+/, "")}`),
      beside,
    ].filter((candidate): candidate is string => candidate !== null);
    return { path: await this.firstExisting(candidates), url: null };
  }

  /** The images an image field can pick from its media folder (`field`
   * as for imagePreview). */
  async imageChoices(
    path: ValuePath,
    field: Field | null = this.fieldAtPath(path),
    current?: string,
    scope: FieldScope = this.ownScope(),
  ): Promise<{
    media: { name: string; label: string | null; input: string } | null;
    files: Array<{ name: string; path: string; value: string }>;
    /** Set when picked images belong on a CDN, which can be browsed too. */
    cdnSource: CdnSource | null;
  }> {
    const config = this.config;
    const media = field ? this.imageFieldMedia(field, current, scope) : (config.media[0] ?? null);
    if (!media) return { media: null, files: [], cdnSource: null };
    const sourceName =
      typeof field?.options?.mediaSource === "string" ? field.options.mediaSource : media.name;
    const cdnSource = config.cdnSources?.find((source) => source.name === sourceName) ?? null;
    const dir = `${this.host.root}/${media.input}`;
    const listed =
      (await invoke<FileEntry[] | null>("list_dir_files_optional", {
        dir,
        extensions: IMAGE_EXTENSIONS,
      })) ?? [];
    return {
      media: { name: media.name, label: media.label ?? null, input: media.input },
      files: listed.flatMap((file) => {
        const value = mediaOutputPath(this.host.root, media, file.path, scope.documentPath);
        return value ? [{ name: file.name, path: file.path, value }] : [];
      }),
      cdnSource,
    };
  }

  /** The media folder an image field picks from: the one its current
   * value lives in (as the desktop picker opens), else the field's own. */
  private imageFieldMedia(
    field: Field | null,
    current: string | undefined,
    scope: FieldScope,
  ): MediaEntry | null {
    if (!field) return null;
    const config = this.config;
    const values = scope.templateValues();
    return (
      (current ? resolveMediaForValue(config, field, current, values) : null) ??
      resolveMedia(config, field, values)
    );
  }

  /** The value an image field stores for a file picked in the media
   * picker, or null when the field can't reference it:
   * - inside the field's media folder: as the desktop field picker writes it;
   * - among the static files: the address the site serves it at;
   * - elsewhere, for a field storing document-relative paths (Astro
   *   `image()`): relative to the document, as Astro imports it. */
  imageFieldValue(
    path: ValuePath,
    absolutePath: string,
    field: Field | null = this.fieldAtPath(path),
    current?: string,
    scope: FieldScope = this.ownScope(),
  ): string | null {
    const root = this.host.root;
    const media = this.imageFieldMedia(field, current, scope);
    if (media) {
      const value = mediaOutputPath(root, media, absolutePath, scope.documentPath);
      if (value) return value;
    }
    const address = staticOutputPath(root, absolutePath, layoutOf(this.host.project().config));
    if (address) return decodeURIComponent(address);
    const documentPath = scope.documentPath;
    if (media?.relative && documentPath) return relativeMediaPath(documentPath, absolutePath);
    return null;
  }

  /** The stored value for a file picked into the body, as the desktop body
   * editor writes it (markdownMediaOutputPath): the address of a
   * static file, relative to the document anywhere else (an image library,
   * `src/`, a media folder). */
  bodyMediaValue(absolutePath: string): string {
    return markdownMediaOutputPath(
      this.host.root,
      this.path,
      absolutePath,
      layoutOf(this.host.project().config),
    );
  }

  /** The markdown the desktop body editor inserts for picked media
   * (markdownMediaEditorContent, as Tiptap writes it out): an image, an
   * `<audio>`/`<video>` element, or a link. A local file gets its path from
   * bodyMediaValue; `url` (a CDN image) is used as is. Without `kind`, the
   * file's extension decides. */
  bodyMediaSnippet(pick: {
    absolutePath?: string | null;
    url?: string | null;
    kind?: string | null;
    /** The image's alt text. Without it, the file's name: as the desktop
     * picker writes it, but without the extension, as the app always has. */
    alt?: string | null;
    /** The file's name, which a link shows. */
    label?: string | null;
  }): { snippet: string; kind: MarkdownMediaKind } {
    const outputPath = pick.url
      ? pick.url
      : pick.absolutePath
        ? this.bodyMediaValue(pick.absolutePath)
        : null;
    if (!outputPath) throw new Error("Choose a file or a URL to insert.");
    const kinds: MarkdownMediaKind[] = ["image", "audio", "video", "link"];
    const kind = kinds.includes(pick.kind as MarkdownMediaKind)
      ? (pick.kind as MarkdownMediaKind)
      : markdownMediaKind(pick.absolutePath ?? outputPath);
    const file = pick.absolutePath ?? outputPath.replace(/[?#].*$/, "");
    const label = pick.label || file.slice(file.lastIndexOf("/") + 1);
    const html = markdownMediaHtml({ outputPath, label, kind });
    if (html) return { snippet: html, kind };
    if (kind === "image") {
      const alt =
        pick.alt ?? (label.includes(".") ? label.slice(0, label.lastIndexOf(".")) : label);
      return { snippet: markdownImage(alt, outputPath), kind };
    }
    return { snippet: `[${markdownLabel(label)}](${markdownDestination(outputPath)})`, kind };
  }

  async referenceOptions(
    path: ValuePath,
    field: Field | null = this.fieldAtPath(path),
  ): Promise<{
    options: SelectValue[];
    collection: { name: string; label: string } | null;
  }> {
    const config = this.config;
    const collection =
      config.content.find(
        (entry) => entry.type === "collection" && entry.name === field?.options?.collection,
      ) ?? null;
    if (!field || !collection) return { options: [], collection: null };
    return {
      options: await referenceChoices({
        root: this.host.root,
        project: this.host.project(),
        groups: this.host.groups(),
        collection,
        field,
      }),
      collection: { name: collection.name, label: collection.label ?? collection.name },
    };
  }

  close(): Promise<void> {
    const pending = this.flushPendingSave();
    this.closed = true;
    return pending;
  }
}

/** Where an image library's files are served from when no media folder
 * says otherwise (BodyEditor's defaultLibraryMedia). */
export function defaultLibraryMedia(library: MediaLibrary): MediaEntry {
  const input = library.base.replace(/^\.\//, "").replace(/^\/+|\/+$/g, "");
  return { name: `library:${library.collection}`, input, output: `/${input}` };
}

/** Alt or link text that stays one label: brackets and backslashes escaped,
 * line breaks folded (a newline would end the image's paragraph). */
function markdownLabel(text: string): string {
  return text.replace(/[\\[\]]/g, "\\$&").replace(/\s*[\r\n]+\s*/g, " ");
}

/** A link or image destination; one with spaces, parentheses or angle
 * brackets (a document-relative path keeps its file's name as is) goes in
 * `<…>`, as CommonMark allows. */
function markdownDestination(path: string): string {
  if (!/[\s()<>]/.test(path)) return path;
  return `<${path.replace(/[<>]/g, (character) => encodeURIComponent(character))}>`;
}

function markdownImage(alt: string, src: string): string {
  return `![${markdownLabel(alt)}](${markdownDestination(src)})`;
}

/** An absolute path with `.` and `..` segments resolved; null when it
 * climbs above the root. */
function normalizeAbsolute(path: string): string | null {
  if (!path.startsWith("/")) return null;
  const parts: string[] = [];
  for (const part of path.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") {
      if (parts.length === 0) return null;
      parts.pop();
    } else {
      parts.push(part);
    }
  }
  return `/${parts.join("/")}`;
}
