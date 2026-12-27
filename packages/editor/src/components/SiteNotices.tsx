import { Popover, Stack, Text } from "@mantine/core";
import { TriangleAlert } from "lucide-react";
import type { SiteNotice } from "@posto/core/project/project";

/** Mistakes in the site's settings and the like, in one row that opens them.
 * Everyone sees them, except for those that are only technical. */
export function SiteNotices(props: { notices: SiteNotice[]; developerMode: boolean }) {
  const notices = props.notices.filter((notice) => props.developerMode || !notice.technical);
  if (notices.length === 0) return null;
  const label = `${notices.length} site ${notices.length === 1 ? "notice" : "notices"}`;
  return (
    <Popover position="right-end" width={340} shadow="md" withArrow>
      <Popover.Target>
        <button type="button" className="sidebar-footer-action site-notices-action">
          <TriangleAlert size={14} />
          {label}
        </button>
      </Popover.Target>
      <Popover.Dropdown aria-label={label}>
        <Stack gap="sm">
          {notices.map((notice) => (
            <div key={`${notice.collection}:${notice.code}:${notice.message}`}>
              <Text size="xs" fw={700} c="yellow.7">
                {notice.collection ?? "Project"}
              </Text>
              <Text size="sm">{notice.message}</Text>
            </div>
          ))}
        </Stack>
      </Popover.Dropdown>
    </Popover>
  );
}
