/**
 * The Prettier that formats what's saved. It's a script of its own, for an engine of its
 * own: a long page takes a while, and typing doesn't wait for that. Rust asks for it, with
 * the options of the site (`crates/posto-backend/src/format/host.rs`).
 */
import type { Options, Plugin } from "prettier";
import { format } from "prettier/standalone";
import * as babel from "prettier/plugins/babel";
import * as estree from "prettier/plugins/estree";
import * as glimmer from "prettier/plugins/glimmer";
import * as graphql from "prettier/plugins/graphql";
import * as html from "prettier/plugins/html";
import * as markdown from "prettier/plugins/markdown";
import * as postcss from "prettier/plugins/postcss";
import * as typescript from "prettier/plugins/typescript";
import * as yaml from "prettier/plugins/yaml";

/** What Rust asks for. */
export interface FormatRequest {
  id: number;
  path: string;
  text: string;
  options: Options;
}

/** The arguments of the command `answer_formatter`. */
export interface FormatAnswer {
  id: number;
  text: string | null;
  error: string | null;
}

// All that a page can have code of.
const plugins: Plugin[] = [
  babel,
  // It has no types.
  estree as Plugin,
  glimmer,
  graphql,
  html,
  markdown,
  postcss,
  typescript,
  yaml,
];

export async function answer({ id, path, text, options }: FormatRequest): Promise<FormatAnswer> {
  try {
    const formatted = await format(text, { ...options, filepath: path, plugins });
    return { id, text: formatted, error: null };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return { id, text: null, error: message.split("\n", 1)[0] ?? "" };
  }
}

declare global {
  // oxlint-disable-next-line no-var -- called by Swift
  var postoFormat: ((request: string, done: (answer: string) => void) => void) | undefined;
}

globalThis.postoFormat = (request, done) => {
  void answer(JSON.parse(request) as FormatRequest).then((given) => done(JSON.stringify(given)));
};
