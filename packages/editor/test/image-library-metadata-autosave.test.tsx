// @vitest-environment jsdom

import React from "react";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import { afterEach, expect, test, vi } from "vitest";
import type { MediaLibrary } from "@posto/core/site/config";
import type { ImageLibraryAsset } from "@posto/core/project/mediaLibrary";
import { flushRegisteredSaves } from "../src/autosave";
import { ImageLibraryReferenceField } from "../src/components/ImageLibraryReferenceField";
import type { FieldContext } from "../src/components/FieldEditor";
import { MediaDragDropProvider } from "../src/components/MediaDragDrop";

const mocks = vi.hoisted(() => ({
  invoke: vi.fn().mockResolvedValue({ question: null, error: null }),
}));

const assets: ImageLibraryAsset[] = [
  {
    entryId: "a",
    metadataPath: "/repo/photos/a.yml",
    imagePath: "/repo/photos/a.jpg",
    metadata: { image: "./a.jpg", alt: "Old A" },
    health: ["valid"],
  },
  {
    entryId: "b",
    metadataPath: "/repo/photos/b.yml",
    imagePath: "/repo/photos/b.jpg",
    metadata: { image: "./b.jpg", alt: "Old B" },
    health: ["valid"],
  },
];
let currentAssets = assets;

vi.mock("@posto/ipc", () => ({
  invoke: mocks.invoke,
  thumbnailUrl: vi.fn().mockResolvedValue(null),
}));

vi.mock("../src/hooks/useImageLibraryAssets", () => ({
  useImageLibraryAssets: () => ({
    assets: currentAssets,
    directories: [],
    error: null,
    loading: false,
    refresh: vi.fn(),
  }),
}));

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

afterEach(() => {
  cleanup();
  currentAssets = assets;
  mocks.invoke.mockClear();
});

const library: MediaLibrary = {
  collection: "photos",
  base: "photos",
  patterns: ["**/*.yml"],
  metadataExtensions: ["yml"],
  imageFieldPath: ["image"],
  fields: [
    { name: "image", type: "image" },
    { name: "alt", type: "string" },
  ],
};

test("flushes pending metadata to the asset being left", async () => {
  let selected = "a";
  const ctx: FieldContext = {
    config: { media: [], content: [], mediaLibraries: [library] },
    root: "/repo",
    entry: null,
    documentPath: "/repo/post.md",
    groups: [],
    errors: () => new Map(),
    templateValues: () => ({}),
    value: () => selected,
    edit: vi.fn(),
    listAppend: vi.fn(),
    listRemove: vi.fn(),
    listMove: vi.fn(),
  };
  const view = () => (
    <MantineProvider forceColorScheme="light">
      <MediaDragDropProvider>
        <ImageLibraryReferenceField
          field={{ name: "photo", type: "reference" }}
          path={["photo"]}
          ctx={ctx}
          library={library}
        />
      </MediaDragDropProvider>
    </MantineProvider>
  );
  const rendered = render(view());

  fireEvent.change(await screen.findByDisplayValue("Old A"), {
    target: { value: "Edited A" },
  });
  selected = "b";
  rendered.rerender(view());
  await act(async () => undefined);

  const saves = mocks.invoke.mock.calls.filter(([command]) => command === "save_library_image");
  expect(saves).toHaveLength(1);
  // What it was, too, so that a change made elsewhere stays.
  expect(saves[0][1]).toMatchObject({
    library: "photos",
    asset: { metadataPath: "/repo/photos/a.yml", metadata: { alt: "Old A" } },
    metadata: { image: "./a.jpg", alt: "Edited A" },
    filename: null,
  });
});

test("a later edit is of what the one before it saved", async () => {
  const ctx: FieldContext = {
    config: { media: [], content: [], mediaLibraries: [library] },
    root: "/repo",
    entry: null,
    documentPath: "/repo/post.md",
    groups: [],
    errors: () => new Map(),
    templateValues: () => ({}),
    value: () => "a",
    edit: vi.fn(),
    listAppend: vi.fn(),
    listRemove: vi.fn(),
    listMove: vi.fn(),
  };
  render(
    <MantineProvider forceColorScheme="light">
      <MediaDragDropProvider>
        <ImageLibraryReferenceField
          field={{ name: "photo", type: "reference" }}
          path={["photo"]}
          ctx={ctx}
          library={library}
        />
      </MediaDragDropProvider>
    </MantineProvider>,
  );
  const type = async (from: string, value: string) => {
    fireEvent.change(await screen.findByDisplayValue(from), { target: { value } });
    await act(() => flushRegisteredSaves());
  };
  await type("Old A", "One");
  await type("One", "Two");
  const saves = mocks.invoke.mock.calls.filter(([command]) => command === "save_library_image");
  expect(saves.map(([, args]) => [args.asset.metadata.alt, args.metadata.alt])).toEqual([
    ["Old A", "One"],
    ["One", "Two"],
  ]);
});

test("preserves dirty metadata when the selected asset is refreshed", async () => {
  const ctx: FieldContext = {
    config: { media: [], content: [], mediaLibraries: [library] },
    root: "/repo",
    entry: null,
    documentPath: "/repo/post.md",
    groups: [],
    errors: () => new Map(),
    templateValues: () => ({}),
    value: () => "a",
    edit: vi.fn(),
    listAppend: vi.fn(),
    listRemove: vi.fn(),
    listMove: vi.fn(),
  };
  const view = () => (
    <MantineProvider forceColorScheme="light">
      <MediaDragDropProvider>
        <ImageLibraryReferenceField
          field={{ name: "photo", type: "reference" }}
          path={["photo"]}
          ctx={ctx}
          library={library}
        />
      </MediaDragDropProvider>
    </MantineProvider>
  );
  const rendered = render(view());

  fireEvent.change(await screen.findByDisplayValue("Old A"), {
    target: { value: "Unsaved edit" },
  });
  currentAssets = assets.map((asset) => ({
    ...asset,
    metadata: structuredClone(asset.metadata),
  }));
  rendered.rerender(view());
  await act(async () => undefined);

  expect(screen.getByDisplayValue("Unsaved edit")).toBeTruthy();
});
