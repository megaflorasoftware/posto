export function normalizeFilePath(path: string): string {
  return path.replace(/\\/g, "/");
}
