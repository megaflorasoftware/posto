import { Button, Group, Text } from "@mantine/core";
import { Trash2 } from "lucide-react";
import type { MediaChanged } from "../mediaChanges";
import { Dialog } from "./Dialog";
import { MediaChangeNotice, useMediaChange } from "./MediaChange";

/** Deletes files and folders of media, once more if there's more in the folders
 * than that. */
export function DeleteMediaDialog(props: {
  count: number;
  onDelete: (agreed: string[]) => Promise<MediaChanged>;
  onClose: () => void;
  onDeleted: () => void;
}) {
  const one = props.count === 1;
  const deleting = useMediaChange({
    change: props.onDelete,
    onDone: () => {
      props.onDeleted();
      props.onClose();
    },
    // Some of it can be gone.
    onFailed: props.onDeleted,
  });
  const title = one ? "Delete item?" : `Delete ${props.count} items?`;
  return (
    <Dialog opened onClose={props.onClose} title={title} size="sm">
      <MediaChangeNotice error={deleting.error} question={deleting.question} />
      {!deleting.question && (
        <Text size="sm">
          This deletes the selected {one ? "item" : "items"} and everything inside selected folders
          from the project. This cannot be undone in Posto.
        </Text>
      )}
      <Group justify="flex-end" mt="sm">
        <Button variant="default" onClick={props.onClose}>
          Cancel
        </Button>
        <Button
          color="red"
          leftSection={<Trash2 size={16} />}
          loading={deleting.pending}
          onClick={() => void deleting.run()}
        >
          {deleting.question ? "Delete anyway" : one ? "Delete item" : "Delete items"}
        </Button>
      </Group>
    </Dialog>
  );
}
