import { siteFolder } from "@posto/core/media/layout";
import type { SiteConfig } from "@posto/core/site/config";
import { useCallback, useEffect, useState } from "react";
import { openFile, openFiles, type FileEntry } from "@posto/ipc";
import { importMedia, listMedia } from "../mediaChanges";

/** The media in a folder of the site, by its path from there. */
export function useMediaFolder(root: string, config: SiteConfig, folder: string) {
  const [files, setFiles] = useState<FileEntry[]>([]);
  const [directories, setDirectories] = useState<string[]>([]);
  const [error, setError] = useState<string | null>(null);

  const refresh = useCallback(async () => {
    setError(null);
    try {
      const listed = await listMedia(root, config, folder);
      setFiles(listed.files);
      setDirectories(listed.directories);
    } catch (caught) {
      setError(caught instanceof Error ? caught.message : String(caught));
    }
  }, [root, config, folder]);

  useEffect(() => {
    void refresh();
  }, [refresh]);

  return { directoryRoot: siteFolder(root, folder), files, directories, error, refresh };
}

/** Asks for files, and copies those that are media into a folder of static
 * files. */
export async function chooseAndImportMedia(
  root: string,
  config: SiteConfig,
  input: { folder: string; directory: string; multiple?: boolean },
): Promise<string[]> {
  const { multiple = true, folder, directory } = input;
  const chosen = multiple ? await openFiles() : [await openFile()];
  const sources = chosen.filter((path): path is string => path !== null);
  return sources.length === 0 ? [] : importMedia(root, config, { folder, directory, sources });
}
