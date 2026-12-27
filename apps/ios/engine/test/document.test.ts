import { expect, it } from "vitest";
import { EMPTY_PROJECT, type LoadedProject } from "@posto/core/project/project";
import { DocumentSession, type DocumentHost } from "../src/document";
import { setTransport } from "../src/host";

const BEFORE = "---\ntitle: One\n---\nIntro.\n\n[top](/one/#top)\n";

/** A page whose link to itself follows when it's renamed, as Rust does it. */
async function openPage() {
  const disk = { text: BEFORE };
  setTransport({
    async invoke(command, args) {
      switch (command) {
        case "read_text_file":
          return disk.text;
        case "form_fields":
          return { fields: [{ name: "title", type: "string" }], error: null };
        case "save_file": {
          const { base, content } = args as { base: string; content: string };
          disk.text = base === disk.text ? content : content.replace("/one/", "/two/");
          return disk.text;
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
