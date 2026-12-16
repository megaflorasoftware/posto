// Records what @posto/core's MDX scanners and prop-field helpers return, so
// the Rust port in crates/posto-core/src/mdx can be checked against them.
//
//   node scripts/golden/mdx.mjs
//
// Writes crates/posto-core/tests/golden/mdx.json. Node 24 strips the
// TypeScript types; the resolve hook adds the `.ts` the sources leave off.

import { registerHooks } from "node:module";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

registerHooks({
  resolve(specifier, context, next) {
    try {
      return next(specifier, context);
    } catch (error) {
      if (specifier.startsWith(".") && !specifier.endsWith(".ts")) {
        return next(`${specifier}.ts`, context);
      }
      throw error;
    }
  },
});

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const mdx = await import(join(root, "packages/core/src/mdx/mdx.ts"));
const fields = await import(join(root, "packages/core/src/mdx/propFields.ts"));

// Element snippets for the JSX and HTML scanners.
const elements = [
  `<Card />`,
  `<Card/>`,
  `<Card title="Hi" />`,
  `<Card title='It"s' count={3} flag {...rest} />`,
  `<Card>child</Card>`,
  `<Card>\n  nested <Card>inner</Card> text\n</Card> after`,
  `<Card><Card /><Card>x</Card></Card>`,
  `<Card data={{ a: { b: "}" } }}>x</Card>`,
  "<Card tpl={`a ${b} }`}>x</Card>",
  `<Card str="a > b">x</Card>`,
  `<Card fn={() => "<Card>"}>x</Card>`,
  `<Card>{/* comment </Card> */}</Card>`,
  `<Card>unclosed`,
  `<Card title="unterminated />`,
  `<Card data={{ unbalanced }>x</Card>`,
  `<Card.Body>x</Card.Body>`,
  `<Card.Body>x</Card>`,
  `<Card>x</Card >`,
  `<Card>x</ Card>`,
  `<Card>x</Card\n>`,
  `<Cards>x</Cards><Card>`,
  `<Card>a<Cards>b</Cards>c</Card>`,
  `<Card>a</CardX></Card>`,
  `<Card>a<Card b="unterminated>c</Card></Card>`,
  `<card>x</card>`,
  `<x:Svg>y</x:Svg>`,
  `<svg:rect width="1" />`,
  `<my-element a="1">x</my-element>`,
  `<div>a<span>b</span><br>c<img src="x"></div>`,
  `<div>a<span>b</div></span>`,
  `<div><!-- </div> --></div>`,
  `<div><!-- unclosed</div>`,
  `<div>a < b</div>`,
  `<div>1 <2</div>`,
  `<br>`,
  `<BR>`,
  `<hr/>`,
  `<img src="a.png" alt="x">rest`,
  `<p>x</P>`,
  `<>fragment</>`,
  `< div>x</div>`,
  `<div`,
  `<div>`,
  `<div\u00a0class="x">nbsp</div>`,
  `<Card title="é">ünïcödé 🎉</Card>`,
  `<Card title="🎉">{"🎉"}</Card>`,
  `<Fragment slot="a">x</Fragment>`,
  `<Card>\n  <Fragment slot="title">Hi</Fragment>\n  Body\n</Card>`,
  `<_x>y</_x>`,
  `<Card a={'{'} b="}">x</Card>`,
  `<Card a={"\\"}"}>x</Card>`,
];

const childrenSamples = [
  null,
  "",
  "plain text",
  `<Fragment slot="title">The *title*</Fragment>\nBody text`,
  `Intro\n<Fragment slot="a">A1</Fragment><Fragment slot="a">A2</Fragment>\n<Fragment slot="b">B</Fragment>`,
  `<Badge slot="icon" kind="x" />rest`,
  `<span slot="note">raw <b>html</b></span> and default`,
  `<span slot={dyn}>dynamic</span>`,
  `<div>no slot</div> <Card slot='q'>q</Card>`,
  `a < b <c <unclosed slot="x">`,
  `<Fragment slot="x">unclosed`,
  `  <Fragment slot="a">\n    indented\n  </Fragment>\n  default`,
  `é <Fragment slot="ü">ö</Fragment> 🎉`,
  `<p slot="x">one</p><p slot="x">two</p>`,
];

const dedentSamples = [
  "",
  "no indent",
  "  a\n  b",
  "    a\n  b\n\n      c",
  "\ta\n\t\tb",
  "  a\n\n  \n  b",
  "  a\n \u00a0b",
  "\u00a0 a\n  b",
  "   \n   ",
  "  é\n    ü",
];

const propsSamples = [
  "",
  ` title="Hi" count={3} flag`,
  ` a='x"y' b="it's"`,
  ` {...rest} a={{b: 1}}`,
  ` {notSpread}`,
  ` a=b`,
  ` a="unterminated`,
  ` a={unbalanced`,
  ` data-x="1" aria:label='y' _z`,
  ` 9bad="x"`,
  ` a = "spaced"  b =  {2} `,
  ` a="é" b={"🎉"}`,
  `\u00a0a="nbsp"`,
  ` a={\`tpl \${x}\`}`,
  ` a="" b={} c={ }`,
  ` slot="x" class="y"`,
  `slot='single'`,
  ` xslot="no"`,
];

const importStatements = [
  `import Card from "../components/Card.astro";`,
  `import Card, { Badge, Icon as Ico } from './x.astro'`,
  `import { a,\n  b as c,\n} from "y"`,
  `import "./side-effect.css";`,
  `import * as ns from "z";`,
  `import type { T } from "t";`,
  `import   Weird$Name   from   'w'`,
  `import {} from "empty"`,
  `import x from bare`,
  `import { alias as } from "a"`,
  `import { has as  b } from "a"`,
];

const markdownSamples = [
  "",
  `import Card from "./Card.astro";\n\n# Title`,
  `import A from "a";\nimport { B,\n  C } from "b";\n\n\nBody\nimport D from "d";`,
  `\n\nimport A from "a";\n\n\n\nText`,
  `# No imports\nimport A from "a";`,
  "```js\nimport x from 'y';\n```",
  `import { unclosed\nfrom "a"`,
  `importer is not an import`,
  `import\tTabbed from "t";\nText`,
  `import A from "a";`,
  `import A from "a";\n`,
  `  import Indented from "i";\nText`,
];

const pathPairs = [
  ["src/content/blog/post.mdx", "../../components/Card.astro"],
  ["src/content/blog/post.mdx", "./local.astro"],
  ["src/content/blog/post.mdx", "././a/./b.astro"],
  ["post.mdx", "../../up.astro"],
  ["src/a.mdx", "@/components/Card.astro"],
  ["src/a.mdx", "pkg"],
];

const relativePairs = [
  ["src/content/blog/post.mdx", "src/components/Card.astro"],
  ["src/content/blog/post.mdx", "src/content/blog/Card.astro"],
  ["post.mdx", "Card.astro"],
  ["post.mdx", "src/Card.astro"],
  ["a/b/c.mdx", "a/b"],
  ["a/b/c.mdx", "x/y/z.astro"],
];

const fileNames = [
  "captioned-image.astro",
  "Card.astro",
  "my_component.name.astro",
  "noext",
  ".hidden",
  "a--b__c  d.astro",
  "über-card.astro",
  "ßeta.astro",
  "😀-face.astro",
  "",
];

const astroSources = [
  `---\ninterface Props { title: string; count?: number }\n---\n<div><slot /><slot name="footer"/><slot name='footer'/><slot name="aside"></slot></div>`,
  `<slot name="a"><slot>`,
  `---\r\nconst x = 1;\r\n---\r\n<slot\nname="crlf" />`,
  `<slotted /><slot-x /><slot>`,
  `no slots`,
  `---\nexport interface Props extends Base<T> {\n  readonly id: string,\n  tags: string[]\n  kind: 'a' | "b"\n  onClick(): void;\n  nested: { a: number; b?: { c: string } };\n  map: Record<string, number>;\n  fn: (a: number, b: string) => void;\n}\n---`,
  `---\ntype Props = {\n  a: string;\n  b?: 'x' | 'y';\n};\n---`,
  `---\nimport type { CollectionEntry } from 'astro:content';\ntype Props = CollectionEntry<'blog'>['data'];\n---`,
  `---\nimport type { CollectionEntry as E } from "astro:content";\ntype A = E<'a'>;\ntype B = A['data'];\ninterface Props { b: B; c: A }\n---`,
  `---\nimport type * as C from 'astro:content';\ninterface Props { k: C.CollectionKey; e: C . CollectionEntry<'x'>; i: import("astro:content").SchemaContext }\n---`,
  `---\nconst s = "type Fake = string;";\ntype Props = { a: string };\n---`,
  `---\ntype Props = { unterminated: string;\n---`,
  `interface Props { é: string; ü?: number; emoji: '🎉' | "✓" }`,
];

const typeBodies = [
  "a: string; b?: number",
  "readonly a: string\nreadonly: boolean",
  "a: { b: string; c: number }, d: 'x;y'",
  "fn: (x: number) => void; g: Array<string>",
  "method(): void; other?(): string",
  "a: string;;;",
  "",
  "é: string",
  "a: `tpl;${x}`; b: string",
];

/** JSON can't hold undefined, so it's tagged; objects keep JS key order. */
function encode(value) {
  if (value === undefined) return { undefined: true };
  if (Array.isArray(value)) return { array: value.map(encode) };
  if (value !== null && typeof value === "object") {
    return { object: Object.entries(value).map(([key, item]) => [key, encode(item)]) };
  }
  if (typeof value === "number") return { number: String(value) };
  return { scalar: value };
}

const result = {
  elements: elements.map((src) => ({
    src,
    jsx: mdx.scanJsxBlock(src),
    any: mdx.scanAnyElement(src),
  })),
  slots: childrenSamples.map((children) => ({ children, buckets: mdx.splitSlots(children) })),
  slotAttr: propsSamples.map((source) => ({ source, value: mdx.slotAttr(source) })),
  assemble: [
    ["", []],
    ["  ", [{ name: "a", text: "  " }]],
    ["Body", [{ name: "title", text: "Hi" }]],
    ["", [{ name: "icon", text: ` <Badge slot="icon" /> ` }]],
    ["", [{ name: "icon", text: `<Badge slot="other" />` }]],
    ["x", [{ name: "a", text: `<span slot="a">s</span> trailing` }]],
  ].map(([defaultContent, named]) => ({
    defaultContent,
    named,
    result: mdx.assembleSlotChildren(defaultContent, named),
  })),
  dedent: dedentSamples.map((text) => ({ text, result: mdx.dedent(text) })),
  props: propsSamples.map((source) => {
    const props = mdx.parseProps(source);
    return {
      source,
      props,
      serialized: props ? mdx.serializeJsx("Card", props, null) : null,
      withChildren: props ? mdx.serializeJsx("Card", props, "kids") : null,
      values: props
        ? props.map((prop) => {
            const value = fields.propJsValue(prop);
            return value === fields.UNPARSED ? { unparsed: true } : { value: encode(value) };
          })
        : null,
    };
  }),
  importInfo: importStatements.map((statement) => ({ statement, info: mdx.importInfo(statement) })),
  extractImports: markdownSamples.map((markdown) => ({
    markdown,
    imports: mdx.extractImports(markdown),
    leading: mdx.splitLeadingImports(markdown),
  })),
  resolveImportPath: pathPairs.map(([file, spec]) => ({
    file,
    spec,
    result: mdx.resolveImportPath(file, spec),
  })),
  relativeImportPath: relativePairs.map(([from, to]) => ({
    from,
    to,
    result: mdx.relativeImportPath(from, to),
  })),
  componentName: fileNames.map((file) => ({ file, name: mdx.componentNameFromFile(file) })),
  astro: astroSources.map((source) => ({
    source,
    slots: mdx.parseAstroSlots(source),
    props: mdx.parseAstroProps(source),
    propsType: mdx.parseAstroPropsType(source),
    exportedProps: mdx.parseAstroExportedType(source, "Props"),
  })),
  typeMembers: typeBodies.map((body) => ({ body, defs: mdx.parseTypeMembers(body) })),
  literals: [
    "1",
    "-2.5e3",
    "1e400",
    "0.000001",
    "1e-7",
    "123456789012345678901234",
    "'single'",
    `"esc \\n \\t \\" \\\\ \\q"`,
    "{ a: 1, 'b': [true, false, null], c: undefined, }",
    "{ b: 1, 2: 'two', a: 3, 1: 'one' }",
    "{ b: 1, '2': 'two', '01': 'x' }",
    "[1, 2, ]",
    "[undefined, 1]",
    "{}",
    "[]",
    "{ a: b }",
    "foo()",
    "`tpl`",
    "trueish",
    "{ a: 1 } extra",
    "'unterminated",
    "'trailing\\",
    "{ $x_1: 'ok' }",
    " { a : 'é🎉' } ",
    "-0",
    "1.",
    "{ a: 1, a: 2 }",
  ].map((src) => {
    const value = fields.propJsValue({ name: "p", value: src, kind: "expression" });
    return {
      src,
      value: value === fields.UNPARSED ? { unparsed: true } : { value: encode(value) },
    };
  }),
  jsValueProps: [
    [undefined, false],
    [null, false],
    ["", false],
    [true, false],
    [false, false],
    [false, true],
    ["text", false],
    [3, false],
    [0.1, false],
    [1e21, false],
    [1.5e-7, false],
    [-0, false],
    [[], false],
    [[], true],
    [[1, "a", null, undefined], false],
    [{ b: 1, 2: "two", a: { c: "é\n\u0001", d: undefined } }, false],
  ].map(([value, required]) => ({
    value: encode(value),
    required,
    prop: fields.jsValueProp("p", value, required),
  })),
};

const out = join(root, "crates/posto-core/tests/golden/mdx.json");
mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, JSON.stringify(result, null, 1) + "\n");
console.log(`wrote ${out}`);
