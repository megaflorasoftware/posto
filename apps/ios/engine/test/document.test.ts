import { expect, it, vi } from "vitest";
import { EMPTY_PROJECT, type LoadedProject } from "@posto/core/project/project";
import { DocumentSession, type DocumentHost } from "../src/document";
import { setTransport } from "../src/host";

const BEFORE = "---\ntitle: One\n---\nIntro.\n\n[top](/one/#top)\n";

const host: DocumentHost = {
  root: "/site",
  project: (): LoadedProject => EMPTY_PROJECT,
  groups: () => [],
  developerMode: () => false,
  afterSave() {},
  afterFormat() {},
  changed() {},
};

/** A page whose link to itself follows when it's renamed, as Rust does it. */
async function openPage() {
  const disk = { text: BEFORE, formats: false };
  setTransport({
    async invoke(command, args) {
      switch (command) {
        case "read_text_file":
          return disk.text;
        case "form_fields":
          return { fields: [{ name: "title", type: "string" }], error: null };
        case "save_formatted_file": {
          const { disk: known, content } = args as Record<string, string>;
          const isMerged = known !== disk.text;
          disk.text = isMerged ? content.replace("/one/", "/two/") : content;
          return { content: disk.text, disk: content };
        }
        case "format_saved_file": {
          const formatted = disk.text.replace(/^\* /gm, "- ");
          if (!disk.formats || args?.disk !== disk.text || formatted === disk.text) return null;
          return (disk.text = formatted);
        }
        default:
          throw new Error(`Unexpected command: ${command}`);
      }
    },
  });
  const file = { name: "one.md", path: "/site/one.md", collection: null };
  const document = await DocumentSession.open(host, file);
  const rename = async () => {
    disk.text = disk.text.replace("/one/", "/two/");
    return { path: "/site/two.md", collection: null, folder: null, problem: null };
  };
  return { disk, document, rename };
}

it("keeps the links that followed a rename when it's edited meanwhile", async () => {
  const { disk, document, rename } = await openPage();
  await document.renameOpenFile(async () => {
    const renamed = await rename();
    document.setBody("Hello.\n\n[top](/one/#top)\n");
    return renamed;
  });
  await document.flushPendingSave();
  const both = BEFORE.replace("Intro.", "Hello.").replace("/one/", "/two/");
  expect(disk.text).toBe(both);
  expect(document.content).toBe(both);

  document.edit(["title"], "Two");
  await document.flushPendingSave();
  expect(disk.text).toBe(both.replace("title: One", 'title: "Two"'));
});

it("shows them after the rename, but reads nothing over an edit", async () => {
  const { disk, document, rename } = await openPage();
  await document.renameOpenFile(rename);
  expect(document.content).toBe(BEFORE.replace("/one/", "/two/"));
  document.setBody("Mine\n");
  document.clearPendingSave();
  expect(await document.reloadFromDisk()).toBe(false);
  // Unless that's what was asked for, by reverting the file.
  expect(await document.reloadFromDisk(true)).toBe(true);
  expect(document.content).toBe(disk.text);
});

it("goes on with the text as it was typed when the file is formatted", async () => {
  const { disk, document, rename } = await openPage();
  disk.formats = true;
  document.setBody("* a\n");
  await document.flushPendingSave();
  const typed = "---\ntitle: One\n---\n* a\n";
  expect(disk.text).toBe(typed.replace("* a", "- a"));
  expect(document.content).toBe(typed);
  const { revision } = document.view();
  // That's what it has, so nothing changed.
  expect(await document.reloadFromDisk()).toBe(false);

  document.setBody("* a\n* b\n");
  await document.flushPendingSave();
  expect(disk.text).toBe(typed.replace("* a", "- a\n- b"));
  expect(document.view().revision).toBe(revision);

  // What did change is shown, and reverting has what's on disk.
  document.setBody("* a\n\n[top](/one/#top)\n");
  await document.flushPendingSave();
  await document.renameOpenFile(rename);
  expect(document.content).toBe(disk.text);
  document.setBody("* c\n");
  await document.flushPendingSave();
  expect(await document.reloadFromDisk(true)).toBe(true);
  expect(document.content).toBe(disk.text);
});

it("keeps an edit of an entry that waits for a slow save when the file is read again", async () => {
  vi.useFakeTimers();
  const wait = (time: number) => new Promise((done) => setTimeout(done, time));
  const identity = { positional: false, id: "a", content: "", shared: false, list: "" };
  const dataEntry = { collection: "x", id: "a", path: ["a"], format: "yaml" as const, identity };
  let disk = "a: 0\nb: 0\nc: 0\n";
  setTransport({
    async invoke(command, args) {
      await wait(1);
      switch (command) {
        case "read_text_file":
          return disk;
        case "form_fields":
          return { fields: [], error: null, dataEntry, missing: null };
        case "save_data_entry": {
          await wait(3000);
          disk = args?.content as string;
          return { content: disk, disk, dataEntry, givenEntry: dataEntry, problem: null };
        }
        case "format_saved_file":
          return null;
        default:
          throw new Error(`Unexpected command: ${command}`);
      }
    },
  });
  const file = { name: "a", path: "/site/d.yml", key: "/site/d.yml#x:a", dataEntry };
  const opening = DocumentSession.open(host, { ...file, collection: "x" });
  await vi.advanceTimersByTimeAsync(20);
  const document = await opening;
  for (const edit of ["a: 1\nb: 0\nc: 0\n", "a: 1\nb: 2\nc: 0\n"]) {
    await document.setRaw(edit);
    await vi.advanceTimersByTimeAsync(900);
  }
  void document.reloadFromDisk();
  await vi.advanceTimersByTimeAsync(20);
  expect(document.content).toContain("b: 2");
  await vi.advanceTimersByTimeAsync(9000);
  await document.setRaw(document.content.replace("c: 0", "c: 3"));
  await vi.advanceTimersByTimeAsync(9000);
  expect(disk).toBe("a: 1\nb: 2\nc: 3\n");
  vi.useRealTimers();
});

/** Someone's in the text, which stays as it is there while the file changes. */
async function openText(path: string, isEntry: boolean) {
  const disk = { text: "a: 0\nb: 0\nc: 0\n" };
  const identity = { positional: false, id: "a", content: "", shared: false, list: "" };
  const dataEntry = { collection: "x", id: "a", path: ["a"], format: "yaml" as const, identity };
  /** Takes the lines that were edited, and the others as they are now. */
  const save = ({ base, disk: known, content }: Record<string, string>) => {
    const [before, ours, now] = [base, content, disk.text].map((text) => text.split("\n"));
    const merged = now.map((line, at) => (ours[at] === before[at] ? line : ours[at])).join("\n");
    disk.text = disk.text === known ? content : merged;
    return { content: disk.text, disk: content };
  };
  setTransport({
    async invoke(command, args) {
      switch (command) {
        case "read_text_file":
          return disk.text;
        case "form_fields":
          return { fields: [], error: null, dataEntry, missing: null };
        case "save_formatted_file":
          return save(args as Record<string, string>);
        case "save_data_entry": {
          const saved = save(args as Record<string, string>);
          return { ...saved, dataEntry, givenEntry: dataEntry, problem: null };
        }
        case "format_saved_file":
          return null;
        default:
          throw new Error(`Unexpected command: ${command}`);
      }
    },
  });
  const entry = isEntry ? { key: `${path}#x:a`, dataEntry, collection: "x" } : {};
  const file = { name: "a", path, collection: null, ...entry };
  const document = await DocumentSession.open(host, file);
  await document.setTab("raw");
  return { disk, document };
}

it.each([
  ["a file", "/site/a.txt", false],
  ["an entry of a data file", "/site/d.yml", true],
])("keeps all that changed in %s while someone was in its text", async (_, path, isEntry) => {
  const { disk, document } = await openText(path, isEntry);
  const { textRevision } = document.view();
  for (let change = 1; change <= 12; change++) {
    disk.text = disk.text.replace(/b: \d+/, `b: ${change}`);
    expect(await document.reloadFromDisk()).toBe(true);
  }
  await document.setRaw("a: 1\nb: 0\nc: 0\n", textRevision);
  await document.flushPendingSave();
  expect(disk.text).toBe("a: 1\nb: 12\nc: 0\n");
  expect(document.content).toBe(disk.text);

  // The save brought that in, and the text view can still have the text from before it.
  await document.setRaw("a: 1\nb: 0\nc: 2\n", textRevision);
  await document.flushPendingSave();
  expect(disk.text).toBe("a: 1\nb: 12\nc: 2\n");

  // And the text from after it.
  await document.setRaw("a: 3\nb: 12\nc: 2\n", document.view().textRevision);
  await document.flushPendingSave();
  expect(disk.text).toBe("a: 3\nb: 12\nc: 2\n");
});

it.each([
  ["a file", "/site/a.txt", false],
  ["an entry of a data file", "/site/d.yml", true],
])("doesn't bring back what was reverted in %s", async (_, path, isEntry) => {
  const { disk, document } = await openText(path, isEntry);
  const original = disk.text;
  await document.setRaw("a: 1\nb: 0\nc: 0\n", document.view().textRevision);
  await document.flushPendingSave();
  await document.setRaw("a: 1\nb: 2\nc: 0\n", document.view().textRevision);
  document.clearPendingSave();
  const { textRevision } = document.view();
  disk.text = original;
  expect(await document.reloadFromDisk(true)).toBe(true);
  await document.setRaw("a: 1\nb: 2\nc: 3\n", textRevision);
  await document.flushPendingSave();
  expect(disk.text).toBe("a: 0\nb: 0\nc: 3\n");
});

it("saves the last edit after all when its file couldn't be deleted", async () => {
  const { disk, document } = await openText("/site/a.txt", false);
  await document.setRaw("a: 1\nb: 0\nc: 0\n", document.view().textRevision);
  const failing = document.delete(() => Promise.reject(new Error("It's in use.")));
  await expect(failing).rejects.toThrow("in use");
  document.keepEdits();
  await document.flushPendingSave();
  expect(disk.text).toBe("a: 1\nb: 0\nc: 0\n");
  expect(document.saveState).toBe("saved");
});

it("keeps what changed elsewhere when a text gets a form while someone is in it", async () => {
  const { disk, document } = await openText("/site/a.txt", false);
  const { textRevision } = document.view();
  // As when a schema puts it in a collection.
  await document.setTab("content");
  await document.setTab("raw");
  disk.text = disk.text.replace("b: 0", "b: 1");
  expect(await document.reloadFromDisk()).toBe(true);
  await document.setRaw("a: 1\nb: 0\nc: 0\n", textRevision);
  await document.flushPendingSave();
  expect(disk.text).toBe("a: 1\nb: 1\nc: 0\n");
});

it("doesn't write a deleted file again for what's typed meanwhile", async () => {
  vi.useFakeTimers();
  const { disk, document } = await openText("/site/a.txt", false);
  const deleting = document.delete(async () => {
    await new Promise((done) => setTimeout(done, 3000));
    disk.text = "";
  });
  await vi.advanceTimersByTimeAsync(500);
  await document.setRaw("a: 1\n", document.view().textRevision);
  await vi.advanceTimersByTimeAsync(2000);
  vi.spyOn(console, "error").mockImplementation(() => {});
  await document.setRaw("a: 2\n", document.view().textRevision);
  await vi.advanceTimersByTimeAsync(5000);
  await deleting;
  expect(disk.text).toBe("");
  vi.restoreAllMocks();
  vi.useRealTimers();
});

/** A page in both tabs, with someone who changes it elsewhere. */
async function openInTabs() {
  const disk = { text: "---\ntitle: t\n---\nmine\ntheirs\n" };
  setTransport({
    async invoke(command, given) {
      const args = given as Record<string, string>;
      switch (command) {
        case "read_text_file":
          return disk.text;
        case "form_fields":
          return { fields: [{ name: "title", type: "string" }], error: null };
        case "save_formatted_file": {
          const [base, ours, now] = [args.base, args.content, disk.text].map((text) =>
            text.split("\n"),
          );
          const merged = now.map((line, at) => (ours[at] === base[at] ? line : ours[at]));
          disk.text = disk.text === args.disk ? args.content : merged.join("\n");
          return { content: disk.text, disk: args.content };
        }
        case "format_saved_file":
          return null;
        default:
          throw new Error(`Unexpected command: ${command}`);
      }
    },
  });
  const file = { name: "a.md", path: "/site/a.md", collection: null };
  return { disk, document: await DocumentSession.open(host, file) };
}

it("keeps what was typed in the page while the file's text took its place", async () => {
  const { disk, document } = await openInTabs();
  const { textRevision } = document.bodyContext();
  document.setBody("one\ntheirs\n", textRevision);
  await document.flushPendingSave();
  await document.setTab("raw");
  const raw = document.view();
  document.setBody("one two\ntheirs\n", textRevision);
  await document.flushPendingSave();
  expect(document.view().textRevision).not.toBe(raw.textRevision);
  await document.setRaw(raw.raw!.replace("theirs", "theirs!"), raw.textRevision);
  await document.flushPendingSave();
  expect(disk.text).toBe("---\ntitle: t\n---\none two\ntheirs!\n");
});

it("keeps what was typed in the file's text while the page took its place", async () => {
  const { disk, document } = await openInTabs();
  await document.setTab("raw");
  const { raw, textRevision } = document.view();
  await document.setTab("content");
  const early = document.bodyContext();
  await document.setRaw(raw!.replace("mine", "mine raw"), textRevision);
  const { body, textRevision: now } = document.bodyContext();
  expect(body).toBe("mine raw\ntheirs\n");
  document.setBody("mine raw\ntheirs!\n", now);
  await document.flushPendingSave();
  expect(disk.text).toBe("---\ntitle: t\n---\nmine raw\ntheirs!\n");
  document.setBody(early.body.replace("theirs", "theirs?"), early.textRevision);
  await document.flushPendingSave();
  expect(disk.text).toBe("---\ntitle: t\n---\nmine raw\ntheirs?\n");
});
