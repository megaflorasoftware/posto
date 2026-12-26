// @vitest-environment jsdom

import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { invoke } from "@posto/ipc";
import { DeleteMediaDialog } from "../src/components/DeleteMediaDialog";
import { FileMediaEditDialog } from "../src/components/FileMediaManageDialogs";
import type { RunChange } from "../src/fileChanges";

(globalThis as typeof globalThis & { React: typeof React }).React = React;
Object.defineProperty(window, "matchMedia", {
  writable: true,
  value: vi.fn().mockImplementation((query: string) => ({
    matches: false,
    media: query,
    onchange: null,
    addListener: vi.fn(),
    removeListener: vi.fn(),
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    dispatchEvent: vi.fn(),
  })),
});

vi.mock("@posto/ipc", () => ({
  invoke: vi.fn(),
  thumbnailUrl: vi.fn().mockResolvedValue(null),
}));

const files = ["layouts/list.html"];
const question = {
  title: "Some files can't be updated",
  message: "These.\n\nlayouts/list.html",
  files,
};
const nothing = { question: null, moved: [], removed: [], error: null };
const config = { media: [], content: [] };

beforeEach(() => vi.mocked(invoke).mockReset());
afterEach(cleanup);

function dialog() {
  const calls = { onClose: vi.fn(), onChanged: vi.fn() };
  const ran = vi.fn();
  const onChange: RunChange = (work) => {
    ran();
    return work();
  };
  render(
    <MantineProvider forceColorScheme="light">
      <FileMediaEditDialog
        root="/site"
        config={config}
        folder="static"
        file={{ name: "x.pdf", path: "/site/static/x.pdf" }}
        onChange={onChange}
        {...calls}
      />
    </MantineProvider>,
  );
  const name = (filename: string) =>
    fireEvent.change(screen.getByLabelText("Filename"), { target: { value: filename } });
  return { ...calls, ran, name };
}

const renamed = (filename: string, agreed: string[]) => [
  "rename_media",
  {
    root: "/site",
    config,
    folder: "static",
    path: "/site/static/x.pdf",
    filename,
    agreed,
  },
];

test("a rename that some files can't follow is asked about before it goes on", async () => {
  vi.mocked(invoke)
    .mockResolvedValueOnce({ ...nothing, question })
    .mockResolvedValueOnce(nothing);
  const { name, ran, onChanged, onClose } = dialog();
  name("y.pdf");
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));

  expect(await screen.findByText(/layouts\/list\.html/)).toBeTruthy();
  expect(ran).toHaveBeenCalledOnce();
  expect(onChanged).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Rename anyway" }));
  await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  expect(vi.mocked(invoke).mock.calls).toEqual([renamed("y.pdf", []), renamed("y.pdf", files)]);
  expect(onChanged).toHaveBeenCalledOnce();
});

test("another name is asked about again", async () => {
  vi.mocked(invoke).mockResolvedValue({ ...nothing, question });
  const { name } = dialog();
  name("y.pdf");
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  await screen.findByRole("button", { name: "Rename anyway" });
  name("z.pdf");
  expect(screen.queryByText(question.title)).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  await screen.findByRole("button", { name: "Rename anyway" });
  expect(vi.mocked(invoke).mock.calls).toEqual([renamed("y.pdf", []), renamed("z.pdf", [])]);
});

test("pages that would go with a folder are named before it's deleted", async () => {
  const page = "trips/rome/index.md";
  const asked = { title: "Delete item?", message: `That includes ${page}.`, files: [page] };
  const onDelete = vi
    .fn()
    .mockResolvedValueOnce({ ...nothing, question: asked })
    .mockResolvedValueOnce({ ...nothing, removed: ["/site/trips"] });
  const [onClose, onDeleted] = [vi.fn(), vi.fn()];
  render(
    <MantineProvider forceColorScheme="light">
      <DeleteMediaDialog count={1} onDelete={onDelete} onClose={onClose} onDeleted={onDeleted} />
    </MantineProvider>,
  );
  fireEvent.click(await screen.findByRole("button", { name: "Delete item" }));
  expect(await screen.findByText(asked.message)).toBeTruthy();
  expect(onDeleted).not.toHaveBeenCalled();
  fireEvent.click(screen.getByRole("button", { name: "Delete anyway" }));
  await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  expect(onDelete.mock.calls).toEqual([[[]], [[page]]]);
  expect(onDeleted).toHaveBeenCalledOnce();
});
