// Key presses through the editor's keymaps (handleKeyDown only; an unhandled
// key records result false and changes nothing, since the browser's native
// editing is not part of the model).

import { contexts } from "./richtext-contexts";
import {
  bimg,
  bq,
  code,
  comp,
  h,
  hBlock,
  hr,
  img,
  item,
  p,
  rawBlock,
  slot,
  ul,
} from "./richtext-docs";
import {
  after,
  at,
  before,
  cur,
  gap,
  key,
  nsel,
  past,
  rng,
  type,
  type CaseDef,
} from "./richtext-harness";

/** Which named positions of each shared context every key is pressed at. */
const keyPositions: Record<string, Record<string, string[]>> = {
  Enter: {
    paragraph: ["start", "after emoji", "end"],
    heading: ["start", "middle", "end"],
    "first heading": ["start"],
    "empty paragraphs": ["first empty", "last empty"],
    "nested bullets": ["one end", "two middle", "three start", "three end", "after start"],
    "nested ordered": ["first start", "third end"],
    "list with empty item": ["empty", "full end"],
    blockquote: ["start", "end", "second end"],
    "code block": ["start", "line end", "end"],
    "code block at end": ["end"],
    slot: ["slot start", "slot middle", "slot end", "footer end", "before end"],
    "slot only": ["end"],
    "empty slot": ["inside"],
    marks: ["bold inside", "link inside", "code end"],
    "inline atoms": ["before image", "after image", "after break", "only image end"],
    "block atoms": ["top end", "mid start"],
  },
  Backspace: {
    paragraph: ["start", "after emoji", "second start"],
    heading: ["start"],
    "first heading": ["start"],
    "empty paragraphs": ["first empty", "text start", "third empty"],
    "nested bullets": ["one start", "two start", "three start", "four start", "after start"],
    "nested ordered": ["second start", "tail start"],
    "list with empty item": ["empty", "last start"],
    blockquote: ["start", "second start", "out start"],
    "code block": ["start", "second line", "after start"],
    slot: ["slot start", "second start", "footer start", "after start"],
    "slot only": ["start"],
    "empty slot": ["inside"],
    marks: ["bold start", "code end"],
    "inline atoms": ["after image", "after break", "after html", "after raw", "only image end"],
    "block atoms": ["mid start", "bottom start"],
  },
  Delete: {
    paragraph: ["end", "after emoji"],
    heading: ["end"],
    "empty paragraphs": ["first empty", "text end", "last empty"],
    "nested bullets": ["one end", "two middle", "three end", "four end"],
    "nested ordered": ["first end", "third end"],
    "list with empty item": ["empty", "full end"],
    blockquote: ["end", "second end"],
    "code block": ["line end", "end"],
    "code block at end": ["end"],
    slot: ["slot end", "second end", "footer end", "before end"],
    "empty slot": ["inside"],
    marks: ["link end"],
    "inline atoms": ["before image", "before html", "before raw", "only image start"],
    "block atoms": ["top end", "mid end"],
  },
};

function matrix(keyName: string): CaseDef[] {
  const cases: CaseDef[] = [];
  for (const [contextName, labels] of Object.entries(keyPositions[keyName])) {
    const context = contexts.find((c) => c.name === contextName);
    if (!context) throw new Error(`no context ${contextName}`);
    for (const label of labels) {
      const pos = context.positions[label];
      if (pos === undefined) throw new Error(`no position ${label} in ${contextName}`);
      cases.push({
        name: `${keyName} in ${context.name} at ${label}`,
        mdx: context.mdx,
        doc: context.doc,
        sel: cur(pos),
        steps: [key(keyName)],
      });
    }
  }
  return cases;
}

const paragraphs = contexts.find((c) => c.name === "paragraph")!;
const bullets = contexts.find((c) => c.name === "nested bullets")!;
const slotContext = contexts.find((c) => c.name === "slot")!;
const quote = contexts.find((c) => c.name === "blockquote")!;
const codeContext = contexts.find((c) => c.name === "code block")!;
const headingContext = contexts.find((c) => c.name === "heading")!;

function sameKeyAt(
  keyName: string,
  context: (typeof contexts)[number],
  labels: string[],
): CaseDef[] {
  return labels.map((label) => ({
    name: `${keyName} in ${context.name} at ${label}`,
    mdx: context.mdx,
    doc: context.doc,
    sel: cur(context.positions[label]),
    steps: [key(keyName)],
  }));
}

export const enterCases = matrix("Enter");
export const backspaceCases = matrix("Backspace");
export const deleteCases = matrix("Delete");

export const otherKeyCases: CaseDef[] = [
  ...sameKeyAt("Shift-Enter", paragraphs, ["start", "after emoji", "end"]),
  ...sameKeyAt("Shift-Enter", headingContext, ["middle"]),
  ...sameKeyAt("Shift-Enter", bullets, ["two middle"]),
  ...sameKeyAt("Shift-Enter", codeContext, ["line end"]),
  ...sameKeyAt("Shift-Enter", slotContext, ["slot middle"]),
  ...sameKeyAt("Mod-Enter", paragraphs, ["after emoji"]),
  ...sameKeyAt("Mod-Enter", codeContext, ["line end", "end"]),
  ...sameKeyAt("Mod-Enter", slotContext, ["slot end"]),
  ...sameKeyAt("Tab", paragraphs, ["start"]),
  ...sameKeyAt("Tab", bullets, ["one start", "two start", "three start", "four start", "four end"]),
  ...sameKeyAt("Shift-Tab", bullets, ["one start", "two start", "three end", "four start"]),
  ...sameKeyAt("Tab", codeContext, ["line end"]),
  ...sameKeyAt("Mod-Backspace", paragraphs, ["after emoji", "second start"]),
  ...sameKeyAt("Alt-Backspace", paragraphs, ["after emoji", "second start"]),
  ...sameKeyAt("Shift-Backspace", quote, ["start"]),
  ...sameKeyAt("Mod-Delete", paragraphs, ["end"]),
  ...sameKeyAt("Ctrl-d", paragraphs, ["end"]),
  ...sameKeyAt("Ctrl-h", paragraphs, ["second start"]),
  ...sameKeyAt("Ctrl-a", paragraphs, ["after emoji"]),
  ...sameKeyAt("Ctrl-e", headingContext, ["middle"]),
  ...sameKeyAt("Mod-a", slotContext, ["slot middle"]),
  // The other ArrowDown paths measure the DOM, which jsdom cannot do.
  ...sameKeyAt("ArrowDown", slotContext, ["footer end", "second end"]),
  ...sameKeyAt("ArrowRight", paragraphs, ["end"]),
  ...sameKeyAt("ArrowLeft", paragraphs, ["start"]),
  ...sameKeyAt("Escape", paragraphs, ["start"]),
  {
    name: "Enter twice in empty nested item exits two levels",
    doc: [ul(item("a", ul(item("b"))))],
    sel: cur(after("b")),
    steps: [key("Enter"), key("Enter"), key("Enter"), type("é"), key("Enter"), key("Enter")],
  },
  {
    name: "Enter three times at end of code block exits it",
    doc: [code("x = 1", "py"), p("next")],
    sel: cur(after("x = 1")),
    steps: [key("Enter"), key("Enter"), key("Enter")],
  },
  {
    name: "Enter three times at end of last code block exits it",
    doc: [p("a"), code("中")],
    sel: cur(after("中")),
    steps: [key("Enter"), key("Enter"), key("Enter"), type("z")],
  },
  {
    name: "Enter twice in middle of code block stays inside",
    doc: [code("ab")],
    sel: cur(after("a")),
    steps: [key("Enter"), key("Enter"), key("Enter")],
  },
  {
    name: "Backspace twice after inline image selects then deletes",
    doc: [p("x", img("/i.png", "i"), "y 👍")],
    sel: cur(at("y")),
    steps: [key("Backspace"), key("Backspace"), key("Backspace")],
  },
  {
    name: "Backspace twice after block image selects then deletes",
    doc: [p("top"), bimg("/b.jpg", "B"), p("under é")],
    sel: cur(at("under")),
    steps: [key("Backspace"), key("Backspace")],
  },
  {
    name: "Delete twice before horizontal rule",
    doc: [p("above ü"), hr(), p("below")],
    sel: cur(after("above ü")),
    steps: [key("Delete"), key("Delete")],
  },
  {
    name: "Backspace after component card selects it then deletes",
    mdx: true,
    doc: [comp("Card", [slot(null, p("in"))]), p("tail é")],
    sel: cur(at("tail")),
    steps: [key("Backspace"), key("Backspace")],
  },
  {
    name: "Delete before component card",
    mdx: true,
    doc: [p("head"), comp("Card", [slot(null, p("in"))])],
    sel: cur(after("head")),
    steps: [key("Delete"), key("Delete")],
  },
  {
    name: "Backspace with node selection on html block",
    mdx: false,
    doc: [p("a"), hBlock("<div>x</div>"), p("b")],
    sel: nsel(before("htmlBlock")),
    steps: [key("Backspace")],
  },
  {
    name: "Delete with node selection on inline image",
    doc: [p("a", img("/x.png", "x"), "b")],
    sel: nsel(before("image")),
    steps: [key("Delete")],
  },
  {
    name: "Enter with node selection on block image",
    doc: [p("a"), bimg("/x.png", "x"), p("b")],
    sel: nsel(before("blockImage")),
    steps: [key("Enter"), type("new")],
  },
  {
    name: "Enter with node selection on inline image",
    doc: [p("a", img("/x.png", "x"), "b")],
    sel: nsel(before("image")),
    steps: [key("Enter")],
  },
  {
    name: "Enter on gap cursor between rule and html block",
    doc: [p("a"), hr(), hBlock("<div>y</div>"), p("b")],
    sel: gap(past("horizontalRule")),
    steps: [key("Enter"), type("ü")],
  },
  {
    name: "Typing on gap cursor between raw blocks",
    mdx: true,
    doc: [rawBlock("<A />"), rawBlock("<B />")],
    sel: gap(past("mdxRawBlock")),
    steps: [type("中"), key("Backspace"), key("Backspace")],
  },
  {
    name: "Backspace on gap cursor before html block",
    doc: [hr(), hBlock("<div>y</div>")],
    sel: gap(past("horizontalRule")),
    steps: [key("Backspace"), key("Backspace")],
  },
  {
    name: "Enter across paragraphs selection",
    doc: [p("first é"), p("second 中"), p("third")],
    sel: rng(after("fir"), after("sec")),
    steps: [key("Enter")],
  },
  {
    name: "Backspace across heading and list selection",
    doc: [h(1, "Head ü"), ul(item("one"), item("two 👍")), p("end")],
    sel: rng(after("He"), after("tw")),
    steps: [key("Backspace")],
  },
  {
    name: "Delete across blockquote boundary",
    doc: [p("out é"), bq(p("in 中"), p("more"))],
    sel: rng(after("ou"), after("in")),
    steps: [key("Delete")],
  },
  {
    name: "Backspace across two slots selection",
    mdx: true,
    doc: [comp("Card", [slot(null, p("main é")), slot("aside", p("side 中"))])],
    sel: rng(after("ma"), after("si")),
    steps: [key("Backspace")],
  },
  {
    name: "Backspace across slot into outside",
    mdx: true,
    doc: [p("outside ü"), comp("Card", [slot(null, p("inside"))])],
    sel: rng(after("outs"), after("ins")),
    steps: [key("Backspace")],
  },
  {
    name: "Enter across list items selection",
    doc: [ul(item("alpha"), item("beta é"), item("gamma"))],
    sel: rng(after("al"), after("ga")),
    steps: [key("Enter")],
  },
  {
    name: "Mod-a then Backspace in slot document",
    mdx: true,
    doc: [p("x"), comp("Card", [slot(null, p("y"))])],
    sel: cur(at("x")),
    steps: [key("Mod-a"), key("Backspace")],
  },
  {
    name: "Mod-a then Delete starting with heading",
    doc: [h(2, "Title"), p("text 👍")],
    sel: cur(at("text")),
    steps: [key("Mod-a"), key("Delete"), type("a")],
  },
  {
    name: "Mod-a then Enter",
    doc: [p("one"), p("two")],
    sel: cur(at("one")),
    steps: [key("Mod-a"), key("Enter")],
  },
  {
    name: "Tab in middle of list sinks with nested children",
    doc: [ul(item("a"), item("b", ul(item("c"))), item("d"))],
    sel: cur(at("b")),
    steps: [key("Tab"), key("Shift-Tab"), key("Shift-Tab")],
  },
];
