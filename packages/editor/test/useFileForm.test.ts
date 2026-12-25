// @vitest-environment jsdom

import { act, renderHook } from "@testing-library/react";
import type { ContentEntry, Field } from "@posto/core/pagescms/config";
import { invoke } from "@posto/ipc";
import { beforeEach, expect, test, vi } from "vitest";
import { FrontmatterForm } from "../src/forms";
import { useFileForm } from "../src/hooks/useFileForm";

vi.mock("@posto/ipc", () => ({ invoke: vi.fn() }));

/** The questions Rust got, to answer in any order. */
const asked: Array<{ content: string; answer: (fields: Field[]) => Promise<void> }> = [];

beforeEach(() => {
  asked.length = 0;
  vi.mocked(invoke).mockImplementation(((_command: string, args: { content: string }) => {
    return new Promise((resolve) => {
      asked.push({
        content: args.content,
        answer: (fields) => act(async () => resolve({ fields, error: null })),
      });
    });
  }) as typeof invoke);
});

const title: Field = { name: "title", type: "string" };
const tags: Field = { name: "tags", type: "string", list: true, options: { inferred: true } };
const one = "---\ntitle: One\n---\n";
const two = "---\ntitle: Two\n---\n";

function open(content: string) {
  const changes: string[] = [];
  const entry: ContentEntry = { name: "posts", type: "collection", path: "posts", fields: [title] };
  const hook = renderHook(
    (props: { content: string; entry: ContentEntry }) =>
      useFileForm({
        root: "/site",
        path: "/site/posts/a.md",
        ...props,
        create: (text, fields, currentEntry) => new FrontmatterForm(text, fields, currentEntry),
        onChange: (next) => changes.push(next),
      }),
    { initialProps: { content, entry } },
  );
  const show = (next: string, fields = [title]) =>
    hook.rerender({ content: next, entry: { ...entry, fields } });
  return { hook, changes, show };
}

test("the form waits for its fields, and keeps them through its own edits", async () => {
  const { hook, changes, show } = open(one);
  expect(hook.result.current.form).toBeNull();
  await asked[0].answer([title]);
  const { form } = hook.result.current;
  expect(form?.values()).toEqual({ title: "One" });

  act(() => hook.result.current.context.edit(["title"], "Edited"));
  show(changes[0]);
  expect(hook.result.current.form).toBe(form);
  expect(asked).toHaveLength(1);
});

test("an edit never brings back what a file had before it changed on disk", async () => {
  const { hook, changes, show } = open(one);
  await asked[0].answer([title]);
  show(two);
  expect(asked[1].content).toBe(two);
  act(() => hook.result.current.context.edit(["title"], "Late"));
  expect(changes).toEqual([]);
  await asked[1].answer([title]);
  expect(hook.result.current.values).toEqual({ title: "Two" });
  act(() => hook.result.current.context.edit(["title"], "In time"));
  expect(changes).toEqual(['---\ntitle: "In time"\n---\n']);
});

test("another schema keeps what isn't in the file", async () => {
  const { hook, show } = open(one);
  await asked[0].answer([title, tags]);
  act(() => hook.result.current.context.listAppend(["tags"], ""));
  show(one, [title, tags]);
  await asked[1].answer([title, { ...tags, label: "Tags" }]);
  expect(hook.result.current.values).toEqual({ title: "One", tags: [""] });
  expect(hook.result.current.form?.fields[1].label).toBe("Tags");
});

test("only the last answer counts", async () => {
  const { hook, show } = open(one);
  show(two);
  await asked[1].answer([title]);
  await asked[0].answer([]);
  expect(hook.result.current.form?.fields).toEqual([title]);
  expect(hook.result.current.values).toEqual({ title: "Two" });
});
