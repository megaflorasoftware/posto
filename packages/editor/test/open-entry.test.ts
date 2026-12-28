// @vitest-environment jsdom

import { act, renderHook } from "@testing-library/react";
import type { DataEntryRef, KnownEntry } from "@posto/core/project/project";
import { invoke, type FileEntry } from "@posto/ipc";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { AUTOSAVE_DELAY_MS } from "../src/autosave";
import { useCurrentFile } from "../src/hooks/useCurrentFile";

vi.mock("@posto/ipc", () => ({ invoke: vi.fn() }));

const path = "/site/nav.json";
/** What's on disk: a list of names, which is all that tells them apart. */
let disk: string[] = [];
const text = () => JSON.stringify(disk);

function refer(names: string[], name: string): DataEntryRef | null {
  const at = names.indexOf(name);
  if (at < 0 || names.lastIndexOf(name) !== at) return null;
  const identity = {
    positional: true,
    id: null,
    content: name,
    shared: false,
    list: names.join(),
  };
  return { collection: "nav", id: String(at + 1), path: [at], format: "json", identity };
}

const listed = (name: string): FileEntry => {
  const dataEntry = refer(disk, name)!;
  return { name, path, key: `${path}#nav:${dataEntry.path[0]}`, dataEntry };
};

const names = (content: string) => JSON.parse(content) as string[];

/** Where an entry is, as Rust says it. */
function find({ entry, text: known, edited }: KnownEntry, content: string) {
  const at = entry.path[0] as number;
  const name = known === null ? entry.identity!.content : names(known)[at];
  const sameLength = known !== null && names(known).length === names(content).length;
  return refer(names(content), edited && sameLength ? names(content)[at] : name);
}

beforeEach(() => {
  vi.useFakeTimers();
  disk = ["Home", "About", "Blog"];
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation((async (command: string, args: Record<string, unknown>) => {
    if (command === "read_text_file") return text();
    if (command === "form_fields") {
      const dataEntry = find(args.dataEntry as KnownEntry, args.content as string);
      return { fields: [], error: null, dataEntry, missing: dataEntry ? null : "It's gone." };
    }
    if (command !== "save_data_entry") throw new Error(command);
    const { base, content, entry } = args as Record<string, string> & { entry: DataEntryRef };
    const at = entry.path[0] as number;
    const given = names(content)[at];
    const there = disk.indexOf(names(base)[at]);
    if (there >= 0) disk[there] = given;
    const dataEntry = refer(disk, given);
    const problem = there >= 0 ? null : "It's gone.";
    const givenEntry = refer(names(content), given);
    return { content: text(), disk: content, dataEntry, givenEntry, problem };
  }) as typeof invoke);
});

afterEach(() => vi.useRealTimers());

async function open(name: string) {
  const errors: string[] = [];
  const hook = renderHook(() => useCurrentFile({ onOpenError: (error) => errors.push(error) }));
  await act(() => hook.result.current.openFile(listed(name)));
  const current = () => hook.result.current;
  const save = () => act(() => vi.advanceTimersByTimeAsync(AUTOSAVE_DELAY_MS));
  const type = (content: string[]) =>
    act(() => current().onFormEdit(JSON.stringify(content), true));
  return { current, errors, save, type };
}

test("an entry is followed when one before it goes", async () => {
  const { current, save, type } = await open("About");
  disk = ["About", "Blog"];
  await act(() => current().reloadFromDisk());
  expect(current().activeKey).toBe(`${path}#nav:0`);
  type(["Us", "Blog"]);
  await save();
  expect(disk).toEqual(["Us", "Blog"]);
  // A list that isn't up to date still knows it by its old name.
  expect(current().knownEntry?.entry.identity?.content).toBe("Us");
});

test("a save keeps what changed elsewhere, also under what's typed meanwhile", async () => {
  const { current, save, type } = await open("About");
  type(["Home", "Us", "Blog"]);
  disk = ["New", "Home", "About", "Blog"];
  await save();
  expect(disk).toEqual(["New", "Home", "Us", "Blog"]);
  expect(current().fileContent).toBe(text());
  expect(current().activeKey).toBe(`${path}#nav:2`);

  type(["New", "Home", "We", "Blog"]);
  disk = ["Home", "Us", "Blog"];
  act(() => void vi.advanceTimersByTime(AUTOSAVE_DELAY_MS));
  type(["New", "Home", "They", "Blog"]);
  await save();
  expect(disk).toEqual(["Home", "They", "Blog"]);
  expect(current().fileContent).toBe(text());
});

test("an entry that's gone is said to be, and nothing is written for it", async () => {
  const { current, errors, save, type } = await open("About");
  const row = listed("About");
  type(["Home", "Us", "Blog"]);
  disk = ["Home", "Blog"];
  await save();
  expect(disk).toEqual(["Home", "Blog"]);
  expect(current().missingEntry).toBe("It's gone.");
  expect(current().activeKey).toBeNull();
  // The one that comes back can be another.
  disk = ["Home", "Us", "Blog"];
  await act(() => current().reloadFromDisk());
  expect(current().missingEntry).toBe("It's gone.");
  await act(() => current().openFile(row));
  expect(errors).toEqual(["It's gone."]);
  await act(() => current().openFile(listed("Us")));
  expect(current().missingEntry).toBeNull();
});
