// Golden fixtures for the body editor port (crates/posto-richtext).
//
// Runs the real TipTap editor, configured exactly as
// packages/editor/src/components/BodyEditor.tsx configures it, in jsdom with a
// Mac platform and a fake clock, applies scripted steps, and records the
// outcome of every step. Writes crates/posto-richtext/tests/golden/editor-*.json.
//
// Regenerate from the repo root:
//
//   packages/editor/node_modules/.bin/vitest run --config scripts/golden/richtext.vitest.config.ts
//
// The fixture format, the action vocabulary and the position convention
// (UTF-8 byte positions) are described in richtext-harness.ts and in the
// header of each case file.

import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, expect, test, vi } from "vitest";
import type { Schema } from "@tiptap/pm/model";

import { createEditor, runCase, type CaseDef, type CaseRecord } from "./richtext-harness";
import { activeCases } from "./richtext-cases-active";
import { blockCases } from "./richtext-cases-blocks";
import { clipboardCases } from "./richtext-cases-clipboard";
import { commandCases } from "./richtext-cases-commands";
import { historyCases } from "./richtext-cases-history";
import { inputRuleCases } from "./richtext-cases-input-rules";
import { insertMoveCases } from "./richtext-cases-insert-move";
import { backspaceCases, deleteCases, enterCases, otherKeyCases } from "./richtext-cases-keys";
import { listCases } from "./richtext-cases-lists";
import { markCases } from "./richtext-cases-marks";
import { normalizerCases } from "./richtext-cases-normalizers";
import { pasteCases } from "./richtext-cases-paste";

const here = dirname(fileURLToPath(import.meta.url));
const outDir = join(here, "..", "..", "crates", "posto-richtext", "tests", "golden");

const topics: Record<string, CaseDef[]> = {
  active: activeCases,
  blocks: blockCases,
  clipboard: clipboardCases,
  commands: commandCases,
  history: historyCases,
  "input-rules": inputRuleCases,
  "insert-move": insertMoveCases,
  "keys-enter": enterCases,
  "keys-backspace": backspaceCases,
  "keys-delete": deleteCases,
  "keys-other": otherKeyCases,
  lists: listCases,
  marks: markCases,
  normalizers: normalizerCases,
  paste: pasteCases,
};

beforeAll(() => {
  vi.useFakeTimers({ toFake: ["Date"] });
});
afterAll(() => {
  vi.useRealTimers();
});

/** One case per line group: the case header, then one line per step. Keeps
 * diffs readable without the bulk of fully indented JSON. */
function formatCases(cases: CaseRecord[]): string {
  const blocks = cases.map((c) => {
    const { steps, ...head } = c;
    const headJson = JSON.stringify(head);
    const stepLines = steps.map((s) => "    " + JSON.stringify(s));
    return `  ${headJson.slice(0, -1)},"steps":[\n${stepLines.join(",\n")}\n  ]}`;
  });
  return `{"cases":[\n${blocks.join(",\n")}\n]}\n`;
}

function schemaJson(schema: Schema) {
  const attrs = (spec: Record<string, { default?: unknown }> | undefined) =>
    Object.fromEntries(
      Object.entries(spec ?? {}).map(([name, attr]) => [
        name,
        "default" in attr ? { default: attr.default ?? null } : { required: true },
      ]),
    );
  return {
    topNode: schema.topNodeType.name,
    nodes: Object.values(schema.nodes).map((type) => {
      const spec = type.spec;
      return {
        name: type.name,
        content: spec.content ?? "",
        group: spec.group ?? null,
        marks: spec.marks ?? null,
        inline: type.isInline,
        atom: type.isAtom,
        leaf: type.isLeaf,
        textblock: type.isTextblock,
        isolating: spec.isolating ?? false,
        defining: spec.defining ?? false,
        definingAsContext: spec.definingAsContext ?? null,
        definingForContent: spec.definingForContent ?? null,
        selectable: spec.selectable ?? true,
        draggable: spec.draggable ?? false,
        code: spec.code ?? false,
        whitespace: type.whitespace,
        attrs: attrs(spec.attrs as Record<string, { default?: unknown }>),
        contentMatch: {
          defaultType: type.contentMatch.defaultType?.name ?? null,
          firstTypes: Array.from(
            { length: type.contentMatch.edgeCount },
            (_, i) => type.contentMatch.edge(i).type.name,
          ),
          validEnd: type.contentMatch.validEnd,
        },
      };
    }),
    marks: Object.values(schema.marks).map((type) => {
      const spec = type.spec;
      return {
        name: type.name,
        inclusive: spec.inclusive ?? true,
        excludes: spec.excludes ?? null,
        // ProseMirror's resolved exclusion set (a mark always excludes itself
        // unless `excludes` says otherwise).
        excludedTypes: Object.values(schema.marks)
          .filter((other) => type.excludes(other))
          .map((other) => other.name),
        spanning: spec.spanning ?? true,
        code: spec.code ?? false,
        attrs: attrs(spec.attrs as Record<string, { default?: unknown }>),
      };
    }),
  };
}

function editorInfo(mdx: boolean) {
  const editor = createEditor(mdx, { type: "doc", content: [{ type: "paragraph" }] });
  const info = {
    extensions: editor.extensionManager.extensions.map((extension) => ({
      name: extension.name,
      type: extension.type,
      priority: extension.config.priority ?? 100,
    })),
    // Plugin keys carry a global counter suffix ("history$", "autolink$12",
    // "plugin$345"); keep only the name so reruns stay byte-identical.
    plugins: editor.state.plugins.map((plugin) =>
      (plugin as unknown as { key: string }).key.replace(/\$\d*$/, ""),
    ),
    schema: schemaJson(editor.schema),
  };
  editor.destroy();
  return info;
}

test("writes the editor golden fixtures", () => {
  mkdirSync(outDir, { recursive: true });
  const names = new Set<string>();
  let total = 0;
  for (const [topic, cases] of Object.entries(topics)) {
    const records = cases.map((c) => {
      expect(names.has(c.name), `duplicate case name ${c.name}`).toBe(false);
      names.add(c.name);
      return runCase(c);
    });
    total += records.length;
    const text = formatCases(records);
    writeFileSync(join(outDir, `editor-${topic}.json`), text);
    console.log(`editor-${topic}.json: ${records.length} cases, ${text.length} bytes`);
  }
  writeFileSync(
    join(outDir, "editor-schema.json"),
    JSON.stringify({ md: editorInfo(false), mdx: editorInfo(true) }, null, 1) + "\n",
  );
  console.log(`total: ${total} cases`);
});
