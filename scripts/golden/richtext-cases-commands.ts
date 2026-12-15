// The lower-level commands the keymaps are built from, called directly.

import { contexts } from "./richtext-contexts";
import { bimg, bq, code, comp, h, hBlock, hr, img, item, p, slot, ul } from "./richtext-docs";
import {
  ALL,
  P,
  after,
  at,
  before,
  cmd,
  cur,
  gap,
  inside,
  nsel,
  past,
  rng,
  type CaseDef,
} from "./richtext-harness";

/** Shared-context positions each command is called at. */
const commandPositions: Record<string, [string, string][]> = {
  joinBackward: [
    ["paragraph", "second start"],
    ["heading", "start"],
    ["nested bullets", "two start"],
    ["blockquote", "start"],
    ["slot", "footer start"],
    ["block atoms", "mid start"],
    ["empty paragraphs", "third empty"],
  ],
  joinForward: [
    ["paragraph", "end"],
    ["nested bullets", "one end"],
    ["blockquote", "end"],
    ["slot", "slot end"],
    ["block atoms", "mid end"],
  ],
  selectNodeBackward: [
    ["inline atoms", "after image"],
    ["block atoms", "mid start"],
    ["slot", "after start"],
    ["paragraph", "second start"],
  ],
  selectNodeForward: [
    ["block atoms", "mid end"],
    ["slot", "before end"],
    ["inline atoms", "before html"],
  ],
  newlineInCode: [
    ["code block", "line end"],
    ["paragraph", "end"],
  ],
  exitCode: [
    ["code block", "line end"],
    ["code block at end", "end"],
    ["paragraph", "end"],
  ],
  createParagraphNear: [
    ["paragraph", "end"],
    ["code block", "line end"],
  ],
  liftEmptyBlock: [
    ["empty paragraphs", "third empty"],
    ["list with empty item", "empty"],
    ["empty slot", "inside"],
    ["nested bullets", "two start"],
  ],
  splitBlock: [
    ["paragraph", "after emoji"],
    ["heading", "end"],
    ["nested bullets", "two middle"],
    ["code block", "line end"],
    ["slot", "slot middle"],
    ["marks", "bold inside"],
    ["inline atoms", "after image"],
  ],
  deleteSelection: [["paragraph", "end"]],
};

function commandMatrix(): CaseDef[] {
  const cases: CaseDef[] = [];
  for (const [command, picks] of Object.entries(commandPositions)) {
    for (const [contextName, label] of picks) {
      const context = contexts.find((c) => c.name === contextName);
      const pos = context?.positions[label];
      if (!context || pos === undefined) throw new Error(`no ${contextName} / ${label}`);
      cases.push({
        name: `${command} in ${contextName} at ${label}`,
        mdx: context.mdx,
        doc: context.doc,
        sel: cur(pos),
        steps: [cmd(command)],
      });
    }
  }
  return cases;
}

export const commandCases: CaseDef[] = [
  ...commandMatrix(),
  {
    name: "deleteSelection across slot sections",
    mdx: true,
    doc: [comp("Card", [slot(null, p("main é")), slot("aside", p("side"))])],
    sel: rng(after("ma"), after("si")),
    steps: [cmd("deleteSelection")],
  },
  {
    name: "deleteSelection of node selection component",
    mdx: true,
    doc: [p("a"), comp("Card", [slot(null, p("x"))]), p("b")],
    sel: nsel(before("mdxComponent")),
    steps: [cmd("deleteSelection")],
  },
  {
    name: "deleteSelection select all with heading",
    doc: [h(1, "Title 中"), p("body")],
    sel: ALL,
    steps: [cmd("deleteSelection")],
  },
  {
    name: "splitBlock keepMarks false",
    doc: [p("a"), p("bold here")],
    sel: cur(after("bold")),
    steps: [cmd("toggleBold"), cmd("splitBlock", { keepMarks: false })],
  },
  {
    name: "splitBlock in heading end makes paragraph",
    doc: [h(3, "Head ü")],
    sel: cur(after("ü")),
    steps: [cmd("splitBlock")],
  },
  {
    name: "splitBlock in heading middle keeps heading",
    doc: [h(3, "Head ü")],
    sel: cur(after("He")),
    steps: [cmd("splitBlock")],
  },
  {
    name: "splitBlock with range",
    doc: [p("abcdef")],
    sel: rng(after("ab"), after("abcd")),
    steps: [cmd("splitBlock")],
  },
  {
    name: "splitBlock with node selection on inline image",
    doc: [p("a", img("/i.png", "i"), "b")],
    sel: nsel(before("image")),
    steps: [cmd("splitBlock")],
  },
  {
    name: "createParagraphNear with node selection on block image",
    doc: [bimg("/b.png", "b")],
    sel: nsel(before("blockImage")),
    steps: [cmd("createParagraphNear")],
  },
  {
    name: "createParagraphNear with node selection on first hr",
    doc: [hr(), p("x")],
    sel: nsel(before("horizontalRule")),
    steps: [cmd("createParagraphNear")],
  },
  {
    name: "createParagraphNear on gap cursor",
    doc: [hr(), hBlock("<div>x</div>")],
    sel: gap(past("horizontalRule")),
    steps: [cmd("createParagraphNear")],
  },
  {
    name: "liftEmptyBlock in empty blockquote paragraph",
    doc: [bq(p("a"), p(), p("b"))],
    sel: cur(inside("paragraph", 1)),
    steps: [cmd("liftEmptyBlock")],
  },
  {
    name: "liftEmptyBlock in empty slot paragraph",
    mdx: true,
    doc: [comp("Card", [slot(null, p("a"), p())])],
    sel: cur(inside("paragraph", 1)),
    steps: [cmd("liftEmptyBlock")],
  },
  {
    name: "exitCode at end of last code block",
    doc: [code("x")],
    sel: cur(after("x")),
    steps: [cmd("exitCode")],
  },
  {
    name: "newlineInCode over range",
    doc: [code("abcd")],
    sel: rng(after("a"), after("abc")),
    steps: [cmd("newlineInCode")],
  },
  {
    name: "selectAll then selectParentNode",
    doc: [p("a")],
    sel: cur(at("a")),
    steps: [cmd("selectAll"), cmd("selectParentNode")],
  },
  {
    name: "selectParentNode climbs from slot",
    mdx: true,
    doc: [comp("Card", [slot(null, ul(item("deep é")))])],
    sel: cur(after("de")),
    steps: [
      cmd("selectParentNode"),
      cmd("selectParentNode"),
      cmd("selectParentNode"),
      cmd("selectParentNode"),
      cmd("selectParentNode"),
    ],
  },
  {
    name: "deleteRange inside paragraph with emoji",
    doc: [p("Añadir 👍🏽 中文")],
    sel: cur(at("Añ")),
    steps: [cmd("deleteRange", { from: P(at("👍🏽")), to: P(after("👍🏽")) })],
  },
  {
    name: "deleteRange across blocks",
    doc: [h(1, "Head"), p("body é"), ul(item("li"))],
    sel: cur(at("Head")),
    steps: [cmd("deleteRange", { from: P(after("He")), to: P(after("l")) })],
  },
  {
    name: "deleteRange whole node range",
    doc: [p("a"), hr(), p("b")],
    sel: cur(at("a")),
    steps: [
      cmd("deleteRange", { from: P(before("horizontalRule")), to: P(past("horizontalRule")) }),
    ],
  },
  {
    name: "setTextSelection range and clamp",
    doc: [p("abc 中"), p("def")],
    sel: cur(at("abc")),
    steps: [
      cmd("setTextSelection", { from: P(after("ab")), to: P(after("de")) }),
      cmd("setTextSelection", P(0)),
      cmd("setNodeSelection", P(0)),
    ],
  },
  {
    name: "deleteCurrentNode in empty paragraph",
    doc: [p("a"), p(), p("b")],
    sel: cur(inside("paragraph", 1)),
    steps: [cmd("deleteCurrentNode")],
  },
  {
    name: "joinUp and joinDown blockquotes",
    doc: [bq(p("a")), bq(p("b")), bq(p("c"))],
    sel: cur(at("b")),
    steps: [cmd("joinUp"), cmd("joinDown")],
  },
  {
    name: "selectTextblockStart and End",
    doc: [p("hello wörld")],
    sel: cur(after("hello")),
    steps: [cmd("selectTextblockEnd"), cmd("selectTextblockStart")],
  },
  {
    name: "joinBackward from code block into paragraph",
    doc: [p("a"), code("b")],
    sel: cur(at("b")),
    steps: [cmd("joinBackward")],
  },
  {
    name: "joinForward from heading into list",
    doc: [h(2, "h"), ul(item("x"))],
    sel: cur(after("h")),
    steps: [cmd("joinForward")],
  },
];
