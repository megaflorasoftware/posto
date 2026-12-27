// @vitest-environment jsdom

import React from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import type { ImageLibraryAsset } from "@posto/core/project/mediaLibrary";
import type { CdnSource } from "@posto/core/media/sources";
import { invoke, saveMediaCredential, validateLibraryImages } from "@posto/ipc";
import { ValidateImageLibraryAssetsDialog } from "../src/components/ImageLibraryManageDialogs";
import type { RunChange } from "../src/fileChanges";
import {
  allItemsSelected,
  selectAllItems,
  visibleLibraryItems,
} from "../src/imageLibrarySelection";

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
  saveMediaCredential: vi.fn(),
  validateLibraryImages: vi.fn(),
}));

const root = "/site/src/media/photos";
function asset(name: string) {
  return {
    libraryId: "photos",
    entryId: name,
    metadataPath: `${root}/${name}.yml`,
    imagePath: `${root}/${name}.jpg`,
    metadata: {},
    metadataSource: "",
    health: ["valid"],
  } as ImageLibraryAsset;
}

afterEach(cleanup);

describe("the Validate items dialog", () => {
  const chosen = { library: "photos", entries: [`${root}/harbor.yml`], folders: [] };
  const config = { media: [], content: [] };

  function answer(needs: { notApplicable: string | null; sources: CdnSource[] }) {
    vi.mocked(invoke).mockImplementation(async (command) =>
      command === "library_validation_needs" ? needs : false,
    );
  }

  function dialog() {
    const calls = { onClose: vi.fn(), onValidated: vi.fn(), ran: vi.fn() };
    const onChange: RunChange = (work) => {
      calls.ran();
      return work();
    };
    render(
      <MantineProvider forceColorScheme="light">
        <ValidateImageLibraryAssetsDialog
          root="/site"
          config={config}
          chosen={chosen}
          onChange={onChange}
          onClose={calls.onClose}
          onValidated={calls.onValidated}
        />
      </MantineProvider>,
    );
    return calls;
  }

  beforeEach(() => {
    vi.mocked(invoke).mockReset();
    vi.mocked(saveMediaCredential).mockReset();
    vi.mocked(validateLibraryImages)
      .mockReset()
      .mockResolvedValue({ updated: ["harbor"], unchanged: 1, failed: [] });
  });

  test("reports what changed and refreshes the library", async () => {
    answer({ notApplicable: null, sources: [] });
    const { onValidated, ran } = dialog();

    expect(await screen.findByText(/Updated 1 item\. 1 item was already correct\./)).toBeTruthy();
    expect(validateLibraryImages).toHaveBeenCalledWith(
      { root: "/site", config, ...chosen },
      expect.any(Function),
    );
    expect(ran).toHaveBeenCalledOnce();
    expect(onValidated).toHaveBeenCalledOnce();
  });

  test("explains when no fields come from the image", async () => {
    answer({ notApplicable: "photos has no fields that take a value.", sources: [] });
    const { onValidated } = dialog();

    expect(await screen.findByText(/no fields that take a value/)).toBeTruthy();
    expect(validateLibraryImages).not.toHaveBeenCalled();
    expect(onValidated).not.toHaveBeenCalled();
  });

  test("asks for the storage password before uploading", async () => {
    const photos: CdnSource = {
      name: "photos",
      provider: "bunny",
      bucket: "photos",
      prefix: "photo",
      publicUrl: "https://photos.example.com",
    };
    answer({ notApplicable: null, sources: [photos] });
    dialog();

    fireEvent.change(await screen.findByLabelText("Storage zone password"), {
      target: { value: "zone-pass" },
    });
    expect(validateLibraryImages).not.toHaveBeenCalled();
    fireEvent.click(screen.getByRole("button", { name: "Save and continue" }));

    expect(await screen.findByText(/Updated 1 item\./)).toBeTruthy();
    expect(saveMediaCredential).toHaveBeenCalledWith(photos, { secret: "zone-pass" }, "photo");
  });
});

describe("selecting library items", () => {
  const assets = [
    asset("harbor"),
    asset("dock"),
    { ...asset("broken"), health: ["missing-image" as const] },
    { ...asset("trips/boat"), metadataPath: `${root}/trips/boat.yml` },
  ];
  const directories = [`${root}/trips`, `${root}/trips/2026`];
  const visible = visibleLibraryItems(root, "", directories, assets);

  test("select all covers the folders and valid entries in view", () => {
    expect(visible).toEqual({
      assetIds: [`${root}/harbor.yml`, `${root}/dock.yml`],
      folders: [`${root}/trips`],
    });
    const next = selectAllItems(visible, new Set(), new Set());
    expect(allItemsSelected(visible, next.selected, next.selectedDirectories)).toBe(true);
    expect(allItemsSelected(visible, new Set([`${root}/harbor.yml`]), new Set())).toBe(false);
    expect(allItemsSelected({ assetIds: [], folders: [] }, new Set(), new Set())).toBe(false);
  });

  test("selecting a folder drops selections inside it", () => {
    const next = selectAllItems(
      visible,
      new Set([`${root}/trips/boat.yml`]),
      new Set([`${root}/trips/2026`]),
    );
    expect([...next.selected].sort()).toEqual([`${root}/dock.yml`, `${root}/harbor.yml`]);
    expect([...next.selectedDirectories]).toEqual([`${root}/trips`]);
  });
});
