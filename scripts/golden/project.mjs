// Records what @posto/core's project, Astro and `.posto` config code returns,
// so the Rust port in crates/posto-core can be checked against it.
//
//   node --experimental-transform-types scripts/golden/project.mjs
//
// (`mediaLibrary.ts` uses a parameter property, which plain type stripping
// can't run.) Writes crates/posto-core/tests/golden/project.json: the Astro adapter's
// derived config for the synthetic site in
// crates/posto-core/tests/fixtures/astro-site (before and after `.posto`
// settings), the `.posto` writers' output and image library metadata
// serialization.
//
// To compare a real site instead, which writes nothing to the repo:
//
//   POSTO_GOLDEN_SITE=/path/to/site POSTO_GOLDEN_SITE_OUT=/tmp/site.json \
//     node --experimental-transform-types scripts/golden/project.mjs
//
// then run the ignored Rust test `real_site_matches_typescript` with the same
// two variables.

import { registerHooks } from "node:module";
import { existsSync, mkdirSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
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

const repo = join(dirname(fileURLToPath(import.meta.url)), "../..");
const core = (path) => import(join(repo, "packages/core/src", path));
const { loadAstroDerivedConfig } = await core("project/astro.ts");
const posto = await core("posto/config.ts");
const { serializeImageLibraryMetadata } = await core("project/mediaLibrary.ts");

/** A ProjectIO over `dir`, seen at the virtual root `/site` so recorded
 * paths don't depend on where the repo is checked out. */
function siteIO(dir) {
  const real = (path) => (path === "/site" ? dir : join(dir, path.slice("/site/".length)));
  return {
    async pathExists(path, kind) {
      if (!existsSync(real(path))) return false;
      const stat = statSync(real(path));
      return kind === "directory" ? stat.isDirectory() : kind === "file" ? stat.isFile() : true;
    },
    async readTextFileOptional(path) {
      return existsSync(real(path)) && statSync(real(path)).isFile()
        ? readFileSync(real(path), "utf8")
        : null;
    },
    async listDirFilesOptional(path, extensions) {
      if (!existsSync(real(path))) return null;
      return readdirSync(real(path), { withFileTypes: true })
        .filter((entry) => entry.isFile() && extensions.includes(entry.name.split(".").pop()))
        .map((entry) => entry.name)
        .sort()
        .map((name) => ({ name, path: `${path}/${name}` }));
    },
  };
}

/** `.posto` as the app reads it: the index plus one file per collection. */
async function postoConfig(io) {
  const index = await io.readTextFileOptional("/site/.posto/index.json");
  const files = (await io.listDirFilesOptional("/site/.posto/collections", ["json"])) ?? [];
  const collections = {};
  for (const file of files) {
    const settings = posto.parsePostoCollection(await io.readTextFileOptional(file.path));
    if (settings) collections[file.name.slice(0, -".json".length)] = settings;
  }
  return { ...(index ? posto.parsePostoIndex(index) : {}), collections };
}

/** JSON with `undefined` dropped, as the Rust side serializes. */
const plain = (value) => (value === undefined ? null : JSON.parse(JSON.stringify(value)));

/** The site's own `.posto` files rewritten with the settings read from
 * them, as the settings dialogs do on save. */
async function rewrites(io) {
  const out = [];
  const index = await io.readTextFileOptional("/site/.posto/index.json");
  if (index !== null) {
    const order = posto.parsePostoIndex(index).collectionOrder ?? [];
    out.push({ path: "index.json", output: posto.updatePostoIndexSource(index, order) });
  }
  for (const file of (await io.listDirFilesOptional("/site/.posto/collections", ["json"])) ?? []) {
    const source = await io.readTextFileOptional(file.path);
    const settings = posto.parsePostoCollection(source) ?? {};
    out.push({ path: file.name, output: posto.updatePostoCollectionSource(source, settings) });
    for (const [field, schema] of Object.entries(settings.fields ?? {})) {
      out.push({
        path: file.name,
        field,
        output: posto.updatePostoFieldTemplateSource(source, field, schema),
      });
    }
  }
  return out;
}

async function site(dir) {
  const io = siteIO(dir);
  const derived = await loadAstroDerivedConfig("/site", io);
  const settings = await postoConfig(io);
  return {
    derived: plain(derived),
    posto: plain(settings),
    merged: derived ? plain(posto.mergePostoConfig(derived.config, settings)) : null,
    rewrites: await rewrites(io),
  };
}

function write(path, value) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, JSON.stringify(value, null, 2) + "\n");
}

if (process.env.POSTO_GOLDEN_SITE) {
  const out = process.env.POSTO_GOLDEN_SITE_OUT;
  if (!out) throw new Error("set POSTO_GOLDEN_SITE_OUT too");
  write(out, await site(process.env.POSTO_GOLDEN_SITE));
  console.log(`wrote ${out}`);
  process.exit(0);
}

// Sources for the `.posto` writers: absent, malformed, unknown keys to keep,
// index-like keys JavaScript sorts first, odd numbers and escapes.
const sources = [
  null,
  "",
  "not json",
  "[1, 2]",
  "{}",
  '{"version":0,"collections":{"order":["a"]},"media":{"sources":[]}}',
  '{"displayName":"Old","slug":"x","mediaDir":"y","fields":{"title":{"template":"{fields.a}"}},"zeta":1.50,"2":"two","10":"ten","alpha":[1e2, -0, 12345678901234567890]}',
  '{"filename":"{slug}.md","fields":{"filename":{"template":"{fields.slug}.md"},"b":null},"sort":{"by":"date"},"pinned":[],"version":"3"}',
  '{"collections":[],"text":"tab\\tquote\\"slash\\\\ctrl\\u0001 emoji 😀 \\u2028","nested":{"deep":{"x":{}}}}',
  '{"version": 2, "collections": {"order": ["x"], "hidden": ["y"]}}',
  '{"a":1,"a":2}',
];

const collectionSettings = [
  {},
  { displayName: "Posts", entryName: "{fields.title}" },
  { displayName: "", sort: { by: "fields.date", direction: "asc" }, pinned: ["a.md", "b.md"] },
  { sort: { by: "label", direction: "desc" }, pinned: [] },
];

const fieldTemplates = [
  ["filename", { template: "{fields.slug}.mdx", editBehavior: "controlled" }],
  ["filename", { editBehavior: "manual" }],
  ["slug", { template: "{fields.title|slug}", editBehavior: "manual", rows: 1 }],
  ["description", { editBehavior: "manual", rows: 3 }],
  ["7", { template: "{fields.n}", editBehavior: "controlled" }],
  ["title", null],
];

const orders = [[], ["posts"], ["pages", "posts", "gallery"]];

const writers = [];
for (const source of sources) {
  for (const settings of collectionSettings) {
    writers.push({
      writer: "collection",
      source,
      settings,
      output: posto.updatePostoCollectionSource(source, settings),
    });
  }
  for (const [field, schema] of fieldTemplates) {
    writers.push({
      writer: "fieldTemplate",
      source,
      field,
      schema,
      output: posto.updatePostoFieldTemplateSource(source, field, schema),
    });
  }
  for (const order of orders) {
    writers.push({
      writer: "index",
      source,
      order,
      output: posto.updatePostoIndexSource(source, order),
    });
  }
}

const readers = sources
  .filter((source) => source !== null)
  .map((source) => ({
    source,
    index: plain(posto.parsePostoIndex(source)),
    collection: plain(posto.parsePostoCollection(source)),
  }));

const metadataCases = [
  {},
  { image: "./a.jpg", alt: "A photo", tags: [], width: 1200 },
  { asset: { image: "./b.png", alt: "Line one\nline two" }, credit: "staff", 3: "three" },
  { title: "yes", count: 0.5, empty: "", nothing: null, list: [{ a: 1 }, "x"] },
];

const metadata = metadataCases.flatMap((value) =>
  ["yaml", "json"].map((format) => ({
    value,
    format,
    output: serializeImageLibraryMetadata(value, format),
  })),
);

write(join(repo, "crates/posto-core/tests/golden/project.json"), {
  site: await site(join(repo, "crates/posto-core/tests/fixtures/astro-site")),
  writers,
  readers,
  metadata,
});
console.log("wrote crates/posto-core/tests/golden/project.json");
