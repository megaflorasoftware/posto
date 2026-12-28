/**
 * The open entry of a data file. Its place in the file isn't its own: a pull,
 * another app or a deleted neighbour can put another entry there. So Rust looks
 * it up in every text of the file, and says so when it's gone or could be more
 * than one.
 */
import type {
  CreatedEntry,
  DataEntryRef,
  FormFields,
  KnownEntry,
  SavedDataFile,
} from "@posto/core/project/project";
import type { FileEntry } from "@posto/ipc";
import { formFields, saveDataEntry } from "./project";

/** Whether both are of the same entry, by what each says of it. */
export function isSameEntry(one: DataEntryRef, two: DataEntryRef): boolean {
  if (one.collection !== two.collection) return false;
  const [a, b] = [one.identity, two.identity];
  if (!a || !b) return one.id === two.id;
  if (a.id !== null || b.id !== null) return a.id === b.id;
  // Of some that are the same, the place says which.
  const alike = a.shared || b.shared;
  return a.content === b.content && (!alike || one.path.join() === two.path.join());
}

/** Whether a listed file is the entry that was just made. */
export function isMade(file: FileEntry, made: CreatedEntry): boolean {
  if (!made.dataEntry) return file.path === made.path;
  const { dataEntry } = file;
  return file.path === made.path && !!dataEntry && isSameEntry(dataEntry, made.dataEntry);
}

export class OpenEntry {
  /** Why it can't be edited any more. */
  missing: string | null = null;
  /** As lists that aren't up to date can still have it. */
  private readonly known = new Set<string>();

  private constructor(
    /** Where it is in `base`. */
    public ref: DataEntryRef,
    /** The text that edits are made to. */
    public base: string,
    /** What the file had for it, which can be formatted. */
    public disk = base,
  ) {
    this.known.add(JSON.stringify(ref));
  }

  /** The entry that a list has, in the file as it is. Throws what to tell the
   * user when it isn't there. */
  static async open(path: string, listed: DataEntryRef, content: string): Promise<OpenEntry> {
    const found = await find(path, { entry: listed, text: null, edited: false }, content);
    if (!found.dataEntry) throw new Error(found.missing ?? "That entry no longer exists.");
    const open = new OpenEntry(found.dataEntry, content);
    open.known.add(JSON.stringify(listed));
    return open;
  }

  /** For the form of `content`, which was made from what's on disk. */
  in(content: string): KnownEntry {
    return { entry: this.ref, text: this.base, edited: content !== this.base };
  }

  key(path: string): string {
    return `${path}#${this.ref.collection}:${this.ref.path.join(".")}`;
  }

  /** Whether a listed file is this entry, also as it was before an edit here. */
  is({ dataEntry }: FileEntry): boolean {
    if (!dataEntry || this.missing !== null) return false;
    return this.known.has(JSON.stringify(dataEntry)) || isSameEntry(dataEntry, this.ref);
  }

  private move(ref: DataEntryRef | null, problem: string | null): void {
    if (ref && this.missing === null) {
      this.ref = ref;
      this.known.add(JSON.stringify(ref));
    } else {
      // It stays that way until it's opened again: the one that's left by then
      // can be another that looks like it.
      this.missing ??= problem ?? "That entry no longer exists.";
    }
  }

  /** Writes an edit. The file can have more than that afterwards: see
   * {@link OpenEntry.accept}. */
  async save(path: string, content: string): Promise<SavedDataFile> {
    const { base, disk, ref: entry } = this;
    const saved = await saveDataEntry({ path, base, disk, content, entry });
    if (saved.content === content) this.accept(saved);
    this.disk = saved.disk;
    if (saved.content !== content) {
      this.base = content;
      if (saved.givenEntry) this.ref = saved.givenEntry;
    }
    return saved;
  }

  /** Takes what a save left in the file as what's edited from here on. Not when
   * there are later edits, whose save puts them in there. */
  accept(saved: SavedDataFile): void {
    this.base = this.disk = saved.content;
    this.move(saved.dataEntry, saved.problem);
  }

  /** Where it is once someone else changed the file to this. */
  found(path: string, content: string): Promise<FormFields> {
    return find(path, { ...this.in(content), edited: false }, content);
  }

  /** Takes that, if nothing else happened meanwhile. */
  reloaded(content: string, found: FormFields): void {
    this.base = this.disk = content;
    this.move(found.dataEntry ?? null, found.missing ?? null);
  }
}

function find(path: string, dataEntry: KnownEntry, content: string) {
  return formFields({ root: "", collection: null, path, content, dataEntry });
}
