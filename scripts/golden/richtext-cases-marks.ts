// Mark commands, mark shortcuts, links and stored marks.

import {
  B,
  C,
  I,
  L,
  S,
  bq,
  code,
  comp,
  h,
  img,
  item,
  p,
  slot,
  t,
  ul,
  hInline,
  br,
} from "./richtext-docs";
import {
  after,
  at,
  chain,
  cmd,
  cur,
  key,
  P,
  rng,
  type,
  ALL,
  type CaseDef,
} from "./richtext-harness";

const sentence = [p("Añadir 👍🏽 中文 text")];

function toggleCases(command: string, shortcut: string, label: string): CaseDef[] {
  return [
    {
      name: `${command} on emoji range`,
      doc: sentence,
      sel: rng(at("👍🏽"), after("中文")),
      steps: [cmd(command), cmd(command)],
    },
    {
      name: `${command} at collapsed cursor then type`,
      doc: sentence,
      sel: cur(after("Añadir")),
      steps: [cmd(command), type("é"), cmd(command), type("x")],
    },
    {
      name: `${shortcut} on reversed range`,
      doc: sentence,
      sel: rng(after("中文"), at("Añ")),
      steps: [key(shortcut)],
    },
    {
      name: `${command} across paragraphs`,
      doc: [p("first ü"), h(3, "second 中"), p("third")],
      sel: rng(after("fir"), after("th")),
      steps: [cmd(command), key(shortcut)],
    },
    {
      name: `${command} on select all with atoms (${label})`,
      doc: [p("a", img("/i.png", "i"), "b"), ul(item("c 👍"))],
      sel: ALL,
      steps: [cmd(command)],
    },
  ];
}

export const markCases: CaseDef[] = [
  ...toggleCases("toggleBold", "Mod-b", "bold"),
  ...toggleCases("toggleItalic", "Mod-i", "italic"),
  ...toggleCases("toggleStrike", "Mod-Shift-s", "strike"),
  ...toggleCases("toggleCode", "Mod-e", "code"),
  {
    name: "toggleBold over partly bold text",
    doc: [p(t("pre "), t("bold 中", B), t(" post"))],
    sel: rng(at("pre"), after("post")),
    steps: [cmd("toggleBold"), cmd("toggleBold")],
  },
  {
    name: "toggleBold inside bold removes from range",
    doc: [p(t("all bold é text", B))],
    sel: rng(at("bold"), after("é")),
    steps: [cmd("toggleBold")],
  },
  {
    name: "toggleCode over bold and link text",
    doc: [p(t("x "), t("bold", B), t(" "), t("link", L("/a")), t(" y"))],
    sel: rng(at("bold"), after("link")),
    steps: [cmd("toggleCode")],
  },
  {
    name: "toggleBold inside code mark",
    doc: [p(t("a "), t("code 中", C), t(" b"))],
    sel: rng(at("code"), after("中")),
    steps: [cmd("toggleBold"), key("Mod-i")],
  },
  {
    name: "toggleBold in code block",
    doc: [code("let x = 1")],
    sel: rng(at("let"), after("x")),
    steps: [cmd("toggleBold"), key("Mod-b")],
  },
  {
    name: "Mod-b in empty paragraph stores mark",
    doc: [p(), p("x")],
    sel: cur(1),
    steps: [key("Mod-b"), key("Mod-i"), type("bi 👍"), key("Mod-b"), type("i")],
  },
  {
    name: "typing at end of bold continues bold",
    doc: [p(t("plain "), t("bold", B))],
    sel: cur(after("bold")),
    steps: [type("ü")],
  },
  {
    name: "typing at start of bold is plain",
    doc: [p(t("bold", B), t(" plain"))],
    sel: cur(at("bold")),
    steps: [type("中")],
  },
  {
    name: "typing at end of code mark is outside code",
    doc: [p(t("x "), t("code", C))],
    sel: cur(after("code")),
    steps: [type("é")],
  },
  {
    name: "typing at end of link",
    doc: [p(t("go "), t("here", L("https://example.com")))],
    sel: cur(after("here")),
    steps: [type("ü")],
  },
  {
    name: "typing inside link keeps link",
    doc: [p(t("go "), t("here", L("https://example.com")))],
    sel: cur(after("he")),
    steps: [type("ü")],
  },
  {
    name: "stored marks cleared by selection change",
    doc: [p("abc def")],
    sel: cur(after("abc")),
    steps: [
      key("Mod-b"),
      cmd("setTextSelection", { from: P(after("def")), to: P(after("def")) }),
      type("x"),
    ],
  },
  {
    name: "setLink on range",
    doc: [p("visit the site 中 now")],
    sel: rng(at("the"), after("中")),
    steps: [cmd("setLink", { href: "https://example.com/ü" })],
  },
  {
    name: "setLink at collapsed cursor",
    doc: [p("visit the site")],
    sel: cur(after("visit")),
    steps: [cmd("setLink", { href: "https://example.com" }), type("x")],
  },
  {
    name: "setLink with javascript href is rejected",
    doc: [p("visit the site")],
    sel: rng(at("the"), after("site")),
    steps: [cmd("setLink", { href: "javascript:alert(1)" })],
  },
  {
    name: "setLink across paragraphs",
    doc: [p("one é"), p("two 中")],
    sel: rng(at("é"), at("中")),
    steps: [cmd("setLink", { href: "/x" })],
  },
  {
    name: "setLink over existing link",
    doc: [p(t("a "), t("linked", L("/old")), t(" b"))],
    sel: rng(after("li"), after("b")),
    steps: [cmd("setLink", { href: "/new" })],
  },
  {
    name: "unsetLink on part of link",
    doc: [p(t("a "), t("linked text 👍", L("/old")), t(" b"))],
    sel: rng(after("linked "), after("👍")),
    steps: [cmd("unsetLink")],
  },
  {
    name: "unsetLink at collapsed cursor in link",
    doc: [p(t("linked", L("/old")))],
    sel: cur(after("lin")),
    steps: [cmd("unsetLink")],
  },
  {
    name: "Mantine set link at cursor inside link",
    doc: [p(t("see "), t("the docs ü", L("https://old.example")), t(" here"))],
    sel: cur(after("the d")),
    steps: [
      chain(
        ["focus"],
        ["extendMarkRange", "link"],
        ["setLink", { href: "https://new.example", target: "_blank" }],
      ),
    ],
  },
  {
    name: "Mantine set link on plain selection",
    doc: [p("see the docs here")],
    sel: rng(at("the"), after("docs")),
    steps: [
      chain(["focus"], ["extendMarkRange", "link"], ["setLink", { href: "/docs", target: null }]),
    ],
  },
  {
    name: "Mantine set link at collapsed cursor outside link",
    doc: [p("see the docs here")],
    sel: cur(after("the")),
    steps: [
      chain(["focus"], ["extendMarkRange", "link"], ["setLink", { href: "/docs", target: null }]),
    ],
  },
  {
    name: "Mantine unset link at cursor inside link",
    doc: [p(t("see "), t("the 中 docs", L("https://old.example", "_blank")), t(" here"))],
    sel: cur(after("the")),
    steps: [chain(["focus"], ["extendMarkRange", "link"], ["unsetLink"])],
  },
  {
    name: "Mantine unset link at link end",
    doc: [p(t("see "), t("docs", L("/d")), t(" here"))],
    sel: cur(after("docs")),
    steps: [chain(["focus"], ["extendMarkRange", "link"], ["unsetLink"])],
  },
  {
    name: "extendMarkRange link over bold split link",
    doc: [p(t("a "), t("one ", L("/l")), t("two", L("/l"), B), t(" three", L("/l")), t(" b"))],
    sel: cur(after("tw")),
    steps: [cmd("extendMarkRange", "link")],
  },
  {
    name: "extendMarkRange bold at cursor",
    doc: [p(t("a "), t("bold é", B), t(" b"))],
    sel: cur(after("bo")),
    steps: [cmd("extendMarkRange", "bold")],
  },
  {
    name: "Mod-k is handled by Mantine link",
    doc: [p("text")],
    sel: rng(at("text"), after("text")),
    steps: [key("Mod-k")],
  },
  {
    name: "unsetAllMarks on mixed range",
    doc: [p(t("b", B), t("i", I), t("s", S), t("c", C), t("l", L("/l")))],
    sel: rng(at("b"), after("l")),
    steps: [cmd("unsetAllMarks")],
  },
  {
    name: "setMark and unsetMark bold",
    doc: [p("hello 世界")],
    sel: rng(at("hello"), after("世界")),
    steps: [cmd("setMark", "bold"), cmd("unsetMark", "bold"), cmd("toggleMark", "italic")],
  },
  {
    name: "toggleItalic in heading inside blockquote",
    doc: [bq(h(2, "Quote head é"))],
    sel: rng(at("Quote"), after("é")),
    steps: [cmd("toggleItalic")],
  },
  {
    name: "toggleBold inside slot",
    mdx: true,
    doc: [comp("Card", [slot(null, p("slot text ü"))])],
    sel: rng(at("text"), after("ü")),
    steps: [cmd("toggleBold"), key("Mod-Shift-s")],
  },
  {
    name: "toggleBold over slot boundary",
    mdx: true,
    doc: [p("out é"), comp("Card", [slot(null, p("in"))])],
    sel: rng(at("out"), after("in")),
    steps: [cmd("toggleBold")],
  },
  {
    name: "toggleStrike around hard break and html inline",
    doc: [p("a", br(), "b", hInline("<kbd>K</kbd>"), "c")],
    sel: rng(at("a"), after("c")),
    steps: [cmd("toggleStrike")],
  },
];
