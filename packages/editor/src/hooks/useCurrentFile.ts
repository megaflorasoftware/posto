import { useEffect, useReducer, useRef, useState } from "react";
import { invoke } from "@posto/ipc";
import type { FileEntry } from "@posto/ipc";
import type { RenamedEntry } from "@posto/core/project/project";
import { AUTOSAVE_DELAY_MS } from "../autosave";
import { isRemoved, pathAfter, type FileChanges } from "../fileChanges";
import { OpenEntry } from "../openEntry";
import { saveFile } from "../project";

export type SaveState = "saved" | "saving" | "error" | "invalid";

type Callbacks = {
  /** Runs after each successful write to disk. */
  onAfterSave?: (path: string, content: string) => void;
  /** Runs after a file is opened and its content loaded. */
  onOpened?: (path: string, content: string, file?: FileEntry) => void;
  onOpenError?: (message: string) => void;
  /** Runs as the open file gets another path. */
  onRenamed?: (entry: RenamedEntry) => void;
};

/** The open file: load, in-memory edits, debounced autosave, save state. */
export function useCurrentFile(callbacks: Callbacks) {
  const [filePath, setFilePath] = useState<string | null>(null);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  // The open entry of a data file, which changes with what's on disk.
  const openEntry = useRef<OpenEntry | null>(null);
  const [, entryChanged] = useReducer((count: number) => count + 1, 0);
  const [fileContent, setFileContent] = useState("");
  // Another for each file or entry that's opened, and the same after a rename.
  const [session, setSession] = useState(0);
  const [saveState, setSaveState] = useState<SaveState>("saved");
  // The form shows values that the content doesn't have. Everything else is
  // saved all the same.
  const [incomplete, setIncomplete] = useState(false);
  const incompleteRef = useRef(false);

  // Latest values for callbacks that outlive the render they were created in
  // (autosave timer, awaited file opens).
  const filePathRef = useRef(filePath);
  const fileContentRef = useRef(fileContent);
  const activeKeyRef = useRef(activeKey);
  const cb = useRef(callbacks);
  useEffect(() => {
    filePathRef.current = filePath;
    fileContentRef.current = fileContent;
    activeKeyRef.current = activeKey;
    cb.current = callbacks;
  });

  const saveTimer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const activeSave = useRef<Promise<void> | null>(null);
  // The text of the file that the content was made from, another for each file
  // that's opened. Content still differing after a flush could not be saved (a
  // failed write).
  const openText = useRef({ saved: "" });
  // Bumped when another document opens or the file closes, never on renames,
  // so a close that waited on a save can tell it still applies.
  const openGeneration = useRef(0);
  // Files that were deleted with edits still to be saved.
  const removedPaths = useRef(new Set<string>());

  useEffect(() => {
    return () => clearTimeout(saveTimer.current);
  }, []);

  function saveNow(path: string, content: string): Promise<void> {
    setSaveState("saving");
    const previous = activeSave.current ?? Promise.resolve();
    const entry = openEntry.current;
    const text = openText.current;
    // The target path resolves when the write actually runs, not when it was
    // scheduled: a rename queued ahead of it may have moved the file, and a
    // write to the old path would resurrect it.
    let target = path;
    const task = previous
      .then(() => {
        if (removedPaths.current.has(target)) throw new Error("The file was deleted.");
        if (filePathRef.current !== null) target = filePathRef.current;
        return entry
          ? saveEntry(entry, target, content).then(() => content)
          : saveText(text, target, content);
      })
      .then((saved) => {
        setSaveState("saved");
        cb.current.onAfterSave?.(target, saved);
      })
      .catch(() => {
        setSaveState("error");
      })
      .finally(() => {
        if (activeSave.current === task) activeSave.current = null;
      });
    activeSave.current = task;
    return task;
  }

  /** The file can have more than the edit afterwards, such as links that
   * followed a rename. */
  async function saveText(text: { saved: string }, path: string, content: string) {
    const saved = await saveFile(path, text.saved, content);
    const canShow = fileContentRef.current === content && !incompleteRef.current;
    if (openText.current === text && saved !== content && canShow) showContent(saved);
    // Later edits don't have the rest yet, so their save adds it again.
    else text.saved = content;
    return saved;
  }

  /** The file can have more than the edit afterwards. */
  async function saveEntry(entry: OpenEntry, path: string, content: string) {
    const saved = await entry.save(path, content);
    if (openEntry.current !== entry) return;
    const typed = fileContentRef.current !== content;
    if (!typed && saved.content !== content) {
      entry.accept(saved);
      showContent(saved.content);
    } else openText.current.saved = content;
    followEntry();
  }

  /** Its key says where it is. */
  function followEntry() {
    const path = filePathRef.current;
    const entry = openEntry.current;
    if (entry && path) {
      const key = entry.missing === null ? entry.key(path) : null;
      setActiveKey(key);
      activeKeyRef.current = key;
    }
    entryChanged();
  }

  function showContent(content: string) {
    setFileContent(content);
    fileContentRef.current = content;
    openText.current.saved = content;
  }

  /** Runs work after the saves that are waiting, and before later ones. */
  function inSaveQueue<T>(work: () => Promise<T>): Promise<T> {
    const result = (activeSave.current ?? Promise.resolve()).then(work);
    const settled = () => {
      if (activeSave.current === task) activeSave.current = null;
    };
    const task = result.then(settled, settled);
    activeSave.current = task;
    return result;
  }

  /** The open file is at `path` now, and can have other text: links to itself,
   * or addresses of media. Values that can't be saved stay in the form, whose
   * next save adds that text. */
  async function followFile(path: string) {
    if (path !== filePathRef.current) {
      setFilePath(path);
      filePathRef.current = path;
      setActiveKey(path);
      activeKeyRef.current = path;
      followEntry();
    }
    if (!incompleteRef.current) await reloadFromDisk();
  }

  /** Renames the open file, once its content is at `from`. Null when it's no
   * longer the open one by then. */
  function renameOpenFile(
    from: string,
    rename: () => Promise<RenamedEntry>,
  ): Promise<RenamedEntry | null> {
    return inSaveQueue(async () => {
      if (filePathRef.current !== from) return null;
      try {
        const renamed = await rename();
        // The user may have closed the file meanwhile.
        if (renamed.path !== from && filePathRef.current === from) {
          cb.current.onRenamed?.(renamed);
          await followFile(renamed.path);
        }
        return renamed;
      } catch (error) {
        return { path: from, collection: null, folder: null, problem: String(error) };
      }
    });
  }

  /** Runs work that can move, rewrite or delete files, between saves: edits are
   * saved before it, and later ones wait. The open file follows, and shows what
   * it was left with. */
  function changeFiles<T extends FileChanges>(work: () => Promise<T>): Promise<T> {
    void flushPendingSave();
    return inSaveQueue(async () => {
      const changes = await work();
      const path = filePathRef.current;
      if (path && isRemoved(path, changes)) {
        clearPendingSave();
        removedPaths.current.add(path);
        closeFile();
      } else if (path) await followFile(pathAfter(path, changes));
      return changes;
    });
  }

  async function flushPendingSave() {
    if (saveTimer.current !== undefined) {
      clearTimeout(saveTimer.current);
      saveTimer.current = undefined;
      const path = filePathRef.current;
      if (path) await saveNow(path, fileContentRef.current);
      return;
    }
    if (activeSave.current) await activeSave.current;
  }

  /** Drops a pending autosave without writing it (delete/revert flows, where
   * a late write would resurrect the file or the edits). */
  function clearPendingSave() {
    clearTimeout(saveTimer.current);
    saveTimer.current = undefined;
  }

  function hasPendingSave() {
    return saveTimer.current !== undefined;
  }

  function onEdit(content: string) {
    setFileContent(content);
    fileContentRef.current = content;
    setSaveState("saving");
    clearTimeout(saveTimer.current);
    saveTimer.current = setTimeout(() => {
      saveTimer.current = undefined;
      const path = filePathRef.current;
      if (path) void saveNow(path, content);
    }, AUTOSAVE_DELAY_MS);
  }

  function markIncomplete(next: boolean) {
    incompleteRef.current = next;
    setIncomplete(next);
  }

  /** What a form emits can always be saved. `valid` is false while it shows
   * values the file can't have, which stay in the form. */
  function onFormEdit(content: string, valid: boolean) {
    markIncomplete(!valid);
    if (content !== fileContentRef.current) onEdit(content);
  }

  async function openFile(target: string | FileEntry) {
    const file = typeof target === "string" ? undefined : target;
    const path = typeof target === "string" ? target : target.path;
    const key = file?.key ?? path;
    const listed = file?.dataEntry;
    const isOpen = listed
      ? path === filePathRef.current && openEntry.current?.is(file)
      : key === activeKeyRef.current;
    if (isOpen) return;
    openGeneration.current++;
    await flushPendingSave();
    if (path === filePathRef.current && fileContentRef.current !== openText.current.saved) {
      // They're in the same file, which is about to be read again.
      cb.current.onOpenError?.("Your last edits to this file couldn't be saved.");
      return;
    }
    markIncomplete(false);
    try {
      const content = await invoke<string>("read_text_file", { path });
      const entry = listed ? await OpenEntry.open(path, listed, content) : null;
      setSession((count) => count + 1);
      setFilePath(path);
      filePathRef.current = path;
      setFileContent(content);
      fileContentRef.current = content;
      openText.current = { saved: content };
      setActiveKey(key);
      activeKeyRef.current = key;
      openEntry.current = entry;
      removedPaths.current.delete(path);
      followEntry();
      setSaveState("saved");
      cb.current.onOpened?.(path, content, file);
    } catch (e) {
      cb.current.onOpenError?.(e instanceof Error ? e.message : String(e));
    }
  }

  /** Resets to "no file selected". */
  function closeFile() {
    openGeneration.current++;
    setFilePath(null);
    filePathRef.current = null;
    setFileContent("");
    setActiveKey(null);
    activeKeyRef.current = null;
    openEntry.current = null;
    fileContentRef.current = "";
    openText.current = { saved: "" };
    markIncomplete(false);
    setSaveState("saved");
  }

  /** Saves pending edits, then closes the file. "unsaved" leaves it open
   * because some edits could not be saved; the caller decides whether to
   * discard them with closeFile. "superseded" means another document was
   * opened while the save ran. */
  async function closeFileAfterSave(): Promise<"closed" | "unsaved" | "superseded"> {
    const generation = openGeneration.current;
    await flushPendingSave();
    if (openGeneration.current !== generation) return "superseded";
    if (incompleteRef.current || fileContentRef.current !== openText.current.saved) {
      return "unsaved";
    }
    closeFile();
    return "closed";
  }

  /** Replaces the in-memory content with what's on disk (already read). */
  function setContentFromDisk(content: string) {
    markIncomplete(false);
    showContent(content);
    setSaveState("saved");
  }

  /** Re-reads the open file after an external change (git pull, another
   * editor) — only while no local edit is pending, so the user's in-progress
   * changes are never clobbered. */
  async function reloadFromDisk() {
    const open = filePathRef.current;
    if (!open || saveTimer.current !== undefined) return;
    if (fileContentRef.current !== openText.current.saved) return;
    let content: string;
    try {
      content = await invoke<string>("read_text_file", { path: open });
    } catch {
      return; // deleted externally; the refreshed sidebar reflects it
    }
    const entry = openEntry.current;
    const shown = fileContentRef.current;
    const canShow = () =>
      filePathRef.current === open &&
      openEntry.current === entry &&
      saveTimer.current === undefined &&
      fileContentRef.current === shown;
    if (!canShow() || content === shown) return;
    if (entry) {
      const known = await entry.found(open, content);
      if (!canShow()) return;
      entry.reloaded(content, known);
    }
    setContentFromDisk(content);
    if (entry) followEntry();
  }

  return {
    session,
    filePath,
    activeKey,
    dataEntry: openEntry.current?.ref,
    /** Where the entry is in the content, for its form. */
    knownEntry: openEntry.current?.in(fileContent) ?? null,
    missingEntry: openEntry.current?.missing ?? null,
    filePathRef,
    fileContent,
    fileContentRef,
    saveState: incomplete ? ("invalid" as const) : saveState,
    openFile,
    closeFile,
    closeFileAfterSave,
    onEdit,
    onFormEdit,
    renameOpenFile,
    changeFiles,
    flushPendingSave,
    clearPendingSave,
    hasPendingSave,
    setContentFromDisk,
    reloadFromDisk,
  };
}
