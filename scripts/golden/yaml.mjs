// Records how npm `yaml` (through @posto/core's frontmatter helpers) parses
// and edits YAML, so the Rust port in crates/posto-core/src/yaml can be
// checked against it.
//
//   node scripts/golden/yaml.mjs
//
// Writes crates/posto-core/tests/golden/yaml.json:
//   parse   sources and the value `YAML.parse` gives (or that it fails)
//   edits   hand-written edit scripts: the text and value after them
//   random  seeded random edit scripts over ordinary frontmatter
//   files   parseFile/serializeFile and scalarFrontmatter on whole files
//   data    data documents (JSON, YAML, TOML) edited through dataDocument.ts
// Node 24 strips the TypeScript types; the resolve hook adds the `.ts` the
// sources leave off.

import { registerHooks, createRequire } from "node:module";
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
const require = createRequire(join(root, "packages/core/package.json"));
const YAML = require("yaml");
const fm = await import(join(root, "packages/core/src/pagescms/frontmatter.ts"));
const scalars = await import(join(root, "packages/core/src/pagescms/frontmatterScalars.ts"));
const data = await import(join(root, "packages/core/src/project/dataDocument.ts"));
const { edits } = await import(join(root, "scripts/golden/yaml-cases.mjs"));

/** JSON for values npm `yaml` returns: Infinity and NaN become null like
 * JSON.stringify, dates become ISO strings. */
function plain(value) {
  return value === undefined ? null : JSON.parse(JSON.stringify(value));
}

// ---- parse -------------------------------------------------------------

const parseSources = [
  "",
  "# only a comment\n",
  "a: 1\n",
  "a: 007\nb: 0o14\nc: 1e3\nd: .inf\ne: ~\nf: yes\ng: 2020-01-01\nh: -.INF\ni: +12\nj: 0x1F\nk: 1.\nl: .5\nm: 1_000\nn: -0\no: 0X1F\np: 0O17\nq: .NaN\nr: 1.50\ns: 12e-3\nt: 2001-12-14t21:59:43.10-05:00\nu: True\nv: NULL\nw: nUll\nx: 0b101\ny: 0x\nz: 1e\n",
  "1: one\n2.5: two\ntrue: three\n~: four\n\"quoted\": five\n'single': six\n",
  's1: \'it\'\'s\'\ns2: "tab\\there \\u00e9 \\x41 \\\\ \\" \\/"\ns3: "line\\nbreak"\ns4: "folded\n  across\n\n  lines"\ns5: plain\n  continued\n  lines\n',
  "lit: |\n  a\n  b\nlitkeep: |+\n  a\n\nlitstrip: |-\n  a\nfold: >\n  a\n  b\n\n  c\nindented: |2\n    two extra\n",
  "seq:\n- a\n- b\nnested:\n  - [1, 2]\n  - {x: y}\n  -\n  - - deep\nflow: {a: [1, {b: c}], 'k': \"v\"}\nmulti: [\n  one,\n  two,\n]\n",
  "base: &b\n  x: 1\nref: *b\nmerge:\n  <<: *b\n  y: 2\nscalar: &s hello\nagain: *s\n",
  "tagged: !!str 12\nint: !!int 12\nbadint: !!int abc\nfloat: !!float 1.5\ncustom: !thing value\nbool: !!bool true\nnull: !!null ''\nnonspecific: ! 12\n",
  "---\na: 1\n...\n",
  "%YAML 1.2\n---\na: 1\n",
  "a: 1\r\nb:\r\n  - x\r\n",
  "\ufeffa: 1\n",
  "key: value # comment\n# trailing\n",
  "? complex key\n: value\n? [a, b]\n: flow key\n",
  "a: 1\na: 2\n",
  "a: [\n",
  "a: b: c\n",
  "- a\n- b\n",
  "plain string\n",
  "---\na: 1\n---\nb: 2\n",
  "a:\n\tb: 1\n",
  "unicode: été 日本 🎉\nemoji_key_🎉: yes\n",
  "empty_flow: []\nempty_map: {}\nempty_str: ''\nempty_dq: \"\"\nnull_value:\n",
  "a: *missing\n",
  "a: 'unterminated\n",
  "a: 1\n b: 2\n",
  'key with spaces: 1\n"key: colon": 2\n',
  "big: 12345678901234567890\nneg: -9007199254740993\nhexbig: 0xFFFFFFFFFFFFFFFFFF\n",
  "date: 2024-01-15\ndatetime: 2024-01-15T10:30:00Z\nspaced: 2024-01-15 10:30:00\n",
];

function parseCase(source) {
  const doc = YAML.parseDocument(source);
  if (doc.errors.length > 0) return { source, error: doc.errors[0].message };
  try {
    return { source, value: plain(doc.toJS()) };
  } catch (error) {
    // `YAML.parse` throws here too (an alias without its anchor).
    return { source, error: error.message };
  }
}

// ---- edits ---------------------------------------------------------------

function applyOps(doc, ops) {
  for (const op of ops) {
    switch (op.op) {
      case "set":
        fm.setValue(doc, op.path, op.value, op.date ? { dateField: true } : undefined);
        break;
      case "delete":
        fm.deleteValue(doc, op.path);
        break;
      case "push":
        fm.appendListItem(doc, op.path, op.value);
        break;
      case "remove":
        fm.removeListItem(doc, op.path, op.index);
        break;
      case "move":
        fm.moveListItem(doc, op.path, op.from, op.to);
        break;
      default:
        throw new Error(`unknown op ${op.op}`);
    }
  }
}

function editCase({ name, source, ops, empty }) {
  const doc = empty ? new YAML.Document({}) : YAML.parseDocument(source);
  try {
    applyOps(doc, ops);
    const output = doc.toString({ lineWidth: 0 });
    return { name, source: empty ? null : source, ops, output, value: plain(doc.toJS()) };
  } catch (error) {
    return { name, source: empty ? null : source, ops, throws: error.message };
  }
}

// ---- random ----------------------------------------------------------------

// A small deterministic generator (mulberry32) so the cases are stable.
function rng(seed) {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const randomBases = [
  'title: "Hello world"\ndescription: "A post"\ndate: 2024-01-15\ndraft: false\ntags:\n  - "one"\n  - "two"\n',
  "title: Plain title\nauthor:\n  name: Ann\n  url: https://example.com\nimages:\n  - src: /a.png\n    alt: First\n  - src: /b.png\n    alt: Second\n",
  "layout: post\ncount: 3\nratio: 1.5\nempty:\nlist: []\nmap: {}\n",
  "",
];

const words = [
  "alpha",
  "beta",
  "Gamma ray",
  "",
  "123",
  "true",
  "null",
  "2024-02-03",
  "a: b",
  "# hash",
  "line\nbreak",
  'quote " mark',
  "it's",
  " lead",
  "trail ",
  "é日🎉",
  "x".repeat(45) + "\nwrapped",
];

function randomValue(next, depth = 0) {
  const r = next();
  if (depth < 2 && r < 0.12) {
    const n = Math.floor(next() * 3);
    return Array.from({ length: n }, () => randomValue(next, depth + 1));
  }
  if (depth < 2 && r < 0.22) {
    const n = Math.floor(next() * 3);
    const out = {};
    for (let i = 0; i < n; i++)
      out[["k", "name", "src", "alt", "x y"][Math.floor(next() * 5)]] = randomValue(
        next,
        depth + 1,
      );
    return out;
  }
  if (r < 0.3) return Math.floor(next() * 2000) - 1000;
  if (r < 0.35) return Math.round(next() * 1e4) / 100;
  if (r < 0.4) return next() < 0.5;
  if (r < 0.43) return null;
  return words[Math.floor(next() * words.length)];
}

function randomPath(next, value) {
  const path = [];
  let current = value;
  for (;;) {
    if (Array.isArray(current) && current.length > 0 && next() < 0.6) {
      const index = Math.floor(next() * current.length);
      path.push(index);
      current = current[index];
    } else if (
      current &&
      typeof current === "object" &&
      !Array.isArray(current) &&
      Object.keys(current).length > 0 &&
      next() < 0.6
    ) {
      const keys = Object.keys(current);
      const key = keys[Math.floor(next() * keys.length)];
      path.push(key);
      current = current[key];
    } else {
      return { path, current };
    }
  }
}

function randomCases(count) {
  const cases = [];
  for (let seed = 1; cases.length < count; seed++) {
    const next = rng(seed);
    const source = randomBases[seed % randomBases.length];
    const doc = source === "" ? new YAML.Document({}) : YAML.parseDocument(source);
    const ops = [];
    const steps = 1 + Math.floor(next() * 5);
    let failed = false;
    for (let step = 0; step < steps; step++) {
      const value = plain(doc.toJS()) ?? {};
      const { path, current } = randomPath(next, value);
      const r = next();
      let op;
      if (Array.isArray(current) && r < 0.3) {
        op = { op: "push", path, value: randomValue(next) };
      } else if (Array.isArray(current) && current.length > 1 && r < 0.5) {
        op = {
          op: "move",
          path,
          from: Math.floor(next() * current.length),
          to: Math.floor(next() * current.length),
        };
      } else if (Array.isArray(current) && current.length > 0 && r < 0.6) {
        op = { op: "remove", path, index: Math.floor(next() * current.length) };
      } else if (path.length > 0 && r < 0.7) {
        op = { op: "delete", path };
      } else if (current && typeof current === "object" && !Array.isArray(current) && r < 0.9) {
        op = {
          op: "set",
          path: [...path, ["title", "new_key", "tags", "k"][Math.floor(next() * 4)]],
          value: randomValue(next),
        };
      } else if (path.length > 0) {
        op = { op: "set", path, value: randomValue(next), date: next() < 0.2 };
      } else {
        op = { op: "set", path: ["added"], value: randomValue(next) };
      }
      ops.push(op);
      try {
        applyOps(doc, [op]);
        doc.toString({ lineWidth: 0 });
      } catch {
        failed = true;
        break;
      }
    }
    if (failed) continue;
    cases.push({
      name: `random ${seed}`,
      source: source === "" ? null : source,
      ops,
      output: doc.toString({ lineWidth: 0 }),
      value: plain(doc.toJS()),
    });
  }
  return cases;
}

// ---- files -----------------------------------------------------------------

const fileSources = [
  "---\ntitle: Hello\n---\nBody text\n",
  "---\ntitle: Hello\n---\n",
  "---\ntitle: Hello\n---",
  "---\r\ntitle: Hello\r\ndate: 2024-01-01\r\n---\r\nBody\r\n",
  "---\n---\nBody only\n",
  "# No frontmatter\n\nText\n",
  "---\ntitle: [unclosed\n---\nBody\n",
  "---\n# just a comment\n---\nBody\n",
  "---\ntitle: x\n---\n\n---\nnot frontmatter\n---\n",
  '---\ntitle: "A: colon"\nslug: "hello:world"\nleading_zero: 01\ninteger: 12\ndecimal: 1.50\nhexadecimal: 0x1F\nhexadecimal_uppercase: 0X1F\noctal: 0o17\noctal_uppercase: 0O17\nenabled: true\ndisabled: FALSE\nlegacy_boolean: yes\nempty:\nnested:\n  child: value\nsequence:\n  - first\ninline_map: { child: value }\ninline_sequence: [first, second]\nplain_with_comment: visible # hidden comment\n---\n\nFixture body.\n',
  "---\nnum: -007\nplus: +01\nzero: 0\nfloat: 1.0\nblank: '   '\n---\n",
];

function fileCase(content) {
  const parsed = fm.parseFile(content);
  const set = fm.parseFile(content);
  let edited = null;
  if (!set.error) {
    try {
      fm.setValue(set.doc, ["title"], "Edited");
      edited = fm.serializeFile(set);
    } catch (error) {
      edited = { throws: error.message };
    }
  }
  return {
    content,
    had_frontmatter: parsed.hadFrontmatter,
    body: parsed.body,
    error: parsed.error ?? null,
    value: parsed.error ? null : plain(parsed.doc.toJS()),
    serialized: parsed.error ? null : fm.serializeFile(parsed),
    edited_title: edited,
    scalars: scalars.scalarFrontmatter(content),
  };
}

// ---- data documents --------------------------------------------------------

const dataCases = [
  { format: "json", source: '[{"id":"one","title":"One"}]\n' },
  {
    format: "json",
    source:
      '{\n  "$schema": "x",\n  "a": {"title": "A", "n": 1.5e300, "small": 1e-7},\n  "b": {"title": "B"}\n}\n',
  },
  { format: "json", source: '{"authors": [{"slug": "ann", "n": 1}, {"slug": 2}]}' },
  { format: "yaml", source: "# authors\n- id: one\n  title: One # keep me\n" },
  { format: "yaml", source: "one:\n  title: One\ntwo:\n  title: Two\n" },
  { format: "yaml", source: "authors:\n  - id: one\n  - id: two\n" },
  { format: "toml", source: '[one]\ntitle = "One"\n\n[two]\ntitle = "Two"\n' },
  {
    format: "toml",
    source:
      '# people\n[[authors]]\nid = "one"\ntitle = "One"\n\n[[authors]]\nid = "two"\ntitle = "Two"\n',
  },
  { format: "json", source: "{broken" },
  { format: "yaml", source: "a: [\n" },
  { format: "toml", source: "a = \n" },
];

function dataCase({ format, source }) {
  const parsed = data.parseDataDocument(source, format);
  const result = {
    format,
    source,
    error: parsed.error ? true : false,
    value: parsed.error ? null : plain(parsed.yaml ? parsed.yaml.toJS() : parsed.value),
    entries: data.dataDocumentEntries(parsed),
  };
  if (parsed.error) return result;
  const entries = result.entries;
  if (entries.length > 0) {
    const first = entries[0];
    data.setDataValue(parsed, [...first.path, "title"], "Updated");
    data.setDataValue(parsed, [...first.path, "profile", "name"], "Nested");
    data.appendDataListItem(parsed, [...first.path, "tags"], "t1");
    data.appendDataListItem(parsed, [...first.path, "tags"], "t2");
    data.moveDataListItem(parsed, [...first.path, "tags"], 0, 1);
    data.removeDataListItem(parsed, [...first.path, "tags"], 1);
    data.deleteDataValue(parsed, [...first.path, "profile"]);
  }
  const added = data.appendDataEntry(parsed, { id: "three", title: "Three" });
  result.added = added;
  result.after_append = plain(parsed.yaml ? parsed.yaml.toJS() : parsed.value);
  result.output = data.serializeDataDocument(parsed);
  result.entries_after = data.dataDocumentEntries(data.parseDataDocument(result.output, format));
  if (entries.length > 0) {
    data.removeDataEntry(parsed, entries[0]);
    result.after_remove = plain(parsed.yaml ? parsed.yaml.toJS() : parsed.value);
    result.output_after_remove = data.serializeDataDocument(parsed);
  }
  return result;
}

const golden = {
  generator: "scripts/golden/yaml.mjs",
  yaml_version: require("yaml/package.json").version,
  parse: parseSources.map(parseCase),
  edits: edits.map(editCase),
  random: randomCases(300),
  files: fileSources.map(fileCase),
  data: dataCases.map(dataCase),
};

const out = join(root, "crates/posto-core/tests/golden/yaml.json");
mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, JSON.stringify(golden) + "\n");
console.log(`wrote ${out}`);
