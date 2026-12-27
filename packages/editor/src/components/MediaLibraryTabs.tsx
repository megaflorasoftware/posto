import { sourceFolder, type SiteLayout } from "@posto/core/media/layout";
import type { MediaLibrary } from "@posto/core/site/config";

export const PUBLIC_MEDIA_TAB = "__posto_public__";
export const SOURCE_MEDIA_TAB = "__posto_src__";

/** The tab of a static folder after the first. */
export function staticFolderTab(path: string): string {
  return `__posto_static__:${path}`;
}

export function MediaLibraryTabs(props: {
  libraries: MediaLibrary[];
  layout: SiteLayout;
  showSource?: boolean;
  /** The static folders to choose between, if not only the first. */
  staticFolders?: Array<{ path: string; label: string }>;
  selected: string;
  onSelect: (value: string) => void;
}) {
  const tabs = [
    ...props.libraries.map((library) => ({
      value: library.collection,
      label: library.collection,
    })),
    ...(props.showSource
      ? [{ value: SOURCE_MEDIA_TAB, label: sourceFolder(props.layout) ?? "src" }]
      : []),
    { value: PUBLIC_MEDIA_TAB, label: props.layout.staticFolders[0].path || "site" },
    ...(props.staticFolders ?? []).slice(1).map(({ path, label }) => ({
      value: staticFolderTab(path),
      label,
    })),
  ];
  return (
    <div className="media-library-tabs" role="tablist" aria-label="Media library">
      {tabs.map((tab) => (
        <button
          key={tab.value}
          type="button"
          role="tab"
          className={`media-library-tab${props.selected === tab.value ? " is-active" : ""}`}
          aria-selected={props.selected === tab.value}
          onClick={() => props.onSelect(tab.value)}
        >
          {tab.label}
        </button>
      ))}
    </div>
  );
}
