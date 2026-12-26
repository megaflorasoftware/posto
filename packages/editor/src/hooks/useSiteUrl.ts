import { useEffect, useState } from "react";
import type { ProjectType } from "@posto/core/project/project";
import { siteUrl } from "../project";

/** The open site's live URL as its own files give it, or null. Looked up again
 * whenever `version` changes. */
export function useSiteUrl(root: string, project: ProjectType, version = 0): string | null {
  const [url, setUrl] = useState<string | null>(null);
  useEffect(() => {
    let active = true;
    setUrl(null);
    // The address is optional: without it there's no link.
    void siteUrl(root, project)
      .catch(() => null)
      .then((found) => {
        if (active) setUrl(found);
      });
    return () => {
      active = false;
    };
  }, [root, project, version]);
  return url;
}
