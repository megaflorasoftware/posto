// Records what the TypeScript form editors write for a series of edits, so
// the Rust port in crates/posto-engine (`form.rs`, `new_file.rs`) can be
// checked byte for byte.
//
//   node scripts/golden/forms.mjs
//
// Writes crates/posto-engine/tests/golden/forms.json. Each case gives a
// site config, the collection it edits, a file's content and a list of
// operations; after each operation it records the file's new content and
// whether the form is valid. The glue reproduces FormEditor.tsx,
// DataFormEditor.tsx and the FieldEditor handlers the operations stand for
// (text, date and list controls) over the real @posto/core and editor
// modules, which can't be imported directly because they're React
// components.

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

const repo = join(dirname(fileURLToPath(import.meta.url)), "../..");
const core = (path) => import(join(repo, "packages/core/src", path));
const editor = (path) => import(join(repo, "packages/editor/src", path));

const config = await core("pagescms/config.ts");
const fm = await core("pagescms/frontmatter.ts");
const { validateForm } = await core("pagescms/validate.ts");
const data = await core("project/dataDocument.ts");
const model = await editor("formModel.ts");
const dates = await editor("dateValues.ts");
const newFile = await editor("newFile.ts");

const ROOT = "/site";

function collection(site, name, extra) {
  const entry = site.content.find((candidate) => candidate.name === name);
  if (!entry) throw new Error(`no collection ${name}`);
  return { ...entry, ...extra };
}

function valueAt(values, path) {
  let value = values;
  for (const key of path) {
    if (value === null || typeof value !== "object") return undefined;
    value = value[key];
  }
  return value;
}

/** The frontmatter form, as FormEditor.tsx holds it. */
function frontmatterForm(content, entry) {
  const state = { parsed: fm.parseFile(content), lastEmitted: null, defaultsApplied: false };
  state.prefix = state.parsed.body.match(/^\r?\n/)?.[0] ?? "";
  state.inferred = entry ? [] : config.inferFields(model.plainValues(state.parsed));
  const fields = () => (entry ? config.frontmatterFields(entry) : state.inferred);
  state.values = model.plainValues(state.parsed);
  state.errors = validateForm(fields(), state.values);
  const emit = () => {
    state.values = model.plainValues(state.parsed);
    state.errors = validateForm(fields(), state.values);
    const content = fm.serializeFile(state.parsed);
    state.lastEmitted = content;
    return { content, valid: state.errors.size === 0 };
  };
  const beforeEdit = () => {
    if (!state.defaultsApplied) {
      state.defaultsApplied = true;
      model.materializeDefaults(state.parsed.doc, fields(), []);
    }
  };
  return {
    fields,
    values: () => state.values,
    edit(path, value) {
      beforeEdit();
      if (value === undefined && !entry) value = "";
      if (value === undefined) fm.deleteValue(state.parsed.doc, path);
      else
        fm.setValue(state.parsed.doc, path, value, {
          dateField: config.plainDateField(model.fieldAt(fields(), path)),
        });
      model.applyControlledTemplates(state.parsed.doc, entry);
      return emit();
    },
    listAppend(path, value) {
      beforeEdit();
      fm.appendListItem(state.parsed.doc, path, value);
      return emit();
    },
    listRemove(path, index) {
      beforeEdit();
      fm.removeListItem(state.parsed.doc, path, index);
      return emit();
    },
    listMove(path, from, to) {
      beforeEdit();
      fm.moveListItem(state.parsed.doc, path, from, to);
      return emit();
    },
    body(text) {
      beforeEdit();
      state.parsed.body = state.prefix + text;
      const content = fm.serializeFile(state.parsed);
      state.lastEmitted = content;
      return { content, valid: state.errors.size === 0 };
    },
    sync(content) {
      if (content === state.lastEmitted) return;
      state.parsed = fm.parseFile(content);
      state.lastEmitted = null;
      state.defaultsApplied = false;
      state.values = model.plainValues(state.parsed);
      if (!entry) state.inferred = config.inferFields(state.values);
      state.prefix = state.parsed.body.match(/^\r?\n/)?.[0] ?? "";
      state.errors = validateForm(fields(), state.values);
    },
  };
}

/** The data form, as DataFormEditor.tsx holds it. */
function dataForm(content, entry, dataEntry) {
  const format = entry.dataFile.format;
  const fields = () => entry.fields.filter((field) => field.name !== "body");
  const state = { parsed: data.parseDataDocument(content, format), defaultsApplied: false };
  state.locator = data
    .dataDocumentEntries(state.parsed)
    .find((item) => item.id === dataEntry.id) ?? {
    id: dataEntry.id,
    path: dataEntry.path,
  };
  const current = () => data.dataEntryValues(state.parsed, state.locator) ?? {};
  state.values = current();
  state.errors = validateForm(fields(), state.values);
  const full = (path) => [...state.locator.path, ...path];
  const materialize = (fieldList, base) => {
    const values = current();
    for (const field of fieldList) {
      const path = [...base, field.name];
      const value = valueAt(values, path);
      if (value === undefined && field.default !== undefined) {
        data.setDataValue(state.parsed, full(path), field.default, {
          dateField: config.plainDateField(field),
        });
      } else if (field.type === "object" && !field.list && field.fields) {
        materialize(field.fields, path);
      }
    }
  };
  const beforeEdit = () => {
    if (state.defaultsApplied) return;
    state.defaultsApplied = true;
    materialize(fields(), []);
  };
  const templates = () => {
    const schemas = entry.fieldSchemas;
    if (!schemas) return;
    const controlled = Object.entries(schemas).filter(
      ([name, schema]) =>
        name !== "filename" && schema.template && schema.editBehavior === "controlled",
    );
    for (let pass = 0; pass <= controlled.length; pass++) {
      let changed = false;
      for (const [name, schema] of Object.entries(schemas)) {
        if (name === "filename" || !schema.template || schema.editBehavior !== "controlled")
          continue;
        const values = current();
        const expanded = config.expandFieldTemplate(schema.template, values);
        const path = name.split(".");
        if (expanded === null || valueAt(values, path) === expanded) continue;
        data.setDataValue(state.parsed, full(path), expanded);
        changed = true;
      }
      if (!changed) break;
    }
  };
  const emit = () => {
    state.values = current();
    state.errors = validateForm(fields(), state.values);
    return { content: data.serializeDataDocument(state.parsed), valid: state.errors.size === 0 };
  };
  return {
    fields,
    values: () => state.values,
    edit(path, value) {
      beforeEdit();
      if (value === undefined) data.deleteDataValue(state.parsed, full(path));
      else
        data.setDataValue(state.parsed, full(path), value, {
          dateField: config.plainDateField(model.fieldAt(fields(), path)),
        });
      templates();
      return emit();
    },
    listAppend(path, value) {
      beforeEdit();
      data.appendDataListItem(state.parsed, full(path), value);
      return emit();
    },
    listRemove(path, index) {
      beforeEdit();
      data.removeDataListItem(state.parsed, full(path), index);
      return emit();
    },
    listMove(path, from, to) {
      beforeEdit();
      data.moveDataListItem(state.parsed, full(path), from, to);
      return emit();
    },
  };
}

/** One operation, as the FieldEditor control it stands for performs it. */
function apply(form, op) {
  const text = (path, raw) => form.edit(path, raw === "" ? undefined : raw);
  switch (op.op) {
    case "text":
      return text(op.path, op.text);
    case "edit":
      return form.edit(op.path, op.value ?? undefined);
    case "date": {
      const field = model.fieldAt(form.fields(), op.path);
      const raw = model.asString(valueAt(form.values(), op.path));
      if (!field?.options?.time && !dates.hasTimeOfDay(raw)) {
        const native = raw === "" || dates.dateControlValue(raw) !== "";
        return text(op.path, native ? dates.dateValueFromControl(op.input, raw) : op.input);
      }
      return text(op.path, dates.dateTimeValueFromControl(op.input, raw));
    }
    case "append":
      return form.listAppend(op.path, model.newItemValue(model.fieldAt(form.fields(), op.path)));
    case "appendValue":
      return form.listAppend(op.path, op.value);
    case "remove":
      return form.listRemove(op.path, op.index);
    case "move":
      return form.listMove(op.path, op.from, op.to);
    case "body":
      return form.body(op.text);
    case "sync":
      form.sync(op.content);
      return null;
    default:
      throw new Error(`unknown op ${op.op}`);
  }
}

const POSTS = {
  media: [],
  content: [
    {
      name: "posts",
      label: "Posts",
      type: "collection",
      path: "src/content/posts",
      filename: "{fields.title}.md",
      fields: [
        { name: "title", type: "string", required: true },
        { name: "date", type: "date" },
        { name: "draft", type: "boolean", default: false },
        { name: "rating", type: "number", default: 3 },
        { name: "tags", type: "string", list: true },
        {
          name: "seo",
          type: "object",
          fields: [
            { name: "description", type: "string", default: "" },
            { name: "noindex", type: "boolean", default: true },
          ],
        },
        {
          name: "links",
          type: "object",
          list: true,
          fields: [
            { name: "label", type: "string", required: true },
            { name: "href", type: "string", default: "https://" },
          ],
        },
        { name: "kind", type: "select", options: { values: ["note", "essay"] } },
        { name: "body", type: "text" },
      ],
    },
  ],
};

const PEOPLE = {
  media: [],
  content: [
    {
      name: "people",
      type: "collection",
      path: "src/data",
      fields: [
        { name: "id", type: "string", required: true },
        { name: "name", type: "string", required: true },
        { name: "born", type: "date" },
        { name: "active", type: "boolean", default: true },
        { name: "roles", type: "string", list: true },
        {
          name: "address",
          type: "object",
          fields: [{ name: "city", type: "string", default: "Paris" }],
        },
      ],
    },
  ],
};

const frontmatterCases = [
  {
    name: "comments, quoting and defaults on first edit",
    config: POSTS,
    collection: "posts",
    path: "/site/src/content/posts/hello.md",
    content: `---\ntitle: 'Hello: world'\n\n# When\ndate: 2024-01-05\ntags:\n  - a\n  - b\n---\n\nBody text\n`,
    ops: [
      { op: "text", path: ["title"], text: "Hello again" },
      { op: "date", path: ["date"], input: "2024-02-29" },
      { op: "append", path: ["tags"] },
      { op: "text", path: ["tags", 2], text: "c" },
      { op: "move", path: ["tags"], from: 2, to: 0 },
      { op: "remove", path: ["tags"], index: 1 },
      { op: "append", path: ["links"] },
      { op: "text", path: ["links", 0, "label"], text: "Home" },
      { op: "text", path: ["seo", "description"], text: "Multi\nline" },
      { op: "edit", path: ["rating"], value: 4.5 },
      { op: "edit", path: ["draft"], value: true },
      { op: "text", path: ["kind"], text: "essay" },
      { op: "text", path: ["title"], text: "" },
      { op: "body", text: "New body\n" },
    ],
  },
  {
    name: "date spellings are kept",
    config: POSTS,
    collection: "posts",
    path: "/site/src/content/posts/dates.md",
    content: `---\ntitle: Dates\ndate: "Jul 08 2022"\n---\n`,
    ops: [
      { op: "date", path: ["date"], input: "2023-12-31" },
      { op: "date", path: ["date"], input: "" },
      { op: "date", path: ["date"], input: "2020-01-02" },
    ],
  },
  {
    name: "date times keep their zone and seconds",
    config: POSTS,
    collection: "posts",
    path: "/site/src/content/posts/times.md",
    content: `---\ntitle: Times\ndate: 2026-10-06T14:27:43+02:00\n---\nBody`,
    ops: [{ op: "date", path: ["date"], input: "2026-10-07T09:05:00" }],
  },
  {
    name: "controlled templates follow their fields",
    config: POSTS,
    collection: "posts",
    fieldSchemas: {
      "seo.description": { template: "About {fields.title}", editBehavior: "controlled" },
    },
    path: "/site/src/content/posts/templated.md",
    content: `---\ntitle: First\n---\n`,
    ops: [
      { op: "text", path: ["title"], text: "Second" },
      { op: "text", path: ["title"], text: "" },
    ],
  },
  {
    name: "outside changes are re-read",
    config: POSTS,
    collection: "posts",
    path: "/site/src/content/posts/sync.md",
    content: `---\ntitle: One\n---\n`,
    ops: [
      { op: "text", path: ["title"], text: "Two" },
      { op: "sync", content: `---\ntitle: Outside\nrating: 1\n---\n\nOutside body\n` },
      { op: "text", path: ["title"], text: "Three" },
      { op: "body", text: "Edited" },
    ],
  },
  {
    name: "no schema infers fields and blanks instead of deleting",
    config: POSTS,
    collection: null,
    path: "/site/notes/free.md",
    content: `---\ntitle: Free\ncount: 2\nflags:\n  - x\nnested:\n  a: 1\n---\nText\n`,
    ops: [
      { op: "text", path: ["title"], text: "" },
      { op: "edit", path: ["count"], value: 3 },
      { op: "append", path: ["flags"] },
      { op: "text", path: ["nested", "a"], text: "two" },
    ],
  },
  {
    name: "a file without frontmatter gets one",
    config: POSTS,
    collection: "posts",
    path: "/site/src/content/posts/bare.md",
    content: `Just a body\n`,
    ops: [
      { op: "text", path: ["title"], text: "Bare" },
      { op: "body", text: "Just a body, edited\n" },
    ],
  },
];

// npm \`yaml\` reformats parts of the document an edit didn't touch (flow
// list spacing, CRLF line ends, \`007\`) and drops a comment on a replaced
// value's line or above a deleted key; the Rust port leaves those bytes alone on purpose (see
// crates/posto-core/src/yaml/mod.rs). Cases marked \`exact: false\` are
// compared by value instead of by byte.
frontmatterCases.push({
  name: "reformatting npm yaml does that the port doesn't",
  exact: false,
  config: POSTS,
  collection: "posts",
  path: "/site/src/content/posts/reformat.md",
  content: `---\r\n# The title\r\ntitle: 'Hello: world' # inline\r\ntags: [a, b]\r\nrating: 007\r\n---\r\n\r\nBody\r\n`,
  ops: [
    { op: "text", path: ["title"], text: "Hello" },
    { op: "appendValue", path: ["tags"], value: "c" },
    { op: "body", text: "Edited\r\n" },
    { op: "text", path: ["title"], text: "" },
  ],
});

const dataSources = {
  json: `[\n  {\n    "id": "ada",\n    "name": "Ada",\n    "roles": ["math"]\n  },\n  {\n    "id": "bob",\n    "name": "Bob"\n  }\n]\n`,
  yaml: `# People\n- id: ada # first\n  name: Ada\n  roles:\n    - math\n- id: bob\n  name: Bob\n`,
  toml: `[ada]\nname = "Ada"\nroles = ["math"]\n\n[bob]\nname = "Bob"\n`,
};

const dataCases = Object.entries(dataSources).map(([format, content]) => ({
  name: `${format} data entries`,
  // smol-toml re-spaces inline arrays; the port merges edits into the TOML
  // as read so its comments survive.
  ...(format === "toml" ? { exact: false } : {}),
  config: PEOPLE,
  collection: "people",
  dataFile: { format, path: `src/data/people.${format}` },
  fieldSchemas: { name: { template: "{fields.id}", editBehavior: "manual" } },
  path: `/site/src/data/people.${format}`,
  content,
  entryId: "bob",
  ops: [
    { op: "text", path: ["name"], text: "Robert" },
    { op: "date", path: ["born"], input: "1990-05-06" },
    { op: "append", path: ["roles"] },
    { op: "text", path: ["roles", 0], text: "art" },
    { op: "appendValue", path: ["roles"], value: "music" },
    { op: "move", path: ["roles"], from: 1, to: 0 },
    { op: "remove", path: ["roles"], index: 1 },
    { op: "text", path: ["address", "city"], text: "" },
    { op: "edit", path: ["active"], value: false },
    { op: "text", path: ["name"], text: "" },
  ],
}));

function run(testCase) {
  const entry = testCase.collection
    ? collection(testCase.config, testCase.collection, {
        ...(testCase.fieldSchemas ? { fieldSchemas: testCase.fieldSchemas } : {}),
        ...(testCase.dataFile ? { dataFile: testCase.dataFile } : {}),
      })
    : null;
  let form;
  if (testCase.entryId) {
    const parsed = data.parseDataDocument(testCase.content, entry.dataFile.format);
    const locator = data.dataDocumentEntries(parsed).find((item) => item.id === testCase.entryId);
    testCase.entryPath = locator.path;
    form = dataForm(testCase.content, entry, { id: testCase.entryId, path: locator.path });
  } else {
    form = frontmatterForm(testCase.content, entry);
  }
  testCase.results = testCase.ops.map((op) => apply(form, op));
  return testCase;
}

const newFileCases = [
  {
    group: "/site/src/content/posts",
    files: [],
    values: { title: "Hello", tags: ["a"], date: "2024-01-05" },
  },
  { group: "/site/src/content/posts", files: ["hello.md"], values: { title: "hello" } },
  { group: "/site/src/content/posts", files: [], values: { title: "a/b" } },
  { group: "/site/src/content/posts", files: ["untitled.md"], values: {} },
  { group: "/site/elsewhere", files: ["untitled.md", "untitled-2.md"], values: { title: "x" } },
].map((testCase) => {
  const group = {
    label: "",
    path: testCase.group,
    files: testCase.files.map((name) => ({ name, path: `${testCase.group}/${name}` })),
  };
  const result = newFile.buildNewFileFromValues(ROOT, group, { config: POSTS }, testCase.values);
  const rename = newFile.renameTargetForContent(
    ROOT,
    "/site/src/content/posts/old.md",
    `---\ntitle: ${JSON.stringify(testCase.values.title ?? "")}\n---\n`,
    { config: POSTS },
  );
  return { ...testCase, config: POSTS, result, rename };
});

const out = join(repo, "crates/posto-engine/tests/golden/forms.json");
mkdirSync(dirname(out), { recursive: true });
writeFileSync(
  out,
  JSON.stringify(
    { forms: [...frontmatterCases, ...dataCases].map(run), newFiles: newFileCases },
    null,
    2,
  ) + "\n",
);
console.log(`wrote ${out}`);
