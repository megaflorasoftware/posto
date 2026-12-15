// Shared starting documents with named cursor positions, used by the
// key and command matrices.

import type { JSONContent } from "@tiptap/core";

import {
  C,
  B,
  I,
  L,
  bimg,
  bq,
  br,
  code,
  comp,
  h,
  hBlock,
  hInline,
  hr,
  img,
  item,
  ol,
  p,
  rawBlock,
  rawInline,
  slot,
  t,
  ul,
} from "./richtext-docs";
import { after, at, inside, insideEnd, type PosRef } from "./richtext-harness";

export interface Context {
  name: string;
  mdx: boolean;
  doc: JSONContent[];
  positions: Record<string, PosRef>;
}

export const contexts: Context[] = [
  {
    name: "paragraph",
    mdx: false,
    doc: [p("Añadir 👍🏽 中文"), p("second ü")],
    positions: {
      start: at("Añadir"),
      "after emoji": after("👍🏽"),
      "after é-like": after("Añ"),
      end: after("中文"),
      "second start": at("second"),
      "second end": after("second ü"),
    },
  },
  {
    name: "heading",
    mdx: false,
    doc: [p("intro"), h(2, "Überschrift 中"), p("body")],
    positions: {
      start: at("Über"),
      middle: after("Über"),
      end: after("schrift 中"),
      "body start": at("body"),
    },
  },
  {
    name: "first heading",
    mdx: false,
    doc: [h(1, "Título 👨‍👩‍👧"), p("body")],
    positions: { start: at("Título"), end: after("👨‍👩‍👧") },
  },
  {
    name: "empty paragraphs",
    mdx: false,
    doc: [p(), p("text é"), p(), p()],
    positions: {
      "first empty": inside("paragraph", 0),
      "text start": at("text"),
      "text end": after("é"),
      "third empty": inside("paragraph", 2),
      "last empty": inside("paragraph", 3),
    },
  },
  {
    name: "nested bullets",
    mdx: false,
    doc: [ul(item("one é", ul(item("two 中", ul(item("three 👨‍👩‍👧"))))), item("four")), p("after")],
    positions: {
      "one start": at("one"),
      "one end": after("one é"),
      "two start": at("two"),
      "two middle": after("two "),
      "three start": at("three"),
      "three end": after("👨‍👩‍👧"),
      "four start": at("four"),
      "four end": after("four"),
      "after start": at("after"),
    },
  },
  {
    name: "nested ordered",
    mdx: false,
    doc: [ol(3, item("α first"), item("β second", ol(null, item("γ third")))), p("tail")],
    positions: {
      "first start": at("α"),
      "first end": after("α first"),
      "second start": at("β"),
      "third start": at("γ"),
      "third end": after("γ third"),
      "tail start": at("tail"),
    },
  },
  {
    name: "list with empty item",
    mdx: false,
    doc: [ul(item("full ü"), li0(), item("last")), p("x")],
    positions: {
      empty: inside("paragraph", 1),
      "full end": after("full ü"),
      "last start": at("last"),
    },
  },
  {
    name: "blockquote",
    mdx: false,
    doc: [p("before"), bq(p("quoted é"), p("second 👍")), p("out")],
    positions: {
      start: at("quoted"),
      middle: after("quoted "),
      end: after("quoted é"),
      "second start": at("second"),
      "second end": after("👍"),
      "out start": at("out"),
    },
  },
  {
    name: "code block",
    mdx: false,
    doc: [p("intro"), code("let x = '中';\nfoo()", "js"), p("after")],
    positions: {
      start: inside("codeBlock"),
      "line end": after("'中';"),
      "second line": at("foo"),
      end: insideEnd("codeBlock"),
      "after start": at("after"),
    },
  },
  {
    name: "code block at end",
    mdx: false,
    doc: [p("intro"), code("x\n")],
    positions: { end: insideEnd("codeBlock"), start: inside("codeBlock") },
  },
  {
    name: "slot",
    mdx: true,
    doc: [
      p("before"),
      comp("Card", [slot(null, p("inside ü"), p("two 中")), slot("footer", p("foot"))]),
      p("after"),
    ],
    positions: {
      "slot start": at("inside"),
      "slot middle": after("inside "),
      "slot end": after("inside ü"),
      "second start": at("two"),
      "second end": after("two 中"),
      "footer start": at("foot"),
      "footer end": after("foot"),
      "after start": at("after"),
      "before end": after("before"),
    },
  },
  {
    name: "slot only",
    mdx: true,
    doc: [comp("Box", [slot(null, p("solo é"))])],
    positions: { start: at("solo"), end: after("solo é") },
  },
  {
    name: "empty slot",
    mdx: true,
    doc: [p("a"), comp("Box", [slot(null, p())]), p("b")],
    positions: { inside: inside("paragraph", 1) },
  },
  {
    name: "marks",
    mdx: false,
    doc: [
      p(
        t("plain "),
        t("bold 👍", B),
        t(" mid "),
        t("both", B, I),
        t(" "),
        t("link é", L("https://example.com")),
        t(" "),
        t("code", C),
        t(" end"),
      ),
    ],
    positions: {
      "bold start": at("bold"),
      "bold inside": after("bold "),
      "bold end": after("👍"),
      "both end": after("both"),
      "link start": at("link"),
      "link inside": after("link"),
      "link end": after("link é"),
      "code inside": after("co"),
      "code end": after("code"),
      end: after("end"),
    },
  },
  {
    name: "inline atoms",
    mdx: true,
    doc: [
      p(
        t("a"),
        img("/a.png", "A"),
        t("b"),
        br(),
        t("c"),
        hInline("<kbd>K</kbd>"),
        t("d"),
        rawInline('<Badge tone="x" />'),
        t("é"),
      ),
      p(img("/only.png", "only")),
    ],
    positions: {
      "after image": at("b"),
      "before image": after("a"),
      "after break": at("c"),
      "after html": at("d"),
      "before html": after("c"),
      "after raw": at("é"),
      "before raw": after("d"),
      "only image start": inside("paragraph", 1),
      "only image end": insideEnd("paragraph", 1),
    },
  },
  {
    name: "block atoms",
    mdx: true,
    doc: [
      p("top"),
      bimg("/hero.jpg", "Hero"),
      p("mid é"),
      hr(),
      hBlock("<div>\n</div>"),
      rawBlock("<Thing>{x}</Thing>"),
      p("bottom"),
    ],
    positions: {
      "top end": after("top"),
      "mid start": at("mid"),
      "mid end": after("mid é"),
      "bottom start": at("bottom"),
    },
  },
];

function li0(): JSONContent {
  return { type: "listItem", content: [{ type: "paragraph" }] };
}
