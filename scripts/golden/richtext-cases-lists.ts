// List commands: toggling, splitting, sinking, lifting, and ListKeymap's
// Backspace/Delete behaviour at item edges.

import { bq, code, comp, h, item, li, ol, p, slot, ul } from "./richtext-docs";
import { after, at, cmd, cur, inside, key, rng, type, ALL, type CaseDef } from "./richtext-harness";

const nested = [
  ul(item("one é", ul(item("two 中", ul(item("three 👨‍👩‍👧"))), item("two-b"))), item("four")),
  p("after"),
];
const nestedOrdered = [ol(2, item("α", ol(null, item("β"), item("γ 中"))), item("δ"))];
const mixed = [ul(item("bullet", ol(null, item("number ü", ul(item("deep")))))), p("x")];

export const listCases: CaseDef[] = [
  {
    name: "toggleBulletList on paragraph and back",
    doc: [p("item é")],
    sel: cur(after("it")),
    steps: [cmd("toggleBulletList"), cmd("toggleBulletList")],
  },
  {
    name: "toggleOrderedList on paragraph and back",
    doc: [p("item 中")],
    sel: cur(after("it")),
    steps: [cmd("toggleOrderedList"), cmd("toggleOrderedList")],
  },
  {
    name: "toggleOrderedList converts bullet list",
    doc: nested,
    sel: cur(after("tw")),
    steps: [cmd("toggleOrderedList")],
  },
  {
    name: "toggleBulletList converts ordered list",
    doc: nestedOrdered,
    sel: cur(at("α")),
    steps: [cmd("toggleBulletList")],
  },
  {
    name: "toggleBulletList across paragraphs",
    doc: [p("a"), p("b 👍"), p("c")],
    sel: rng(at("a"), after("b")),
    steps: [cmd("toggleBulletList")],
  },
  {
    name: "toggleBulletList across heading and paragraph",
    doc: [h(2, "Head"), p("para")],
    sel: rng(at("Head"), after("para")),
    steps: [cmd("toggleBulletList")],
  },
  {
    name: "toggleBulletList in blockquote",
    doc: [bq(p("q é"))],
    sel: cur(at("q")),
    steps: [cmd("toggleBulletList")],
  },
  {
    name: "toggleOrderedList in slot",
    mdx: true,
    doc: [comp("Steps", [slot(null, p("first"), p("second"))])],
    sel: rng(at("first"), after("second")),
    steps: [cmd("toggleOrderedList"), key("Enter"), type("third")],
  },
  {
    name: "toggleBulletList in code block",
    doc: [code("x")],
    sel: cur(at("x")),
    steps: [cmd("toggleBulletList")],
  },
  {
    name: "toggleBulletList on select all",
    doc: [p("a"), ul(item("b")), p("c")],
    sel: ALL,
    steps: [cmd("toggleBulletList")],
  },
  {
    name: "Mod-Shift-8 and Mod-Shift-7 shortcuts",
    doc: [p("short ü")],
    sel: cur(at("short")),
    steps: [key("Mod-Shift-8"), key("Mod-Shift-7"), key("Mod-Shift-7")],
  },
  {
    name: "toggleBulletList on second nested item lifts all",
    doc: nested,
    sel: cur(at("three")),
    steps: [cmd("toggleBulletList")],
  },
  {
    name: "splitListItem in middle of text",
    doc: nested,
    sel: cur(after("two ")),
    steps: [cmd("splitListItem", "listItem")],
  },
  {
    name: "splitListItem at start of item",
    doc: nested,
    sel: cur(at("four")),
    steps: [cmd("splitListItem", "listItem")],
  },
  {
    name: "splitListItem at end of item with nested list",
    doc: nested,
    sel: cur(after("one é")),
    steps: [cmd("splitListItem", "listItem")],
  },
  {
    name: "splitListItem in empty deep item",
    doc: [ul(item("a", ul(item("b", ul(li(p()))))))],
    sel: cur(inside("paragraph", 2)),
    steps: [
      cmd("splitListItem", "listItem"),
      cmd("splitListItem", "listItem"),
      cmd("splitListItem", "listItem"),
    ],
  },
  {
    name: "splitListItem with range across items",
    doc: nested,
    sel: rng(after("on"), after("thr")),
    steps: [cmd("splitListItem", "listItem")],
  },
  {
    name: "splitListItem outside list",
    doc: [p("x")],
    sel: cur(at("x")),
    steps: [cmd("splitListItem", "listItem")],
  },
  {
    name: "sinkListItem first item fails",
    doc: nested,
    sel: cur(at("one")),
    steps: [cmd("sinkListItem", "listItem")],
  },
  {
    name: "sinkListItem with nested children",
    doc: nested,
    sel: cur(at("four")),
    steps: [
      cmd("sinkListItem", "listItem"),
      cmd("sinkListItem", "listItem"),
      cmd("sinkListItem", "listItem"),
    ],
  },
  {
    name: "sinkListItem range of items",
    doc: [ul(item("a"), item("b"), item("c 中"))],
    sel: rng(at("b"), after("中")),
    steps: [cmd("sinkListItem", "listItem")],
  },
  {
    name: "liftListItem deep item",
    doc: nested,
    sel: cur(after("three")),
    steps: [
      cmd("liftListItem", "listItem"),
      cmd("liftListItem", "listItem"),
      cmd("liftListItem", "listItem"),
      cmd("liftListItem", "listItem"),
    ],
  },
  {
    name: "liftListItem middle item with siblings",
    doc: [ul(item("a"), item("b é"), item("c"))],
    sel: cur(at("b")),
    steps: [cmd("liftListItem", "listItem")],
  },
  {
    name: "liftListItem range across levels",
    doc: nested,
    sel: rng(at("two"), after("two-b")),
    steps: [cmd("liftListItem", "listItem")],
  },
  {
    name: "liftListItem in ordered nested list",
    doc: nestedOrdered,
    sel: cur(at("γ")),
    steps: [cmd("liftListItem", "listItem"), key("Shift-Tab")],
  },
  {
    name: "Tab and Shift-Tab in mixed lists",
    doc: mixed,
    sel: cur(at("deep")),
    steps: [key("Shift-Tab"), key("Shift-Tab"), key("Tab"), key("Tab")],
  },
  {
    name: "Enter on empty last item exits list",
    doc: [ul(item("a"), li(p())), p("after")],
    sel: cur(inside("paragraph", 1)),
    steps: [key("Enter")],
  },
  {
    name: "Enter on empty middle item splits list",
    doc: [ol(5, item("a"), li(p()), item("c"))],
    sel: cur(inside("paragraph", 1)),
    steps: [key("Enter")],
  },
  {
    name: "Enter on empty nested item lifts",
    doc: [ul(item("a", ul(li(p()))), item("b"))],
    sel: cur(inside("paragraph", 1)),
    steps: [key("Enter"), key("Enter")],
  },
  {
    name: "Enter in item inside slot then exit",
    mdx: true,
    doc: [comp("Card", [slot(null, ul(item("x é")))])],
    sel: cur(after("é")),
    steps: [key("Enter"), key("Enter"), type("out")],
  },
  {
    name: "Backspace at start of first item lifts",
    doc: [p("before"), ul(item("a 中"), item("b"))],
    sel: cur(at("a")),
    steps: [key("Backspace"), key("Backspace")],
  },
  {
    name: "Backspace at start of second item joins",
    doc: [ul(item("a"), item("b ü"))],
    sel: cur(at("b")),
    steps: [key("Backspace"), key("Backspace")],
  },
  {
    name: "Backspace at start of nested first item",
    doc: nested,
    sel: cur(at("two")),
    steps: [key("Backspace")],
  },
  {
    name: "Backspace at start of item after nested list",
    doc: nested,
    sel: cur(at("four")),
    steps: [key("Backspace")],
  },
  {
    name: "Backspace at start of paragraph after list",
    doc: nested,
    sel: cur(at("after")),
    steps: [key("Backspace")],
  },
  {
    name: "Backspace in empty item after nested list",
    doc: [ul(item("a", ul(item("b"))), li(p()))],
    sel: cur(inside("paragraph", 2)),
    steps: [key("Backspace"), key("Backspace")],
  },
  {
    name: "Delete at end of item before nested list",
    doc: nested,
    sel: cur(after("one é")),
    steps: [key("Delete")],
  },
  {
    name: "Delete at end of last item",
    doc: nested,
    sel: cur(after("four")),
    steps: [key("Delete")],
  },
  {
    name: "Delete at end of paragraph before list",
    doc: [p("lead é"), ul(item("a", ul(item("b"))))],
    sel: cur(after("é")),
    steps: [key("Delete"), key("Delete")],
  },
  {
    name: "Delete at end of deepest item",
    doc: nested,
    sel: cur(after("👨‍👩‍👧")),
    steps: [key("Delete")],
  },
  {
    name: "wrapInList and toggleList",
    doc: [p("a"), p("b")],
    sel: cur(at("b")),
    steps: [
      cmd("wrapInList", "orderedList", { start: 4 }),
      cmd("toggleList", "bulletList", "listItem"),
      cmd("toggleList", "bulletList", "listItem"),
    ],
  },
  {
    name: "ordered list start attribute survives split",
    doc: [ol(7, item("seven"))],
    sel: cur(after("seven")),
    steps: [key("Enter"), type("eight"), cmd("toggleOrderedList")],
  },
];
