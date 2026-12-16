// Shared code for the markdown parse/serialize golden generator
// (richtext-md.test.ts, richtext-mdx.test.ts, richtext-site*.test.ts).
//
// Builds the body editor exactly as packages/editor/src/components/BodyEditor.tsx
// does (same extension objects, same order, `contentType: "markdown"`), feeds
// it a file body, and records what TipTap parses and serializes. The corpus
// lives in richtext-corpus.ts; README.md here has the commands.
//
// @tiptap/markdown registers every editor's tokenizers on the global `marked`
// singleton, so tokenizers accumulate across editors in one module context.
// The app has one context for all files; here each mode gets its own test
// file (and so its own module registry), and a file only ever creates editors
// of its own mode. The fixtures therefore show each mode as it behaves when
// it is the first kind of file opened. In the app, once an .mdx file has been
// open, .md editors also run the MDX tokenizers (with no node to parse their
// tokens into), so leading imports and `{…}` text vanish from .md files.

import React from "react";
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { vi } from "vitest";
import { Editor, type JSONContent } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { Markdown } from "@tiptap/markdown";
import { Link } from "@mantine/tiptap";

import {
  EditableBlockImage,
  EditableImage,
} from "../../packages/editor/src/components/EditableImage";
import { htmlNodes } from "../../packages/editor/src/components/HtmlNodes";
import {
  componentSchemas,
  mdxNodes,
  type ComponentBlockSchema,
} from "../../packages/editor/src/components/MdxNodes";
import { importInfo, splitLeadingImports } from "../../packages/core/src/mdx/mdx";
import { parseFile } from "../../packages/core/src/pagescms/frontmatter";

// The app's .tsx files compile with the classic JSX runtime here.
(globalThis as typeof globalThis & { React: typeof React }).React = React;

export type Mode = "md" | "mdx";

/** The part of a component schema the editor's markdown pipeline reads. */
export interface SlotSchema {
  slots: string[];
  hasDefaultSlot: boolean;
}

export interface CorpusCase {
  name: string;
  input: string;
  /** Modes to run in; both when omitted. */
  modes?: Mode[];
  /** MDX only: component schemas installed after creation (see `afterSchemas`). */
  schemas?: Record<string, SlotSchema>;
}

export interface Snapshot {
  doc: JSONContent;
  markdown: string;
  composed: string;
}

export interface GoldenRecord {
  name: string;
  mode: Mode;
  input: string;
  body: string;
  imports: string[];
  doc?: JSONContent;
  markdown?: string;
  composed?: string;
  afterTransaction?: Snapshot;
  schemas?: Record<string, SlotSchema>;
  afterSchemas?: Snapshot;
  /** MDX documents with component cards: after every card's `raw` source is
   * dropped, as the first edit inside a card does, so cards serialize from
   * their props and slots. */
  afterRawCleared?: Snapshot;
  /** Message of the exception thrown while creating or updating the editor. */
  error?: string;
  /** Which step threw. */
  errorPhase?: "create" | "transaction" | "schemas" | "rawCleared";
  /** Set when `doc.check()` rejects the parsed document. */
  checkError?: string;
  /** console.error / console.warn output produced by the case. */
  console?: string[];
}

/* --- Editor construction ------------------------------------------------- */

export function editorExtensions(mdx: boolean) {
  // Same objects, same order as BodyEditor.tsx.
  return [
    StarterKit.configure({ link: false, underline: false }),
    Link,
    Markdown,
    EditableBlockImage,
    EditableImage,
    ...htmlNodes,
    ...(mdx ? mdxNodes : []),
  ];
}

export function createBodyEditor(mode: Mode, body: string): Editor {
  return new Editor({
    extensions: editorExtensions(mode === "mdx"),
    content: body,
    contentType: "markdown",
  });
}

/* --- Managed imports (BodyEditor's composeMarkdown) ---------------------- */

interface ManagedImport {
  statement: string;
  names: string[];
  pinned: boolean;
}

/** BodyEditor's `bodyComponentNames`. */
function bodyComponentNames(markdown: string): Set<string> {
  return new Set([...markdown.matchAll(/<([A-Z][\w.]*)[\s/>]/g)].map((m) => m[1].split(".")[0]));
}

/** BodyEditor's `toManagedImports`. */
function toManagedImports(statements: string[], body: string): ManagedImport[] {
  const used = bodyComponentNames(body);
  return statements.map((statement) => {
    const { names } = importInfo(statement);
    return { statement, names, pinned: !names.some((name) => used.has(name)) };
  });
}

/** BodyEditor's `composeMarkdown`, with `importsRef.current` passed in. The
 * list is stateful in the app (pins drop once an import is used), so callers
 * thread one list through the emissions of a session. */
function composeMarkdown(mode: Mode, state: { imports: ManagedImport[] }, body: string): string {
  if (mode !== "mdx") return body;
  const used = bodyComponentNames(body);
  const kept = state.imports.filter((imp) => {
    if (imp.names.length === 0) return true;
    if (imp.names.some((name) => used.has(name))) {
      imp.pinned = false;
      return true;
    }
    return imp.pinned;
  });
  state.imports = kept;
  if (kept.length === 0) return body;
  return kept.map((imp) => imp.statement).join("\n") + "\n\n" + body;
}

/* --- Recording ------------------------------------------------------------ */

function message(error: unknown): string {
  return error instanceof Error ? `${error.name}: ${error.message}` : String(error);
}

function toSchemas(schemas: Record<string, SlotSchema>): Record<string, ComponentBlockSchema> {
  return Object.fromEntries(
    Object.entries(schemas).map(([name, s]) => [
      name,
      { fields: [], slots: [...s.slots], hasDefaultSlot: s.hasDefaultSlot },
    ]),
  );
}

/**
 * Runs one file body through a fresh editor and records:
 * - `doc`/`markdown`: right after creation;
 * - `composed`: what composeMarkdown would emit for that markdown, from a fresh
 *   managed-import list (the app never emits before the first update);
 * - `afterTransaction`: after one empty transaction, so appendTransaction
 *   hooks run (the app emits on the first such update); its `composed`
 *   starts the app's managed-import list for this file;
 * - `afterSchemas` (cases with `schemas`): after installing the schemas and
 *   dispatching the `mdxSchemas` poke, continuing the same import list;
 * - `afterRawCleared` (MDX documents with cards): after one transaction that
 *   sets every card's `raw` to null the way MdxRawInvalidate does, so the
 *   structured serializer runs; continues the same import list.
 */
export function recordCase(c: CorpusCase, mode: Mode): GoldenRecord {
  const split = mode === "mdx" ? splitLeadingImports(c.input) : { imports: [], body: c.input };
  const record: GoldenRecord = {
    name: c.name,
    mode,
    input: c.input,
    body: split.body,
    imports: split.imports,
  };
  const logs: string[] = [];
  const capture =
    (kind: string) =>
    (...args: unknown[]) => {
      logs.push(
        `${kind}: ${args.map((a) => (a instanceof Error ? message(a) : String(a))).join(" ")}`,
      );
    };
  const errorSpy = vi.spyOn(console, "error").mockImplementation(capture("error"));
  const warnSpy = vi.spyOn(console, "warn").mockImplementation(capture("warn"));
  componentSchemas.current = {};
  let editor: Editor | null = null;
  let phase: NonNullable<GoldenRecord["errorPhase"]> = "create";
  try {
    editor = createBodyEditor(mode, split.body);
    const snap = (state: { imports: ManagedImport[] }): Snapshot => {
      const markdown = editor!.getMarkdown();
      return { doc: editor!.getJSON(), markdown, composed: composeMarkdown(mode, state, markdown) };
    };
    const initial = snap({ imports: toManagedImports(split.imports, split.body) });
    record.doc = initial.doc;
    record.markdown = initial.markdown;
    record.composed = initial.composed;
    try {
      editor.state.doc.check();
    } catch (error) {
      record.checkError = message(error);
    }

    const session = { imports: toManagedImports(split.imports, split.body) };
    phase = "transaction";
    editor.view.dispatch(editor.state.tr.setMeta("golden", true));
    record.afterTransaction = snap(session);

    if (c.schemas && mode === "mdx") {
      record.schemas = c.schemas;
      phase = "schemas";
      componentSchemas.current = toSchemas(c.schemas);
      editor.view.dispatch(editor.state.tr.setMeta("mdxSchemas", true));
      record.afterSchemas = snap(session);
    }

    if (mode === "mdx") {
      phase = "rawCleared";
      const tr = editor.state.tr;
      editor.state.doc.descendants((node, pos) => {
        if (node.type.name === "mdxComponent" && typeof node.attrs.raw === "string") {
          tr.setNodeAttribute(pos, "raw", null);
        }
        return true;
      });
      if (tr.docChanged) {
        editor.view.dispatch(tr.setMeta("mdxRawInvalidate", true));
        record.afterRawCleared = snap(session);
      }
    }
  } catch (error) {
    record.error = message(error);
    record.errorPhase = phase;
  } finally {
    try {
      editor?.destroy();
    } catch {
      // A failed destroy says nothing about markdown handling.
    }
    componentSchemas.current = {};
    errorSpy.mockRestore();
    warnSpy.mockRestore();
  }
  if (logs.length > 0) record.console = logs;
  return record;
}

/** Writes an array as JSON with one record per line, which keeps fixture
 * diffs readable without the size of pretty-printing. */
export function writeRecords(path: string, records: unknown[]) {
  mkdirSync(dirname(path), { recursive: true });
  const lines = records.map((record) => JSON.stringify(record));
  writeFileSync(path, lines.length === 0 ? "[]\n" : `[\n${lines.join(",\n")}\n]\n`);
}

/* --- Site check ----------------------------------------------------------- */

const skippedDirs = new Set(["node_modules", "dist", ".astro", ".git"]);

/** Content files under `root` in the given mode, sorted, as paths relative
 * to `root`. FormEditor treats .md and .markdown as plain markdown and .mdx
 * as MDX. */
export function siteFiles(root: string, mode: Mode): string[] {
  const pattern = mode === "mdx" ? /\.mdx$/i : /\.(md|markdown)$/i;
  const found: string[] = [];
  const walk = (dir: string) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.isDirectory()) {
        if (!skippedDirs.has(entry.name)) walk(join(dir, entry.name));
      } else if (entry.isFile() && pattern.test(entry.name)) {
        found.push(relative(root, join(dir, entry.name)));
      }
    }
  };
  walk(root);
  return found.sort();
}

/** The body FormEditor hands BodyEditor: parseFile's body without the one
 * line break that separates it from the frontmatter. */
export function editorBody(content: string): string {
  const { body } = parseFile(content);
  const prefix = body.match(/^\r?\n/)?.[0] ?? "";
  return body.slice(prefix.length);
}

/** Where the site check writes one mode's records; richtext-site.global.ts
 * merges the parts into `POSTO_GOLDEN_SITE_OUT` once every file has run. */
export function sitePartPath(out: string, mode: Mode): string {
  return `${out}.${mode}.part.json`;
}

export function recordSite(mode: Mode) {
  const root = process.env.POSTO_GOLDEN_SITE!;
  const out = process.env.POSTO_GOLDEN_SITE_OUT;
  if (!out) throw new Error("POSTO_GOLDEN_SITE_OUT must name the output file");
  const records = siteFiles(root, mode).map((path) =>
    recordCase({ name: path, input: editorBody(readFileSync(join(root, path), "utf8")) }, mode),
  );
  writeRecords(sitePartPath(out, mode), records);
  return records;
}
