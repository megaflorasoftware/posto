// Block-type commands and their shortcuts in many containers.

import { contexts } from "./richtext-contexts";
import { bimg, bq, code, comp, h, hBlock, hr, img, item, ol, p, slot, ul } from "./richtext-docs";
import {
  ALL,
  after,
  at,
  before,
  cmd,
  cur,
  key,
  nsel,
  rng,
  type,
  type CaseDef,
} from "./richtext-harness";

const where = [
  ["paragraph", "after emoji"],
  ["nested bullets", "two middle"],
  ["blockquote", "middle"],
  ["code block", "line end"],
  ["slot", "slot middle"],
] as const;

function inContexts(name: string, ...steps: CaseDef["steps"]): CaseDef[] {
  return where.map(([contextName, label]) => {
    const context = contexts.find((c) => c.name === contextName)!;
    return {
      name: `${name} in ${contextName}`,
      mdx: context.mdx,
      doc: context.doc,
      sel: cur(context.positions[label]),
      steps,
    };
  });
}

export const blockCases: CaseDef[] = [
  ...[1, 2, 3, 4, 5, 6].map((level): CaseDef => ({
    name: `toggleHeading ${level} twice`,
    doc: [p("Título 中 👍🏽"), p("next")],
    sel: cur(after("Tít")),
    steps: [cmd("toggleHeading", { level }), cmd("toggleHeading", { level })],
  })),
  ...[0, 1, 2, 3, 4, 5, 6].map((level): CaseDef => ({
    name: `Mod-Alt-${level} shortcut`,
    doc: [h(4, "start ü"), p("x")],
    sel: cur(after("start")),
    steps: [key(`Mod-Alt-${level}`)],
  })),
  ...inContexts("toggleHeading 2", cmd("toggleHeading", { level: 2 })),
  ...inContexts("toggleBlockquote", cmd("toggleBlockquote"), cmd("toggleBlockquote")),
  ...inContexts("toggleCodeBlock", cmd("toggleCodeBlock")),
  ...inContexts("setHorizontalRule", cmd("setHorizontalRule")),
  ...inContexts("setHardBreak", cmd("setHardBreak")),
  ...inContexts("clearNodes", cmd("clearNodes")),
  ...inContexts("setParagraph", cmd("setParagraph")),
  {
    name: "toggleHeading changes level of existing heading",
    doc: [h(2, "Level two")],
    sel: cur(after("Level")),
    steps: [cmd("toggleHeading", { level: 3 })],
  },
  {
    name: "toggleHeading across paragraphs and list",
    doc: [p("one é"), p("two"), ul(item("three"))],
    sel: rng(at("one"), after("three")),
    steps: [cmd("toggleHeading", { level: 1 })],
  },
  {
    name: "toggleBlockquote across paragraphs",
    doc: [p("one"), p("two 中"), p("three")],
    sel: rng(after("on"), after("tw")),
    steps: [cmd("toggleBlockquote"), key("Mod-Shift-b")],
  },
  {
    name: "toggleBlockquote over list",
    doc: [ul(item("a"), item("b é"))],
    sel: rng(at("a"), after("é")),
    steps: [cmd("toggleBlockquote")],
  },
  {
    name: "toggleCodeBlock across paragraphs with marks",
    doc: [p("first é"), p("second 👍")],
    sel: rng(at("first"), after("👍")),
    steps: [cmd("toggleCodeBlock"), cmd("toggleCodeBlock")],
  },
  {
    name: "toggleCodeBlock with language",
    doc: [p("print(1)")],
    sel: cur(at("print")),
    steps: [cmd("toggleCodeBlock", { language: "python" }), key("Mod-Alt-c")],
  },
  {
    name: "setCodeBlock on heading",
    doc: [h(1, "Head 中")],
    sel: cur(at("Head")),
    steps: [cmd("setCodeBlock")],
  },
  {
    name: "setHorizontalRule replaces selection",
    doc: [p("keep this ü away")],
    sel: rng(at("this"), after("ü")),
    steps: [cmd("setHorizontalRule")],
  },
  {
    name: "setHorizontalRule at end of last paragraph",
    doc: [p("end é")],
    sel: cur(after("é")),
    steps: [cmd("setHorizontalRule"), type("x")],
  },
  {
    name: "setHorizontalRule at start of first paragraph",
    doc: [p("start")],
    sel: cur(at("start")),
    steps: [cmd("setHorizontalRule")],
  },
  {
    name: "setHorizontalRule with node selection on image",
    doc: [p("a"), bimg("/a.jpg", "a"), p("b")],
    sel: nsel(before("blockImage")),
    steps: [cmd("setHorizontalRule")],
  },
  {
    name: "setHardBreak over range keeps marks",
    doc: [p("one two three")],
    sel: rng(after("one"), at("three")),
    steps: [cmd("setHardBreak"), key("Shift-Enter"), key("Mod-Enter")],
  },
  {
    name: "clearNodes over mixed blocks",
    doc: [h(1, "Head"), bq(p("quote")), ul(item("li 中")), code("code")],
    sel: ALL,
    steps: [cmd("clearNodes")],
  },
  {
    name: "clearNodes in nested list item",
    doc: [ul(item("a", ol(null, item("b é"))))],
    sel: cur(after("b")),
    steps: [cmd("clearNodes")],
  },
  {
    name: "setParagraph across heading and code",
    doc: [h(2, "H"), code("c"), p("p")],
    sel: rng(at("H"), after("p")),
    steps: [cmd("setParagraph")],
  },
  {
    name: "toggleBlockquote around component",
    mdx: true,
    doc: [p("a"), comp("Card", [slot(null, p("in"))]), p("b")],
    sel: rng(at("a"), after("b")),
    steps: [cmd("toggleBlockquote")],
  },
  {
    name: "toggleCodeBlock with node selection on html block",
    doc: [p("a"), hBlock("<div>x</div>")],
    sel: nsel(before("htmlBlock")),
    steps: [cmd("toggleCodeBlock"), cmd("toggleHeading", { level: 1 })],
  },
  {
    name: "toggleHeading over inline image paragraph",
    doc: [p("a ", img("/i.png", "i"), " b")],
    sel: cur(at("a")),
    steps: [cmd("toggleHeading", { level: 2 })],
  },
  {
    name: "wrapIn and lift blockquote",
    doc: [p("a"), p("b")],
    sel: cur(at("b")),
    steps: [cmd("wrapIn", "blockquote"), cmd("lift", "blockquote")],
  },
  {
    name: "setNode heading in blockquote and toggleNode back",
    doc: [bq(p("x é"))],
    sel: cur(at("x")),
    steps: [
      cmd("setNode", "heading", { level: 5 }),
      cmd("toggleNode", "heading", "paragraph", { level: 5 }),
    ],
  },
  {
    name: "unsetBlockquote nested",
    doc: [bq(bq(p("deep")))],
    sel: cur(at("deep")),
    steps: [cmd("unsetBlockquote"), cmd("unsetBlockquote"), cmd("unsetBlockquote")],
  },
  {
    name: "hr between rule blocks",
    doc: [hr(), p("x")],
    sel: cur(at("x")),
    steps: [cmd("setHorizontalRule"), cmd("setHorizontalRule")],
  },
];
