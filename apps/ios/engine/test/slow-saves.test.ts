import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { EMPTY_PROJECT } from "@posto/core/project/project";
import { DocumentSession, type DocumentHost, type DocumentView } from "../src/document";
import { setTransport } from "../src/host";

/** Random numbers that are the same each time. */
function numbers(seed: number) {
  let state = seed;
  return () => {
    state = (Math.imul(state, 1103515245) + 12345) & 0x7fffffff;
    return (state >>> 8) / 0x800000;
  };
}

const wait = (time: number) => new Promise<void>((done) => setTimeout(done, time));
const format = (text: string) => text.replace(/^\* /gm, "- ");
const page = (title: string, mine: string, theirs: string) =>
  `---\ntitle: ${title}\n---\n* ${mine}\n* ${theirs}\n`;

const identity = { positional: false, id: "a", content: "", shared: false, list: "" };
const dataEntry = { collection: "x", id: "a", path: ["a"], format: "yaml" as const, identity };

/** A file that others change as well, and Rust, which takes its time. */
class Disk {
  path = "/site/one.md";
  text = page("t0", "m0", "o0");
  fails = false;
  private formatted: [string, string] | null = null;

  constructor(
    private readonly random: () => number,
    private readonly slowest: number,
  ) {}

  private later = (most: number) => wait(this.random() * most);

  /** Takes the lines that were edited, and the others as they are now. */
  private merge(base: string, content: string): string {
    const [before, ours, now] = [base, content, this.text].map((text) => text.split("\n"));
    return now.map((line, at) => (ours[at] === before[at] ? line : ours[at])).join("\n");
  }

  async invoke(command: string, args: Record<string, string>): Promise<unknown> {
    await this.later(20);
    switch (command) {
      case "read_text_file": {
        const { text } = this;
        await this.later(20);
        return text;
      }
      case "form_fields":
        return { fields: [{ name: "title", type: "string" }], error: null, dataEntry };
      case "save_data_entry":
      case "save_formatted_file": {
        const found = { dataEntry, givenEntry: dataEntry, problem: null };
        if (this.fails) throw new Error("The disk is full.");
        const { base, content } = args;
        const known = this.formatted?.[0] === args.disk ? this.formatted[1] : args.disk;
        this.formatted = null;
        if (this.text === known || this.text === content) {
          this.text = content;
          return { content, disk: content, ...found };
        }
        // All versions are formatted for that.
        await this.later(this.slowest);
        const text = (this.text = this.merge(base, content));
        await this.later(20);
        return { content: text, disk: content, ...found };
      }
      case "format_saved_file": {
        const { path, disk } = args;
        await this.later(this.slowest);
        if (path !== this.path || this.text !== disk || format(disk) === disk) return null;
        const text = (this.text = format(disk));
        this.formatted = [disk, text];
        await this.later(20);
        return text;
      }
      default:
        throw new Error(`Unexpected command: ${command}`);
    }
  }

  /** Someone else's edit. */
  change(theirs: string) {
    this.text = this.text.replace(/^([*-]) o\d+$/m, `$1 ${theirs}`);
  }
}

/** The app's `DocumentModel`: it has the text, and sends it a little later. */
class Editor {
  text: string;
  private view: DocumentView;
  private revision: number;
  private pending: string | null = null;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private sending = 0;
  private isOutdated = false;
  /** Someone is in the text. */
  isEditing = false;

  constructor(
    private readonly document: DocumentSession,
    private readonly random: () => number,
  ) {
    this.view = document.view();
    this.text = this.textOf(this.view);
    this.revision = this.view.textRevision;
  }

  private textOf = ({ body, raw }: DocumentView) => raw ?? body!.text;

  private get isBusy() {
    return this.sending > 0 || this.pending !== null || this.isEditing;
  }

  async catchUp() {
    if (!this.isOutdated || this.isBusy) return;
    this.isOutdated = false;
    await this.apply(this.document.view());
  }

  async apply(view: DocumentView) {
    await wait(this.random() * 10);
    if (view.revision < this.view.revision) return;
    this.view = view;
    if (view.textRevision === this.revision) return;
    if (this.isBusy) {
      this.isOutdated = true;
      return;
    }
    this.isOutdated = false;
    this.revision = view.textRevision;
    this.text = this.textOf(view);
  }

  type(mine: string) {
    this.text = this.text.replace(/m\d+/, mine);
    this.pending = this.text;
    clearTimeout(this.timer);
    this.timer = setTimeout(() => void this.send(), 250);
  }

  async send() {
    clearTimeout(this.timer);
    if (this.pending === null) return;
    const [text, revision] = [this.pending, this.revision];
    this.pending = null;
    this.sending += 1;
    await wait(this.random() * 10);
    if (this.view.raw === null) this.document.setBody(text, revision);
    else await this.document.setRaw(text, revision);
    await wait(this.random() * 10);
    this.sending -= 1;
    await this.catchUp();
  }
}

beforeEach(() => {
  vi.useFakeTimers();
  // Failed saves say so.
  vi.spyOn(console, "error").mockImplementation(() => {});
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

async function open(seed: number, slowest: number, isEntry = false) {
  const random = numbers(seed);
  const disk = new Disk(random, slowest);
  setTransport({ invoke: (command, args) => disk.invoke(command, args as Record<string, string>) });
  let editor: Editor | undefined;
  const show = () => {
    if (editor) void editor.apply(document.view());
  };
  const host: DocumentHost = {
    root: "/site",
    project: () => EMPTY_PROJECT,
    groups: () => [],
    developerMode: () => false,
    afterSave() {},
    afterFormat() {},
    changed: () => {
      show();
    },
  };
  const entry = isEntry ? { key: `${disk.path}#x:a`, dataEntry } : {};
  const file = { name: "one.md", path: disk.path, collection: null, ...entry };
  const opening = DocumentSession.open(host, file);
  await vi.advanceTimersByTimeAsync(200);
  const document = await opening;
  if (isEntry) await document.setTab("raw");
  editor = new Editor(document, random);
  return { random, disk, document, editor, show };
}

it("writes the newest edit at once, however long formatting takes", async () => {
  const { disk, editor } = await open(1, 0);
  const invoke = disk.invoke.bind(disk);
  disk.invoke = async (command, args) => {
    if (command === "format_saved_file") await wait(4000);
    return invoke(command, args);
  };
  for (let edit = 1; edit <= 20; edit++) {
    editor.type(`m${edit}`);
    await vi.advanceTimersByTimeAsync(1200);
    expect(disk.text).toContain(` m${edit}\n`);
  }
});

it.each([
  ["a page", "quick", 5, false],
  ["a page", "slow", 4000, false],
  ["an entry's file", "quick", 5, true],
  ["an entry's file", "slow", 4000, true],
])("loses nothing of %s with %s formatting", async (_, _speed, slowest, isEntry) => {
  for (let seed = 1; seed <= 150; seed++) {
    vi.clearAllTimers();
    const { random, disk, document, editor, show } = await open(seed, slowest, isEntry);
    const last = { title: "t0", mine: "m0", theirs: "o0" };
    const steps: string[] = [];
    for (let step = 1; step <= 25; step++) {
      const kind = Math.floor(random() * 9);
      steps.push(`${kind}`);
      editor.isEditing = kind <= 3 ? random() < 0.8 : editor.isEditing && random() < 0.7;
      if (!editor.isEditing) void editor.catchUp();
      if (kind <= 3) editor.type((last.mine = `m${step}`));
      else if (kind === 4 && !isEntry) document.edit(["title"], (last.title = `t${step}`));
      else if (kind === 5) disk.change((last.theirs = `o${step}`));
      else if (kind === 6) void document.reloadFromDisk().then((isNew) => isNew && show());
      else if (kind === 7 && !isEntry) {
        const to = `/site/${step}.md`;
        void document.renameOpenFile(async () => {
          await wait(random() * 30);
          disk.path = to;
          return { path: to, collection: null, folder: null, problem: null };
        });
      } else disk.fails = !disk.fails && random() < 0.3;
      await vi.advanceTimersByTimeAsync(random() * (random() < 0.3 ? 3000 : 300));
    }
    disk.fails = editor.isEditing = false;
    // A failed save is made up for by the next edit.
    editor.type((last.mine = "m99"));
    await vi.advanceTimersByTimeAsync(60_000);
    const text = page(last.title, last.mine, last.theirs);
    const at = `${seed}: ${steps.join("")}`;
    expect([at, disk.text.replaceAll('"', "")]).toEqual([at, format(text)]);
    void document.reloadFromDisk().then((isNew) => isNew && show());
    await vi.advanceTimersByTimeAsync(1000);
    const shown = isEntry ? editor.text : `---\ntitle: ${last.title}\n---\n${editor.text}`;
    expect([at, format(shown).trim()]).toEqual([at, format(text).trim()]);
  }
});
