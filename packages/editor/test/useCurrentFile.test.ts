// @vitest-environment jsdom

import { act, renderHook } from "@testing-library/react";
import type { RenamedEntry } from "@posto/core/project/project";
import { invoke } from "@posto/ipc";
import { useLayoutEffect, useRef } from "react";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { AUTOSAVE_DELAY_MS } from "../src/autosave";
import { useCurrentFile } from "../src/hooks/useCurrentFile";

vi.mock("@posto/ipc", () => ({ invoke: vi.fn() }));

const invokeMock = vi.mocked(invoke);

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((resolvePromise, rejectPromise) => {
    resolve = resolvePromise;
    reject = rejectPromise;
  });
  return { promise, resolve, reject };
}

/** A rename as Rust answers it, once `done` resolves. */
function renamed(path: string, done: Promise<void> = Promise.resolve()) {
  return vi.fn(async (): Promise<RenamedEntry> => {
    await done;
    return { path, collection: null, folder: null, problem: null };
  });
}

function commandCalls(command: string) {
  return invokeMock.mock.calls.filter(([called]) => called === command);
}

/** Rust's answer when nobody else changed the file. */
const unchanged = (args: unknown) => (args as { content: string }).content;

describe("useCurrentFile concurrency", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    invokeMock.mockReset();
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "read_text_file") return `disk:${String(args?.path)}`;
      return command === "save_file" ? unchanged(args) : undefined;
    });
  });

  afterEach(() => {
    vi.useRealTimers();
  });

  test("retargets an autosave queued behind a rename", async () => {
    const rename = deferred<void>();
    const afterSave = vi.fn();
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "read_text_file") return `disk:${String(args?.path)}`;
      return command === "save_file" ? unchanged(args) : undefined;
    });
    const { result } = renderHook(() => useCurrentFile({ onAfterSave: afterSave }));
    await act(() => result.current.openFile("/site/old.md"));

    let renameResult!: Promise<RenamedEntry | null>;
    act(() => {
      renameResult = result.current.renameOpenFile(
        "/site/old.md",
        renamed("/site/new.md", rename.promise),
      );
      result.current.onEdit("changed");
      vi.advanceTimersByTime(AUTOSAVE_DELAY_MS);
    });
    expect(commandCalls("save_file")).toHaveLength(0);

    await act(async () => {
      rename.resolve();
      await renameResult;
    });

    expect(commandCalls("save_file")).toEqual([
      ["save_file", { path: "/site/new.md", base: "disk:/site/old.md", content: "changed" }],
    ]);
    expect(afterSave).toHaveBeenCalledWith("/site/new.md", "changed");
  });

  test("queues rename behind an in-flight save", async () => {
    const write = deferred<void>();
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "read_text_file") return `disk:${String(args?.path)}`;
      if (command === "save_file") return write.promise;
      return command === "save_file" ? unchanged(args) : undefined;
    });
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/old.md"));
    await act(async () => {
      result.current.onEdit("changed");
      vi.advanceTimersByTime(AUTOSAVE_DELAY_MS);
      await Promise.resolve();
    });
    expect(commandCalls("save_file")[0]?.[1]).toMatchObject({
      path: "/site/old.md",
      content: "changed",
    });

    let renameResult!: Promise<RenamedEntry | null>;
    const rename = renamed("/site/new.md");
    act(() => {
      renameResult = result.current.renameOpenFile("/site/old.md", rename);
    });
    expect(rename).not.toHaveBeenCalled();

    await act(async () => {
      write.resolve();
      await renameResult;
    });
    expect(rename).toHaveBeenCalledOnce();
    expect(result.current.filePath).toBe("/site/new.md");
  });

  test("flushes pending edits to the old file before opening another", async () => {
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/old.md"));
    act(() => result.current.onEdit("changed"));

    await act(() => result.current.openFile("/site/next.md"));

    const calls = invokeMock.mock.calls.filter(([command]) =>
      ["save_file", "read_text_file"].includes(command),
    );
    expect(calls.slice(-2)).toEqual([
      ["save_file", { path: "/site/old.md", base: "disk:/site/old.md", content: "changed" }],
      ["read_text_file", { path: "/site/next.md" }],
    ]);
    expect(result.current.filePath).toBe("/site/next.md");
  });

  test("a post-commit layout-phase flush writes the latest raw edit", async () => {
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "read_text_file") return "before";
      return command === "save_file" ? unchanged(args) : undefined;
    });
    let layoutFlush: Promise<void> | undefined;
    const { result } = renderHook(() => {
      const currentFile = useCurrentFile({});
      const flushAfterCommit = useRef(false);
      useLayoutEffect(() => {
        if (!flushAfterCommit.current) return;
        flushAfterCommit.current = false;
        layoutFlush = currentFile.flushPendingSave();
      });
      return {
        currentFile,
        editAndFlushAfterCommit(content: string) {
          flushAfterCommit.current = true;
          currentFile.onEdit(content);
        },
      };
    });
    await act(() => result.current.currentFile.openFile("/site/post.md"));

    act(() => result.current.editAndFlushAfterCommit("after"));
    expect(layoutFlush).toBeDefined();
    await act(() => layoutFlush);

    expect(commandCalls("save_file").at(-1)?.[1]).toMatchObject({
      path: "/site/post.md",
      content: "after",
    });
  });

  test("an immediate flush writes the latest valid form edit", async () => {
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/post.md"));

    let flush!: Promise<void>;
    act(() => {
      result.current.onFormEdit("latest form edit", true);
      flush = result.current.flushPendingSave();
    });
    await act(() => flush);

    expect(commandCalls("save_file").at(-1)?.[1]).toMatchObject({
      path: "/site/post.md",
      content: "latest form edit",
    });
  });

  test("a value the file can't have doesn't keep the rest from being saved", async () => {
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/post.md"));

    act(() => result.current.onFormEdit("the rest", false));
    await act(() => result.current.flushPendingSave());
    expect(commandCalls("save_file").at(-1)?.[1]).toMatchObject({
      path: "/site/post.md",
      content: "the rest",
    });
    expect(result.current.saveState).toBe("invalid");

    // The form took another value it can't write, so nothing changes on disk.
    act(() => result.current.onFormEdit("the rest", false));
    expect(result.current.hasPendingSave()).toBe(false);
    act(() => result.current.onFormEdit("the rest", true));
    expect(result.current.saveState).toBe("saved");
  });

  test("clearPendingSave prevents a deleted or reverted file from being rewritten", () => {
    const { result } = renderHook(() => useCurrentFile({}));
    act(() => {
      result.current.onEdit("changed");
      result.current.clearPendingSave();
      vi.advanceTimersByTime(AUTOSAVE_DELAY_MS);
    });
    expect(commandCalls("save_file")).toHaveLength(0);
  });

  test("reloadFromDisk does not clobber a pending edit", async () => {
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/post.md"));
    act(() => result.current.onEdit("local edit"));

    await act(() => result.current.reloadFromDisk());

    expect(commandCalls("read_text_file")).toHaveLength(1);
    expect(result.current.fileContent).toBe("local edit");
  });

  /** What Rust has on disk, where a rename changed the page's link to itself. */
  function siteWithLinks() {
    const disk = { text: "Intro.\n\n[top](/old/#top)\n" };
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "read_text_file") return disk.text;
      if (command !== "save_file") return undefined;
      const { base, content } = args as { base: string; content: string };
      const links = base === disk.text ? "" : "/new/";
      disk.text = links ? content.replace("/old/", links) : content;
      return disk.text;
    });
    const rename = async (): Promise<RenamedEntry> => {
      disk.text = disk.text.replace("/old/", "/new/");
      return { path: "/site/new.md", collection: null, folder: null, problem: null };
    };
    return { disk, rename };
  }

  test("a rename shows the links that followed it", async () => {
    const { disk, rename } = siteWithLinks();
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/old.md"));
    await act(() => result.current.renameOpenFile("/site/old.md", rename));
    expect(result.current.fileContent).toBe(disk.text);

    act(() => result.current.onEdit(disk.text.replace("Intro.", "Hello.")));
    await act(() => result.current.flushPendingSave());
    expect(disk.text).toBe("Hello.\n\n[top](/new/#top)\n");
  });

  test("an edit that was made during a rename leaves the links that followed it", async () => {
    const { disk, rename } = siteWithLinks();
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/old.md"));
    const before = result.current.fileContent;
    act(() => result.current.onEdit(before.replace("Intro.", "Hello.")));
    await act(() => result.current.renameOpenFile("/site/old.md", rename));
    await act(() => result.current.flushPendingSave());

    expect(commandCalls("save_file")[0][1]).toMatchObject({ path: "/site/new.md", base: before });
    expect(result.current.fileContent).toBe("Hello.\n\n[top](/new/#top)\n");
    expect(disk.text).toBe(result.current.fileContent);
  });

  test("a save that outlasts its file is still made from that file's text", async () => {
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/post.md"));
    act(() => result.current.onEdit("changed"));
    await act(async () => {
      const saved = result.current.flushPendingSave();
      result.current.closeFile();
      await saved;
    });
    expect(commandCalls("save_file")[0][1]).toMatchObject({ base: "disk:/site/post.md" });
  });

  test("a failed template rename leaves later autosaves on the original path", async () => {
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/old.md"));

    let answer: RenamedEntry | null = null;
    await act(async () => {
      const rename = () => Promise.reject(new Error("no answer"));
      answer = await result.current.renameOpenFile("/site/old.md", rename);
    });
    expect(answer).toMatchObject({ path: "/site/old.md", problem: "Error: no answer" });
    expect(result.current.filePath).toBe("/site/old.md");

    act(() => {
      result.current.onEdit("still here");
      vi.advanceTimersByTime(AUTOSAVE_DELAY_MS);
    });
    await act(async () => Promise.resolve());
    expect(commandCalls("save_file").at(-1)?.[1]).toMatchObject({
      path: "/site/old.md",
      content: "still here",
    });
  });

  test("closeFileAfterSave writes pending edits before closing", async () => {
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/post.md"));
    act(() => result.current.onEdit("changed"));

    let outcome: string | undefined;
    await act(async () => {
      outcome = await result.current.closeFileAfterSave();
    });

    expect(outcome).toBe("closed");
    expect(commandCalls("save_file")).toEqual([
      ["save_file", { path: "/site/post.md", base: "disk:/site/post.md", content: "changed" }],
    ]);
    expect(result.current.filePath).toBeNull();
  });

  test("closeFileAfterSave keeps a file open when its edits could not be saved", async () => {
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/post.md"));
    act(() => result.current.onFormEdit("the rest", false));

    let outcome: string | undefined;
    await act(async () => {
      outcome = await result.current.closeFileAfterSave();
    });

    expect(outcome).toBe("unsaved");
    expect(result.current.filePath).toBe("/site/post.md");
    expect(result.current.fileContent).toBe("the rest");
  });

  test("closeFileAfterSave keeps a file open when its last write failed", async () => {
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "read_text_file") return `disk:${String(args?.path)}`;
      if (command === "save_file") throw new Error("disk full");
      return command === "save_file" ? unchanged(args) : undefined;
    });
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/post.md"));
    act(() => result.current.onEdit("changed"));

    let outcome: string | undefined;
    await act(async () => {
      outcome = await result.current.closeFileAfterSave();
    });

    expect(outcome).toBe("unsaved");
    expect(result.current.filePath).toBe("/site/post.md");
  });

  test("closeFileAfterSave yields to a file opened while its save was in flight", async () => {
    const write = deferred<void>();
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "read_text_file") return `disk:${String(args?.path)}`;
      if (command === "save_file") return write.promise;
      return command === "save_file" ? unchanged(args) : undefined;
    });
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/old.md"));
    act(() => result.current.onEdit("changed"));

    let close!: Promise<string>;
    let open!: Promise<void>;
    act(() => {
      close = result.current.closeFileAfterSave();
      open = result.current.openFile("/site/next.md");
    });
    let outcome: string | undefined;
    await act(async () => {
      write.resolve();
      outcome = await close;
      await open;
    });

    expect(outcome).toBe("superseded");
    expect(result.current.filePath).toBe("/site/next.md");
  });

  test("closeFileAfterSave still closes a file renamed while it waited", async () => {
    const rename = deferred<void>();
    invokeMock.mockImplementation(async (command, args) => {
      if (command === "read_text_file") return `disk:${String(args?.path)}`;
      return command === "save_file" ? unchanged(args) : undefined;
    });
    const { result } = renderHook(() => useCurrentFile({}));
    await act(() => result.current.openFile("/site/old.md"));

    let close!: Promise<string>;
    act(() => {
      const answer = renamed("/site/new.md", rename.promise);
      void result.current.renameOpenFile("/site/old.md", answer);
      close = result.current.closeFileAfterSave();
    });
    let outcome: string | undefined;
    await act(async () => {
      rename.resolve();
      outcome = await close;
    });

    expect(outcome).toBe("closed");
    expect(result.current.filePath).toBeNull();
  });
});
