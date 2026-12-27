// Records what Chromium, which Obsidian runs in, makes of variables and colors,
// for posto-engine's `theme::css`. Needs a Chrome or Chromium:
//
//   CHROME="/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" \
//     node scripts/golden/theme-css.mjs

import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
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

const cases = [...COLORS.map((color) => `body { --x: ${color} }`), ...SHEETS];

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
// Until then the body isn't the last child of anything.
addEventListener("load", () => {
  document.body.textContent = JSON.stringify(cases.map((css) => [css, read(css)]));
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
  const answers = JSON.parse(text).map(([css, color]) => ({ css, color }));
  const out = new URL("../../crates/posto-engine/tests/golden/theme_css.json", import.meta.url);
  writeFileSync(out, `${JSON.stringify(answers, null, 2)}\n`);
  console.log(`${answers.length} cases in ${fileURLToPath(out)}`);
} finally {
  rmSync(folder, { recursive: true, force: true });
}
