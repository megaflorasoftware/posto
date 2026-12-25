import { useEffect, useRef, useState } from "react";
import { invoke } from "@posto/ipc";
import type { FileEntry } from "@posto/ipc";
import { AUTOSAVE_DELAY_MS } from "../autosave";

export type SaveState = "saved" | "saving" | "error" | "invalid";

type Callbacks = {
  /** Runs after each successful write to disk. */
  onAfterSave?: (path: string, content: string) => void;
  /** Runs after a file is opened and its content loaded. */
  onOpened?: (path: string, content: string, file?: FileEntry) => void;
  onOpenError?: (message: string) => void;
};

/** The open file: load, in-memory edits, debounced autosave, save state. */
export function useCurrentFile(callbacks: Callbacks) {
  const [filePath, setFilePath] = useState<string | null>(null);
  const [activeKey, setActiveKey] = useState<string | null>(null);
  const [dataEntry, setDataEntry] = useState<FileEntry["dataEntry"]>(undefined);
  const [fileContent, setFileContent] = useState("");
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

  useEffect(() => {
    return () => clearTimeout(saveTimer.current);
  }, []);

  function saveNow(path: string, content: string): Promise<void> {
    setSaveState("saving");
    const previous = activeSave.current ?? Promise.resolve();
    // The target path resolves when the write actually runs, not when it was
    // scheduled: a rename queued ahead of it may have moved the file, and a
    // write to the old path would resurrect it.
    let target = path;
    const task = previous
      .then(() => {
        if (filePathRef.current !== null) target = filePathRef.current;
        return invoke("write_text_file", { path: target, content });
      })
      .then(() => {
        if (filePathRef.current === target) savedContentRef.current = content;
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

  /** Moves the open file on disk, queued behind any in-flight save so the
   * content lands at `from` before the move. Resolves false when the rename
   * failed (e.g. the target appeared meanwhile); the file then keeps its
   * name. */
  function renameOpenFile(from: string, to: string): Promise<boolean> {
    const previous = activeSave.current ?? Promise.resolve();
    let renamed = false;
    const task = previous
      .then(() => invoke("rename_file", { from, to }))
      .then(() => {
        renamed = true;
        // Only retarget state still pointing at the old path — the user may
        // have switched files while the rename was queued.
        if (filePathRef.current === from) {
          setFilePath(to);
          filePathRef.current = to;
          setActiveKey(to);
          activeKeyRef.current = to;
        }
      })
      .catch(() => {})
      .finally(() => {
        if (activeSave.current === task) activeSave.current = null;
      });
    activeSave.current = task;
    return task.then(() => renamed);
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
    if (key === activeKeyRef.current) return;
    openGeneration.current++;
    await flushPendingSave();
    markIncomplete(false);
    if (path === filePathRef.current) {
      setActiveKey(key);
      activeKeyRef.current = key;
      setDataEntry(file?.dataEntry);
      cb.current.onOpened?.(path, fileContentRef.current, file);
      return;
    }
    try {
      const content = await invoke<string>("read_text_file", { path });
      setFilePath(path);
      filePathRef.current = path;
      setFileContent(content);
      fileContentRef.current = content;
      savedContentRef.current = content;
      setActiveKey(key);
      activeKeyRef.current = key;
      setDataEntry(file?.dataEntry);
      setSaveState("saved");
      cb.current.onOpened?.(path, content, file);
    } catch (e) {
      cb.current.onOpenError?.(String(e));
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
    setDataEntry(undefined);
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
    setFileContent(content);
    fileContentRef.current = content;
    savedContentRef.current = content;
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
    if (
      filePathRef.current === open &&
      saveTimer.current === undefined &&
      content !== fileContentRef.current
    ) {
      setContentFromDisk(content);
    }
  }

  return {
    filePath,
    activeKey,
    dataEntry,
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
    flushPendingSave,
    clearPendingSave,
    hasPendingSave,
    setContentFromDisk,
    reloadFromDisk,
  };
}
