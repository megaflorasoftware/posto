// Hand-written YAML edit scripts for scripts/golden/yaml.mjs. Each case
// starts from `source` (or `new Document({})` when `empty` is set) and runs
// `ops` through @posto/core's frontmatter helpers.

const set = (path, value, date) => ({ op: "set", path, value, ...(date ? { date: true } : {}) });
const del = (path) => ({ op: "delete", path });
const push = (path, value) => ({ op: "push", path, value });
const remove = (path, index) => ({ op: "remove", path, index });
const move = (path, from, to) => ({ op: "move", path, from, to });

const post = 'title: "Hello"\ndate: 2024-01-15\ndraft: false\ntags:\n  - "one"\n  - "two"\n';

export const edits = [
  // Scalars in place.
  { name: "set plain to string", source: "title: Hello\n", ops: [set(["title"], "World")] },
  { name: "set keeps other keys", source: post, ops: [set(["title"], "Bye")] },
  { name: "set number", source: "count: 1\n", ops: [set(["count"], 42)] },
  { name: "set float", source: "ratio: 1\n", ops: [set(["ratio"], 0.25)] },
  {
    name: "set big and small numbers",
    source: "a: 1\n",
    ops: [set(["big"], 1e21), set(["small"], 1e-7), set(["neg"], -3.5)],
  },
  { name: "set boolean", source: "draft: true\n", ops: [set(["draft"], false)] },
  { name: "set null", source: "a: 1\n", ops: [set(["a"], null)] },
  { name: "set empty string", source: "a: 1\n", ops: [set(["a"], "")] },
  {
    name: "set looks like number",
    source: "a: x\n",
    ops: [set(["a"], "007"), set(["b"], "true"), set(["c"], "1e3"), set(["d"], "~")],
  },
  { name: "set needs escapes", source: "a: x\n", ops: [set(["a"], 'say "hi" \\ there\ttab')] },
  {
    name: "set control characters",
    source: "a: x\n",
    ops: [set(["a"], "bell\u0007 nul\u0000 esc\u001b vt\u000b del\u007f")],
  },
  { name: "set short multi-line", source: "a: x\n", ops: [set(["a"], "one\ntwo")] },
  {
    name: "set long multi-line",
    source: "a: x\n",
    ops: [
      set(
        ["a"],
        "This line is long enough to fold the quotes\nsecond line\n\n\nafter blanks\n leading space",
      ),
    ],
  },
  {
    name: "set long multi-line nested",
    source: "a:\n  b: x\n",
    ops: [set(["a", "b"], "This line is long enough to fold the quotes\nsecond")],
  },
  {
    name: "set long multi-line in list",
    source: "l:\n  - x\n",
    ops: [
      set(["l", 0], "This line is long enough to fold the quotes\nsecond"),
      push(["l"], { k: "Another line that is long enough to fold\nhere" }),
    ],
  },
  {
    name: "set string with document marker",
    source: "a: x\n",
    ops: [set(["a"], "---\nnot a doc")],
  },
  { name: "set unicode", source: "a: x\n", ops: [set(["a"], "été 日本 🎉 \u2028")] },
  { name: "set trailing and leading spaces", source: "a: x\n", ops: [set(["a"], "  padded  ")] },
  {
    name: "set over comment",
    source: "title: One # keep me\nnext: 2\n",
    ops: [set(["title"], "Updated")],
  },
  { name: "set over single quoted", source: "a: 'single'\n", ops: [set(["a"], "double")] },
  { name: "set over double quoted", source: 'a: "x" # c\n', ops: [set(["a"], "y")] },
  {
    name: "set over block literal",
    source: "a: |\n  one\n  two\nb: 2\n",
    ops: [set(["a"], "flat")],
  },
  { name: "set over block keep", source: "a: |+\n  one\n\nb: 2\n", ops: [set(["a"], "flat")] },
  { name: "set over folded", source: "a: >-\n  one\n  two\nb: 2\n", ops: [set(["a"], "flat")] },
  { name: "set over multi-line plain", source: "a: one\n  two\nb: 2\n", ops: [set(["a"], "flat")] },
  { name: "set over empty value", source: "a:\nb: 2\n", ops: [set(["a"], "now")] },
  { name: "set over tilde", source: "a: ~\n", ops: [set(["a"], "now")] },
  { name: "set over tagged", source: "a: !!str 12\n", ops: [set(["a"], "13")] },
  { name: "set over flow seq", source: "a: [1, 2]\n", ops: [set(["a"], "flat")] },
  { name: "set same value", source: "title: Hello\n", ops: [set(["title"], "Hello")] },

  // Dates.
  { name: "date field plain", empty: true, ops: [set(["publish_date"], "2026-08-06", true)] },
  {
    name: "date field datetime",
    empty: true,
    ops: [set(["publish_date"], "2026-08-06T10:30:00Z", true)],
  },
  {
    name: "date field fraction offset",
    empty: true,
    ops: [set(["d"], "2026-08-06 10:30:00.5+02:00", true)],
  },
  {
    name: "date field no seconds stays quoted",
    empty: true,
    ops: [set(["d"], "2026-08-06T10:30", true)],
  },
  { name: "date field not a date", empty: true, ops: [set(["d"], "tomorrow", true)] },
  { name: "non-date field with date", empty: true, ops: [set(["d"], "2026-08-06")] },
  {
    name: "date field over existing",
    source: "date: 2024-01-01\n",
    ops: [set(["date"], "2024-02-02", true)],
  },

  // New keys.
  { name: "new key at end", source: post, ops: [set(["author"], "Ann")] },
  { name: "new nested map", source: "a: 1\n", ops: [set(["b", "c", "d"], "x")] },
  { name: "new nested list", source: "a: 1\n", ops: [set(["b", "c", 0], "x")] },
  { name: "new key in nested map", source: "a:\n  b: 1\nc: 2\n", ops: [set(["a", "x"], "y")] },
  {
    name: "new key in deep map",
    source: "a:\n  b:\n    c: 1\n  d: 2\n",
    ops: [set(["a", "b", "e"], "y")],
  },
  { name: "new key after nested", source: "a:\n  b: 1\n", ops: [set(["c"], "y")] },
  { name: "new key after list", source: "a:\n  - 1\n  - 2\n", ops: [set(["c"], "y")] },
  { name: "new key after block scalar", source: "a: |\n  text\n", ops: [set(["c"], "y")] },
  { name: "new key after keep block scalar", source: "a: |+\n  text\n\n", ops: [set(["c"], "y")] },
  { name: "new key before trailing comment", source: "a: 1\n# trailing\n", ops: [set(["b"], "x")] },
  { name: "new key after comment line", source: "a: 1 # c\n", ops: [set(["b"], "x")] },
  { name: "new key no final newline", source: "a: 1", ops: [set(["b"], "x")] },
  { name: "new key four-space indent", source: "a:\n    b: 1\n", ops: [set(["a", "c"], "x")] },
  {
    name: "new keys needing quotes",
    source: "a: 1\n",
    ops: [
      set(["b"], {
        "key: x": 1,
        123: 2,
        true: 3,
        "": 4,
        "-": 5,
        'has "dq"': 6,
        "it's": 7,
        "#x": 8,
        "a #b": 9,
        " lead": 10,
        null: 11,
        "x\ny": 12,
      }),
    ],
  },
  { name: "new key in flow map", source: "m: {a: 1}\n", ops: [set(["m", "b"], "x")] },
  {
    name: "new key in padded flow map",
    source: "m: { a: 1 }\n",
    ops: [set(["m", "b"], [1, "two"])],
  },
  { name: "new key in empty flow map", source: "m: {}\n", ops: [set(["m", "b"], "x")] },
  {
    name: "new key in multi-line flow map",
    source: "m: {\n  a: 1,\n  b: 2\n}\n",
    ops: [set(["m", "c"], "x")],
  },
  {
    name: "new key with collection",
    source: "a: 1\n",
    ops: [
      set(["b"], {
        list: [1, "two", { three: 3 }],
        empty_list: [],
        empty_map: {},
        nested: { deep: { deeper: "x" } },
      }),
    ],
  },
  { name: "new list of lists", source: "a: 1\n", ops: [set(["b"], [[1, 2], ["a"], [], [[3]]])] },
  {
    name: "new list of maps",
    source: "a: 1\n",
    ops: [set(["b"], [{ x: 1, y: [1, 2] }, { z: { w: 1 } }])],
  },
  {
    name: "new integer-like keys order",
    source: "a: 1\n",
    ops: [set(["b"], { z: 1, 10: 2, 2: 3, a: 4 })],
  },
  { name: "empty doc set", empty: true, ops: [set(["title"], "x")] },
  { name: "empty doc set nested", empty: true, ops: [set(["a", "b"], "x"), set(["a", "c"], [1])] },
  { name: "comment-only doc set", source: "# only comment\n", ops: [set(["a"], "x")] },
  { name: "document markers", source: "---\na: 1\n...\n", ops: [set(["b"], "x")] },
  { name: "document start only", source: "---\na: 1\n", ops: [set(["a"], "x"), set(["b"], "y")] },

  // Collections replacing scalars and the reverse.
  { name: "scalar to list", source: "a: x\nb: 2\n", ops: [set(["a"], ["p", "q"])] },
  { name: "scalar to map", source: "a: x\nb: 2\n", ops: [set(["a"], { p: 1 })] },
  { name: "scalar with comment to list", source: "a: x # note\nb: 2\n", ops: [set(["a"], ["p"])] },
  { name: "list to scalar", source: "a:\n  - p\n  - q\nb: 2\n", ops: [set(["a"], "x")] },
  { name: "map to scalar", source: "a:\n  p: 1\nb: 2\n", ops: [set(["a"], "x")] },
  { name: "list to map", source: "a:\n  - p\nb: 2\n", ops: [set(["a"], { p: 1 })] },
  { name: "list to empty list", source: "a:\n  - p\nb: 2\n", ops: [set(["a"], [])] },
  { name: "map to empty map", source: "a:\n  p: 1\nb: 2\n", ops: [set(["a"], {})] },
  {
    name: "list replaced by list",
    source: "tags:\n  - a\n  - b\n",
    ops: [set(["tags"], ["a", "b", "c"])],
  },
  {
    name: "list replaced by shorter list",
    source: "tags:\n  - a # first\n  # about b\n  - b\n  - c\n",
    ops: [set(["tags"], ["x", "y"])],
  },
  {
    name: "map replaced by map",
    source: "obj:\n  a: 1 # one\n  b: 2\n",
    ops: [set(["obj"], { a: 10, b: 2 })],
  },
  {
    name: "map replaced by map new keys",
    source: "obj:\n  a: 1\n  b: 2\n",
    ops: [set(["obj"], { b: 3, c: 4 })],
  },
  { name: "flow list replaced", source: "tags: [a, b]\n", ops: [set(["tags"], ["c"])] },
  { name: "empty flow list replaced", source: "tags: []\n", ops: [set(["tags"], ["c", "d"])] },
  {
    name: "indentless list replaced",
    source: "tags:\n- a\n- b\nnext: 1\n",
    ops: [set(["tags"], ["c"])],
  },
  {
    name: "indentless list to map",
    source: "tags:\n- a\nnext: 1\n",
    ops: [set(["tags"], { k: "v" })],
  },
  { name: "null to map", source: "parent:\nnext: 1\n", ops: [set(["parent", "child"], "x")] },
  { name: "tilde to map", source: "parent: ~\n", ops: [set(["parent", "child"], "x")] },
  { name: "scalar in the way", source: "parent: text\n", ops: [set(["parent", "child"], "x")] },

  // Lists.
  { name: "push block", source: post, ops: [push(["tags"], "three")] },
  { name: "push map item", source: "items:\n  - a: 1\n", ops: [push(["items"], { a: 2, b: [1] })] },
  { name: "push nested list item", source: "items:\n  - [1]\n", ops: [push(["items"], [2, 3])] },
  { name: "push indentless", source: "tags:\n- a\nnext: 1\n", ops: [push(["tags"], "b")] },
  { name: "push flow", source: "tags: [a, b]\n", ops: [push(["tags"], "c")] },
  { name: "push empty flow", source: "tags: []\n", ops: [push(["tags"], "c")] },
  { name: "push absent", source: "a: 1\n", ops: [push(["tags"], "c")] },
  { name: "push to scalar", source: "tags: x\n", ops: [push(["tags"], "c")] },
  { name: "push to null", source: "tags:\n", ops: [push(["tags"], "c")] },
  { name: "push after comment", source: "tags:\n  - a # c\n# end\n", ops: [push(["tags"], "b")] },
  { name: "push into list of lists", source: "l:\n  - - a\n    - b\n", ops: [push(["l", 0], "c")] },
  { name: "remove middle", source: "tags:\n  - a\n  - b\n  - c\n", ops: [remove(["tags"], 1)] },
  { name: "remove first", source: "tags:\n  - a\n  - b\n", ops: [remove(["tags"], 0)] },
  { name: "remove last", source: "tags:\n  - a\n  - b\nnext: 1\n", ops: [remove(["tags"], 1)] },
  { name: "remove only", source: "tags:\n  - a\nnext: 1\n", ops: [remove(["tags"], 0)] },
  {
    name: "remove all",
    source: "tags:\n  - a\n  - b\n",
    ops: [remove(["tags"], 0), remove(["tags"], 0)],
  },
  {
    name: "remove all then push",
    source: "tags:\n  - a\n",
    ops: [remove(["tags"], 0), push(["tags"], "b")],
  },
  {
    name: "remove map item",
    source: "items:\n  - a: 1\n    b: 2\n  - a: 3\n",
    ops: [remove(["items"], 0)],
  },
  {
    name: "remove flow",
    source: "tags: [a, b, c]\n",
    ops: [remove(["tags"], 1), remove(["tags"], 1)],
  },
  { name: "remove out of range", source: "tags:\n  - a\n", ops: [remove(["tags"], 5)] },
  { name: "move down", source: "l:\n  - a\n  - b\n  - c\n", ops: [move(["l"], 0, 1)] },
  { name: "move up", source: "l:\n  - a\n  - b\n  - c\n", ops: [move(["l"], 2, 0)] },
  {
    name: "move with comments",
    source: "l:\n  # first\n  - a # ca\n  # second\n  - b\n  - c\n",
    ops: [move(["l"], 0, 1)],
  },
  { name: "move maps", source: "l:\n  - a: 1\n    b: 2\n  - a: 3\n", ops: [move(["l"], 1, 0)] },
  { name: "move flow", source: "l: [a, b, c]\n", ops: [move(["l"], 0, 2)] },
  { name: "move out of range", source: "l:\n  - a\n  - b\n", ops: [move(["l"], 0, 2)] },
  { name: "move last item without newline", source: "l:\n  - a\n  - b", ops: [move(["l"], 1, 0)] },
  { name: "set list item", source: "l:\n  - a\n  - b\n", ops: [set(["l", 1], "x")] },
  {
    name: "set list item map field",
    source: "l:\n  - a: 1\n    b: 2\n",
    ops: [set(["l", 0, "b"], "x"), set(["l", 0, "c"], "y")],
  },
  {
    name: "set list item to map",
    source: "l:\n  - a\n  - b\n",
    ops: [set(["l", 0], { k: 1, j: 2 })],
  },
  { name: "set list item to list", source: "l:\n  - a\n", ops: [set(["l", 0], [1, 2])] },
  { name: "set list end index", source: "l:\n  - a\n", ops: [set(["l", 1], "b")] },
  { name: "set empty list item", source: "l:\n  -\n  - b\n", ops: [set(["l", 0], "a")] },
  {
    name: "set in flow seq",
    source: "l: [a, b]\n",
    ops: [set(["l", 0], "x"), set(["l", 1], { k: "v" })],
  },

  // Deletes.
  { name: "delete middle key", source: post, ops: [del(["date"])] },
  { name: "delete first key", source: "a: 1\nb: 2\n", ops: [del(["a"])] },
  {
    name: "delete key with comment above",
    source: "a: 1\n# about b\nb: 2\nc: 3\n",
    ops: [del(["b"])],
  },
  { name: "delete key with block value", source: "a:\n  - 1\n  - 2\nb: 2\n", ops: [del(["a"])] },
  { name: "delete nested last key", source: "a:\n  b: 1\nc: 2\n", ops: [del(["a", "b"])] },
  { name: "delete nested key", source: "a:\n  b: 1\n  c: 2\n", ops: [del(["a", "b"])] },
  { name: "delete only root key", source: "a: 1\n", ops: [del(["a"])] },
  { name: "delete all then set", source: "a: 1\n", ops: [del(["a"]), set(["b"], "x")] },
  { name: "delete absent", source: "a: 1\n", ops: [del(["b"]), del(["x", "y"])] },
  {
    name: "delete in flow map",
    source: "m: {a: 1, b: 2, c: 3}\n",
    ops: [del(["m", "b"]), del(["m", "c"])],
  },
  {
    name: "delete first key of list item map",
    source: "l:\n  - a: 1\n    b: 2\n",
    ops: [del(["l", 0, "a"])],
  },
  { name: "delete keep block scalar", source: "a: |+\n  x\n\nb: 2\n", ops: [del(["a"])] },

  // Unusual layouts.
  {
    name: "crlf edit",
    source: "a: 1\r\nb:\r\n  - x\r\n",
    ops: [set(["a"], "y"), push(["b"], "z"), set(["c"], { d: 1 })],
  },
  { name: "anchor replaced", source: "base: &b 1\nref: *b\n", ops: [set(["base"], 2)] },
  {
    name: "anchor map key edit",
    source: "base: &b\n  x: 1\nother: 2\n",
    ops: [set(["base", "x"], 5)],
  },
  { name: "explicit key", source: "? a\n: 1\nb: 2\n", ops: [set(["a"], "x"), set(["c"], "y")] },
  {
    name: "quoted keys",
    source: "\"a\": 1\n'b': 2\n",
    ops: [set(["a"], "x"), set(["b"], "y"), del(["a"])],
  },
  { name: "numeric key", source: "1: one\n", ops: [set(["2"], "two")] },
  { name: "tab after colon", source: "a:\tx\n", ops: [set(["a"], "y")] },
  { name: "extra spaces after colon", source: "a:    x\n", ops: [set(["a"], "y")] },
  {
    name: "comment between key and block",
    source: "a: # note\n  b: 1\n",
    ops: [set(["a"], "flat")],
  },
  { name: "root list push", source: "- a\n", ops: [push([], { id: "x", t: "y" })] },
  { name: "root list remove only", source: "- a\n", ops: [remove([], 0)] },
  {
    name: "merge key kept",
    source: "base: &b\n  x: 1\nm:\n  <<: *b\n  y: 2\n",
    ops: [set(["m", "y"], 3)],
  },
];
