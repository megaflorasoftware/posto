// Records what Chromium, which Obsidian runs in, makes of variables, colors and
// elements, for posto-engine's `theme::css`. Needs a Chrome or Chromium:
//
//   CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
//     node scripts/golden/theme-css.mjs

import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

/** Colors on their own. */
const COLORS = [
  "#abc",
  "#abcd",
  "#A1B2C3",
  "#a1b2c380",
  "#abcde",
  "RebeccaPurple",
  "transparent",
  "nonsense",
  "rgb(1, 2, 3)",
  "rgba(1, 2, 3, .5)",
  "rgb(1 2 3 / 50%)",
  "rgb(10%, 20%, 30%)",
  "rgb(10% 20 30)",
  "rgb(10%, 20, 30)",
  "rgba(#fff, .5)",
  "rgb(300, -5, 12.6)",
  "rgb(1, 2)",
  "rgb(1 2 3, .5)",
  "rgb(none 20 30)",
  "hsl(258, 88%, 66%)",
  "hsl(258deg 88% 66%)",
  "hsl(258 88 66)",
  "hsl(258, 88, 66%)",
  "hsla(0.5turn, 40%, 50%, 25%)",
  "hsl(-120, 150%, 50%)",
  "hsl(calc(258 - 3), calc(88% * 1.02), calc(66% * 1.15))",
  "hsl(258 calc(88% + 5) 66%)",
  "hwb(200 20% 30%)",
  "hwb(200 80% 80%)",
  "lab(50% 40 -30)",
  "lch(60 50% 120)",
  "oklab(0.6 0.1 -0.1)",
  "oklch(70% 0.1 200)",
  "oklch(0.7 40% 200deg / 0.4)",
  "oklch(0.8 0.3 150)",
  "color(srgb 0.2 0.4 0.6)",
  "color(srgb-linear 0.2 0.4 0.6)",
  "color(display-p3 0.2 0.4 0.6 / .5)",
  "color(xyz 0.2 0.3 0.4)",
  "color(xyz-d50 0.2 0.3 0.4)",
  "color-mix(in srgb, red, blue)",
  "color-mix(in srgb, red 20%, blue)",
  "color-mix(in srgb, red, 20% blue)",
  "color-mix(in srgb, red 20%, blue 20%)",
  "color-mix(in srgb, red 0%, blue 0%)",
  "color-mix(in srgb, #123456 30%, transparent)",
  "color-mix(in oklch, #123456 30%, transparent)",
  "color-mix(in oklch, #dce0e8 55%, transparent)",
  "color-mix(in oklch, white 6.7%, transparent)",
  "color-mix(in oklab, rgba(255, 0, 0, .3), blue)",
  "color-mix(in hsl, red, blue)",
  "color-mix(in hsl longer hue, red, lime)",
  "color-mix(in oklch increasing hue, red 40%, blue)",
  "color-mix(in lch decreasing hue, red 40%, blue)",
  "color-mix(in hwb, #808080, red)",
  "color-mix(in lab, teal 60%, gold)",
  "color-mix(in display-p3, teal 60%, gold)",
  "color-mix(in srgb-linear, teal 60%, gold)",
  "color-mix(in xyz, teal 60%, gold)",
  "color-mix(in srgb, color-mix(in oklch, red, blue) 40%, white)",
  "color-mix(in nowhere, red, blue)",
  "color-mix(in srgb, red)",
  "rgb(from #123456 r g b / 50%)",
  "rgb(from #123456 calc(r * 2) g 0)",
  "hsl(from #4080c0 h s calc(l + 10))",
  "hsl(from #4080c0 calc(h + 180) s l / alpha)",
  "oklch(from #4080c0 calc(l * 0.8) c h)",
  "oklch(from #4080c0 l calc(c / 2) h)",
  "oklab(from rgba(9, 9, 200, .4) l a b)",
  "color(from #4080c0 srgb r calc(g * 0.5) b)",
  "light-dark(red, blue)",
  "contrast-color(#777)",
  "contrast-color(#123456)",
  "rgb(min(10, 20) max(10, 20) clamp(0, 300, 255))",
  "rgb(calc(1 -1) 2 3)",
  "hsl(from #a882ff h calc(s * 1.5) l)",
  "hsl(258 150% 50%)",
  "color-mix(in oklch longer hue, red, white)",
];

/** Stylesheets that set `--x`. */
const SHEETS = [
  "body { --x: var(--y, #111) }",
  "body { --x: var(--y,) }",
  "body { --x: var(--y); --y: var(--x) }",
  "body { --x: var(--y, #111); --y: var(--z, #222); --z: var(--y) }",
  "body { --x: rgb(var(--y)); --y: 1, 2, 3 }",
  "body { --x: rgba(var(--y), var(--z)); --y: 1, 2, 3; --z: .5 }",
  "body { --x: hsl(var(--h)var(--s)50%); --h: 20; --s: 30% }",
  "body { --x: #111; --x: var(-y) }",
  "body { --x: #111; --x: color.mix(var(var(--y))) }",
  "body { --x: #111; --x: #222) }",
  "body { --x: #111; --x: }",
  "body { --X: #111 }",
  "body { --\\78: #111 }",
  "body { --x : #111 ! important; --x: #222 }",
  "body { --x: #111; ; ; color: red; --y: { a: b } ; }",
  ":root { --x: var(--y); --y: #111 } body { --y: #222 }",
  ":root { --x: #111 } body { --x: inherit }",
  ":root { --x: #111 } body { --x: initial }",
  ":root { --x: #111 !important } body { --x: #222 }",
  ".theme-dark { --x: #111 } body { --x: #222 }",
  ".theme-dark { --x: #111 } body.theme-dark { --x: #222 } .theme-dark { --x: #333 }",
  "body:not(.a) { --x: #111 } .theme-dark { --x: #222 }",
  "body:not(#a) { --x: #111 } .theme-dark { --x: #222 }",
  ":is(body, #a) { --x: #111 } .theme-dark { --x: #222 }",
  ":where(.theme-dark) { --x: #111 } body { --x: #222 }",
  ":is(:nonsense, body) { --x: #111 }",
  "body, :nonsense { --x: #111 }",
  "body, ::-webkit-nonsense { --x: #111 }",
  "body:has(.nothing) { --x: #111 }",
  "body::before { --x: #111 }",
  "body[class] { --x: #111 }",
  "body[class*='dark' i] { --x: #111 }",
  "body[class~=theme-dark] { --x: #111 }",
  "html > body.theme-dark { --x: #111 }",
  "* { --x: #111 }",
  "BODY { --x: #111 }",
  ".THEME-DARK { --x: #111 }",
  "body { &.theme-dark { --x: #111 } --x: #222 }",
  "body { .theme-dark& { --x: #111 } }",
  ".theme-dark { body& { --x: #111 } }",
  "html { body { --x: #111 } > body { --x: #222 } }",
  "body { @media screen { --x: #111 } }",
  "@media (min-width: 400px) { body { --x: #111 } }",
  "@media print { body { --x: #111 } }",
  "@media not print { body { --x: #111 } }",
  "@media (width >= 400px) and (hover: hover) { body { --x: #111 } }",
  "@supports (color: red) { body { --x: #111 } }",
  "@supports not (color: red) { body { --x: #111 } }",
  "@supports (-moz-appearance: none) { body { --x: #111 } }",
  "@supports selector(:has(a)) { body { --x: #111 } }",
  "@layer a, b; @layer b { body { --x: #111 } } @layer a { body { --x: #222 } }",
  "@layer a { body { --x: #111 } } body { --x: #222 }",
  "@layer a { body { --x: #111 !important } } body { --x: #222 !important }",
  "@layer { body { --x: #111 } } @layer { body { --x: #222 } }",
  "@import 'x.css'; body { --x: #111 }",
  "@font-face { src: url(data:font/woff2;base64,{}) } body { --x: #111 }",
  "@keyframes a { from { --x: #222 } } body { --x: #111 }",
  "/* body { --x: #222 } */ body { --x: #111 /* } */ }",
  "body { --x: #111 } } body { --x: #222 } body { --y: 0 }",
  "body { content: '}'; --x: #111 }",
  "body { content: 'a\n'; --x: #111; --z: 1; --x: #222 }",
  "body { background: url(a;b}c); --x: #111 }",
  "body { --x: #111",
  "@layer a { body { --x: #111 } @layer b { body { --x: #222 } } }",
  "@layer a, b; @layer b { body { --x: #111 } } @layer a.c { body { --x: #222 } }",
  "@layer a { @layer b { body { --x: #111 !important } } body { --x: #222 !important } }",
  "@layer a { @layer { body { --x: #111 } } @layer { body { --x: #222 } } }",
  "@layer a.b { body { --x: #111 } } @layer a { body { --x: #222 } }",
  "@media not screen and (max-width: 500px) { body { --x: #111 } }",
  "@media not (nonsense: 3) { body { --x: #111 } }",
  "@media (nonsense: 3), (color) { body { --x: #111 } }",
  "@media (min-resolution: 1dppx) { body { --x: #111 } }",
  "@media (min-aspect-ratio: 1/1) { body { --x: #111 } }",
  "@media (width: 1280px) { body { --x: #111 } }",
  "@supports (-webkit-touch-callout: none) { body { --x: #111 } }",
  "@supports not (-webkit-touch-callout: none) { body { --x: #111 } }",
  "body:first-of-type { --x: #111 }",
  "body:last-child { --x: #111 }",
  "body:first-child { --x: #111 }",
  "body:only-of-type:dir(ltr) { --x: #111 }",
  "head + body { --x: #111 }",
  "head ~ body { --x: #111 }",
  "html + body { --x: #111 }",
  ":scope > body { --x: #111 }",
  "body::nonsense, body { --x: #111 }",
  ":matches(body) { --x: #111 }",
  "body { &&, & { &.theme-dark { --x: #111 } } --x: #222 }",
  "<!-- body { --x: #111 } -->",
];

/** Stylesheets on top of Obsidian's own, with an element of the sample page and
 * the property to look at. */
const ELEMENTS = [
  ["h1 { font: italic 600 2em/1.1 'A B', Georgia, serif }", "h1", "font-family"],
  ["h1 { font: italic 600 2em/1.1 'A B', Georgia, serif }", "h1", "font-size"],
  ["h1 { font: italic 600 2em/1.1 'A B', Georgia, serif }", "h1", "font-weight"],
  ["h1 { font: italic 600 2em/1.1 'A B', Georgia, serif }", "h1", "line-height"],
  ["h1 { font: italic 600 2em/1.1 'A B', Georgia, serif }", "h1", "font-style"],
  ["body { --h2-size: 1.5rem }", "h2", "font-size"],
  ["body { --h2-size: calc(1em + 4px) }", "h2", "font-size"],
  ["body { --h2-size: clamp(1em, 3em, 40px) }", "h2", "font-size"],
  ["body { --font-text-size: 20px }", "h3", "font-size"],
  [".markdown-preview-view h3 { font-size: larger }", "h3", "font-size"],
  [".markdown-preview-view h3 { font-size: 150% }", "h3", "font-size"],
  ["body { --h1-weight: 0 }", "h1", "font-weight"],
  ["strong { font-weight: bolder }", "bold", "font-weight"],
  ["body { --bold-modifier: 100; --font-weight: 300 }", "bold", "font-weight"],
  ["body { --font-text-theme: 'X', 'Y Z' }", "paragraph", "font-family"],
  ["body { --line-height-normal: 1.8 }", "paragraph", "line-height"],
  ["p { line-height: 150% }", "bold", "line-height"],
  ["body { --p-spacing: 1.25em }", "paragraph", "margin-bottom"],
  ["p { margin-block: 3px 5px }", "paragraph", "margin-bottom"],
  ["body { --p-spacing: 10px }", "h2", "margin-top"],
  [".markdown-rendered h2 { margin: 1em 0 }", "h2", "margin-top"],
  ["body { --file-line-width: 40rem }", "text", "max-width"],
  ["body { --bold-color: red }", "bold", "color"],
  ["p { -webkit-text-fill-color: teal }", "bold", "-webkit-text-fill-color"],
  [
    "p { -webkit-text-fill-color: currentColor } strong { color: teal }",
    "bold",
    "-webkit-text-fill-color",
  ],
  [".markdown-rendered p > em { color: color-mix(in srgb, currentcolor, red) }", "italic", "color"],
  ["blockquote p { color: teal }", "quote-text", "color"],
  ["body { --blockquote-color: teal }", "quote-text", "color"],
  ["body { --blockquote-font-style: italic }", "quote-text", "font-style"],
  ["body { --blockquote-border-thickness: 5px }", "quote", "border-left-width"],
  [".markdown-rendered blockquote { border: none }", "quote", "border-left-width"],
  [
    ".markdown-rendered blockquote { border-left: thick dashed #123456 }",
    "quote",
    "border-left-width",
  ],
  [
    ".markdown-rendered blockquote { border-left: thick dashed #123456 }",
    "quote",
    "border-left-color",
  ],
  [
    ".markdown-rendered blockquote { background: url(a.png) no-repeat, #abc }",
    "quote",
    "background-color",
  ],
  [".markdown-rendered blockquote { background: var }", "quote", "background-color"],
  [
    ".markdown-rendered blockquote { background: #abc; background-color: }",
    "quote",
    "background-color",
  ],
  ["h2 { border-bottom: 1px solid }", "h2", "border-bottom-width"],
  ["h2 { border-bottom: 1px solid; color: #345 }", "h2", "border-bottom-color"],
  ["h2 { border-width: 1px 2px 3px; border-style: solid }", "h2", "border-bottom-width"],
  ["h2 { border-width: 1px 2px 3px; border-style: solid }", "h2", "border-left-width"],
  ["h2 { border-bottom: 1px solid red blue }", "h2", "border-bottom-width"],
  ["h2 { text-align: center }", "h2", "text-align"],
  ["h2 { border-top-left-radius: 0; border-radius: 1em 2px }", "h2", "border-top-left-radius"],
  ["body { --radius-s: 0 }", "code", "border-top-left-radius"],
  ["body { --radius-s: 0px }", "code", "border-top-left-radius"],
  ["body { --code-size: 90% }", "code", "font-size"],
  [".markdown-rendered pre { border: 1px solid #111 }", "code-block", "border-top-width"],
  [
    "a { text-decoration: none } .external-link { text-decoration: none }",
    "link",
    "text-decoration-line",
  ],
  ["a { text-decoration: none }", "link", "text-decoration-line"],
  ["tr:nth-child(2n) td { background: #eee }", "second-cell", "background-color"],
  ["tr:nth-child(2n) { background: #eee }", "second-row", "background-color"],
  ["tr:nth-child(2n) { background: #eee }", "first-row", "background-color"],
  ["body { --table-row-alt-background: #eee }", "first-row", "background-color"],
  ["thead { background: #eee }", "header-row", "background-color"],
  [".el-p:has(> p > strong) strong { color: red }", "bold", "color"],
  [".el-h1:has(+ .el-p strong) h1 { color: red }", "h1", "color"],
  [".el-h1:has(+ .el-p em, + .el-p) h1 { color: red }", "h1", "color"],
  [".el-h1:has(+ .el-quote p) h1 { color: red }", "h1", "color"],
  ["body { --bold-modifier: 700 }", "bold", "font-weight"],
  [".markdown-rendered h2 { margin: 3em 5% 1em }", "h2", "margin-bottom"],
  ["li:nth-child(-n-9223372036854775807) { color: red }", "item", "color"],
  ["[class~='external-link'][class*='NAL' i] { color: red }", "link", "color"],
  ["[class|='external'] { color: red }", "link", "color"],
  [".markdown-rendered th { font-weight: lighter }", "header-cell", "font-weight"],
  ["hr { border-top: 3px dotted red !important }", "rule", "border-top-width"],
  ["hr { border-top: 3px dotted red !important }", "rule", "border-top-color"],
  ["button { background: tomato }", "button", "background-color"],
  ["button:not(.clickable-icon) { background: tomato }", "button", "background-color"],
  ["button:not(.clickable-icon) { background: tomato }", "main-button", "background-color"],
  ["button.mod-cta:hover { background: tomato }", "main-button", "background-color"],
  ["button { border-radius: 99px }", "button", "border-top-left-radius"],
  ["input[type='text'], input[type='search'] { border: 0 }", "input", "border-top-width"],
  ["input:checked { background: tomato }", "checkbox", "background-color"],
  ["input:not(:checked) { background: tomato }", "checkbox", "background-color"],
  [".menu { border-radius: inherit }", "menu", "border-top-left-radius"],
  ["li:has(> input:checked) { color: gray }", "done-task", "color"],
  ["h1 + h2, .el-p + .el-h2 > h2 { color: tomato }", "h2", "color"],
  [".el-h1 ~ .el-h3 > :first-child { color: tomato }", "h3", "color"],
  [".markdown-rendered { & h4 { color: tomato } }", "h4", "color"],
  ["[data-type=markdown] [class^=markdown] h4 { color: tomato }", "h4", "color"],
  ["body { --a: 2em } h4 { padding-left: var(--a) }", "h4", "padding-left"],
];

const cases = [...COLORS.map((color) => `body { --x: ${color} }`), ...SHEETS];

const theme = (file) =>
  readFileSync(new URL(`../../crates/posto-engine/src/theme/${file}`, import.meta.url), "utf8");

const page = `<!doctype html><meta charset="utf-8"><body class="theme-dark"><script>
const cases = ${JSON.stringify(cases).replaceAll("<", "\\u003c")};
const pixel = document.createElement("canvas").getContext("2d");
const probe = document.createElement("i");
document.body.append(probe);
document.documentElement.style.colorScheme = "dark";
const read = (css) => {
  const style = document.createElement("style");
  style.textContent = css;
  document.head.append(style);
  const value = getComputedStyle(document.body).getPropertyValue("--x").trim();
  let answer = null;
  if (value && CSS.supports("color", value)) {
    probe.style.color = value;
    pixel.clearRect(0, 0, 1, 1);
    pixel.fillStyle = getComputedStyle(probe).color;
    pixel.fillRect(0, 0, 1, 1);
    answer = [...pixel.getImageData(0, 0, 1, 1).data];
  }
  style.remove();
  return answer;
};
const addStyle = (css) => {
  const style = document.createElement("style");
  style.textContent = css;
  document.head.append(style);
  return style;
};
// What's in the sample page, which has an element in every line.
const build = (text) => {
  const named = {};
  const around = [{ depth: -1 }];
  for (const line of text.split("\\n")) {
    const element = line.trimStart();
    if (!element || element.startsWith("#")) continue;
    const depth = line.length - element.length;
    const [, tag, classes, attributes, name] =
      /^(\\w+)((?:\\.[\\w-]+)*)((?:\\[[^\\]]*\\])*)(?: = (.*))?$/.exec(element);
    while (around.at(-1).depth >= depth) around.pop();
    const known = { html: document.documentElement, head: document.head, body: document.body };
    const node = known[tag] ?? document.createElement(tag);
    node.className = classes.split(".").filter(Boolean).join(" ");
    for (const [, key, value] of attributes.matchAll(/\\[([^=\\]]+)=?([^\\]]*)\\]/g)) {
      node.setAttribute(key, value);
    }
    if (!known[tag]) around.at(-1).node.append(node);
    if (name) named[name] = node;
    around.push({ depth, node });
  }
  return named;
};
const measure = (elements) => {
  // As in the reader, elements only look like what a stylesheet says.
  addStyle(":where(*:not(style, script, head)) { all: unset }");
  addStyle(${JSON.stringify(theme("reader.css")).replaceAll("<", "\\u003c")});
  const named = build(${JSON.stringify(theme("reader.page").replaceAll("CLASS", "theme-dark"))});
  return elements.map(([css, element, property]) => {
    const style = addStyle(css);
    let value = getComputedStyle(named[element]).getPropertyValue(property);
    style.remove();
    if (property.endsWith("color")) {
      pixel.clearRect(0, 0, 1, 1);
      pixel.fillStyle = value;
      pixel.fillRect(0, 0, 1, 1);
      const parts = [...pixel.getImageData(0, 0, 1, 1).data];
      value = "#" + parts.map((part) => part.toString(16).padStart(2, "0")).join("");
    }
    return [css, element, property, value];
  });
};
// Until then the body isn't the last child of anything.
addEventListener("load", () => {
  const colors = cases.map((css) => [css, read(css)]);
  document.body.textContent = "";
  const elements = measure(${JSON.stringify(ELEMENTS)});
  document.body.textContent = JSON.stringify({ colors, elements });
});
</script>`;

const chrome = process.env.CHROME;
if (!chrome) throw new Error("Set CHROME to a Chrome or Chromium");
const folder = mkdtempSync(join(tmpdir(), "theme-css-"));
try {
  writeFileSync(join(folder, "page.html"), page);
  const dom = execFileSync(
    chrome,
    [
      "--headless",
      "--window-size=1280,800",
      `--user-data-dir=${join(folder, "profile")}`,
      "--dump-dom",
      `file://${join(folder, "page.html")}`,
    ],
    { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
  );
  const body = dom.slice(dom.indexOf("<body"), dom.lastIndexOf("</body>"));
  const text = body
    .slice(body.indexOf(">") + 1)
    .replaceAll("&lt;", "<")
    .replaceAll("&gt;", ">")
    .replaceAll("&amp;", "&");
  const { colors, elements } = JSON.parse(text);
  const save = (name, answers) => {
    const out = new URL(`../../crates/posto-engine/tests/golden/${name}`, import.meta.url);
    writeFileSync(out, `${JSON.stringify(answers, null, 2)}\n`);
    console.log(`${answers.length} cases in ${fileURLToPath(out)}`);
  };
  save(
    "theme_css.json",
    colors.map(([css, color]) => ({ css, color })),
  );
  save(
    "theme_elements.json",
    elements.map(([css, element, property, value]) => ({ css, element, property, value })),
  );
} finally {
  rmSync(folder, { recursive: true, force: true });
}
