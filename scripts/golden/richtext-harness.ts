// Runs scripted steps against the body editor exactly as BodyEditor.tsx
// configures it, and records what happened as JSON for crates/posto-richtext.
// Cases author positions in ProseMirror terms (UTF-16); every position that
// reaches a fixture is converted to UTF-8 bytes against the document it
// refers to (the document before the step for arguments, after it for
// results).
//
// Fixture: {"cases": [{name, mdx, doc, selection, steps: [step]}]}. The
// initial selection is installed without a transaction, so no
// appendTransaction plugin has run before the first step. Each step records
// {time, action, result, can?, canError?, error?, doc? (only when changed),
// selection, storedMarks, active, extra?}. Clock: Date.now() is `time`
// (1_000_000 + 10 ms per step; a typed string advances 10 ms per character
// after the first; a wait step advances by its own amount).
//
// Actions (positions are UTF-8 bytes; in command args a bare position is
// written {"pos": n}, and keys named pos/from/to/anchor/head hold positions):
//   {"command": name, "args": [...]}   can = editor.can()[name], result = editor.commands[name]
//   {"chain": [[name, args], ...]}     editor.chain().<name>(...)….run(); can via editor.can().chain()
//   {"key": "Mod-Shift-7"}             keydown through handleKeyDown props only; result = handled
//   {"type": "text"}                   per code point: handleTextInput, else tr.insertText(ch, from, to)
//                                      (caret/range in one textblock) or tr.insertText(ch) (other selections)
//   {"select": Sel}                    tr.setSelection
//   {"paste": {text?, html?, plain?}}  DOM paste event into ProseMirror's paste handler; plain = Shift held
//   {"copy": true} / {"cut": true}     DOM copy/cut event; extra = {text, html} put on the clipboard
//   {"undo": true} / {"redo": true}    editor.commands.undo() / redo()
//   {"wait": ms}                       only advances the clock
//   {"move": {source, pos, blockBoundary}}   bodyNodeMoveTransaction; result = whether one was made
//   {"insertMedia": {media, pos, blockBoundary}}  insertMediaAtLocation; extra.next = returned position
//   {"setSchemas": {...}}              componentSchemas.current = …, then tr.setMeta("mdxSchemas", true)
//   {"updateAttributes": {pos, attrs}} tr.setNodeMarkup(pos, undefined, {...attrs, ...new})
//   {"deleteNode": {pos}}              tr.delete(pos, pos + nodeSize)
//   {"emptyTransaction": true}         dispatches state.tr with no steps
// When an action throws, the step has "error" and result null.

import React from "react";
import { vi } from "vitest";
import { Editor, type JSONContent } from "@tiptap/core";
import StarterKit from "@tiptap/starter-kit";
import { Markdown } from "@tiptap/markdown";
import { Link } from "@mantine/tiptap";
import {
  AllSelection,
  EditorState,
  NodeSelection,
  Selection,
  TextSelection,
} from "@tiptap/pm/state";
import { GapCursor } from "@tiptap/pm/gapcursor";
import type { Node as PmNode } from "@tiptap/pm/model";

import {
  bodyNodeMoveTransaction,
  insertMediaAtLocation,
} from "../../packages/editor/src/components/BodyEditor";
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
import type { MarkdownMediaPick } from "../../packages/editor/src/markdownMedia";
import { pmToByte } from "./richtext-positions";

// The app's .tsx files compile with the classic JSX runtime here.
(globalThis as typeof globalThis & { React: typeof React }).React = React;

export const START_TIME = 1_000_000;
const STEP_GAP = 10;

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

export function createEditor(mdx: boolean, content: JSONContent): Editor {
  return new Editor({ extensions: editorExtensions(mdx), content });
}

/* --- Position references -------------------------------------------------- */

/** A ProseMirror position, fixed or computed from the document at the time
 * the step runs. */
export type PosRef = number | ((doc: PmNode) => number);

export function resolvePos(doc: PmNode, ref: PosRef): number {
  const pos = typeof ref === "number" ? ref : ref(doc);
  if (!Number.isInteger(pos) || pos < 0 || pos > doc.content.size) {
    throw new Error(`position ${pos} outside document of size ${doc.content.size}`);
  }
  return pos;
}

/** Start positions of every occurrence of `marker` within textblocks, where
 * inline atoms count as one U+FFFC character. */
function findText(doc: PmNode, marker: string): number[] {
  const found: number[] = [];
  doc.descendants((node, pos) => {
    if (!node.isTextblock) return true;
    let text = "";
    node.forEach((child) => {
      text += child.isText ? (child.text ?? "") : "￼";
    });
    let index = text.indexOf(marker);
    while (index !== -1) {
      found.push(pos + 1 + index);
      index = text.indexOf(marker, index + 1);
    }
    return false;
  });
  return found;
}

/** Position just before `marker` (its `occurrence`-th match), plus `offset`. */
export function at(marker: string, offset = 0, occurrence = 0): PosRef {
  if (marker === "") throw new Error("empty marker");
  return (doc) => {
    const found = findText(doc, marker)[occurrence];
    if (found === undefined) throw new Error(`marker ${JSON.stringify(marker)} not found`);
    return found + offset;
  };
}

/** Position just after `marker`. */
export function after(marker: string, occurrence = 0): PosRef {
  return at(marker, marker.length, occurrence);
}

function nthNode(doc: PmNode, type: string, index: number): { pos: number; node: PmNode } {
  let seen = 0;
  let result: { pos: number; node: PmNode } | null = null;
  doc.descendants((node, pos) => {
    if (result) return false;
    if (node.type.name === type) {
      if (seen === index) {
        result = { pos, node };
        return false;
      }
      seen++;
    }
    return true;
  });
  if (!result) throw new Error(`no ${type} #${index}`);
  return result;
}

/** Position before the `index`-th node of `type` (document order). */
export function before(type: string, index = 0): PosRef {
  return (doc) => nthNode(doc, type, index).pos;
}

/** Position at the start of the `index`-th `type` node's content. */
export function inside(type: string, index = 0): PosRef {
  return (doc) => nthNode(doc, type, index).pos + 1;
}

/** Position at the end of the `index`-th `type` node's content. */
export function insideEnd(type: string, index = 0): PosRef {
  return (doc) => {
    const { pos, node } = nthNode(doc, type, index);
    return pos + node.nodeSize - 1;
  };
}

/** Position just after the `index`-th node of `type`. */
export function past(type: string, index = 0): PosRef {
  return (doc) => {
    const { pos, node } = nthNode(doc, type, index);
    return pos + node.nodeSize;
  };
}

/** The position the previous insertMedia step returned. */
let lastMediaNext = 0;
export const NEXT: PosRef = () => lastMediaNext;

export const START: PosRef = 0;
export const END: PosRef = (doc) => doc.content.size;
/** First and last text cursor positions. */
export const TEXT_START: PosRef = (doc) => {
  const found = Selection.findFrom(doc.resolve(0), 1, true);
  if (!found) throw new Error("document has no text position");
  return found.from;
};
export const TEXT_END: PosRef = (doc) => {
  const found = Selection.findFrom(doc.resolve(doc.content.size), -1, true);
  if (!found) throw new Error("document has no text position");
  return found.to;
};

/* --- Selections ----------------------------------------------------------- */

export type SelDef =
  | { type: "text"; anchor: PosRef; head?: PosRef }
  | { type: "node"; anchor: PosRef }
  | { type: "all" }
  | { type: "gap"; anchor: PosRef };

export const cur = (anchor: PosRef): SelDef => ({ type: "text", anchor });
export const rng = (anchor: PosRef, head: PosRef): SelDef => ({ type: "text", anchor, head });
export const nsel = (anchor: PosRef): SelDef => ({ type: "node", anchor });
export const gap = (anchor: PosRef): SelDef => ({ type: "gap", anchor });
export const ALL: SelDef = { type: "all" };

function buildSelection(doc: PmNode, def: SelDef): Selection {
  switch (def.type) {
    case "text": {
      const anchor = resolvePos(doc, def.anchor);
      const head = def.head === undefined ? anchor : resolvePos(doc, def.head);
      return TextSelection.create(doc, anchor, head);
    }
    case "node":
      return NodeSelection.create(doc, resolvePos(doc, def.anchor));
    case "all":
      return new AllSelection(doc);
    case "gap":
      return new GapCursor(doc.resolve(resolvePos(doc, def.anchor)));
  }
}

type SelJson =
  | { type: "text"; anchor: number; head: number }
  | { type: "node"; anchor: number }
  | { type: "all" }
  | { type: "gap"; anchor: number };

function selectionJson(doc: PmNode, selection: Selection): SelJson {
  // Matched by JSON type rather than instanceof: @tiptap/extension-blockquote
  // 3.27 bundles its own copy of prosemirror-state, so its Backspace handler
  // creates TextSelections of a different class.
  const json = selection.toJSON() as { type: string };
  switch (json.type) {
    case "gapcursor":
      return { type: "gap", anchor: pmToByte(doc, selection.head) };
    case "all":
      return { type: "all" };
    case "node":
      return { type: "node", anchor: pmToByte(doc, selection.anchor) };
    case "text":
      return {
        type: "text",
        anchor: pmToByte(doc, selection.anchor),
        head: pmToByte(doc, selection.head),
      };
    default:
      throw new Error(`unexpected selection ${JSON.stringify(json)}`);
  }
}

/* --- Steps ---------------------------------------------------------------- */

/** Marks a command argument as a position: a bare one becomes `{"pos": n}`
 * in the fixture; inside an object it must sit under pos/from/to/anchor/head. */
export class PosArg {
  constructor(readonly ref: PosRef) {}
}
export const P = (ref: PosRef) => new PosArg(ref);

const POSITION_KEYS = new Set(["pos", "from", "to", "anchor", "head"]);

export type ActionDef =
  | { command: string; args?: unknown[] }
  | { chain: [string, unknown[]][] }
  | { key: string }
  | { type: string }
  | { select: SelDef }
  | { paste: { html?: string; text?: string; plain?: boolean } }
  | { copy: true }
  | { cut: true }
  | { undo: true }
  | { redo: true }
  | { wait: number }
  | { move: { source: PosRef; pos: PosRef; blockBoundary: boolean } }
  | { insertMedia: { media: MarkdownMediaPick; pos: PosRef; blockBoundary: boolean } }
  | { setSchemas: Record<string, ComponentBlockSchema> }
  | { updateAttributes: { pos: PosRef; attrs: Record<string, unknown> } }
  | { deleteNode: { pos: PosRef } }
  | { emptyTransaction: true };

export const cmd = (command: string, ...args: unknown[]): ActionDef => ({ command, args });
export const chain = (...links: [string, ...unknown[]][]): ActionDef => ({
  chain: links.map(([name, ...args]) => [name, args]),
});
export const key = (k: string): ActionDef => ({ key: k });
export const type = (text: string): ActionDef => ({ type: text });
export const select = (sel: SelDef): ActionDef => ({ select: sel });
export const pasteText = (text: string, plain = false): ActionDef => ({
  paste: plain ? { text, plain } : { text },
});
export const pasteHtml = (html: string, text?: string): ActionDef => ({
  paste: text === undefined ? { html } : { html, text },
});
export const copy: ActionDef = { copy: true };
export const cut: ActionDef = { cut: true };
export const undo: ActionDef = { undo: true };
export const redo: ActionDef = { redo: true };
export const wait = (ms: number): ActionDef => ({ wait: ms });
export const move = (source: PosRef, pos: PosRef, blockBoundary: boolean): ActionDef => ({
  move: { source, pos, blockBoundary },
});
export const insertMedia = (
  media: MarkdownMediaPick,
  pos: PosRef,
  blockBoundary: boolean,
): ActionDef => ({ insertMedia: { media, pos, blockBoundary } });
export const setSchemas = (schemas: Record<string, ComponentBlockSchema>): ActionDef => ({
  setSchemas: schemas,
});
export const updateAttributes = (pos: PosRef, attrs: Record<string, unknown>): ActionDef => ({
  updateAttributes: { pos, attrs },
});
export const deleteNode = (pos: PosRef): ActionDef => ({ deleteNode: { pos } });
export const emptyTransaction: ActionDef = { emptyTransaction: true };

export interface CaseDef {
  name: string;
  mdx?: boolean;
  /** A doc node, or a list of top-level blocks. */
  doc: JSONContent | JSONContent[];
  sel: SelDef;
  steps: ActionDef[];
}

/* --- Keyboard events ------------------------------------------------------ */

const NAMED_KEYS: Record<string, number> = {
  Enter: 13,
  Backspace: 8,
  Delete: 46,
  Tab: 9,
  Escape: 27,
  ArrowLeft: 37,
  ArrowUp: 38,
  ArrowRight: 39,
  ArrowDown: 40,
  Home: 36,
  End: 35,
  " ": 32,
};
const SHIFTED_DIGITS = ")!@#$%^&*(";
// What macOS produces for Option+digit and a few Option+letter keys (US layout).
const OPTION_DIGITS = "º¡™£¢∞§¶•ª";
const OPTION_LETTERS: Record<string, string> = { c: "ç", d: "∂", b: "∫", s: "ß", k: "˚" };

/** Builds the keydown event Safari on macOS would send for a ProseMirror
 * keymap name such as "Mod-Shift-7". */
function keyboardEvent(spec: string): KeyboardEvent {
  const parts = spec.split(/-(?!$)/);
  let base = parts[parts.length - 1];
  let meta = false;
  let ctrl = false;
  let alt = false;
  let shift = false;
  for (const mod of parts.slice(0, -1)) {
    if (mod === "Mod" || mod === "Meta" || mod === "Cmd") meta = true;
    else if (mod === "Ctrl") ctrl = true;
    else if (mod === "Alt") alt = true;
    else if (mod === "Shift") shift = true;
    else throw new Error(`unknown modifier ${mod} in ${spec}`);
  }
  if (base === "Space") base = " ";
  let keyCode: number;
  let keyValue = base;
  if (base in NAMED_KEYS) {
    keyCode = NAMED_KEYS[base];
  } else if (/^[a-z]$/i.test(base)) {
    keyCode = base.toUpperCase().charCodeAt(0);
    keyValue = shift ? base.toUpperCase() : base.toLowerCase();
    if (alt && OPTION_LETTERS[base.toLowerCase()]) keyValue = OPTION_LETTERS[base.toLowerCase()];
  } else if (/^[0-9]$/.test(base)) {
    keyCode = 48 + Number(base);
    if (shift) keyValue = SHIFTED_DIGITS[Number(base)];
    else if (alt) keyValue = OPTION_DIGITS[Number(base)];
  } else {
    throw new Error(`unsupported key ${spec}`);
  }
  const event = new KeyboardEvent("keydown", {
    key: keyValue,
    metaKey: meta,
    ctrlKey: ctrl,
    altKey: alt,
    shiftKey: shift,
    bubbles: true,
    cancelable: true,
  });
  Object.defineProperty(event, "keyCode", { value: keyCode });
  Object.defineProperty(event, "which", { value: keyCode });
  return event;
}

/* --- Clipboard events ----------------------------------------------------- */

class FakeClipboardData {
  private data = new Map<string, string>();
  get types(): string[] {
    return [...this.data.keys()];
  }
  getData(type: string): string {
    return this.data.get(type) ?? "";
  }
  setData(type: string, value: string): void {
    this.data.set(type, value);
  }
  clearData(): void {
    this.data.clear();
  }
}

function clipboardEvent(type: string, data: FakeClipboardData): Event {
  const event = new Event(type, { bubbles: true, cancelable: true });
  Object.defineProperty(event, "clipboardData", { value: data });
  return event;
}

/* --- Running -------------------------------------------------------------- */

function activeState(editor: Editor) {
  let heading: number | null = null;
  for (let level = 1; level <= 6; level++) {
    if (editor.isActive("heading", { level })) heading = level;
  }
  const href = editor.getAttributes("link").href;
  return {
    bold: editor.isActive("bold"),
    italic: editor.isActive("italic"),
    strike: editor.isActive("strike"),
    code: editor.isActive("code"),
    link: editor.isActive("link"),
    linkHref: typeof href === "string" ? href : null,
    paragraph: editor.isActive("paragraph"),
    heading,
    blockquote: editor.isActive("blockquote"),
    bulletList: editor.isActive("bulletList"),
    orderedList: editor.isActive("orderedList"),
    codeBlock: editor.isActive("codeBlock"),
  };
}

/** Resolves PosArgs in command arguments: one form for calling TipTap, one
 * (byte positions) for the fixture. */
function convertArgs(doc: PmNode, args: unknown[]): { call: unknown[]; fixture: unknown[] } {
  const convert = (value: unknown, keyName: string | null, top: boolean): [unknown, unknown] => {
    if (value instanceof PosArg) {
      const pos = resolvePos(doc, value.ref);
      const bytes = pmToByte(doc, pos);
      if (top) return [pos, { pos: bytes }];
      if (keyName !== null && POSITION_KEYS.has(keyName)) return [pos, bytes];
      throw new Error(`position argument under unexpected key ${keyName}`);
    }
    if (Array.isArray(value)) {
      const pairs = value.map((item) => convert(item, null, false));
      return [pairs.map((p) => p[0]), pairs.map((p) => p[1])];
    }
    if (value && typeof value === "object") {
      const call: Record<string, unknown> = {};
      const fixture: Record<string, unknown> = {};
      for (const [k, v] of Object.entries(value)) {
        if (typeof v === "number" && POSITION_KEYS.has(k)) {
          throw new Error(`raw number under position key ${k}: wrap it in P()`);
        }
        const [c, f] = convert(v, k, false);
        call[k] = c;
        fixture[k] = f;
      }
      return [call, fixture];
    }
    return [value, value];
  };
  const pairs = args.map((arg) => convert(arg, null, true));
  return { call: pairs.map((p) => p[0]), fixture: pairs.map((p) => p[1]) };
}

function selFixture(doc: PmNode, def: SelDef): SelJson {
  return selectionJson(doc, buildSelection(doc, def));
}

type Json = unknown;
type StepRecord = Record<string, Json>;

function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

function runChain(editor: Editor, links: [string, unknown[]][], can: boolean): boolean {
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  let builder: any = can ? editor.can().chain() : editor.chain();
  for (const [name, args] of links) {
    if (typeof builder[name] !== "function") throw new Error(`unknown command ${name}`);
    builder = builder[name](...args);
  }
  return builder.run();
}

/** Runs one action; returns the fields to merge into the step record. */
function runAction(editor: Editor, action: ActionDef, time: { now: number }): StepRecord {
  const view = editor.view;
  const before = editor.state.doc;
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  const commands = editor.commands as any;

  if ("command" in action) {
    const { call, fixture } = convertArgs(before, action.args ?? []);
    const record: StepRecord = { action: { command: action.command, args: fixture } };
    if (typeof commands[action.command] !== "function") {
      throw new Error(`unknown command ${action.command}`);
    }
    try {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      record.can = (editor.can() as any)[action.command](...call);
    } catch (error) {
      record.canError = errorMessage(error);
    }
    record.result = commands[action.command](...call);
    return record;
  }
  if ("chain" in action) {
    const calls = action.chain.map(([name, args]) => {
      const { call, fixture } = convertArgs(before, args);
      return { name, call, fixture };
    });
    const links: [string, unknown[]][] = calls.map((c) => [c.name, c.call]);
    const record: StepRecord = { action: { chain: calls.map((c) => [c.name, c.fixture]) } };
    try {
      record.can = runChain(editor, links, true);
    } catch (error) {
      record.canError = errorMessage(error);
    }
    record.result = runChain(editor, links, false);
    return record;
  }
  if ("key" in action) {
    const event = keyboardEvent(action.key);
    const handled = view.someProp("handleKeyDown", (f) => f(view, event)) === true;
    return { action: { key: action.key }, result: handled };
  }
  if ("type" in action) {
    let first = true;
    for (const ch of action.type) {
      if (!first) {
        time.now += STEP_GAP;
        vi.setSystemTime(time.now);
      }
      first = false;
      const selection = view.state.selection;
      const { from, to } = selection;
      // A caret or range inside one textblock types through the DOM (input
      // events → insertText over the range). Any other selection (node, gap
      // cursor, all, or a range across blocks) goes through ProseMirror's
      // keypress handler, which replaces the selection instead.
      const inText =
        (selection.toJSON() as { type: string }).type === "text" &&
        selection.$from.sameParent(selection.$to);
      const deflt = inText
        ? () => view.state.tr.insertText(ch, from, to)
        : () => view.state.tr.insertText(ch).scrollIntoView();
      const handled =
        view.someProp("handleTextInput", (f) => f(view, from, to, ch, deflt)) === true;
      if (!handled) view.dispatch(deflt());
    }
    return { action: { type: action.type }, result: null };
  }
  if ("select" in action) {
    const selection = buildSelection(before, action.select);
    view.dispatch(view.state.tr.setSelection(selection));
    return { action: { select: selectionJson(before, selection) }, result: null };
  }
  if ("paste" in action) {
    const data = new FakeClipboardData();
    if (action.paste.text !== undefined) data.setData("text/plain", action.paste.text);
    if (action.paste.html !== undefined) data.setData("text/html", action.paste.html);
    // ProseMirror treats a paste as plain when Shift was down at the last keydown.
    // eslint-disable-next-line @typescript-eslint/no-explicit-any
    const input = (view as any).input as { shiftKey: boolean; lastKeyCode: number | null };
    const savedShift = input.shiftKey;
    input.shiftKey = action.paste.plain === true;
    const event = clipboardEvent("paste", data);
    view.dom.dispatchEvent(event);
    input.shiftKey = savedShift;
    return { action: { paste: action.paste }, result: event.defaultPrevented };
  }
  if ("copy" in action || "cut" in action) {
    const isCut = "cut" in action;
    const data = new FakeClipboardData();
    const event = clipboardEvent(isCut ? "cut" : "copy", data);
    view.dom.dispatchEvent(event);
    return {
      action: isCut ? { cut: true } : { copy: true },
      result: event.defaultPrevented,
      extra: { text: data.getData("text/plain"), html: data.getData("text/html") },
    };
  }
  if ("undo" in action) return { action: { undo: true }, result: editor.commands.undo() };
  if ("redo" in action) return { action: { redo: true }, result: editor.commands.redo() };
  if ("wait" in action) return { action: { wait: action.wait }, result: null };
  if ("move" in action) {
    const source = resolvePos(before, action.move.source);
    const pos = resolvePos(before, action.move.pos);
    const tr = bodyNodeMoveTransaction(editor.state, source, {
      pos,
      blockBoundary: action.move.blockBoundary,
    });
    if (tr) view.dispatch(tr);
    return {
      action: {
        move: {
          source: pmToByte(before, source),
          pos: pmToByte(before, pos),
          blockBoundary: action.move.blockBoundary,
        },
      },
      result: tr !== null,
    };
  }
  if ("insertMedia" in action) {
    const pos = resolvePos(before, action.insertMedia.pos);
    const next = insertMediaAtLocation(editor, action.insertMedia.media, {
      pos,
      blockBoundary: action.insertMedia.blockBoundary,
    });
    lastMediaNext = next;
    const after = editor.state.doc;
    let nextBytes: number | null = null;
    let nextError: string | undefined;
    try {
      nextBytes = pmToByte(after, next);
    } catch (error) {
      nextError = errorMessage(error);
    }
    return {
      action: {
        insertMedia: {
          media: action.insertMedia.media,
          pos: pmToByte(before, pos),
          blockBoundary: action.insertMedia.blockBoundary,
        },
      },
      result: null,
      extra: nextError === undefined ? { next: nextBytes } : { next: null, nextError },
    };
  }
  if ("setSchemas" in action) {
    componentSchemas.current = action.setSchemas;
    view.dispatch(view.state.tr.setMeta("mdxSchemas", true));
    return { action: { setSchemas: action.setSchemas }, result: null };
  }
  if ("updateAttributes" in action) {
    const pos = resolvePos(before, action.updateAttributes.pos);
    const node = before.nodeAt(pos);
    if (!node) throw new Error(`no node at ${pos}`);
    view.dispatch(
      view.state.tr.setNodeMarkup(pos, undefined, {
        ...node.attrs,
        ...action.updateAttributes.attrs,
      }),
    );
    return {
      action: {
        updateAttributes: { pos: pmToByte(before, pos), attrs: action.updateAttributes.attrs },
      },
      result: null,
    };
  }
  if ("deleteNode" in action) {
    const pos = resolvePos(before, action.deleteNode.pos);
    const node = before.nodeAt(pos);
    if (!node) throw new Error(`no node at ${pos}`);
    view.dispatch(view.state.tr.delete(pos, pos + node.nodeSize));
    return { action: { deleteNode: { pos: pmToByte(before, pos) } }, result: null };
  }
  if ("emptyTransaction" in action) {
    view.dispatch(view.state.tr);
    return { action: { emptyTransaction: true }, result: null };
  }
  throw new Error(`unknown action ${JSON.stringify(action)}`);
}

/** Serializable description of an action before it runs, used when the
 * action itself throws before producing its own record. */
function describeAction(doc: PmNode, action: ActionDef): Json {
  try {
    if ("command" in action)
      return { command: action.command, args: convertArgs(doc, action.args ?? []).fixture };
    if ("select" in action) return { select: selFixture(doc, action.select) };
    return JSON.parse(JSON.stringify(action));
  } catch {
    return JSON.parse(JSON.stringify(action));
  }
}

export interface CaseRecord {
  name: string;
  mdx: boolean;
  doc: Json;
  selection: SelJson;
  steps: StepRecord[];
}

export function runCase(def: CaseDef): CaseRecord {
  const mdx = def.mdx ?? false;
  const content: JSONContent = Array.isArray(def.doc) ? { type: "doc", content: def.doc } : def.doc;
  // Schemas are module state in MdxNodes; every case starts without any.
  componentSchemas.current = {};
  const time = { now: START_TIME };
  vi.setSystemTime(time.now);
  const editor = createEditor(mdx, content);
  const warn = console.warn;
  console.warn = (...args: unknown[]) => warn(`[${def.name}]`, ...args);
  try {
    // TipTap silently falls back to an empty document on invalid content;
    // a case must start from exactly the document it describes.
    editor.schema.nodeFromJSON(content).check();
    // Install the initial selection without a transaction, so no
    // appendTransaction plugin (trailing node, slot sync, …) runs before the
    // first scripted step, as in a freshly created editor.
    const initialDoc = editor.state.doc;
    const selection = buildSelection(initialDoc, def.sel);
    editor.view.updateState(
      EditorState.create({ doc: initialDoc, selection, plugins: editor.state.plugins }),
    );
    const record: CaseRecord = {
      name: def.name,
      mdx,
      doc: editor.getJSON(),
      selection: selectionJson(initialDoc, editor.state.selection),
      steps: [],
    };
    let previousDoc = initialDoc;
    for (const action of def.steps) {
      time.now += "wait" in action ? action.wait : STEP_GAP;
      vi.setSystemTime(time.now);
      const startTime = time.now;
      let fields: StepRecord;
      try {
        fields = runAction(editor, action, time);
      } catch (error) {
        fields = {
          action: describeAction(editor.state.doc, action),
          result: null,
          error: errorMessage(error),
        };
      }
      const state = editor.state;
      const step: StepRecord = { time: startTime, action: fields.action, result: fields.result };
      if ("can" in fields) step.can = fields.can;
      if ("canError" in fields) step.canError = fields.canError;
      if ("error" in fields) step.error = fields.error;
      if (!state.doc.eq(previousDoc)) step.doc = state.doc.toJSON();
      previousDoc = state.doc;
      step.selection = selectionJson(state.doc, state.selection);
      step.storedMarks = state.storedMarks ? state.storedMarks.map((m) => m.toJSON()) : null;
      step.active = activeState(editor);
      if ("extra" in fields) step.extra = fields.extra;
      record.steps.push(step);
    }
    return record;
  } catch (error) {
    throw new Error(`case ${JSON.stringify(def.name)}: ${errorMessage(error)}`, { cause: error });
  } finally {
    console.warn = warn;
    editor.destroy();
  }
}
