// @vitest-environment jsdom

import { beforeAll, expect, test } from "vitest";
import { importFileMediaItem, invoke } from "../src/index";
import { installMockBackend } from "../src/mock";
import type { LoadedProject } from "@posto/core/project/project";

beforeAll(() => installMockBackend());

test("directory commands share fixtures and missing-path behavior", async () => {
  await expect(
    invoke("list_dir_files", {
      dir: "/mock/site/public/images",
      extensions: ["png"],
    }),
  ).resolves.toEqual([
    {
      name: "logo.png",
      path: "/mock/site/public/images/nested/logo.png",
    },
  ]);
  await expect(
    invoke("list_dir_files_optional", {
      dir: "/mock/site/public/images",
      extensions: ["png"],
    }),
  ).resolves.toEqual([
    {
      name: "logo.png",
      path: "/mock/site/public/images/nested/logo.png",
    },
  ]);

  await expect(
    invoke("list_dir_files_optional", {
      dir: "/mock/site/.astro/collections",
      extensions: ["txt"],
    }),
  ).resolves.toEqual([]);
  await expect(
    invoke("list_dir_files_optional", {
      dir: "/mock/site/missing",
      extensions: ["txt"],
    }),
  ).resolves.toBeNull();
  await expect(
    invoke("list_dir_files", {
      dir: "/mock/site/missing",
      extensions: ["txt"],
    }),
  ).rejects.toThrow("Not a directory: /mock/site/missing");
});

test("recursive listings skip hidden entries and generated directories", async () => {
  await expect(
    invoke("list_dir_files", {
      dir: "/mock/site",
      extensions: ["txt"],
    }),
  ).resolves.toEqual([
    { name: "notes.txt", path: "/mock/site/notes.txt" },
    { name: "notes.txt", path: "/mock/site/src/layouts/notes.txt" },
  ]);

  const postoFiles = await invoke<{ path: string }[]>("list_dir_files", {
    dir: "/mock/site/.posto",
    extensions: ["json"],
  });
  expect(postoFiles.map((file) => file.path)).toEqual([
    "/mock/site/.posto/collections/blog.json",
    "/mock/site/.posto/collections/pages.json",
    "/mock/site/.posto/index.json",
  ]);
});

test("public media imports copy a file without a metadata sidecar", async () => {
  await expect(
    importFileMediaItem({
      repositoryRoot: "/mock/site",
      mediaRoot: "/mock/site/public",
      sourceFilePath: "/mock/uploads/brochure.pdf",
      directory: "downloads",
    }),
  ).resolves.toBe("/mock/site/public/downloads/brochure.pdf");
  await expect(
    invoke("list_dir_files", { dir: "/mock/site/public", extensions: ["pdf"] }),
  ).resolves.toContainEqual({
    name: "brochure.pdf",
    path: "/mock/site/public/downloads/brochure.pdf",
  });
  await expect(
    invoke("list_dir_files", { dir: "/mock/site/public/downloads", extensions: ["yml"] }),
  ).resolves.toEqual([]);
});

test("path existence matches native file and directory semantics", async () => {
  await expect(
    invoke("path_exists", { path: "/mock/site/.posto/index.json", kind: "file" }),
  ).resolves.toBe(true);
  await expect(
    invoke("path_exists", { path: "/mock/site/.posto/index.json", kind: "directory" }),
  ).resolves.toBe(false);
  await expect(
    invoke("path_exists", { path: "/mock/site/.astro/collections", kind: "directory" }),
  ).resolves.toBe(true);
  await expect(invoke("path_exists", { path: "/mock/site/missing", kind: "file" })).resolves.toBe(
    false,
  );
  await expect(invoke("path_exists", { path: "/mock/site", kind: "socket" })).rejects.toThrow(
    "Unknown path kind: socket",
  );

  const temporary = "/mock/site/empty-after-delete/temporary.md";
  await invoke("write_text_file", { path: temporary, content: "temporary" });
  await invoke("delete_entry", { file: { path: temporary }, folder: null });
  await expect(invoke("path_exists", { path: temporary, kind: "file" })).resolves.toBe(false);
  await expect(
    invoke("path_exists", { path: "/mock/site/empty-after-delete", kind: "directory" }),
  ).resolves.toBe(true);
});

test("the demo site has the schemas Rust recorded for it", async () => {
  const loaded = await invoke<LoadedProject>("load_project", { root: "/mock/site" });
  expect(loaded.project).toMatchObject({ type: "astro", hasPostoDir: true });
  expect(loaded.error).toBeNull();
  const blog = loaded.config.content.find((entry) => entry.name === "blog");
  expect(blog).toMatchObject({ label: "Writing", order: 1, path: "src/blog" });
});

test("a stale remembered work directory never falls back to the repository root", async () => {
  localStorage.setItem("posto-last-root", "/mock/site");
  localStorage.setItem("posto-work-dir:/mock/site", "/mock/site/apps/renamed");

  await expect(invoke("get_last_selection")).resolves.toEqual({
    root: "/mock/site",
    workDir: null,
  });
  await expect(invoke("get_work_dir", { root: "/mock/site" })).resolves.toBeNull();
  localStorage.removeItem("posto-last-root");
  localStorage.removeItem("posto-work-dir:/mock/site");
});
