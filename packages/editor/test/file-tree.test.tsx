// @vitest-environment jsdom

import React from "react";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import { describe, expect, test, vi } from "vitest";
import { FileTree } from "../src/components/FileTree";
import type { SidebarNode } from "@posto/ipc";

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

const file = (name: string, pinned = false) => {
  const path = `/site/posts/${name}`;
  return { key: path, path, name, label: `The ${name}`, pinned };
};

const folder: SidebarNode = {
  key: "directory:posts:/site/posts",
  label: "Posts",
  path: "/site/posts",
  kind: null,
  dataCollection: null,
  collection: { name: "posts", label: "Posts" },
  canCreate: true,
  open: true,
  files: [file("first.md", true)],
  children: [],
};
const drafts = { ...folder, key: "drafts", label: "drafts", collection: null, canCreate: false };
const posts: SidebarNode = {
  ...folder,
  children: [{ ...drafts, open: false, files: [file("draft.md")] }],
};

const props = {
  activeKey: null,
  developerMode: true,
  onOpen: vi.fn(),
  onNewFile: vi.fn(),
  onSettings: vi.fn(),
};

describe("FileTree", () => {
  test("expands a top-level directory when it arrives after the initial render", async () => {
    const view = render(
      <MantineProvider>
        <FileTree {...props} nodes={[]} />
      </MantineProvider>,
    );

    view.rerender(
      <MantineProvider>
        <FileTree {...props} nodes={[posts]} />
      </MantineProvider>,
    );

    await waitFor(() => expect(screen.getByRole("button", { name: /The first.md/ })).toBeTruthy());

    // As it was laid out: what's pinned, what's closed, and which folder takes files.
    expect(screen.getAllByLabelText("Pinned")).toHaveLength(1);
    expect(screen.queryByText("The draft.md")).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: /The first.md/ }));
    expect(props.onOpen).toHaveBeenCalledWith("/site/posts/first.md");
    fireEvent.click(screen.getByRole("button", { name: /^New file in/ }));
    expect(props.onNewFile).toHaveBeenCalledWith(posts);
    fireEvent.click(screen.getByRole("button", { name: /^Settings for/ }));
    expect(props.onSettings).toHaveBeenCalledWith("posts", posts.files);
  });
});
