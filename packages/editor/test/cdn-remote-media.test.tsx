// @vitest-environment jsdom

import React from "react";
import { cleanup, render, screen } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import type { MediaLibrary, SiteConfig } from "@posto/core/site/config";
import type { ImageLibraryAsset } from "@posto/core/project/mediaLibrary";
import { EMPTY_PROJECT } from "@posto/core/project/project";
import { thumbnailUrl } from "@posto/ipc";
import { CachedImage } from "../src/components/CachedImage";
import { ImageLibraryBrowser } from "../src/components/ImageLibraryBrowser";
import { ImageLibraryEditDialog } from "../src/components/ImageLibraryManageDialogs";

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
  createFileMediaDirectory: vi.fn(),
  invoke: vi.fn().mockResolvedValue(null),
  onFileDrop: vi.fn().mockReturnValue(() => undefined),
  onFsChanged: vi.fn().mockReturnValue(() => undefined),
  openPath: vi.fn(),
  thumbnailUrl: vi.fn().mockResolvedValue(null),
}));

const url = "https://media.example.com/images/harbor-1a2b3c4d.jpg";
const library: MediaLibrary = {
  collection: "photos",
  base: "src/data/photos",
  patterns: ["**/*.yaml"],
  metadataExtensions: ["yaml"],
  imageFieldPath: ["src"],
  fields: [],
};
const published: ImageLibraryAsset = {
  libraryId: "photos",
  entryId: "harbor",
  metadataPath: "/repo/src/data/photos/harbor.yaml",
  imagePath: null,
  imageUrl: url,
  metadata: { src: url, alt: "Harbor" },
  metadataSource: `src: ${url}\nalt: Harbor\n`,
  health: ["valid"],
};

function renderWithTheme(element: React.ReactElement) {
  return render(<MantineProvider forceColorScheme="light">{element}</MantineProvider>);
}

beforeEach(() => vi.clearAllMocks());
afterEach(cleanup);

test("a CDN image loads directly without the local thumbnailer", async () => {
  render(<CachedImage path={url} alt="Harbor" />);
  expect(await screen.findByAltText("Harbor")).toHaveProperty("src", url);
  expect(thumbnailUrl).not.toHaveBeenCalled();
});

test("the library browser previews published images", async () => {
  renderWithTheme(
    <ImageLibraryBrowser
      rootDirectory="/repo/src/data/photos"
      currentDirectory=""
      directories={[]}
      assets={[published]}
      onDirectoryChange={vi.fn()}
    />,
  );
  expect(await screen.findByAltText("Harbor")).toHaveProperty("src", url);
});

test("the edit dialog shows the CDN URL and can't rename the object", async () => {
  renderWithTheme(
    <ImageLibraryEditDialog
      root="/repo"
      library={library}
      project={EMPTY_PROJECT}
      groups={[]}
      asset={published}
      onChange={(work) => work()}
      onClose={vi.fn()}
      onChanged={vi.fn()}
    />,
  );

  const field = await screen.findByLabelText("CDN URL");
  expect(field).toHaveProperty("value", url);
  expect(field).toHaveProperty("readOnly", true);
  expect(screen.queryByLabelText("Filename")).toBeNull();
  expect(screen.getByRole("button", { name: "Save changes" })).toHaveProperty("disabled", false);
});

test("locked fields are shown but can't be edited", async () => {
  const { FieldEditor } = await import("../src/components/FieldEditor");
  const field = (locked: boolean) => ({
    name: locked ? "width" : "height",
    type: "number",
    options: { defaultFrom: { field: ["src"], value: "width", locked } },
  });
  const ctx = {
    config: { media: [], content: [] } as SiteConfig,
    root: "/repo",
    entry: null,
    groups: [],
    errors: () => new Map(),
    templateValues: () => ({}),
    value: () => 1600,
    edit: vi.fn(),
    listAppend: vi.fn(),
    listRemove: vi.fn(),
    listMove: vi.fn(),
  };
  renderWithTheme(
    <>
      <FieldEditor field={field(true)} path={["width"]} ctx={ctx} />
      <FieldEditor field={field(false)} path={["height"]} ctx={ctx} />
    </>,
  );

  const [locked, editable] = screen.getAllByRole("textbox");
  expect(locked).toHaveProperty("disabled", true);
  expect(editable).toHaveProperty("disabled", false);
});
