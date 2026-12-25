import { Popover, Stack, Text } from "@mantine/core";
import { TriangleAlert } from "lucide-react";
import type { SiteConfig } from "@posto/core/site/config";

export function SchemaDiagnostics({ config }: { config: SiteConfig | null }) {
  const diagnostics = config?.diagnostics ?? [];
  if (diagnostics.length === 0) return null;
  const label = `${diagnostics.length} schema ${diagnostics.length === 1 ? "notice" : "notices"}`;
  return (
    <Popover position="right-end" width={340} shadow="md" withArrow>
      <Popover.Target>
        <button type="button" className="sidebar-footer-action schema-diagnostics-action">
          <TriangleAlert size={14} />
          {label}
        </button>
      </Popover.Target>
      <Popover.Dropdown aria-label={label}>
        <Stack gap="sm">
          {diagnostics.map((diagnostic) => (
            <div key={`${diagnostic.collection}:${diagnostic.code}:${diagnostic.message}`}>
              <Text size="xs" fw={700} c="yellow.7">
                {diagnostic.collection ?? "Project"}
              </Text>
              <Text size="sm">{diagnostic.message}</Text>
            </div>
          ))}
        </Stack>
      </Popover.Dropdown>
    </Popover>
  );
}
