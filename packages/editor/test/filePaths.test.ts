import { describe, expect, test } from "vitest";
import { normalizeFilePath } from "../src/filePaths";

describe("filesystem path helpers", () => {
  test("normalizes native Windows separators", () => {
    expect(normalizeFilePath("C:\\Projects\\Site\\public")).toBe("C:/Projects/Site/public");
  });
});
