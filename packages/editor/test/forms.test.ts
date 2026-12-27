import { describe, expect, test } from "vitest";
import type { Collection, Field } from "@posto/core/site/config";
import { DataEntryForm, FrontmatterForm } from "../src/forms";
import { controlValue, inheritedNote, newItemValue, placeholderOf } from "../src/formModel";

const entry = (fields: Field[]): Collection => ({
  name: "posts",
  type: "collection",
  path: "posts",
  fields,
});

const title: Field = { name: "title", label: "Title", type: "string", required: true };
const slug: Field = { name: "slug", type: "string", pattern: "^[a-z-]+$" };

function form(content: string, fields: Field[]) {
  return new FrontmatterForm(content, { fields, error: null }, () => entry(fields));
}

describe("values a file can't have", () => {
  test("stay in the form and don't keep the rest from being saved", () => {
    const post = form("---\ntitle: Hi\nslug: hi\n---\nBody\n", [title, slug]);

    const rejected = post.edit(["slug"], "Not A Slug");
    expect(rejected).toEqual({ content: "---\ntitle: Hi\nslug: hi\n---\nBody\n", valid: false });
    expect(post.values().slug).toBe("Not A Slug");
    expect(post.errors().get("slug")).toMatch(/pattern/);

    expect(post.edit(["title"], "Hello").content).toContain('title: "Hello"\nslug: hi\n');
    expect(post.setBody("New\n").content).toMatch(/slug: hi\n---\nNew\n$/);

    const fixed = post.edit(["slug"], "fixed");
    expect(fixed.valid).toBe(true);
    expect(fixed.content).toContain('slug: "fixed"');
  });

  test("a required value that can't be empty keeps the file's when it's cleared", () => {
    const count: Field = { name: "count", label: "Count", type: "number", required: true };
    const post = form("---\ncount: 1\n---\n", [count]);
    const cleared = post.edit(["count"], undefined);
    expect(cleared).toEqual({ content: "---\ncount: 1\n---\n", valid: false });
    expect(post.values().count).toBeUndefined();
    expect(post.errors().get("count")).toBe("Count is required");
  });

  test("a required text that's cleared is empty", () => {
    const post = form("---\ntitle: Hi\n---\n", [title]);
    expect(post.edit(["title"], undefined)).toEqual({
      content: '---\ntitle: ""\n---\n',
      valid: true,
    });
    expect(post.errors().size).toBe(0);
  });

  test("an optional object comes with what it requires, and goes when it's blank", () => {
    const weight: Field = { name: "weight", type: "number" };
    const seo: Field = { name: "seo", type: "object", fields: [title, weight] };
    const post = form("---\na: 1\n---\n", [seo]);
    expect(post.edit(["seo", "weight"], 2).content).toBe(
      '---\na: 1\nseo:\n  title: ""\n  weight: 2\n---\n',
    );
    expect(post.edit(["seo", "weight"], undefined).content).toBe("---\na: 1\n---\n");
  });

  test("a new list item isn't in the file until it has a value", () => {
    const tags: Field = { name: "tags", type: "string", list: true };
    const post = form("---\ntags:\n  - a\n---\n", [tags]);

    expect(post.listAppend(["tags"], "")).toEqual({
      content: "---\ntags:\n  - a\n---\n",
      valid: true,
    });
    expect(post.values().tags).toEqual(["a", ""]);
    expect(post.edit(["tags", 1], "b").content).toBe('---\ntags:\n  - a\n  - "b"\n---\n');

    post.listAppend(["tags"], "");
    expect(post.listRemove(["tags"], 0).content).toBe('---\ntags:\n  - "b"\n---\n');
    expect(post.values().tags).toEqual(["b", ""]);
    post.listRemove(["tags"], 1);
    expect(post.values().tags).toEqual(["b"]);
  });

  test("an error follows its item when the list changes", () => {
    const links: Field = { name: "links", type: "object", list: true, fields: [slug] };
    const post = form("---\nlinks:\n  - slug: a\n  - slug: b\n---\n", [links]);
    post.edit(["links", 1, "slug"], "B B");
    post.listMove(["links"], 1, 0);
    expect([...post.errors().keys()]).toEqual(["links.0.slug"]);
    post.listRemove(["links"], 0);
    expect(post.errors().size).toBe(0);
  });
});

describe("what an edit writes", () => {
  test("nothing but the edit: no defaults", () => {
    const draft: Field = { name: "draft", type: "boolean", default: true };
    const views: Field = { name: "views", type: "number", options: { buildDefault: 0 } };
    const post = form("---\ntitle: Hi # keep\n---\n", [title, draft, views, slug]);
    expect(post.edit(["slug"], "hi").content).toBe('---\ntitle: Hi # keep\nslug: "hi"\n---\n');
  });

  test("all of a list that's only there by default", () => {
    const tags: Field = {
      name: "tags",
      type: "string",
      list: true,
      options: { buildDefault: ["news"] },
    };
    const post = form("---\ntitle: Hi\n---\n", [title, tags]);
    post.listAppend(["tags"], "");
    expect(post.values().tags).toEqual(["news", ""]);
    expect(post.edit(["tags", 1], "more").content).toContain('tags:\n  - "news"\n  - "more"\n');
  });

  test("null for an empty value whose key has to be there", () => {
    const cover: Field = { name: "cover", type: "string", options: { emptyAsNull: true } };
    const post = form("---\ncover: a.jpg\n---\n", [cover]);
    expect(post.edit(["cover"], undefined)).toEqual({
      content: "---\ncover: null\n---\n",
      valid: true,
    });
  });

  test("a select's choice in the type the schema has", () => {
    const level: Field = { name: "level", type: "select", options: { values: [1, 2] } };
    const post = form("---\nlevel: 1\n---\n", [level]);
    expect(post.edit(["level"], "2").content).toBe("---\nlevel: 2\n---\n");
  });

  test("a value in the kind it had, for a field that takes several", () => {
    const either: Field = {
      name: "either",
      type: "string",
      options: { types: ["string", "number"] },
    };
    const size: Field = {
      name: "size",
      type: "string",
      options: { types: ["number", "boolean"], min: 1 },
    };
    const post = form("---\neither: 5\nsize: 2\n---\n", [either, size]);
    // A number on the way to another one isn't text.
    expect(post.edit(["either"], "5.").content).toContain('either: "5."');
    expect(post.edit(["either"], "5.2").content).toContain("either: 5.2\n");
    expect(post.edit(["either"], "5 km").content).toContain('either: "5 km"');
    expect(post.edit(["size"], "true").content).toContain("size: true\n");
    expect(post.edit(["either"], "7").content).toContain('either: "7"');
    expect(post.edit(["size"], "wide")).toEqual({
      content: '---\neither: "7"\nsize: true\n---\n',
      valid: false,
    });
    expect(post.errors().get("size")).toBe("Must be a number or true or false");
    // A number that's too low isn't something else instead.
    expect(post.edit(["size"], "0").valid).toBe(false);
    expect(post.edit(["size"], "3").content).toContain("size: 3\n");
  });

  test("never a value the form can't edit", () => {
    const extra: Field = { name: "extra", type: "unsupported", required: true };
    const content = "---\ntitle: Hi\nextra: [[1, 2], [3]]\n---\n";
    const post = form(content, [title, extra]);
    expect(post.errors().size).toBe(0);
    expect(post.edit(["extra"], "x").content).toBe(content);
    expect(post.listAppend(["extra"], "x").content).toBe(content);
    expect(post.setBody("Body\n").content).toBe(`${content}Body\n`);
    post.edit(["title"], "Hello");
    expect(post.values().extra).toEqual([[1, 2], [3]]);
  });

  test("the branch of a union that the values pick", () => {
    const when = (value: string) => ({ when: { field: "kind", values: [value] } });
    const fields: Field[] = [
      { name: "kind", type: "select", options: { values: ["link", "size"] } },
      { name: "value", type: "string", required: true, options: when("link") },
      { name: "value", type: "number", options: { ...when("size"), max: 5 } },
    ];
    const post = form("---\nkind: size\nvalue: 1\n---\n", fields);
    expect(post.edit(["value"], 9).valid).toBe(false);
    expect(post.edit(["value"], 3).content).toBe("---\nkind: size\nvalue: 3\n---\n");
  });

  test("a new object item has only defaults and what's required", () => {
    const item: Field = {
      name: "links",
      type: "object",
      list: true,
      fields: [
        { name: "label", type: "string", required: true },
        { name: "url", type: "string" },
        { name: "open", type: "boolean", default: true },
        { name: "rank", type: "number", required: true },
      ],
    };
    expect(newItemValue(item)).toEqual({ label: "", open: true });
  });
});

describe("files this can't write back", () => {
  test.each([
    ["TOML", '+++\ntitle = "Hi" # note\ndate = 2024-02-01\n+++\nBody\n'],
    ["JSON", '{\n  "title": "Hi"\n}\n\nBody\n'],
    ["JSON", '---json\n{ "title": "Hi" }\n---\nBody\n'],
    ["YAML", "\n---\ntitle: Hi\n---\nBody\n"],
    ["YAML", "---yaml\ntitle: Hi\n---\nBody\n"],
  ])("show %s fields, and keep the block when the body changes", (format, content) => {
    const post = form(content, [title]);
    expect(post.parseError).toBeNull();
    expect(post.readOnly).toContain(format);
    expect(post.values().title).toBe("Hi");
    expect(post.edit(["title"], "Changed").content).toBe(content);
    expect(post.setBody("New\n").content).toBe(content.replace("Body\n", "New\n"));
  });

  test.each(["+++\ntitle = \n+++\nBody\n", "---js\n{}\n---\n", "---\ntitle: Hi\nBody\n"])(
    "say so when the fields can't be read: %j",
    (content) => {
      const post = form(content, [title]);
      expect(post.parseError).not.toBeNull();
      expect(post.edit(["title"], "x").content).toBe(content);
    },
  );

  test("a body that only looks like frontmatter is a body", () => {
    for (const content of ["{{ template }}\n", "----\ntext\n", "# Hi\n"]) {
      const post = form(content, [title]);
      expect(post.readOnly).toBeNull();
      expect(post.body()).toBe(content);
    }
  });

  test("TOML data with comments can be seen but not edited", () => {
    const people = { ...entry([title]), dataFile: { format: "toml" as const, path: "a.toml" } };
    const at = {
      id: "ada",
      path: ["ada"] as string[],
      format: "toml" as const,
      collection: "people",
    };
    const commented = '# People\n[ada]\ntitle = "Ada"\n';
    const given = { fields: [title], error: null, dataEntry: at };
    const kept = new DataEntryForm(commented, given, at.format, () => people);
    expect(kept.values()).toEqual({ title: "Ada" });
    expect(kept.readOnly).not.toBeNull();
    const plain = new DataEntryForm('[ada]\ntitle = "Ada"\n', given, at.format, () => people);
    expect(plain.readOnly).toBeNull();
  });

  test("a file that only Rust can't read isn't edited", () => {
    const given = { fields: [title], error: "Duplicate key" };
    const post = new FrontmatterForm("---\ntitle: Hi\n---\n", given, () => entry([title]));
    expect(post.parseError).toBe("Duplicate key");
    expect(post.edit(["title"], "x").content).toBe("---\ntitle: Hi\n---\n");
  });
});

test("an entry that's gone from its file is only shown", () => {
  const people = { ...entry([title]), dataFile: { format: "json" as const, path: "people.json" } };
  const dataEntry = { collection: "people", id: "bob", path: [1], format: "json" as const };
  const given = { fields: [title], error: null, dataEntry };
  const content = '[{"id": "ada", "title": "Ada"}, {"id": "bob", "title": "Bob"}]';
  const bob = new DataEntryForm(content, given, "json", () => people);
  bob.edit(["title"], "Bobby");
  const without = '[{"id": "ada", "title": "Ada"}]';
  bob.lose("Bob is gone.", without);
  expect(bob.readOnly).toBe("Bob is gone.");
  expect(bob.values().title).toBe("Bobby");
  // Whatever is still asked of it leaves the file as it is.
  expect(bob.edit(["title"], "Robert").content).toBe(without);
  expect(bob.values().title).toBe("Bobby");
});

describe("Windows line endings", () => {
  const windows = (text: string) => text.replaceAll("\n", "\r\n");

  test("stay in every line that an edit writes", () => {
    const notes: Field = { name: "notes", type: "text" };
    const content = windows("---\ntitle: Hi # keep\nnotes: |\n  a\n  b\n---\n\nOne\nTwo\n");
    const post = form(content, [title, notes]);
    expect(post.values().notes).toBe("a\nb\n");
    expect(post.edit(["title"], "Hello").content).toBe(
      windows('---\ntitle: "Hello" # keep\nnotes: |\n  a\n  b\n---\n\nOne\nTwo\n'),
    );
    expect(post.setBody("New\nText\n").content).toBe(
      windows('---\ntitle: "Hello" # keep\nnotes: |\n  a\n  b\n---\n\nNew\nText\n'),
    );
    // The editor knows its own text again.
    expect(post.body()).toBe("New\nText\n");
  });

  test("stay in a block that isn't edited here, and in data files", () => {
    const toml = windows('+++\ntitle = "Hi"\n+++\nOne\n');
    expect(form(toml, [title]).setBody("Two\nThree\n").content).toBe(
      windows('+++\ntitle = "Hi"\n+++\nTwo\nThree\n'),
    );
    const people = { ...entry([title]), dataFile: { format: "yaml" as const, path: "a.yml" } };
    const at = {
      id: "ada",
      path: ["ada"] as string[],
      format: "yaml" as const,
      collection: "people",
    };
    const data = windows("ada:\n  title: Ada\nbob:\n  title: Bob\n");
    const given = { fields: [title], error: null, dataEntry: at };
    const ada = new DataEntryForm(data, given, at.format, () => people);
    expect(ada.edit(["title"], "A").content).toBe(
      windows('ada:\n  title: "A"\nbob:\n  title: Bob\n'),
    );
  });
});

describe("fields that are guesses", () => {
  const guess = (name: string, type: string): Field => ({
    name,
    type,
    options: { inferred: true },
  });

  test("another schema keeps what isn't in the file, and the fields shown", () => {
    const tags: Field = { ...guess("tags", "string"), list: true };
    const post = form("---\ntitle: Hi\nown: true\n---\n", [
      guess("title", "string"),
      tags,
      guess("own", "boolean"),
    ]);
    post.listAppend(["tags"], "");
    post.edit(["own"], undefined);
    post.setFields([guess("title", "string"), tags, guess("weight", "number")]);
    expect(post.fields.map(({ name }) => name)).toEqual(["title", "tags", "weight", "own"]);
    expect(post.values()).toEqual({ title: "Hi", tags: [""] });
  });

  test("a schema's own fields replace those that were shown", () => {
    const post = form("---\ntitle: Hi\n---\n", [title, slug]);
    post.setFields([title]);
    expect(post.fields).toEqual([title]);
  });
});

describe("what a file inherits", () => {
  const given = (value: unknown, joined = false): Field => ({
    name: "layout",
    type: "string",
    options: {
      ...(typeof value === "string" ? { buildDefault: value } : {}),
      inherited: { ...(value === null ? {} : { value }), source: "posts.json", joined },
    },
  });

  test("is said beside a field, and by whom", () => {
    expect(inheritedNote(given("post"), undefined)).toBe("From posts.json");
    expect(inheritedNote(given(["a", 2]), undefined)).toBe("From posts.json: a, 2");
    expect(inheritedNote(given({ a: 1 }), undefined)).toBe("Set in posts.json");
    expect(inheritedNote(given(null), undefined)).toBe("Set in posts.json");
    expect(inheritedNote(given("post"), "own")).toBeNull();
    expect(inheritedNote(given(["a"], true), ["own"])).toBe("Added by posts.json: a");
    expect(inheritedNote(title, undefined)).toBeNull();
  });

  test("is a placeholder for text, and the value of other controls", () => {
    const layout = given("post");
    expect(placeholderOf(layout, undefined)).toBe("post");
    expect(placeholderOf(layout, "")).toBeUndefined();
    expect(controlValue(layout, undefined)).toBeUndefined();
    const select = { ...layout, type: "select" };
    expect(controlValue(select, undefined)).toBe("post");
    expect(controlValue(select, "own")).toBe("own");
    expect(placeholderOf(select, undefined)).toBeUndefined();
  });

  test("is never written", () => {
    const post = form("---\ntitle: Hi\n---\n", [title, given("post")]);
    expect(post.values()).toEqual({ title: "Hi" });
    expect(post.edit(["title"], "Hello").content).toBe('---\ntitle: "Hello"\n---\n');
  });
});

describe("blocks", () => {
  const when = (kind: string) => ({ when: { field: "type", values: [kind] } });
  const blocks = (list: boolean): Field => ({
    name: list ? "sections" : "banner",
    type: "object",
    list,
    options: { blockKey: "type" },
    fields: [
      {
        name: "type",
        type: "select",
        required: true,
        default: "hero",
        options: { values: [{ value: "hero", label: "Hero" }, "quote"] },
      },
      { name: "title", type: "string", required: true, options: when("hero") },
      { name: "body", type: "text", required: true, options: when("quote") },
      { name: "title", type: "number", options: when("quote") },
    ],
  });
  const fields = [title, blocks(true), blocks(false)];

  test("start as the first kind, and over as another while they're new", () => {
    const post = form("---\ntitle: A\n---\n", fields);
    post.listAppend(["sections"], newItemValue(blocks(true)));
    expect(post.values().sections).toEqual([{ type: "hero", title: "" }]);
    post.edit(["sections", 0, "type"], "quote");
    expect(post.values().sections).toEqual([{ type: "quote", body: "" }]);
    post.edit(["banner", "type"], "quote");
    expect(post.values().banner).toEqual({ type: "quote", body: "" });
    post.edit(["sections", 0, "body"], "Said");
    const { content } = post.edit(["sections", 0, "type"], "hero");
    // What was typed stays in the file.
    expect(content).toContain('body: "Said"');
    expect(post.errors().get("sections.0.title")).toBe("title is required");
  });

  test("aren't added to what is no list", () => {
    const content = "---\ntitle: A\nsections: text\n---\n";
    const post = form(content, fields);
    expect(post.listAppend(["sections"], newItemValue(blocks(true))).content).toBe(content);
  });

  test("of other kinds are kept as they are", () => {
    const video =
      "  - type: video   # not known\n    url:   'https://a.com/x'\n    title: [1,   2]\n";
    const content = `---\ntitle: A\nsections:\n${video}  - type: hero\n    title: A\n  - just text\n---\n`;
    const post = form(content, fields);
    expect(Object.fromEntries(post.errors())).toEqual({
      "sections.2": "Must be a group of fields",
    });
    for (const at of [
      ["sections", 0, "type"],
      ["sections", 0, "url"],
      ["sections", 2],
    ]) {
      expect(post.edit(at, "hero").content).toBe(content);
      expect(post.edit(at, undefined).content).toBe(content);
      expect(post.listAppend(at, "x").content).toBe(content);
      expect(post.listRemove(at, 0).content).toBe(content);
    }
    post.edit(["sections", 1, "title"], "B");
    // The YAML library has its own spacing for a file that changes.
    const moved = post.listMove(["sections"], 0, 1);
    expect(moved.content).toContain("# not known");
    const kept = { type: "video", url: "https://a.com/x", title: [1, 2] };
    expect((post.values().sections as unknown[])[1]).toEqual(kept);
    expect(post.listRemove(["sections"], 1).content).not.toContain("video");
  });
});

// crates/posto-engine/tests/misfits.rs has the same for Rust's form.
describe("values that don't fit their field", () => {
  const tags: Field = { name: "tags", type: "string", list: true };
  const words: Field = { ...tags, name: "words", options: { words: true } };
  const links: Field = { name: "links", type: "object", list: true, fields: [title, tags] };
  const seo: Field = { name: "seo", type: "object", fields: [{ ...title, required: false }, tags] };
  const draft: Field = { name: "draft", type: "boolean" };
  const fields = [{ ...title, required: false }, tags, words, links, seo, draft];
  const open = (front: string) => form(`---\n${front}---\n`, fields);
  const written = (content: string) => content.slice(4, -4);

  test.each([
    ["seo: text # why\n", ["seo"], "Must be a group of fields"],
    ["seo: [a, b]\n", ["seo"], "Must be a group of fields"],
    ["links: text\n", ["links"], "Must be a list"],
    ["links:\n  title: One\n", ["links"], "Must be a list"],
    ["tags: { a: 1 }\n", ["tags"], "Must be a list"],
    ["title: [a, b]\n", ["title"], "Must be text"],
    ["seo:\n  tags: { a: 1 }\n", ["seo", "tags"], "Must be a list"],
    ["links:\n  - just text\n  - title: B\n", ["links", 0], "Must be a group of fields"],
    ["links:\n  - title: A\n    tags: { a: 1 }\n", ["links", 0, "tags"], "Must be a list"],
    ["tags:\n  - { a: 1 }\n  - b\n", ["tags", 0], "Must be text"],
  ])("are never written: %j", (source, at, error) => {
    const post = open(source);
    expect(post.errors().get(at.join("."))).toBe(error);
    expect(post.needsRaw).toBe(true);
    for (const path of [at, [...at, 0], [...at, "title"], [...at, 0, "title"]]) {
      post.edit(path, "x");
      post.edit(path, undefined);
      post.listAppend(path, "");
      post.listAppend(path, "x");
      post.listMove(path, 0, 1);
      post.listMove(path, 1, 0);
      post.listRemove(path, 0);
    }
    expect(post.edit(["draft"], true)).toEqual({
      content: `---\n${source}draft: true\n---\n`,
      valid: true,
    });
  });

  test("are a list when one value can stand for it, once that changes", () => {
    const post = open("tags: news # one\nwords: a  b\n");
    expect(post.values()).toMatchObject({ tags: ["news"], words: ["a", "b"] });
    expect([post.needsRaw, post.errors().size]).toEqual([false, 0]);
    const other = post.edit(["title"], "A").content;
    expect(other).toBe('---\ntags: news # one\nwords: a  b\ntitle: "A"\n---\n');
    expect(post.listAppend(["tags"], "").content).toBe(other);
    expect(post.values().tags).toEqual(["news", ""]);
    const added = post.edit(["tags", 1], "web").content;
    expect(written(added)).toContain('tags: [ news, "web" ] # one\nwords: a  b\n');
    expect(post.edit(["words", 1], "c").content).toContain('words:\n  - "a"\n  - "c"\n');
    post.listMove(["tags"], 1, 0);
    expect(post.values().tags).toEqual(["web", "news"]);

    expect(open("tags: news\n").edit(["tags", 0], "web").content).toContain('tags: [ "web" ]');
    expect(open("tags: news\n").listRemove(["tags"], 0).content).toContain("tags: []");
    const cleared = open("tags: news\n");
    cleared.edit(["tags", 0], undefined);
    expect(cleared.values().tags).toEqual([""]);
  });

  test("don't include null and empty text", () => {
    for (const nothing of ["", " null", ' ""']) {
      const post = open(`tags:${nothing}\nseo:${nothing}\nlinks:${nothing}\n`);
      expect(post.needsRaw).toBe(false);
      post.listAppend(["tags"], "a");
      post.edit(["seo", "title"], "T");
      post.listAppend(["links"], { title: "L" });
      expect(post.values()).toEqual({ tags: ["a"], seo: { title: "T" }, links: [{ title: "L" }] });
    }
  });

  test("need the raw file, also in an item that's closed", () => {
    const sections: Field = {
      name: "sections",
      type: "object",
      list: true,
      options: { blockKey: "type" },
      fields: [{ name: "type", type: "select", options: { values: ["hero"] } }],
    };
    const post = (kind: string) => form(`---\nsections: [{ type: ${kind} }]\n---\n`, [sections]);
    expect(post("hero").needsRaw).toBe(false);
    expect(post("video").needsRaw).toBe(true);
  });
});

describe("an entry that is a data file", () => {
  const name: Field = { name: "name", type: "string" };
  const tags: Field = { name: "tags", type: "string", list: true };
  const open = (content: string, format: "yaml" | "json" | "toml") =>
    new DataEntryForm(content, { fields: [name, tags], error: null }, format, () =>
      entry([name, tags]),
    );

  test("has the whole file as its fields", () => {
    const jane = open("# Who\nname: Jane # her\nage: 007\ntags: a", "yaml");
    expect(jane.values()).toEqual({ name: "Jane", age: 7, tags: ["a"] });
    expect(jane.edit(["name"], "Janet").content).toContain(
      '# Who\nname: "Janet" # her\nage: 007\ntags: a',
    );
    expect(jane.listAppend(["tags"], "b").content).toContain('tags: [ a, "b" ]');
    const json = open('{\n\t"name": "A",\n\t"n": 1\n}', "json");
    expect(json.edit(["name"], "B").content).toBe('{\n\t"name": "B",\n\t"n": 1\n}');
    expect(open("", "yaml").edit(["name"], "A").content).toBe('name: "A"\n');
  });

  test("isn't edited where that would change its numbers", () => {
    for (const number of ["1.0", "12345678901234567890", "1e3"]) {
      const content = `{ "name": "A 1.0", "n": ${number} }`;
      const json = open(content, "json");
      expect(json.readOnly).toContain("numbers");
      expect(json.edit(["name"], "B").content).toBe(content);
    }
    expect(open('{ "name": "1.0 e", "n": -1.5 }', "json").readOnly).toBeNull();
  });
});
