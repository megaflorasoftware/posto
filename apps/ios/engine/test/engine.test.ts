// End-to-end engine flows against the in-memory demo backend: the same
// methods Swift calls, with the same JSON envelopes.
import { beforeAll, describe, expect, it, vi } from "vitest";
import type { Collection, Field, MediaEntry } from "@posto/core/site/config";
import { changeDemoProject } from "../../../../packages/ipc/src/mockProject";

const scope = globalThis as unknown as Record<string, unknown>;
scope.window = globalThis;

type Envelope = { ok?: unknown; error?: string };
let run: (method: string, args: Record<string, unknown>) => Promise<Envelope>;

async function openBlogPost() {
  const view = await call<{ tree: TreeNode[] }>("repo.view");
  const blog = view.tree.find((node) => node.label === "Writing")!;
  await call("doc.open", { key: blog.files[0].key });
}

/** Waits out the save queue, including a template rename queued after it,
 * and returns the open document's current path. */
async function settledPath(): Promise<string> {
  await call("doc.flush");
  await new Promise((resolve) => setTimeout(resolve, 0));
  await call("doc.flush");
  return (await call<{ path: string }>("doc.view")).path;
}

/** Adds to what Rust would say of the demo site: collections (or more fields
 * for one that's there), and media folders. */
function defineInDemo(content: Collection[], media: MediaEntry[] = []) {
  changeDemoProject((project) => {
    const { config } = project;
    for (const entry of content) {
      const known = config.content.find((candidate) => candidate.name === entry.name);
      if (known) known.fields.push(...entry.fields);
      else config.content.push(entry);
    }
    config.media.push(...media);
    return project;
  });
}

function forgetInDemo(collection: string) {
  changeDemoProject((project) => ({
    ...project,
    config: {
      ...project.config,
      content: project.config.content.filter((entry) => entry.name !== collection),
    },
  }));
}

function teamCollection(fields: Field[]): Collection {
  const path = "src/data/team.json";
  return {
    name: "team",
    label: "Team",
    type: "collection",
    path: "src/data",
    dataFile: { format: "json", path },
    fields,
  };
}

async function call<T>(method: string, args: Record<string, unknown> = {}): Promise<T> {
  const response = await run(method, args);
  if (response.error !== undefined) throw new Error(`${method}: ${response.error}`);
  return response.ok as T;
}

interface TreeNode {
  label: string;
  path: string;
  files: Array<{ key: string; label: string; name: string }>;
  children: TreeNode[];
  canCreate: boolean;
}

function allFiles(nodes: TreeNode[]): Array<{ key: string; label: string; name: string }> {
  return nodes.flatMap((node) => [...node.files, ...allFiles(node.children)]);
}

beforeAll(async () => {
  ({ run } = await import("../src/main"));
  await call("engine.useDemo");
});

describe("demo backend passthrough", () => {
  it("signs in and lists managed repositories", async () => {
    await call("backend.invoke", { command: "sign_in" });
    const status = await call<{ signed_in: boolean }>("backend.invoke", { command: "auth_status" });
    expect(status.signed_in).toBe(true);
    const repos = await call<Array<{ root: string }>>("backend.invoke", { command: "list_repos" });
    expect(repos.map((repo) => repo.root)).toContain("/mock/site");
  });
});

describe("repository session", () => {
  it("opens the fixture site with collections in sidebar order", async () => {
    const view = await call<{
      root: string;
      loading: boolean;
      tree: TreeNode[];
      looseFiles: Array<{ name: string }>;
      fileCount: number;
      branch: string | null;
      mediaLibraryCount: number;
      error: string | null;
    }>("repo.open", {
      repoRoot: "/mock/site",
      repo: {
        owner: "example-org",
        name: "posto",
        cloneUrl: "https://github.com/example-org/posto.git",
        defaultBranch: "main",
      },
      developerMode: true,
    });
    expect(view.error).toBeNull();
    expect(view.loading).toBe(false);
    expect(view.fileCount).toBeGreaterThan(3);
    expect(view.tree.map((node) => node.label)).toContain("Writing");
    expect(view.looseFiles.map((file) => file.name)).toContain("index.md");
    expect(view.branch).toBe("main");
  });

  it("edits frontmatter through the form and autosaves the file", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const blog = view.tree.find((node) => node.label === "Writing")!;
    const file = allFiles([blog]).find((candidate) => candidate.name === "with-slug.mdx")!;
    const document = await call<{
      tabs: string[];
      form: { fields: Array<{ name: string; type: string }>; values: Record<string, unknown> };
      body: { kind: string; text: string };
    }>("doc.open", { key: file.key });
    expect(document.tabs).toEqual(["content", "raw"]);
    expect(document.form.fields.map((field) => field.name)).toContain("title");
    expect(document.body.kind).toBe("mdx");

    const edited = await call<{
      saveState: string;
      form: { values: Record<string, unknown>; errors: Record<string, string> };
    }>("form.edit", { path: ["title"], value: "Edited from the native app" });
    expect(edited.form.values.title).toBe("Edited from the native app");
    expect(edited.saveState).toBe("saving");

    const raw = await call<string>("backend.invoke", {
      command: "read_text_file",
      args: { path: await settledPath() },
    });
    expect(raw).toContain('title: "Edited from the native app"');
  });

  it("edits dates through native picker values in the document's spelling", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const file = allFiles(view.tree).find((candidate) => candidate.label === "Y")!;
    const before = await call<{
      form: { values: Record<string, unknown>; dates: Record<string, { date: string }> };
    }>("doc.open", { key: file.key });
    const originalValue = before.form.values.publish_date;
    const original = typeof originalValue === "string" ? originalValue : "";
    const edited = await call<{
      form: { values: Record<string, unknown>; dates: Record<string, { date: string }> };
    }>("form.editDate", { path: ["publish_date"], control: "2024-03-09", time: false });
    expect(edited.form.dates.publish_date.date).toBe("2024-03-09");
    const stored = String(edited.form.values.publish_date);
    expect(stored).toContain("2024");
    // A value that already had a spelling keeps its shape (ISO stays ISO).
    if (/^\d{4}-\d{2}-\d{2}$/.test(original)) expect(stored).toBe("2024-03-09");
  });

  it("hands the whole body to Rust, and takes it back as it is", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const file = allFiles(view.tree).find((candidate) => candidate.name === "mdx-demo.mdx")!;
    await call("doc.open", { key: file.key });
    type Opening = { context: Record<string, unknown>; body: string };
    const { context, body } = await call<Opening>("doc.bodyContext");
    expect(body).toMatch(/^import Callout/m);
    expect(context).toMatchObject({ root: "/mock/site", project: { type: "astro" } });
    expect(context.path).toBe(await settledPath());
    expect(context.values).toHaveProperty("title");
    await call("doc.setBody", { text: `${body}\nMore.\n` });
    const args = { path: await settledPath() };
    const saved = await call<string>("backend.invoke", { command: "read_text_file", args });
    expect(saved.endsWith(`${body}\nMore.\n`)).toBe(true);
  });

  it("edits the props that Rust describes, with the document's media", async () => {
    await openBlogPost();
    const form = {
      fields: [
        { name: "src", type: "string", required: true },
        { name: "roles", type: "string", label: "roles" },
        {
          name: "media",
          type: "reference",
          options: { collection: "media", idScheme: "framework" },
        },
        { name: "spread-0", type: "string", label: "(spread)" },
      ],
      values: { src: "/images/photo.jpg", "spread-0": "{...rest}" },
      placeholders: { roles: "Role[]" },
      readOnly: ["spread-0"],
      required: ["src"],
    };
    type Shown = { name: string } & Record<string, unknown>;
    const { fields } = await call<{ fields: Shown[] }>("components.form", { form });
    const [src, roles, media, spread] = fields;
    expect(src).toMatchObject({ chooseImage: true, required: true, locked: false });
    expect(roles).toMatchObject({ placeholder: "Role[]", required: false });
    expect(media).toMatchObject({ type: "reference", imageLibrary: "media" });
    expect(spread.locked).toBe(true);
    const target = { form: "component", path: ["src"] };
    const preview = await call<{ path: string }>("form.imagePreview", {
      ...target,
      value: "/images/photo.jpg",
    });
    expect(preview.path).toMatch(/public\/images\/photo\.jpg$/);
    const choices = await call<{ media: unknown }>("form.imageChoices", target);
    expect(choices.media).not.toBeNull();
    const absolutePath = "/mock/site/public/images/photo.jpg";
    expect(await call("form.imageValue", { ...target, absolutePath })).toBe("/images/photo.jpg");
    await call("form.edit", { ...target, value: "/images/other.jpg" });
    expect(await call("components.values")).toEqual({ ...form.values, src: "/images/other.jpg" });
  });

  it("picks body media with the paths the desktop body editor writes", async () => {
    await openBlogPost();
    const pick = (args: Record<string, unknown>) =>
      call<{ outputPath: string; label: string; kind: string; alt: string | null }>(
        "doc.bodyMediaPick",
        args,
      );
    // `public/` files are site paths, encoded as the desktop encodes them.
    const photo = "/mock/site/public/images/my photo (1).jpg";
    expect(await pick({ absolutePath: photo, alt: "x" })).toEqual({
      outputPath: "/images/my%20photo%20%281%29.jpg",
      label: "my photo (1).jpg",
      kind: "image",
      alt: "x",
    });
    // Everything else is relative to the document. A library image brings its
    // alt text, and any other its name.
    const person = "/mock/site/media/portraits/person.jpg";
    expect(await pick({ absolutePath: person })).toMatchObject({
      outputPath: "../../media/portraits/person.jpg",
      alt: "Portrait",
    });
    expect(await call("doc.bodyMediaValue", { absolutePath: person })).toBe(
      "../../media/portraits/person.jpg",
    );
    expect(await pick({ absolutePath: "/mock/site/public/images/photo.jpg" })).toMatchObject({
      alt: "photo",
    });
    expect(await pick({ absolutePath: "/mock/site/public/media/theme.mp3" })).toMatchObject({
      outputPath: "/media/theme.mp3",
      kind: "audio",
      alt: null,
    });
    const guide = "/mock/site/public/downloads/guide.pdf";
    expect(await pick({ absolutePath: guide })).toMatchObject({ label: "guide.pdf", kind: "link" });
    const url = "https://cdn.example.com/a.png";
    expect(await pick({ url, kind: "image", alt: "A" })).toMatchObject({ outputPath: url });
  });

  it("opens files one at a time and drops edits meant for a closed file", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const [first, second] = allFiles(view.tree).filter((file) => /\.mdx?$/.test(file.name));
    // Overlapping opens (arrowing through the sidebar): the last one wins.
    const [, firstView, last] = await Promise.all([
      call<{ key: string; session: number }>("doc.open", { key: second.key }),
      call<{ key: string; session: number }>("doc.open", { key: first.key }),
      call<{ key: string; session: number }>("doc.open", { key: second.key }),
    ]);
    expect(last.key).toBe(second.key);
    expect((await call<{ key: string }>("doc.view")).key).toBe(second.key);
    await expect(
      call("doc.setBody", { session: firstView.session, text: "Typed into the other file" }),
    ).rejects.toThrow(/no longer open/);
    // The open one's session is accepted (it survives template renames).
    await call("doc.setBody", {
      session: last.session,
      text: (await call<{ body: { text: string } }>("doc.view")).body.text,
    });
  });

  it("drops field edits meant for a file that's no longer open", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const [first, second] = view.tree.find((node) => node.label === "Writing")!.files;
    type Opened = { session: number; form: { values: Record<string, unknown> } };
    const firstView = await call<Opened>("doc.open", { key: first.key });
    const secondView = await call<Opened>("doc.open", { key: second.key });
    for (const [method, args] of [
      ["form.edit", { path: ["title"], value: "Typed into the other file" }],
      ["form.listAppend", { path: ["tags"], value: "typed" }],
      ["form.listRemove", { path: ["tags"], index: 0 }],
      ["form.editDate", { path: ["publish_date"], control: "2024-01-02", time: false }],
    ] as const) {
      await expect(call(method, { ...args, session: firstView.session })).rejects.toThrow(
        /no longer open/,
      );
    }
    const current = await call<Opened>("doc.view");
    expect(current.form.values).toEqual(secondView.form.values);
    // The open file's own session is accepted.
    const edited = await call<Opened>("form.edit", {
      session: secondView.session,
      path: ["title"],
      value: "Typed into this file",
    });
    expect(edited.form.values.title).toBe("Typed into this file");
    // Later tests find the file by its title.
    await call("form.edit", {
      session: secondView.session,
      path: ["title"],
      value: secondView.form.values.title,
    });
    await settledPath();
  });

  it("previews an image that is named as it is beside the page", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const file = allFiles(view.tree).find((candidate) => candidate.name.endsWith(".md"))!;
    await call("doc.open", { key: file.key });
    const folder = file.key.slice(0, file.key.lastIndexOf("/"));
    const image = `${folder}/beside.png`;
    await call("backend.invoke", {
      command: "write_text_file",
      args: { path: image, content: "" },
    });
    for (const value of ["beside.png", "./beside.png"]) {
      const preview = await call<{ path: string | null }>("doc.imagePreview", {
        path: ["cover"],
        value,
      });
      expect(preview.path).toBe(image);
    }
    const outside = await call<{ path: string | null }>("doc.imagePreview", {
      path: ["cover"],
      value: "../../../../../beside.png",
    });
    expect(outside.path ?? "/mock/site/").toMatch(/^\/mock\/site\//);
  });

  it("writes image field values the site can serve", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const file = allFiles(view.tree).find((candidate) => candidate.key.includes("/src/blog/"))!;
    await call("doc.open", { key: file.key });
    // Public files: their site path, unencoded.
    expect(
      await call("form.imageValue", {
        path: ["cover"],
        absolutePath: "/mock/site/public/images/my photo.jpg",
      }),
    ).toBe("/images/my photo.jpg");
  });

  it("finds the image-library entry a body image shows", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const file = allFiles(view.tree).find((candidate) => candidate.key.includes("/src/blog/"))!;
    await call("doc.open", { key: file.key });
    type Found = { library: string; asset: { id: string; entryId: string; imagePath: string } };
    const lookup = (src: string) => call<Found | null>("body.imageAsset", { src });

    // As desktop: a site path under the library's folder.
    const served = await lookup("/media/portraits/person.jpg");
    expect(served).toMatchObject({
      library: "media",
      asset: {
        id: "/mock/site/media/portraits/person.yaml",
        entryId: "portraits/person",
        imagePath: "/mock/site/media/portraits/person.jpg",
      },
    });
    // Relative to the document, as images are inserted.
    expect(await lookup("../../media/portraits/person.jpg")).toEqual(served);
    // Not a library image, or not an entry.
    expect(await lookup("/images/photo.jpg")).toBeNull();
    expect(await lookup("/media/portraits/nobody.jpg")).toBeNull();
    expect(await lookup("https://example.com/a.png")).toBeNull();
    // The asset editor opens it from there.
    const asset = await call<{ entryId: string }>("media.openAsset", {
      tab: served!.library,
      id: served!.asset.id,
    });
    expect(asset.entryId).toBe("portraits/person");
    await call("media.closeAsset");
  });

  it("applies a controlled field template saved in developer mode", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const file = allFiles(view.tree).find((candidate) => candidate.label === "Y")!;
    await call("doc.open", { key: file.key });
    const result = await call<{
      error: string | null;
      view: {
        form: {
          values: Record<string, unknown>;
          fields: Array<{ name: string; template: unknown }>;
        };
      };
    }>("collections.saveFieldTemplate", {
      fieldName: "slug",
      schema: { template: "{fields.title|slug}-post", editBehavior: "controlled" },
    });
    expect(result.error).toBeNull();
    expect(result.view.form.values.slug).toBe("y-post");
    expect(result.view.form.fields.find((field) => field.name === "slug")?.template).toMatchObject({
      controlled: true,
    });
  });

  it("tells everyone about mistakes in the settings, and developers the rest", async () => {
    const notice = { feature: "posto-config", collection: "blog", code: "bad-path" };
    changeDemoProject((project) => ({
      ...project,
      notices: [
        { ...notice, message: "path is wrong", technical: false },
        { ...notice, message: "not an image library", technical: true },
      ],
    }));
    const shown = async (enabled: boolean) => {
      await call("repo.setDeveloperMode", { enabled });
      await call("repo.refresh");
      const view = await call<{ notices: Array<{ message: string }> }>("repo.view");
      return view.notices.map(({ message }) => message);
    };
    expect(await shown(false)).toEqual(["path is wrong"]);
    expect(await shown(true)).toEqual(["path is wrong", "not an image library"]);
  });

  it("shows why settings with a mistake in them aren't saved, and leaves them", async () => {
    const index = "/mock/site/.posto/index.json";
    const settings = "/mock/site/.posto/collections/blog.json";
    const write = (path: string, content: string) =>
      call("backend.invoke", { command: "write_text_file", args: { path, content } });
    const read = (path: string) =>
      call<string | null>("backend.invoke", { command: "read_text_file_optional", args: { path } });
    const before: Record<string, string> = {
      [index]: (await read(index)) ?? "{}",
      [settings]: (await read(settings)) ?? "{}",
    };
    const broken = '{ "project": "astro", }';
    for (const path of [index, settings]) await write(path, broken);
    await expect(call("collections.saveOrder", { order: ["blog"] })).rejects.toThrow(/a mistake/);
    await expect(
      call("collections.save", {
        name: "blog",
        displayName: "Blog",
        entryName: "",
        sortBy: null,
        sortDirection: "desc",
        pinned: [],
      }),
    ).rejects.toThrow(/a mistake/);
    for (const path of [index, settings]) {
      expect(await read(path)).toBe(broken);
      await write(path, before[path]);
    }
  });

  it("creates a new entry in a collection and opens it", async () => {
    const view = await call<{ tree: TreeNode[]; root: string }>("repo.view");
    const blog = view.tree.find((node) => node.label === "Writing")!;
    const created = await call<{ path: string; form: { values: Record<string, unknown> } }>(
      "repo.createFile",
      { groupPath: blog.path, dataCollection: null },
    );
    expect(created.path.startsWith(blog.path)).toBe(true);
    expect(created.form.values.title).toBe("Untitled");
  });

  it("creates a referenced entry from a reference field", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const file = allFiles(view.tree).find((candidate) => candidate.label === "Y")!;
    await call("doc.open", { key: file.key });
    const draft = await call<{ collection: { name: string }; values: Record<string, unknown> }>(
      "reference.start",
      { path: ["related"] },
    );
    expect(draft.collection.name).toBe("blog");
    await call("form.edit", { form: "reference", path: ["title"], value: "Fresh related post" });
    const document = await call<{ form: { values: Record<string, unknown> } }>("reference.finish");
    expect(String(document.form.values.related)).toContain("Fresh related post");
  });

  it("lists changes for the publish sheet and publishes", async () => {
    const publish = await call<{ changes: unknown[] | null; changesError: string | null }>(
      "git.loadChanges",
    );
    expect(publish.changesError).toBeNull();
    const result = await call<{ published: boolean }>("git.publish", { message: "Site updates" });
    expect(result.published).toBe(true);
  });

  it("lists branches and switches", async () => {
    const branches = await call<Array<{ name: string }>>("branch.load");
    expect(branches.map((branch) => branch.name)).toContain("drafts");
    const result = await call<{ error: string | null; view: { branch: string } }>("branch.switch", {
      name: "drafts",
    });
    expect(result.error).toBeNull();
    expect(result.view.branch).toBe("drafts");
  });
});

describe("repository home", () => {
  type Status = { id: number; message: string; severity: string } | null;
  type HomeView = {
    tree: TreeNode[];
    documentKey: string | null;
    status: Status;
    workspaceCandidates: Array<{ dir: string }> | null;
    canCancelWorkspaceChooser: boolean;
  };

  async function writeFile(path: string, content: string) {
    await call("backend.invoke", { command: "write_text_file", args: { path, content } });
  }

  it("lists the projects for Settings without leaving the open one", async () => {
    const candidates = await call<Array<{ dir: string; label: string; type: string }>>(
      "repo.listWorkspaceCandidates",
    );
    expect(candidates).toEqual([{ dir: "/mock/site", label: "Repository root", type: "astro" }]);
    const view = await call<HomeView>("repo.view");
    expect(view.workspaceCandidates).toBeNull();
    expect(view.canCancelWorkspaceChooser).toBe(false);

    // The chooser shown over an open project can go back to it.
    const choosing = await call<HomeView>("repo.showWorkspaceChooser");
    expect(choosing.workspaceCandidates).toHaveLength(1);
    expect(choosing.canCancelWorkspaceChooser).toBe(true);
    const back = await call<HomeView>("repo.cancelWorkspaceChooser");
    expect(back.workspaceCandidates).toBeNull();
  });

  it("deletes a file from the list and keeps the open one", async () => {
    await writeFile("/mock/site/src/blog/doomed.md", "---\ntitle: Doomed\n---\n\nBye.\n");
    const view = await call<HomeView>("repo.refresh");
    const doomed = allFiles(view.tree).find((file) => file.name === "doomed.md")!;
    const kept = allFiles(view.tree).find((file) => file.label === "Y")!;
    await call("doc.open", { key: kept.key });

    const after = await call<HomeView>("repo.deleteFile", { key: doomed.key });
    expect(allFiles(after.tree).map((file) => file.name)).not.toContain("doomed.md");
    expect(after.documentKey).toBe(kept.key);
    expect((await call<{ key: string }>("doc.view")).key).toBe(kept.key);
    await expect(call("repo.deleteFile", { key: doomed.key })).rejects.toThrow(/no longer exists/);
  });

  it("closes a file that goes with the folder of a deleted entry", async () => {
    // The demo lists no files of nested folders, so one beside it stands for
    // the entry.
    const folder = "/mock/site/src/blog/trip";
    const entry = "/mock/site/src/blog/trip.md";
    const open = `${folder}/index.fr.md`;
    await writeFile(entry, "---\ntitle: Trip\n---\n");
    await writeFile(open, "---\ntitle: Voyage\n---\n");
    await call("repo.refresh");
    await call("doc.open", { key: open });
    const after = await call<HomeView>("repo.deleteFile", { key: entry, folder });
    expect(after.documentKey).toBeNull();
    expect(allFiles(after.tree).map((file) => file.key)).not.toContain(entry);
    await call("backend.invoke", { command: "delete_entry", args: { file: { path: open } } });
  });

  it("deletes the open file, closing it without its pending save", async () => {
    await writeFile("/mock/site/src/blog/open-doomed.md", "---\ntitle: Open doomed\n---\n\nBye.\n");
    const view = await call<HomeView>("repo.refresh");
    const doomed = allFiles(view.tree).find((file) => file.name === "open-doomed.md")!;
    const opened = await call<{ session: number }>("doc.open", { key: doomed.key });
    // A pending autosave must not write the file back after the delete.
    await call("doc.setBody", { session: opened.session, text: "Typed just before deleting." });

    const after = await call<HomeView>("repo.deleteFile", { key: doomed.key });
    expect(after.documentKey).toBeNull();
    await expect(call("doc.view")).rejects.toThrow(/No file is open/);
    await new Promise((resolve) => setTimeout(resolve, 1_200));
    const refreshed = await call<HomeView>("repo.refresh");
    expect(allFiles(refreshed.tree).map((file) => file.name)).not.toContain("open-doomed.md");
  });

  it("deletes data-document entries, reloading an open sibling", async () => {
    const dataPath = "/mock/site/src/data/team.json";
    const readData = async () =>
      JSON.parse(
        await call<string>("backend.invoke", {
          command: "read_text_file",
          args: { path: dataPath },
        }),
      ) as Record<string, { name: string }>;
    try {
      defineInDemo([teamCollection([{ name: "name", type: "string", required: true }])]);
      await writeFile(dataPath, JSON.stringify({ ada: { name: "Ada" }, bob: { name: "Bob" } }));
      const view = await call<HomeView>("repo.refresh");
      const team = view.tree.find((node) => node.label === "Team")!;
      expect(team.files.map((file) => file.name)).toEqual(["ada", "bob"]);
      const [ada, bob] = team.files;

      // Ada is open with an edit not yet saved; deleting Bob (same file)
      // keeps that edit and Ada stays open.
      await call("doc.open", { key: ada.key });
      await call("form.edit", { path: ["name"], value: "Ada L." });
      const afterBob = await call<HomeView>("repo.deleteFile", { key: bob.key });
      expect(afterBob.documentKey).toBe(ada.key);
      expect(afterBob.tree.find((node) => node.label === "Team")!.files.map((f) => f.name)).toEqual(
        ["ada"],
      );
      expect(await readData()).toEqual({ ada: { name: "Ada L." } });
      expect(
        (await call<{ form: { values: { name: string } } }>("doc.view")).form.values.name,
      ).toBe("Ada L.");

      const afterAda = await call<HomeView>("repo.deleteFile", { key: ada.key });
      expect(afterAda.documentKey).toBeNull();
      expect(await readData()).toEqual({});
    } finally {
      forgetInDemo("team");
      await call("backend.invoke", { command: "delete_entry", args: { file: { path: dataPath } } });
      await call("repo.refresh");
    }
  });

  it("keeps to the open entry when another goes, and says when it's gone itself", async () => {
    const dataPath = "/mock/site/src/data/team.json";
    const person = (id: string) => ({ id, name: id.toUpperCase() });
    type View = {
      key: string;
      session: number;
      form: { readOnly: string | null; values: Record<string, unknown> };
    };
    const list = async () => {
      const view = await call<HomeView>("repo.refresh");
      return allFiles(view.tree).filter(({ key }) => key.startsWith(`${dataPath}#`));
    };
    const read = async () =>
      JSON.parse(
        await call<string>("backend.invoke", {
          command: "read_text_file",
          args: { path: dataPath },
        }),
      ) as unknown;
    try {
      defineInDemo([teamCollection([{ name: "name", type: "string" }])]);
      await writeFile(dataPath, JSON.stringify(["ada", "bob", "cy"].map(person)));
      const rows = await list();
      const bob = await call<View>("doc.open", { key: rows[1].key });
      await call("repo.deleteFile", { key: rows[0].key, folder: null });
      const moved = await call<View>("doc.view");
      expect(moved.form.values.name).toBe("BOB");
      expect(moved.key).toBe(rows[0].key);
      await call("form.edit", { session: bob.session, path: ["name"], value: "Bobby" });
      await call("doc.flush");
      expect(await read()).toEqual([{ id: "bob", name: "Bobby" }, person("cy")]);

      // Listed before it went, it can't be deleted twice.
      await writeFile(dataPath, JSON.stringify([person("cy")]));
      await expect(call("repo.deleteFile", { key: rows[0].key, folder: null })).rejects.toThrow(
        /no longer/,
      );
      expect(await read()).toEqual([person("cy")]);
    } finally {
      await call("doc.close");
      forgetInDemo("team");
      await call("backend.invoke", { command: "delete_entry", args: { file: { path: dataPath } } });
      await call("repo.refresh");
    }
  });

  it("adds an entry to a data file and opens it", async () => {
    const dataPath = "/mock/site/src/data/team.json";
    try {
      defineInDemo([teamCollection([{ name: "name", type: "string", required: true }])]);
      await writeFile(dataPath, JSON.stringify({ ada: { id: "ada", name: "Ada" } }));
      await call("repo.refresh");
      const made = await call<{ isData: boolean; name: string }>("repo.createFile", {
        groupPath: dataPath,
        dataCollection: "team",
      });
      expect(made).toMatchObject({ isData: true, name: "untitled" });
    } finally {
      await call("doc.close");
      forgetInDemo("team");
      await call("backend.invoke", {
        command: "delete_entry",
        args: { file: { path: dataPath } },
      });
      await call("repo.refresh");
    }
  });

  it("shows what a file inherits without writing it", async () => {
    const path = "/mock/site/src/inherits/a.md";
    const given = (value: unknown) => ({
      ...(typeof value === "object" ? {} : { buildDefault: value }),
      inherited: { value, source: "src/inherits/inherits.json" },
    });
    defineInDemo([
      {
        name: "inherits",
        type: "collection",
        path: "src/inherits",
        fields: [
          { name: "title", type: "string" },
          { name: "layout", type: "string", options: given("post") },
          { name: "kind", type: "select", options: { values: ["a", "b"], ...given("b") } },
          { name: "tags", type: "string", list: true, options: given(["x", "y"]) },
          { name: "odd", type: "unsupported" },
        ],
      },
    ]);
    const content = "---\ntitle: A\nodd: [[1], [2]]\n---\n\nText\n";
    await writeFile(path, content);
    try {
      await call("repo.refresh");
      const view = await call<{
        form: {
          fields: Array<{ name: string; placeholder: string | null; locked: boolean }>;
          values: Record<string, unknown>;
          inherited: Record<string, string>;
        };
      }>("doc.open", { key: path });
      const { fields, values, inherited } = view.form;
      expect(inherited).toEqual({
        layout: "From src/inherits/inherits.json",
        kind: "From src/inherits/inherits.json",
        tags: "From src/inherits/inherits.json: x, y",
      });
      expect(fields.find(({ name }) => name === "layout")?.placeholder).toBe("post");
      expect(fields.find(({ name }) => name === "odd")?.locked).toBe(true);
      expect(values).toEqual({ title: "A", kind: "b", odd: "- - 1\n- - 2" });
      await call("form.edit", { path: ["title"], value: "B" });
      await call("doc.flush");
      expect(await call("backend.invoke", { command: "read_text_file", args: { path } })).toBe(
        content.replace("title: A", 'title: "B"'),
      );
    } finally {
      await call("doc.close");
      forgetInDemo("inherits");
      await call("backend.invoke", { command: "delete_entry", args: { file: { path } } });
      await call("repo.refresh");
    }
  });

  it("keeps error notices until they're dismissed", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout"] });
    try {
      await call("repo.setStatus", { message: "Saved", severity: "success" });
      vi.advanceTimersByTime(6_000);
      expect((await call<HomeView>("repo.view")).status).toBeNull();

      await call("repo.setStatus", { message: "Something broke", severity: "error" });
      vi.advanceTimersByTime(60_000);
      const status = (await call<HomeView>("repo.view")).status!;
      expect(status).toMatchObject({ message: "Something broke", severity: "error" });
      // Dismissing an older notice leaves a newer one.
      expect((await call<HomeView>("repo.dismissStatus", { id: status.id - 1 })).status).toEqual(
        status,
      );
      expect((await call<HomeView>("repo.dismissStatus", { id: status.id })).status).toBeNull();
    } finally {
      vi.useRealTimers();
    }
  });

  it("reports a failed branch switch as an error notice", async () => {
    const result = await call<{ error: string | null; view: HomeView }>("branch.switch", {
      name: "no-such-branch",
    });
    expect(result.error).toMatch(/Could not switch branch/);
    expect(result.view.status).toMatchObject({ message: result.error, severity: "error" });
    await call("repo.dismissStatus", { id: result.view.status!.id });
  });
});

describe("media", () => {
  it("lists library, public, and source tabs", async () => {
    const tabs = await call<Array<{ id: string; kind: string }>>("media.tabs");
    expect(tabs.map((tab) => tab.kind)).toContain("public");
    const publicListing = await call<{ folders: Array<{ name: string }>; items: unknown[] }>(
      "media.list",
      { tab: "__posto_public__", directory: "" },
    );
    expect(publicListing.folders.map((folder) => folder.name)).toContain("images");
    const library = tabs.find((tab) => tab.kind === "library");
    if (library) {
      const listing = await call<{ folders: unknown[]; items: unknown[] }>("media.list", {
        tab: library.id,
        directory: "",
      });
      expect(listing.folders.length + listing.items.length).toBeGreaterThan(0);
    }
  });

  it("opens the picker at a folder and gives library items their entry ids", async () => {
    expect(await call("media.locate", { folder: "/mock/site/public/images/nested" })).toEqual({
      tab: "__posto_public__",
      directory: "images/nested",
    });
    const library = await call<{ tab: string; directory: string } | null>("media.locate", {
      folder: "/mock/site/media/portraits",
    });
    expect(library).toEqual({ tab: "media", directory: "portraits" });
    const listing = await call<{ items: Array<{ entryId?: string }> }>("media.list", {
      tab: "media",
      directory: "portraits",
    });
    expect(listing.items.map((item) => item.entryId)).toContain("portraits/person");
  });

  it("has a tab for every static folder", async () => {
    const add = (staticFolders: Array<{ path: string; label: string }>) =>
      changeDemoProject((project) => ({ ...project, staticFolders }));
    const repo = {
      owner: "example-org",
      name: "posto",
      cloneUrl: "https://github.com/example-org/posto.git",
      defaultBranch: "main",
    };
    const reopen = () => call("repo.open", { repoRoot: "/mock/site", repo, developerMode: true });
    const first = { path: "public", label: "public" };
    add([first, { path: "media", label: "media" }]);
    await reopen();
    const tabs = await call<Array<{ id: string; label: string; kind: string }>>("media.tabs");
    const served = tabs.filter((tab) => tab.kind === "public");
    expect(served.map((tab) => tab.label)).toEqual(["public", "media"]);
    const [, { id: tab }] = served;
    const portraits = { tab, directory: "portraits" };
    const imported = await call<string[]>("media.importPublic", {
      ...portraits,
      sources: ["/tmp/new.png"],
    });
    expect(imported).toEqual(["/mock/site/media/portraits/new.png"]);
    await call("media.deleteItems", { tab, ids: imported, folders: [] });
    add([first]);
    await reopen();
  });

  it("has the open document follow a media folder that moves", async () => {
    const backend = <T>(command: string, args: Record<string, unknown>) =>
      call<T>("backend.invoke", { command, args });
    const read = (path: string) => backend<string | null>("read_text_file_optional", { path });
    const page = "/mock/site/public/trips/page.md";
    await backend("write_text_file", { path: page, content: "---\ntitle: A\n---\nOne.\n" });
    await backend("write_text_file", { path: "/mock/site/public/trips/a.png", content: "x" });
    await call("doc.open", { key: page });
    await call("media.moveItems", {
      tab: "__posto_public__",
      ids: [],
      folders: ["/mock/site/public/trips"],
      destination: "images",
    });
    await call("doc.setBody", { text: "Two.\n" });
    await call("doc.flush");
    expect(await read(page)).toBeNull();
    const moved = "/mock/site/public/images/trips";
    expect(await read(`${moved}/page.md`)).toContain("Two.");

    // Deleting the folder says that the page goes too, and closes it.
    const tab = "__posto_public__";
    const remove = (agreed: string[]) =>
      call<{ files: string[]; message: string } | null>("media.deleteItems", {
        tab,
        ids: [],
        folders: [moved],
        agreed,
      });
    const question = await remove([]);
    expect(question?.message).toContain("page.md");
    expect(await read(`${moved}/page.md`)).toContain("Two.");
    expect(await remove(question!.files)).toBeNull();
    expect(await read(`${moved}/page.md`)).toBeNull();
    expect((await call<{ documentKey: string | null }>("repo.view")).documentKey).toBeNull();
  });

  it("shows new addresses in the open document, so an edit keeps them", async () => {
    const backend = <T>(command: string, args: Record<string, unknown>) =>
      call<T>("backend.invoke", { command, args });
    // In no collection, whose template would name it after its title.
    const page = "/mock/site/drafts/page.md";
    const content = "---\ntitle: A\n---\n![](/images/photo.jpg)\n\nOne.\n";
    await backend("write_text_file", { path: page, content });
    await call("doc.open", { key: page });
    // An edit that isn't saved yet.
    await call("doc.setBody", { text: "![](/images/photo.jpg)\n\nTwo.\n" });
    const [tab, folder] = ["__posto_public__", "/mock/site/public/images"];
    const rename = (from: string, filename: string) =>
      call("media.renamePublic", { tab, path: `${folder}/${from}`, filename });
    await rename("photo.jpg", "other.jpg");
    const { body } = await call<{ body: { text: string } }>("doc.view");
    expect(body.text).toBe("![](/images/other.jpg)\n\nTwo.\n");
    await call("doc.setBody", { text: body.text.replace("Two.", "Three.") });
    await call("doc.flush");
    const saved = await backend<string>("read_text_file", { path: page });
    expect(saved).toBe(content.replace("photo", "other").replace("One.", "Three."));
    await call("doc.close");
    await rename("other.jpg", "photo.jpg");
  });

  it("renames and moves media with what mentions it", async () => {
    const read = (path: string) =>
      call<string>("backend.invoke", { command: "read_text_file", args: { path } });
    const post = "/mock/site/src/pages/about.mdx";
    const original = await read(post);
    const before = `${original}\n![A photo](/images/photo.jpg)\n`;
    const write = (content: string) =>
      call("backend.invoke", { command: "write_text_file", args: { path: post, content } });
    await write(before);
    const tab = "__posto_public__";
    const folder = "/mock/site/public/images";
    const rename = (from: string, filename: string) =>
      call("media.renamePublic", { tab, path: `${folder}/${from}`, filename });
    const move = (from: string, ids: string[], destination: string) =>
      call("media.moveItems", { tab: from, ids, folders: [], destination });

    expect(await rename("photo.jpg", "renamed.jpg")).toBeNull();
    expect(await read(post)).toBe(before.replaceAll("images/photo.jpg", "images/renamed.jpg"));
    expect(await move(tab, [`${folder}/renamed.jpg`], "images/nested")).toBeNull();
    expect(await read(post)).toContain("/images/nested/renamed.jpg");
    await move(tab, [`${folder}/nested/renamed.jpg`], "images");
    await rename("renamed.jpg", "photo.jpg");
    expect(await read(post)).toBe(before);
    await write(original);

    const library = "/mock/site/media";
    await call("media.list", { tab: "media", directory: "portraits" });
    await call("media.openAsset", { tab: "media", id: `${library}/portraits/person.yaml` });
    expect(await call("media.saveAsset", { filename: "someone.jpg" })).toBeNull();
    expect(await read(`${library}/portraits/someone.yaml`)).toContain("./someone.jpg");
    expect(await read("/mock/site/posts/first.md")).toContain("hero: portraits/someone\n");
    expect(await move("media", [`${library}/portraits/someone.yaml`], "")).toBeNull();
    expect(await read("/mock/site/posts/first.md")).toContain("hero: someone\n");
    await move("media", [`${library}/someone.yaml`], "portraits");
    await call("media.list", { tab: "media", directory: "portraits" });
    await call("media.openAsset", { tab: "media", id: `${library}/portraits/someone.yaml` });
    await call("media.saveAsset", { filename: "person.jpg" });
    expect(await read("/mock/site/posts/first.md")).toContain("hero: portraits/person\n");
  });
});

describe("deployments", () => {
  it("computes the deployment ring from workflow runs", async () => {
    const status = await call<{
      ring: { state: string };
      siteUrl: string | null;
      latestRun: { id: number; createdAt: string } | null;
      error: string | null;
    }>("deploy.status");
    expect(["running", "queued", "success", "failure", "idle"]).toContain(status.ring.state);
    expect(status.error).toBeNull();
    expect(typeof status.latestRun?.id).toBe("number");
  });

  it("keeps the site and Actions links when runs can't be listed", async () => {
    await call("backend.invoke", { command: "sign_out" });
    try {
      const status = await call<{
        ring: { state: string };
        runs: unknown[];
        latestRun: unknown;
        error: string | null;
        siteUrl: string | null;
        actionsUrl: string;
      }>("deploy.status");
      expect(status.error).toContain("Not signed in");
      expect(status.runs).toEqual([]);
      expect(status.latestRun).toBeNull();
      expect(status.ring.state).toBe("idle");
      expect(status.siteUrl).toBe("https://example.com/");
      expect(status.actionsUrl).toBe("https://github.com/example-org/posto/actions");
    } finally {
      await call("backend.invoke", { command: "sign_in" });
    }
  });
});

describe("live site", () => {
  it("finds the site URL from the project's config", async () => {
    expect(await call<string | null>("repo.siteUrl")).toBe("https://example.com/");
  });

  it("places the open file on the site and says why it may not be there", async () => {
    type Page = {
      siteUrl: string | null;
      route: string | null;
      certain: boolean;
      url: string | null;
      localChanges: string | null;
      draft: boolean;
    };
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const files = allFiles(view.tree);

    // A file-based page: its route is certain.
    const about = files.find((file) => file.name === "about.mdx")!;
    await call("doc.open", { key: about.key });
    expect(await call<Page>("site.page")).toEqual({
      siteUrl: "https://example.com/",
      route: "/about",
      certain: true,
      url: "https://example.com/about",
      localChanges: null,
      draft: false,
    });

    // A collection entry: its route is guessed from the collection and slug.
    const entry = allFiles(view.tree.filter((node) => node.label === "Writing"))[0];
    await call("doc.open", { key: entry.key });
    const guessed = await call<Page>("site.page");
    expect(guessed.certain).toBe(false);
    expect(guessed.route).toMatch(/^\/blog\//);
    expect(guessed.url).toBe(`https://example.com${encodeURI(guessed.route!)}`);
  });

  it("builds search and social cards from a deployed page", async () => {
    const preview = await call<{
      host: string;
      breadcrumb: string;
      siteName: string;
      favicon: string | null;
      image: string | null;
      twitterCard: string | null;
      google: { title: string | null; description: string | null };
      card: { title: string | null; description: string | null };
      facebook: { title: string | null; description: string | null };
    }>("seo.preview", {
      url: "https://example.org/blog/post/",
      html: `<html><head>
        <title>Post &amp; more</title>
        <meta property="og:title" content="OG post">
        <meta name="description" content="${"d".repeat(200)}">
        <meta property="og:image" content="../cover.png">
        <link rel="canonical" href="https://example.com/blog/post/">
      </head></html>`,
    });
    expect(preview.host).toBe("example.com");
    expect(preview.breadcrumb).toBe("example.com › blog › post › ");
    expect(preview.siteName).toBe("example.com");
    expect(preview.favicon).toBe("https://example.org/favicon.ico");
    expect(preview.image).toBe("https://example.org/blog/cover.png");
    expect(preview.twitterCard).toBeNull();
    expect(preview.google.title).toBe("Post & more");
    expect(preview.google.description).toHaveLength(160);
    expect(preview.google.description?.endsWith("…")).toBe(true);
    expect(preview.card.title).toBe("OG post");
    expect(preview.facebook.title).toBe("OG post");
    expect(preview.facebook.description).toHaveLength(110);
  });

  it("tells new files from modified ones", async () => {
    const { changeKind } = await import("../src/site");
    const changed = [
      { status: "M", path: "src/blog/edited.md" },
      { status: "??", path: "src/blog/new.md" },
      { status: "A", path: "src/blog/added.md" },
      { status: "R", path: "src/blog/old.md -> src/blog/renamed.md" },
    ];
    expect(changeKind(changed, "src/blog/edited.md")).toBe("modified");
    expect(changeKind(changed, "src/blog/new.md")).toBe("new");
    expect(changeKind(changed, "src/blog/added.md")).toBe("new");
    expect(changeKind(changed, "src/blog/renamed.md")).toBe("new");
    expect(changeKind(changed, "src/blog/old.md")).toBeNull();
    expect(changeKind(changed, "src/blog/untouched.md")).toBeNull();
  });

  it("joins routes under the site's own path", async () => {
    const { pageUrl } = await import("../src/site");
    expect(pageUrl("https://owner.github.io/repo/", "/blog/post")).toBe(
      "https://owner.github.io/repo/blog/post",
    );
    expect(pageUrl("https://owner.github.io/repo", "/")).toBe("https://owner.github.io/repo/");
    expect(pageUrl("https://example.com", "/notes/café latte")).toBe(
      "https://example.com/notes/caf%C3%A9%20latte",
    );
    expect(pageUrl("not a url", "/x")).toBeNull();
  });
});

// Rewrites the fixture's config, so it runs last: an `authors` collection
// whose photos live in a media folder templated by the entry's slug, a blog
// reference to it, and an Astro `file()` data collection.
describe("form fields", () => {
  const write = (path: string, content: string) =>
    call("backend.invoke", { command: "write_text_file", args: { path, content } });
  const read = (path: string) =>
    call<string>("backend.invoke", { command: "read_text_file", args: { path } });

  beforeAll(async () => {
    defineInDemo(
      [
        {
          name: "blog",
          type: "collection",
          path: "src/blog",
          fields: [{ name: "author", type: "reference", options: { collection: "authors" } }],
        },
        {
          name: "authors",
          label: "Authors",
          type: "collection",
          path: "src/authors",
          fields: [
            { name: "name", label: "Name", type: "string", required: true },
            { name: "slug", label: "Slug", type: "string" },
            { name: "photo", label: "Photo", type: "image", options: { media: "people" } },
            { name: "mentor", type: "reference", options: { collection: "blog" } },
          ],
        },
        teamCollection([
          { name: "name", type: "string", required: true },
          { name: "role", type: "string", required: true },
        ]),
        {
          name: "posts",
          type: "collection",
          path: "posts",
          // An enum as long as an icon set's names (the Lucide one has ~2,400).
          fields: [
            {
              name: "icon",
              type: "select",
              options: { values: Array.from({ length: 3000 }, (_, n) => `icon-${n}`) },
            },
          ],
        },
      ],
      [
        {
          name: "people",
          input: "public/people/{fields.slug}",
          output: "/people/{fields.slug}",
        },
      ],
    );
    await write(
      "/mock/site/src/data/team.json",
      JSON.stringify([{ id: "ada", name: "Ada", role: "Engineer" }], null, 2),
    );
    await call("repo.open", { repoRoot: "/mock/site", repo: null, developerMode: true });
  });

  it("keeps a long select's options out of the form view", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const posts = view.tree.find((node) => node.label === "Posts")!;
    type Field = { name: string; type: string; selectValues: unknown[]; selectCount: number };
    const opened = await call<{ form: { fields: Field[] } }>("doc.open", {
      key: posts.files[0].key,
    });
    const icon = opened.form.fields.find((field) => field.name === "icon")!;
    expect(icon).toMatchObject({ type: "select", selectValues: [], selectCount: 3000 });
    // Short lists still travel with the field.
    const status = opened.form.fields.find((field) => field.name === "status")!;
    expect(status.selectValues).toHaveLength(3);
    expect(status.selectCount).toBe(3);

    const options = await call<Array<{ value: string; label: string }>>("form.selectOptions", {
      path: ["icon"],
    });
    expect(options).toHaveLength(3000);
    expect(options[2999]).toEqual({ value: "icon-2999", label: "icon-2999" });

    // Every edit's reply stays small.
    const edited = await call<{ form: { values: Record<string, unknown> } }>("form.edit", {
      path: ["icon"],
      value: "icon-2999",
    });
    expect(edited.form.values.icon).toBe("icon-2999");
    expect(JSON.stringify(edited)).not.toContain("icon-2998");
  });

  it("adds a list item without values nobody gave it", async () => {
    await openBlogPost();
    type Values = { form: { values: { images?: Array<Record<string, unknown>> } } };
    const before = (await call<Values>("doc.view")).form.values.images?.length ?? 0;
    // Swift sends no item: its dictionaries would reorder the keys.
    const appended = await call<Values>("form.listAppend", { path: ["images"] });
    expect(appended.form.values.images).toHaveLength(before + 1);
    expect(appended.form.values.images![before]).toEqual({});
    // A given item is used as it is.
    const given = await call<Values>("form.listAppend", {
      path: ["images"],
      value: { alt: "Given", src: "/images/given.jpg" },
    });
    expect(given.form.values.images![before + 1]).toEqual({
      alt: "Given",
      src: "/images/given.jpg",
    });
    expect(await read(await settledPath())).not.toContain('""');
  });

  it("resolves a new referenced entry's fields against its own collection", async () => {
    await openBlogPost();
    const draft = await call<{
      collection: { name: string };
      fields: Array<{ name: string; type: string; referenceCollection: string | null }>;
    }>("reference.start", { path: ["author"] });
    expect(draft.collection.name).toBe("authors");
    expect(draft.fields.find((field) => field.name === "photo")?.type).toBe("image");
    await call("form.edit", { form: "reference", path: ["slug"], value: "ada" });

    // The photo's media folder expands from the draft's slug, not the
    // open post's.
    const choices = await call<{ media: { input: string } | null }>("form.imageChoices", {
      form: "reference",
      path: ["photo"],
    });
    expect(choices.media?.input).toBe("public/people/ada");
    expect(
      await call("form.imageValue", {
        form: "reference",
        path: ["photo"],
        absolutePath: "/mock/site/public/people/ada/portrait.jpg",
      }),
    ).toBe("/people/ada/portrait.jpg");
    const preview = await call<{ path: string | null }>("form.imagePreview", {
      form: "reference",
      path: ["photo"],
      value: "/people/ada/portrait.jpg",
    });
    expect(preview.path).toBe("/mock/site/public/people/ada/portrait.jpg");

    // The draft's own references list their collection's entries.
    const options = await call<{
      collection: { name: string } | null;
      options: Array<{ value: string; label: string }>;
    }>("form.referenceOptions", { form: "reference", path: ["mentor"] });
    expect(options.collection?.name).toBe("blog");
    expect(options.options.length).toBeGreaterThan(0);
    expect(options.options.every((option) => option.value.startsWith("src/blog/"))).toBe(true);
    await call("reference.cancel");
  });

  it("saves field templates and row counts on data collection entries", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const team = view.tree.find((node) => node.label === "Team")!;
    const opened = await call<{ isData: boolean }>("doc.open", { key: team.files[0].key });
    expect(opened.isData).toBe(true);
    type Saved = {
      error: string | null;
      view: {
        form: {
          values: Record<string, unknown>;
          fields: Array<{
            name: string;
            template: { controlled: boolean; rows: number | null } | null;
          }>;
        };
      };
    };
    const templated = await call<Saved>("collections.saveFieldTemplate", {
      fieldName: "role",
      schema: { template: "{fields.name|slug}-role", editBehavior: "controlled" },
    });
    expect(templated.error).toBeNull();
    expect(templated.view.form.values.role).toBe("ada-role");
    expect(
      templated.view.form.fields.find((field) => field.name === "role")?.template,
    ).toMatchObject({ controlled: true });
    // Later edits keep the new template applied.
    const edited = await call<{ form: { values: Record<string, unknown> } }>("form.edit", {
      path: ["name"],
      value: "Grace Hopper",
    });
    expect(edited.form.values.role).toBe("grace-hopper-role");
    await call("doc.flush");
    expect(await read("/mock/site/src/data/team.json")).toContain('"role": "grace-hopper-role"');

    const rows = await call<Saved>("collections.saveFieldTemplate", {
      fieldName: "name",
      schema: { editBehavior: "manual", rows: 4 },
    });
    expect(rows.view.form.fields.find((field) => field.name === "name")?.template?.rows).toBe(4);
    // Data entries have no filename of their own.
    await expect(
      call("collections.saveFieldTemplate", {
        fieldName: "filename",
        schema: { template: "{fields.name}.json", editBehavior: "controlled" },
      }),
    ).rejects.toThrow(/no filename template/);
  });

  it("reports a data file's own parse error", async () => {
    const view = await call<{ tree: TreeNode[] }>("repo.view");
    const team = view.tree.find((node) => node.label === "Team")!;
    await call("doc.open", { key: team.files[0].key });
    const original = await read("/mock/site/src/data/team.json");
    await call("doc.setTab", { tab: "raw" });
    await call("doc.setRaw", { text: "[{ broken" });
    const broken = await call<{ form: { parseError: string | null } }>("doc.setTab", {
      tab: "content",
    });
    // The JSON parser's message, not the frontmatter's YAML notice.
    expect(broken.form.parseError).toMatch(/JSON|property|token/i);
    await call("doc.setTab", { tab: "raw" });
    await call("doc.setRaw", { text: original });
    await call("doc.flush");
  });
});

describe("closing a repository", () => {
  /** Counts the demo backend's upstream fetches: the poll a running
   * session keeps up every 30 seconds. */
  function countFetches() {
    let count = 0;
    Object.defineProperty(globalThis, "__mockBehindUpstream", {
      configurable: true,
      get: () => {
        count += 1;
        return false;
      },
      set: () => {},
    });
    return {
      get count() {
        return count;
      },
      restore: () => delete (globalThis as { __mockBehindUpstream?: unknown }).__mockBehindUpstream,
    };
  }

  /** Lets every pending backend reply and timer of the open play out, then
   * a few fetch intervals pass. */
  async function settle() {
    for (let i = 0; i < 20; i += 1) await new Promise((resolve) => setTimeout(resolve, 0));
    vi.advanceTimersByTime(120_000);
    for (let i = 0; i < 5; i += 1) await new Promise((resolve) => setTimeout(resolve, 0));
  }

  const site = {
    repoRoot: "/mock/site",
    repo: {
      owner: "example-org",
      name: "posto",
      cloneUrl: "https://github.com/example-org/posto.git",
      defaultBranch: "main",
    },
  };

  it("stops a repository closed partway through opening", async () => {
    const host = await import("../src/host");
    const fetches = countFetches();
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    let closing: Promise<Envelope> | undefined;
    // The user backs out once the open is underway (its first view).
    host.setNotifier((name, payload) => {
      if (name === "repo" && (payload as { loading: boolean }).loading && !closing) {
        closing = run("repo.close", {});
      }
    });
    try {
      const opened = await run("repo.open", site);
      expect(closing).toBeDefined();
      expect((await closing)?.error).toBeUndefined();
      expect(opened.error).toMatch(/closed while it opened/);
      await settle();
      expect(fetches.count).toBe(0);
      await expect(call("repo.view")).rejects.toThrow(/No repository is open/);
    } finally {
      host.setNotifier(() => {});
      vi.useRealTimers();
      fetches.restore();
    }
  });

  it("stops the repository being opened, not the one it replaces, when closed at once", async () => {
    await call("repo.open", site);
    const fetches = countFetches();
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    try {
      const opening = run("repo.open", { ...site, repo: null });
      await call("repo.close");
      expect((await opening).error).toMatch(/closed while it opened/);
      await settle();
      expect(fetches.count).toBe(0);
      await expect(call("repo.view")).rejects.toThrow(/No repository is open/);
    } finally {
      vi.useRealTimers();
      fetches.restore();
    }
  });
});
