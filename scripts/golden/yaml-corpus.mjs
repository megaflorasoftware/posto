// Records npm `yaml`'s reading of a corpus of YAML for the ignored
// `yaml_corpus` test: the frontmatter of every .md/.mdx file and every
// .yaml/.yml file under the given directories. A directory named
// `yaml-test-suite` (the suite's `data` branch) contributes each test's
// single-document `in.yaml`.
//
//   node scripts/golden/yaml-corpus.mjs OUT.json DIR...
//   YAML_CORPUS=OUT.json cargo test -p posto-core --test yaml_corpus -- --ignored
import { createRequire } from "node:module";
import { readFileSync, writeFileSync, readdirSync, statSync } from "node:fs";
import { basename, join, relative } from "node:path";

const require = createRequire(new URL("../../packages/core/package.json", import.meta.url));
const YAML = require("yaml");
const FRONTMATTER = /^---\r?\n([\s\S]*?)\r?\n?---(\r?\n|$)/;

function walk(dir, files = []) {
  for (const name of readdirSync(dir)) {
    if (name === "node_modules" || name === ".git") continue;
    const path = join(dir, name);
    if (statSync(path).isDirectory()) walk(path, files);
    else files.push(path);
  }
  return files;
}

const out = [];
function add(path, yaml) {
  const doc = YAML.parseDocument(yaml);
  let value = null;
  let error = doc.errors[0]?.message ?? null;
  if (!error) {
    try {
      value = JSON.parse(JSON.stringify(doc.toJS() ?? null));
    } catch (e) {
      error = e.message;
    }
  }
  out.push({ path, yaml, value, error });
}

const [output, ...roots] = process.argv.slice(2);
for (const root of roots) {
  const suite = basename(root).includes("yaml-test-suite");
  for (const file of walk(root)) {
    const text = readFileSync(file, "utf8");
    if (suite) {
      if (basename(file) !== "in.yaml") continue;
      const docs = YAML.parseAllDocuments(text);
      if (Array.isArray(docs) && docs.length > 1) continue;
      add(`yts:${relative(root, file)}`, text);
    } else if (/\.(md|mdx)$/.test(file)) {
      const match = text.match(FRONTMATTER);
      if (match) add(file, match[1]);
    } else if (/\.ya?ml$/.test(file) && !file.endsWith("pnpm-lock.yaml")) {
      add(file, text);
    }
  }
}
writeFileSync(output, JSON.stringify(out));
console.log(`${out.length} documents`);
