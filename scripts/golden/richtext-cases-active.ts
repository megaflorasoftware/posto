// isActive / getAttributes results for many selections. Each case walks a
// document with select steps only.

import { contexts } from "./richtext-contexts";
import { B, C, I, L, S, bq, code, h, item, ol, p, t, ul } from "./richtext-docs";
import { ALL, after, at, cur, nsel, before, rng, select, type CaseDef } from "./richtext-harness";

const walks: CaseDef[] = contexts.map((context) => ({
  name: `active states through ${context.name}`,
  mdx: context.mdx,
  doc: context.doc,
  sel: cur(Object.values(context.positions)[0]),
  steps: Object.values(context.positions).map((pos) => select(cur(pos))),
}));

export const activeCases: CaseDef[] = [
  ...walks,
  {
    name: "active states for ranges over marks",
    doc: [
      p(
        t("b", B),
        t("bi", B, I),
        t("i", I),
        t("s", S),
        t("c", C),
        t("l1", L("/one")),
        t("l2", L("/two")),
      ),
    ],
    sel: cur(at("b")),
    steps: [
      select(rng(at("b"), after("bi"))),
      select(rng(at("bi"), after("i"))),
      select(rng(at("b"), after("l2"))),
      select(rng(at("l1"), after("l1"))),
      select(rng(at("l1"), after("l2"))),
      select(rng(after("l"), after("l2"))),
      select(rng(at("s"), after("s"))),
      select(rng(at("c"), after("c"))),
      select(ALL),
    ],
  },
  {
    name: "active states for ranges over blocks",
    doc: [
      h(2, "head"),
      p("para"),
      ul(item("bullet", ol(null, item("number")))),
      bq(p("quote")),
      code("code"),
    ],
    sel: cur(at("head")),
    steps: [
      select(rng(at("head"), after("para"))),
      select(rng(at("bullet"), after("number"))),
      select(rng(at("number"), after("quote"))),
      select(rng(at("quote"), after("code"))),
      select(rng(after("ead"), after("p"))),
      select(ALL),
    ],
  },
  {
    name: "active states for node selections",
    doc: [
      p(t("a", B), { type: "image", attrs: { src: "/i.png", alt: null } }, t("b", B)),
      { type: "blockImage", attrs: { src: "/b.png", alt: null } },
      ul(item("x")),
    ],
    sel: cur(at("a")),
    steps: [
      select(nsel(before("image"))),
      select(nsel(before("blockImage"))),
      select(nsel(before("bulletList"))),
      select(nsel(before("listItem"))),
    ],
  },
];
