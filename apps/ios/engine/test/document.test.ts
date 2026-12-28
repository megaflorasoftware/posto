import { expect, it } from "vitest";
import { EMPTY_PROJECT, type LoadedProject } from "@posto/core/project/project";
import { DocumentSession, type DocumentHost } from "../src/document";
import { setTransport } from "../src/host";

const BEFORE = "---\ntitle: One\n---\nIntro.\n\n[top](/one/#top)\n";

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
          const format = (text: string) => (disk.formats ? text.replace(/^\* /gm, "- ") : text);
          const own = format(content);
          const isMerged = known !== disk.text;
          disk.text = isMerged ? own.replace("/one/", "/two/") : own;
          return { content: isMerged ? disk.text : content, disk: own };
        }
        default:
          throw new Error(`Unexpected command: ${command}`);
      }
    },
  });
  const host: DocumentHost = {
    root: "/site",
    project: (): LoadedProject => EMPTY_PROJECT,
    groups: () => [],
    developerMode: () => false,
    afterSave() {},
    changed() {},
  };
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
