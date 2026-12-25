import { useEffect, useMemo, useRef, useState } from "react";
import {
  ActionIcon,
  Tree,
  getTreeExpandedState,
  useTree,
  type RenderTreeNodePayload,
  type TreeNodeData,
} from "@mantine/core";
import { FileText, Folder, FolderOpen, Pin, Plus, SlidersHorizontal } from "lucide-react";
import type { SidebarFile, SidebarNode } from "@posto/ipc";

type FileTreeNodeProps =
  | { type: "directory"; node: SidebarNode }
  | { type: "file"; file: SidebarFile };

function fileData(file: SidebarFile): TreeNodeData {
  return {
    value: `file:${file.key}`,
    label: file.label,
    nodeProps: { type: "file", file } satisfies FileTreeNodeProps,
  };
}

/** Files outside of any folder come without one. */
function treeData(nodes: SidebarNode[]): TreeNodeData[] {
  return nodes.flatMap((node) => {
    const files = node.files.map(fileData);
    if (!node.label) return files;
    return {
      value: node.key,
      label: node.label,
      nodeProps: { type: "directory", node } satisfies FileTreeNodeProps,
      children: [...files, ...treeData(node.children)],
    };
  });
}

/** The sidebar as Rust lays it out. */
export function FileTree(props: {
  nodes: SidebarNode[];
  activeKey: string | null;
  developerMode: boolean;
  /** Opens the listed file with this key. */
  onOpen: (key: string) => void;
  onNewFile: (folder: SidebarNode) => void;
  onSettings: (collection: string, files: SidebarFile[]) => void;
}) {
  const data = useMemo(() => treeData(props.nodes), [props.nodes]);
  const open = useMemo(
    () => props.nodes.filter((node) => node.label && node.open).map(({ key }) => key),
    [props.nodes],
  );
  const [expandedState, setExpandedState] = useState(() => getTreeExpandedState(data, open));
  const initialized = useRef(new Set<string>());

  useEffect(() => {
    const added = open.filter((value) => !initialized.current.has(value));
    if (added.length === 0) return;
    added.forEach((value) => initialized.current.add(value));
    setExpandedState((current) => ({
      ...current,
      ...Object.fromEntries(added.map((value) => [value, true])),
    }));
  }, [open]);

  const tree = useTree({
    expandedState,
    onExpandedStateChange: setExpandedState,
    selectedState: props.activeKey ? [`file:${props.activeKey}`] : [],
  });

  function renderDirectory(payload: RenderTreeNodePayload, node: SidebarNode) {
    const { collection, label } = node;
    const Icon = payload.expanded ? FolderOpen : Folder;
    return (
      <div
        {...payload.elementProps}
        className={`${payload.elementProps.className} mobile-file-tree-directory`}
        title={label}
      >
        <Icon size={15} className="file-tree-type-icon" aria-hidden />
        <span className="file-tree-directory-label">{label}</span>
        {node.canCreate && (
          <ActionIcon
            className="mobile-group-action"
            variant="subtle"
            color="gray"
            aria-label={`New file in ${label}`}
            title="New file"
            onClick={(event) => {
              event.preventDefault();
              event.stopPropagation();
              props.onNewFile(node);
            }}
          >
            <Plus size={16} />
          </ActionIcon>
        )}
        {props.developerMode && collection && (
          <ActionIcon
            className="mobile-group-action"
            variant="subtle"
            color="gray"
            aria-label={`Settings for ${label}`}
            title="Collection settings"
            onClick={(event) => {
              event.preventDefault();
              event.stopPropagation();
              props.onSettings(collection.name, node.files);
            }}
          >
            <SlidersHorizontal size={16} />
          </ActionIcon>
        )}
      </div>
    );
  }

  function renderFile(payload: RenderTreeNodePayload, file: SidebarFile) {
    return (
      <div
        {...payload.elementProps}
        className={`${payload.elementProps.className} mobile-file-tree-file`}
      >
        <button
          type="button"
          className="mobile-file-item"
          title={file.name}
          onClick={() => props.onOpen(file.key)}
        >
          <FileText size={15} className="file-tree-type-icon" aria-hidden />
          <span className="mobile-file-label">{file.label}</span>
          {file.pinned && <Pin size={13} className="mobile-file-pin" aria-label="Pinned" />}
        </button>
      </div>
    );
  }

  return (
    <Tree
      className="mobile-file-tree"
      data={data}
      tree={tree}
      levelOffset={18}
      withLines
      renderNode={(payload) => {
        const shown = payload.node.nodeProps as FileTreeNodeProps;
        return shown.type === "directory"
          ? renderDirectory(payload, shown.node)
          : renderFile(payload, shown.file);
      }}
    />
  );
}
