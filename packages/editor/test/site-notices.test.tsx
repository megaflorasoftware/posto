// @vitest-environment jsdom

import React from "react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { MantineProvider } from "@mantine/core";
import { afterEach, expect, test, vi } from "vitest";
import { SiteNotices } from "../src/components/SiteNotices";
import type { SiteNotice } from "@posto/core/project/project";

(globalThis as typeof globalThis & { React: typeof React }).React = React;
Object.defineProperty(window, "matchMedia", {
  writable: true,
  value: vi.fn().mockImplementation((query: string) => ({
    matches: false,
    media: query,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  })),
});

afterEach(cleanup);

const notice = (message: string, technical: boolean): SiteNotice => ({
  feature: "posto-config",
  collection: "posts",
  code: "bad-path",
  message,
  technical,
});

function show(notices: SiteNotice[], developerMode = false) {
  render(
    <MantineProvider env="test">
      <SiteNotices notices={notices} developerMode={developerMode} />
    </MantineProvider>,
  );
}

test("everyone sees mistakes, in one row that opens them", async () => {
  show([notice("path is wrong", false), notice("not an image library", true)]);
  expect(screen.queryByText("path is wrong")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "1 site notice" }));
  expect(await screen.findByText("path is wrong")).toBeTruthy();
  expect(screen.queryByText("not an image library")).toBeNull();
});

test("what's only technical is for developer mode", () => {
  show([notice("not an image library", true)]);
  expect(screen.queryByRole("button")).toBeNull();
  cleanup();
  show([notice("not an image library", true)], true);
  expect(screen.getByRole("button", { name: "1 site notice" })).toBeTruthy();
});
