import { useEffect, useState } from "react";
import { Loader } from "@mantine/core";
import { Spotlight, spotlight } from "@mantine/spotlight";
import { Blocks, CodeXml } from "lucide-react";

import type { ComponentList, InsertableComponent, ProjectType } from "@posto/core/project/project";
import { listComponents } from "../project";

/**
 * Searchable component palette (Mantine Spotlight). Mounted on demand: opens
 * itself on mount and reports closing through `onClose` so the parent can
 * unmount it.
 */
export function ComponentPicker(props: {
  root: string;
  project: ProjectType;
  documentPath: string;
  onClose: () => void;
  onPick: (file: InsertableComponent) => void;
  /** Picked the built-in "HTML" entry (a custom raw-HTML chip). */
  onPickHtml: () => void;
}) {
  const [list, setList] = useState<ComponentList | null>(null);

  useEffect(() => {
    spotlight.open();
    let cancelled = false;
    void listComponents(props.root, props.project, props.documentPath)
      .catch(() => ({ components: [], directories: [] }))
      .then((found) => {
        if (!cancelled) setList(found);
      });
    return () => {
      cancelled = true;
    };
  }, [props.root, props.project, props.documentPath]);

  const actions = [
    {
      id: "__html__",
      label: "HTML",
      description: "Custom HTML element",
      leftSection: <CodeXml size={16} />,
      onClick: props.onPickHtml,
    },
    ...(list?.components ?? []).map((file) => ({
      id: `${file.path}#${file.name}`,
      label: file.name,
      description: file.path.slice(props.root.length + 1),
      leftSection: <Blocks size={16} />,
      onClick: () => props.onPick(file),
    })),
  ];

  return (
    <Spotlight
      shortcut={null}
      actions={actions}
      classNames={{
        content: "component-picker-content",
        body: "component-picker-body",
        actionsList: "component-picker-actions",
        action: "component-picker-action",
        actionBody: "component-picker-action-body",
        actionLabel: "component-picker-action-label",
        actionDescription: "component-picker-action-description",
      }}
      highlightQuery
      onSpotlightClose={props.onClose}
      searchProps={{ placeholder: "Search components…" }}
      nothingFound={
        list === null ? (
          <Loader size="sm" />
        ) : (
          `No components found in ${list.directories.join(", ")}`
        )
      }
    />
  );
}
