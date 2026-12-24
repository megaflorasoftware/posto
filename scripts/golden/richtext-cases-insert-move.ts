// Content insertion, node moves (bodyNodeMoveTransaction), media insertion
// (insertMediaAtLocation) and node-view edits.

import type { Node as PmNode } from "@tiptap/pm/model";

import {
  B,
  bimg,
  bq,
  code,
  comp,
  fromMarkdown,
  h,
  hBlock,
  img,
  item,
  p,
  rawInline,
  slot,
  t,
  ul,
} from "./richtext-docs";
import {
  NEXT,
  P,
  after,
  at,
  before,
  chain,
  cmd,
  cur,
  deleteNode,
  inside,
  insertMedia,
  move,
  nsel,
  past,
  rng,
  TEXT_START,
  updateAttributes,
  ALL,
  type CaseDef,
} from "./richtext-harness";

const card = (slots: { slot: string | null }[]) => ({
  type: "mdxComponent",
  attrs: { name: "Card", props: [], propsSource: "", raw: null },
  content: slots.map((s) => ({
    type: "mdxSlot",
    attrs: { slot: s.slot },
    content: [{ type: "paragraph" }],
  })),
});

const insertTargets: [string, CaseDef["doc"], CaseDef["sel"], boolean][] = [
  ["middle of text", [p("Añadir 👍🏽 中文")], cur(after("👍🏽")), false],
  ["empty paragraph", [p("a"), p(), p("b")], cur(inside("paragraph", 1)), false],
  ["end of document", [p("end é")], cur(after("é")), false],
  ["list item", [ul(item("one", ul(item("two"))))], cur(after("tw")), false],
  ["slot", [comp("Box", [slot(null, p("in ü"))])], cur(after("in")), true],
  ["empty slot", [comp("Box", [slot(null, p())])], cur(inside("paragraph")), true],
  ["code block", [code("x = 1")], cur(after("x")), false],
  ["over range across blocks", [p("one"), p("two")], rng(after("o"), after("t")), false],
];

const contents: [string, unknown][] = [
  ["text", "plain é"],
  ["paragraph node", { type: "paragraph", content: [{ type: "text", text: "para 中" }] }],
  [
    "node array",
    [
      { type: "heading", attrs: { level: 2 }, content: [{ type: "text", text: "H" }] },
      { type: "paragraph", content: [{ type: "text", text: "P" }] },
    ],
  ],
  ["inline image", { type: "image", attrs: { src: "/i.png", alt: "I" } }],
  ["block image", { type: "blockImage", attrs: { src: "/b.png", alt: "B" } }],
  ["html inline", { type: "htmlInline", attrs: { source: "<span></span>" } }],
  ["html block", { type: "htmlBlock", attrs: { source: "<div>\n</div>" } }],
  ["component with slots", card([{ slot: null }, { slot: "footer" }])],
  ["raw inline component", { type: "mdxRawInline", attrs: { source: "<Badge />" } }],
  ["html string", "<p>html <strong>string</strong></p>"],
  ["bold text node", { type: "text", text: "bold", marks: [{ type: "bold" }] }],
];

/** Contents tried at every target; the rest only at the first two. */
const representative = new Set(["text", "node array", "block image", "component with slots"]);

function insertMatrix(): CaseDef[] {
  const cases: CaseDef[] = [];
  for (const [targetName, doc, sel, mdx] of insertTargets) {
    for (const [contentName, content] of contents) {
      const needsMdx = contentName.includes("component");
      const everything = targetName === "middle of text" || targetName === "empty paragraph";
      if (!everything && !representative.has(contentName)) continue;
      cases.push({
        name: `insertContent ${contentName} at ${targetName}`,
        mdx: mdx || needsMdx,
        doc,
        sel,
        steps: [cmd("insertContent", content)],
      });
    }
  }
  return cases;
}

const image = {
  outputPath: "/images/photo é.jpg",
  label: "photo é.jpg",
  alt: "Photo",
  kind: "image" as const,
};
const second = { outputPath: "/images/two.png", label: "two.png", kind: "image" as const };
const audio = { outputPath: "/media/theme.mp3", label: "theme.mp3", kind: "audio" as const };
const video = { outputPath: "/media/clip.mp4", label: "clip.mp4", kind: "video" as const };
const download = { outputPath: "/downloads/guide.pdf", label: "guide.pdf", kind: "link" as const };

export const insertMoveCases: CaseDef[] = [
  ...insertMatrix(),
  {
    name: "insertContent component when cursor in text (insertComponent inline)",
    mdx: true,
    doc: [p("Before after")],
    sel: cur(after("Before")),
    steps: [
      chain(["focus"], ["insertContent", { type: "mdxRawInline", attrs: { source: "<Badge />" } }]),
    ],
  },
  {
    name: "insertContent component in empty paragraph (insertComponent block)",
    mdx: true,
    doc: [p("a"), p(), p("b")],
    sel: cur(inside("paragraph", 1)),
    steps: [chain(["focus"], ["insertContent", card([{ slot: null }])])],
  },
  {
    name: "insertContent html block in empty last paragraph",
    doc: [p("a"), p()],
    sel: cur(inside("paragraph", 1)),
    steps: [
      chain(
        ["focus"],
        ["insertContent", { type: "htmlBlock", attrs: { source: "<div>\n</div>" } }],
      ),
    ],
  },
  {
    name: "insertContent over node selection",
    doc: [p("a"), bimg("/x.png", "x"), p("b")],
    sel: nsel(before("blockImage")),
    steps: [cmd("insertContent", "text")],
  },
  {
    name: "insertContent over select all",
    doc: [h(1, "x"), p("y")],
    sel: ALL,
    steps: [cmd("insertContent", { type: "paragraph", content: [{ type: "text", text: "all" }] })],
  },
  {
    name: "insertContent with updateSelection false",
    doc: [p("ab")],
    sel: cur(after("a")),
    steps: [cmd("insertContent", "X", { updateSelection: false })],
  },
  {
    name: "insertContent invalid node type",
    doc: [p("ab")],
    sel: cur(after("a")),
    steps: [cmd("insertContent", { type: "nope" })],
  },
  {
    name: "insertContentAt position with text",
    doc: [p("Añadir 👍🏽 中文"), p("two")],
    sel: cur(at("two")),
    steps: [cmd("insertContentAt", P(after("👍🏽")), "+")],
  },
  {
    name: "insertContentAt range with node",
    doc: [p("Añadir 👍🏽 中文"), p("two")],
    sel: cur(at("two")),
    steps: [
      cmd(
        "insertContentAt",
        { from: P(at("👍🏽")), to: P(after("中文")) },
        { type: "image", attrs: { src: "/x.png" } },
      ),
    ],
  },
  {
    name: "insertContentAt block boundary with block image",
    doc: [p("one"), p("two")],
    sel: cur(at("one")),
    steps: [
      cmd(
        "insertContentAt",
        P(past("paragraph")),
        { type: "blockImage", attrs: { src: "/b.png", alt: "b" } },
        { updateSelection: true },
      ),
    ],
  },
  {
    name: "insertContentAt document start with paragraph",
    doc: [h(1, "Title")],
    sel: cur(at("Title")),
    steps: [
      cmd("insertContentAt", P(0), { type: "paragraph", content: [{ type: "text", text: "pre" }] }),
    ],
  },
  {
    name: "insertContentAt end with text",
    doc: [ul(item("x"))],
    sel: cur(at("x")),
    steps: [
      cmd(
        "insertContentAt",
        P((d) => d.content.size),
        "tail",
      ),
    ],
  },
  {
    name: "insertContentAt html string with marks",
    doc: [p("a b")],
    sel: cur(at("a")),
    steps: [cmd("insertContentAt", P(after("a ")), "<strong>bold</strong> and <em>it</em>")],
  },
  // insertMediaAtLocation
  {
    name: "insertMedia image inline in text",
    doc: [p("Before after é")],
    sel: cur(at("Before")),
    steps: [insertMedia(image, after("Before"), false), insertMedia(second, NEXT, false)],
  },
  {
    name: "insertMedia image at block boundary twice",
    doc: [p("Before"), p("After")],
    sel: cur(at("Before")),
    steps: [insertMedia(image, past("paragraph"), true), insertMedia(second, NEXT, true)],
  },
  {
    name: "insertMedia image at document end block boundary",
    doc: [p("Only")],
    sel: cur(at("Only")),
    steps: [insertMedia(image, (d) => d.content.size, true), insertMedia(second, NEXT, true)],
  },
  {
    name: "insertMedia image at document start block boundary",
    doc: [h(1, "Title")],
    sel: cur(at("Title")),
    steps: [insertMedia(image, 0, true)],
  },
  {
    name: "insertMedia between block images",
    doc: [bimg("/a.png", "a"), bimg("/b.png", "b")],
    sel: nsel(0),
    steps: [insertMedia(image, past("blockImage"), true)],
  },
  {
    name: "insertMedia inline next to inline image",
    doc: [p(img("/a.png", "a"), img("/b.png", "b"))],
    sel: cur(inside("paragraph")),
    steps: [insertMedia(image, past("image"), false), insertMedia(second, NEXT, false)],
  },
  {
    name: "insertMedia audio and video at block boundary",
    doc: [p("x"), p("y")],
    sel: cur(at("x")),
    steps: [insertMedia(audio, past("paragraph"), true), insertMedia(video, NEXT, true)],
  },
  {
    name: "insertMedia audio inline",
    doc: [p("x y")],
    sel: cur(at("x")),
    steps: [insertMedia(audio, after("x"), false)],
  },
  {
    name: "insertMedia download link inline",
    doc: [p("get it")],
    sel: cur(at("get")),
    steps: [insertMedia(download, after("get "), false), insertMedia(download, NEXT, false)],
  },
  {
    name: "insertMedia download link at block boundary",
    doc: [p("a"), p("b")],
    sel: cur(at("a")),
    steps: [insertMedia(download, past("paragraph"), true)],
  },
  {
    name: "insertMedia image into slot boundary",
    mdx: true,
    doc: [comp("Card", [slot(null, p("one"), p("two"))])],
    sel: cur(at("one")),
    steps: [insertMedia(image, past("paragraph"), true), insertMedia(second, NEXT, true)],
  },
  {
    name: "insertMedia inline into list item",
    doc: [ul(item("li 中"))],
    sel: cur(at("li")),
    steps: [insertMedia(image, after("li"), false)],
  },
  // bodyNodeMoveTransaction (ported from body-editor-mode.test.ts)
  ...moveCases(),
  // Node view edits
  {
    name: "updateAttributes on html inline source",
    doc: [p("a", { type: "htmlInline", attrs: { source: "<kbd>K</kbd>" } }, "b")],
    sel: cur(at("a")),
    steps: [updateAttributes(before("htmlInline"), { source: "<kbd>Ctrl</kbd>" })],
  },
  {
    name: "updateAttributes on block image alt",
    doc: [bimg("/a.png", "old")],
    sel: nsel(0),
    steps: [updateAttributes(0, { alt: "new é", title: "T" })],
  },
  {
    name: "updateAttributes on component clears raw of ancestors",
    mdx: true,
    doc: fromMarkdown('<Outer>\n<Inner tone="a">\ntext\n</Inner>\n</Outer>', true),
    sel: cur(at("text")),
    steps: [updateAttributes(before("mdxComponent", 1), { propsSource: 'tone="b"', raw: null })],
  },
  {
    name: "deleteNode inline image",
    doc: [p("a", img("/i.png", "i"), "b")],
    sel: cur(at("b")),
    steps: [deleteNode(before("image"))],
  },
  {
    name: "deleteNode only block image",
    doc: [bimg("/i.png", "i")],
    sel: nsel(0),
    steps: [deleteNode(0)],
  },
  {
    name: "deleteNode block image in slot",
    mdx: true,
    doc: [comp("Card", [slot(null, bimg("/i.png", "i"))])],
    sel: nsel(before("blockImage")),
    steps: [deleteNode(before("blockImage"))],
  },
];

function moveCases(): CaseDef[] {
  const images = fromMarkdown(
    ["![one](/one.jpg)", "![two](/two.jpg)", "![three](/three.jpg)", "![four](/four.jpg)"].join(
      "\n\n",
    ),
    false,
  );
  const blockMdx = fromMarkdown(
    ['<Gallery tone="warm" />', "Between", '<Callout kind="note" />'].join("\n\n"),
    true,
  );
  const inlineMdx = fromMarkdown(
    'Before <Badge tone="soft" /> middle <Chip size="sm" /> after',
    true,
  );
  const nestedSlots = fromMarkdown(
    [
      "<ExperienceSection>",
      '<TimelineItem name="First">',
      "First role.",
      "</TimelineItem>",
      "",
      '<TimelineItem name="Second">',
      "Second role.",
      "</TimelineItem>",
      "</ExperienceSection>",
      "",
      "<UmamiStatCard />",
    ].join("\n"),
    true,
  );
  const htmlBlocks = fromMarkdown(
    ["<aside>First</aside>", "Middle", "<section>Last</section>"].join("\n\n"),
    false,
  );
  const componentNamed = (name: string) => (d: PmNode) => nthComponent(d, name, 0);
  return [
    {
      name: "move fourth block image before second",
      doc: images,
      sel: nsel(0),
      steps: [move(before("blockImage", 3), before("blockImage", 1), true)],
    },
    {
      name: "move first block image to end",
      doc: images,
      sel: nsel(0),
      steps: [move(before("blockImage", 0), (d) => d.content.size, true)],
    },
    {
      name: "move block image onto itself is rejected",
      doc: images,
      sel: nsel(0),
      steps: [
        move(before("blockImage", 1), before("blockImage", 1), true),
        move(before("blockImage", 1), past("blockImage", 1), true),
      ],
    },
    {
      name: "move block component before another",
      mdx: true,
      doc: blockMdx,
      sel: cur(TEXT_START),
      steps: [move(componentNamed("Callout"), componentNamed("Gallery"), true)],
    },
    {
      name: "move inline raw component before another",
      mdx: true,
      doc: inlineMdx,
      sel: cur(TEXT_START),
      steps: [move(before("mdxRawInline", 1), before("mdxRawInline", 0), false)],
    },
    {
      name: "move inline raw component to block boundary wraps it",
      mdx: true,
      doc: inlineMdx,
      sel: cur(TEXT_START),
      steps: [move(before("mdxRawInline", 0), (d) => d.content.size, true)],
    },
    {
      name: "move component within slot then into slot",
      mdx: true,
      doc: nestedSlots,
      sel: cur(TEXT_START),
      steps: [
        move(
          (d) => nthComponent(d, "TimelineItem", 1),
          (d) => nthComponent(d, "TimelineItem", 0),
          true,
        ),
        move(componentNamed("UmamiStatCard"), (d) => nthComponent(d, "TimelineItem", 0), true),
      ],
    },
    {
      name: "move html block before another",
      doc: htmlBlocks,
      sel: cur(TEXT_START),
      steps: [move(before("htmlBlock", 1), before("htmlBlock", 0), true)],
    },
    {
      name: "move inline image to block boundary and back",
      doc: [p("text ", img("/i.png", "I"), " more"), p("second")],
      sel: cur(TEXT_START),
      steps: [
        move(before("image"), past("paragraph", 1), true),
        move(before("image"), after("text "), false),
      ],
    },
    {
      name: "move only inline image in paragraph to block boundary moves paragraph",
      doc: [p(img("/i.png", "I")), p("a"), p("b")],
      sel: cur(at("a")),
      steps: [move(before("image"), past("paragraph", 2), true)],
    },
    {
      name: "move block image inline is rejected",
      doc: [bimg("/b.png", "b"), p("text")],
      sel: cur(at("text")),
      steps: [move(0, after("te"), false)],
    },
    {
      name: "move paragraph is rejected",
      doc: [p("a"), p("b")],
      sel: cur(at("a")),
      steps: [move(0, past("paragraph", 1), true)],
    },
    {
      name: "move inline html into other paragraph",
      doc: [p("a", { type: "htmlInline", attrs: { source: "<kbd>K</kbd>" } }, "b"), p("c 中 d")],
      sel: cur(at("a")),
      steps: [move(before("htmlInline"), after("c 中"), false)],
    },
    {
      name: "move block image into blockquote",
      doc: [bimg("/b.png", "b"), bq(p("q"))],
      sel: cur(at("q")),
      steps: [move(0, past("paragraph"), true)],
    },
    {
      name: "move inline raw component into slot paragraph",
      mdx: true,
      doc: [p("x", rawInline("<Badge />"), "y"), comp("Card", [slot(null, p("inside"))])],
      sel: cur(at("x")),
      steps: [move(before("mdxRawInline"), after("ins"), false)],
    },
    {
      name: "move block image with bold neighbors",
      doc: [p(t("bold", B)), bimg("/x.png", "x"), p("end")],
      sel: cur(at("end")),
      steps: [move(before("blockImage"), 0, true)],
    },
    {
      name: "move html block into gap between images",
      doc: [bimg("/a.png", "a"), bimg("/b.png", "b"), hBlock("<div>x</div>")],
      sel: nsel(0),
      steps: [move(before("htmlBlock"), past("blockImage", 0), true)],
    },
  ];
}

function nthComponent(d: PmNode, name: string, index: number): number {
  const found: number[] = [];
  d.descendants((node, pos) => {
    if (node.type.name === "mdxComponent" && node.attrs.name === name) found.push(pos);
    return true;
  });
  if (found[index] === undefined) throw new Error(`no ${name} #${index}`);
  return found[index];
}
