// @vitest-environment jsdom

import React from "react";
import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { invoke } from "@posto/ipc";
import { FileMediaEditDialog } from "../src/components/FileMediaManageDialogs";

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

const question = { title: "Some files can't be updated", message: "These.\n\nlayouts/list.html" };
const config = { media: [], content: [] };

beforeEach(() => vi.mocked(invoke).mockReset());
afterEach(cleanup);

function dialog() {
  const calls = { onBeforeChange: vi.fn(async () => {}), onClose: vi.fn(), onChanged: vi.fn() };
  render(
    <MantineProvider forceColorScheme="light">
      <FileMediaEditDialog
        root="/site"
        config={config}
        mediaRoot="/site/static"
        file={{ name: "x.pdf", path: "/site/static/x.pdf" }}
        {...calls}
      />
    </MantineProvider>,
  );
  const name = (filename: string) =>
    fireEvent.change(screen.getByLabelText("Filename"), { target: { value: filename } });
  return { ...calls, name };
}

const renamed = (filename: string, agreed: boolean) => [
  "rename_media",
  {
    root: "/site",
    config,
    mediaRoot: "/site/static",
    path: "/site/static/x.pdf",
    filename,
    agreed,
  },
];

test("a rename that some files can't follow is asked about before it goes on", async () => {
  vi.mocked(invoke).mockResolvedValueOnce(question).mockResolvedValueOnce(null);
  const { name, onBeforeChange, onChanged, onClose } = dialog();
  name("y.pdf");
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));

  expect(await screen.findByText(/layouts\/list\.html/)).toBeTruthy();
  expect(onBeforeChange).toHaveBeenCalledOnce();
  expect(onChanged).not.toHaveBeenCalled();

  fireEvent.click(screen.getByRole("button", { name: "Rename anyway" }));
  await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  expect(vi.mocked(invoke).mock.calls).toEqual([renamed("y.pdf", false), renamed("y.pdf", true)]);
  expect(onChanged).toHaveBeenCalledOnce();
});

test("another name is asked about again", async () => {
  vi.mocked(invoke).mockResolvedValue(question);
  const { name } = dialog();
  name("y.pdf");
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  await screen.findByRole("button", { name: "Rename anyway" });
  name("z.pdf");
  expect(screen.queryByText(question.title)).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Save changes" }));
  await screen.findByRole("button", { name: "Rename anyway" });
  expect(vi.mocked(invoke).mock.calls).toEqual([renamed("y.pdf", false), renamed("z.pdf", false)]);
});
