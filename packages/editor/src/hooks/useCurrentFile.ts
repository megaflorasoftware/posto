import { useEffect, useReducer, useRef, useState } from "react";
import { invoke } from "@posto/ipc";
import type { FileEntry } from "@posto/ipc";
import type { RenamedEntry } from "@posto/core/project/project";
import { AUTOSAVE_DELAY_MS } from "../autosave";
import { isRemoved, pathAfter, type FileChanges } from "../fileChanges";
import { OpenEntry } from "../openEntry";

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
  // The open file's content as last read from or written to disk. Content
  // still differing after a flush could not be saved (a failed write).
  const savedContentRef = useRef("");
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
    // The target path resolves when the write actually runs, not when it was
    // scheduled: a rename queued ahead of it may have moved the file, and a
    // write to the old path would resurrect it.
    let target = path;
    const task = previous
      .then(() => {
        if (removedPaths.current.has(target)) throw new Error("The file was deleted.");
        if (filePathRef.current !== null) target = filePathRef.current;
        return entry
          ? saveEntry(entry, target, content)
          : invoke("write_text_file", { path: target, content });
      })
      .then(() => {
        if (filePathRef.current === target && !entry) savedContentRef.current = content;
        setSaveState("saved");
        cb.current.onAfterSave?.(target, content);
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

  /** The file can have more than the edit afterwards. */
  async function saveEntry(entry: OpenEntry, path: string, content: string) {
    const saved = await entry.save(path, content);
    if (openEntry.current !== entry) return;
    const typed = fileContentRef.current !== content;
    if (!typed && saved.content !== content) {
      entry.accept(saved);
      showContent(saved.content);
    } else savedContentRef.current = content;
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
    savedContentRef.current = content;
  }

  /** Renames the open file, queued behind any in-flight save so the content
   * lands at `from` before the move. Null when it's no longer the open one by
   * then. */
  function renameOpenFile(
    from: string,
    rename: () => Promise<RenamedEntry>,
  ): Promise<RenamedEntry | null> {
    const previous = activeSave.current ?? Promise.resolve();
    let renamed: RenamedEntry | null = null;
    const task = previous
      .then(async () => {
        if (filePathRef.current !== from) return;
        renamed = await rename();
        const { path } = renamed;
        // The user may have closed the file meanwhile.
        if (path === from || filePathRef.current !== from) return;
        setFilePath(path);
        filePathRef.current = path;
        setActiveKey(path);
        activeKeyRef.current = path;
        cb.current.onRenamed?.(renamed);
      })
      .catch((error: unknown) => {
        renamed = { path: from, collection: null, folder: null, problem: String(error) };
      })
      .finally(() => {
        if (activeSave.current === task) activeSave.current = null;
      });
    activeSave.current = task;
    return task.then(() => renamed);
  }

  /** Runs work that can move, rewrite or delete files, between saves: edits are
   * saved before it, and later ones wait. The open file follows, and shows what
   * it was left with. */
  function changeFiles<T extends FileChanges>(work: () => Promise<T>): Promise<T> {
    void flushPendingSave();
    const previous = activeSave.current ?? Promise.resolve();
    const result = previous.then(async () => {
      const changes = await work();
      const path = filePathRef.current;
      if (path && isRemoved(path, changes)) {
        clearPendingSave();
        removedPaths.current.add(path);
        closeFile();
      } else if (path) {
        const next = pathAfter(path, changes);
        if (next !== path) {
          setFilePath(next);
          filePathRef.current = next;
          setActiveKey(next);
          activeKeyRef.current = next;
          followEntry();
        }
        await reloadFromDisk();
      }
      return changes;
    });
    const task = result
      .then(
        () => undefined,
        () => undefined,
      )
      .finally(() => {
        if (activeSave.current === task) activeSave.current = null;
      });
    activeSave.current = task;
    return result;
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
    if (path === filePathRef.current && fileContentRef.current !== savedContentRef.current) {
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
      savedContentRef.current = content;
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
    savedContentRef.current = "";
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
    if (incompleteRef.current || fileContentRef.current !== savedContentRef.current) {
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
