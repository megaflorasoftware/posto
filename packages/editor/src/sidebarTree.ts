import type { FileGroup } from "@posto/ipc";
import type { ContentEntry, PagesConfig } from "@posto/core/pagescms/config";
import type { CollectionFolder } from "@posto/core/project/project";
import { applyCollectionPrefs } from "./collectionPrefs";

export interface DisplayGroup {
  group: FileGroup;
  /** Collection the group's directory belongs to, when one is defined. */
  collection: ContentEntry | null;
  /** True when the group is the collection's own folder (not a subfolder);
   * only these carry the collection's label and settings button. */
  exact: boolean;
}

export interface DisplayGroupNode extends DisplayGroup {
  /** Nested directories inferred from the flat groups returned by the backend. */
  children: DisplayGroupNode[];
  /** Zero for sidebar roots; used to open only top-level directories by default. */
  depth: number;
  defaultOpen: boolean;
}

function normalizedPath(path: string): string {
  return path.replace(/\\/g, "/").replace(/\/+$/, "");
}

function joinedPath(parent: string, child: string): string {
  return `${normalizedPath(parent)}/${child.replace(/\\/g, "/").replace(/^\/+|\/+$/g, "")}`;
}

function relativePath(parent: string, child: string): string | null {
  const normalizedParent = normalizedPath(parent);
  const normalizedChild = normalizedPath(child);
  if (normalizedChild === normalizedParent) return "";
  const prefix = `${normalizedParent}/`;
  return normalizedChild.startsWith(prefix) ? normalizedChild.slice(prefix.length) : null;
}

/** The folder all of a collection's entries are in. It isn't always its base:
 * several collections can share one and tell their files apart by globs. */
function collectionPath(root: string, collection: ContentEntry, folders: Folders): string {
  return joinedPath(root, folders[collection.name]?.folder ?? collection.path);
}

type Folders = Record<string, CollectionFolder>;

function displayNode(
  display: DisplayGroup,
  depth: number,
  label = display.group.label,
): DisplayGroupNode {
  return {
    ...display,
    group: label === display.group.label ? display.group : { ...display.group, label },
    children: [],
    depth,
    defaultOpen: depth === 0,
  };
}

function inferredDirectory(
  path: string,
  label: string,
  collection: ContentEntry | null,
  exact: boolean,
  depth: number,
): DisplayGroupNode {
  return displayNode(
    {
      group: { label, path, files: [] },
      collection,
      exact,
    },
    depth,
  );
}

/**
 * Groups in display order with collection settings applied: loose root files
 * stay at the very top, then groups whose directory belongs to a defined
 * collection — taking that collection's label and sorting by `.posto`
 * collection order, then alphabetically, regardless of schema source — and
 * plain directory groups follow in backend order. Shared with the mobile
 * file list, which renders groups without this component.
 */
export function sidebarDisplayGroups(
  groups: FileGroup[],
  config: PagesConfig | null,
  root: string,
  folders: Folders = {},
): DisplayGroup[] {
  if (!config) return groups.map((group) => ({ group, collection: null, exact: false }));
  return groups
    .map((group, original) => {
      if (group.kind === "styles") {
        return {
          display: { group, collection: null, exact: false },
          tier: 3,
          order: Infinity,
          collectionLabel: "",
          exact: false,
          original,
        };
      }
      const collection =
        (group.label && config.content.find((entry) => entry.name === group.collection)) || null;
      // A collection that is one file is listed with the loose files.
      if (collection?.type === "file") {
        return {
          display: { group: { ...group, label: "" }, collection, exact: true },
          tier: 1,
          order: collection.order ?? Infinity,
          collectionLabel: collection.label ?? collection.name,
          exact: true,
          original,
        };
      }
      const exact =
        collection !== null &&
        normalizedPath(group.path) === collectionPath(root, collection, folders);
      const withPrefs = collection
        ? { ...group, files: applyCollectionPrefs(group.files, collection) }
        : group;
      return {
        // Subfolder groups of a collection sort with it but keep their
        // directory label, so nested dirs stay distinguishable.
        display: {
          group: exact ? { ...withPrefs, label: collection.label ?? collection.name } : withPrefs,
          collection,
          exact,
        },
        tier: !group.label ? 0 : collection ? 1 : 2,
        order: collection?.order ?? Infinity,
        collectionLabel: collection ? (collection.label ?? collection.name) : "",
        exact,
        original,
      };
    })
    .sort(
      (a, b) =>
        a.tier - b.tier ||
        a.order - b.order ||
        a.collectionLabel.localeCompare(b.collectionLabel, undefined, {
          sensitivity: "base",
        }) ||
        Number(b.exact) - Number(a.exact) ||
        a.original - b.original,
    )
    .map((d) => d.display);
}

/**
 * Turns the backend's flat list of file-containing directories into a tree.
 * Collection roots are sidebar roots even when their on-disk path is nested,
 * while ordinary folders are rooted at their first directory below `root`.
 * Missing intermediate directories are inferred so a folder that only holds
 * subdirectories remains navigable.
 */
export function sidebarDisplayTree(
  groups: FileGroup[],
  config: PagesConfig | null,
  root: string,
  folders: Folders = {},
): DisplayGroupNode[] {
  const roots: DisplayGroupNode[] = [];
  const rootsByKey = new Map<string, DisplayGroupNode>();

  for (const display of sidebarDisplayGroups(groups, config, root, folders)) {
    const { group, collection } = display;
    // Loose root files and synthetic groups (Styles and data-document
    // collections) are already complete top-level sections.
    if (!group.label || group.kind) {
      roots.push(displayNode(display, 0));
      continue;
    }

    const groupPath = normalizedPath(group.path);
    const collectionRoot = collection ? collectionPath(root, collection, folders) : null;
    const fromRoot = relativePath(root, groupPath);
    const fromCollection = collectionRoot ? relativePath(collectionRoot, groupPath) : null;
    if (fromRoot === null || (collectionRoot && fromCollection === null)) {
      roots.push(displayNode(display, 0));
      continue;
    }

    const relative = collectionRoot ? fromCollection! : fromRoot;
    const segments = relative.split("/").filter(Boolean);
    const rootSegment = collectionRoot ? null : segments.shift();
    const treeRootPath = collectionRoot ?? joinedPath(root, rootSegment!);
    const rootKey = collection
      ? `collection:${collection.name}`
      : `folder:${normalizedPath(treeRootPath)}`;
    let treeRoot = rootsByKey.get(rootKey);

    if (!treeRoot) {
      const groupIsRoot = groupPath === normalizedPath(treeRootPath);
      treeRoot = groupIsRoot
        ? displayNode(display, 0, collection ? group.label : rootSegment!)
        : inferredDirectory(
            treeRootPath,
            collection ? (collection.label ?? collection.name) : rootSegment!,
            collection,
            collection !== null,
            0,
          );
      rootsByKey.set(rootKey, treeRoot);
      roots.push(treeRoot);
    } else if (groupPath === normalizedPath(treeRootPath)) {
      // A descendant may have caused an inferred root to be created first.
      const replacement = displayNode(display, 0, collection ? group.label : rootSegment!);
      treeRoot.group = replacement.group;
      treeRoot.collection = replacement.collection;
      treeRoot.exact = replacement.exact;
    }

    if (groupPath === normalizedPath(treeRootPath)) continue;

    let parent = treeRoot;
    let currentPath = normalizedPath(treeRootPath);
    for (const [index, segment] of segments.entries()) {
      currentPath = joinedPath(currentPath, segment);
      const final = index === segments.length - 1;
      let child = parent.children.find(
        (candidate) => normalizedPath(candidate.group.path) === normalizedPath(currentPath),
      );
      if (!child) {
        child = final
          ? displayNode(display, parent.depth + 1, segment)
          : inferredDirectory(currentPath, segment, collection, false, parent.depth + 1);
        parent.children.push(child);
      } else if (final) {
        const replacement = displayNode(display, child.depth, segment);
        child.group = replacement.group;
        child.collection = replacement.collection;
        child.exact = replacement.exact;
      }
      parent = child;
    }
  }

  return roots;
}

/**
 * Collections eligible for the order dialog, unique by name in current
 * display order. Derived from the config (not the visible groups) so
 * collections whose folder is currently empty still appear.
 */
export function orderableCollections(config: PagesConfig | null): ContentEntry[] {
  if (!config) return [];
  const seen = new Set<string>();
  return config.content
    .filter((entry) => {
      if (entry.type !== "collection" || seen.has(entry.name)) return false;
      seen.add(entry.name);
      return true;
    })
    .sort(
      (a, b) =>
        (a.order ?? Infinity) - (b.order ?? Infinity) ||
        (a.label ?? a.name).localeCompare(b.label ?? b.name, undefined, { sensitivity: "base" }),
    );
}
