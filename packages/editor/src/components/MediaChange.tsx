import { useState } from "react";
import { Alert, Text } from "@mantine/core";
import type { MediaChanged, MediaQuestion } from "../mediaChanges";

/** A change to media that a dialog makes. If there's something to ask first,
 * `run` again goes on. */
export function useMediaChange(input: {
  /** `agreed` is what the question was about, once it was answered. */
  change: (agreed: string[]) => Promise<MediaChanged>;
  onDone: () => void;
  onFailed?: () => void;
}) {
  const [question, setQuestion] = useState<MediaQuestion | null>(null);
  const [pending, setPending] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const run = async () => {
    setPending(true);
    setError(null);
    try {
      const changed = await input.change(question?.files ?? []);
      setQuestion(changed.question);
      if (changed.error) throw new Error(changed.error);
      if (!changed.question) input.onDone();
    } catch (caught) {
      setQuestion(null);
      input.onFailed?.();
      setError(caught instanceof Error ? caught.message : String(caught));
    } finally {
      setPending(false);
    }
  };

  /** The question was about another change. */
  const forget = () => setQuestion(null);

  return { question, pending, error, run, forget };
}

export function MediaChangeNotice(props: { error: string | null; question: MediaQuestion | null }) {
  return (
    <>
      {props.error && (
        <Alert color="red" mb="sm">
          {props.error}
        </Alert>
      )}
      {props.question && (
        <Alert color="yellow" mb="sm" title={props.question.title}>
          <Text size="sm" style={{ whiteSpace: "pre-line" }}>
            {props.question.message}
          </Text>
        </Alert>
      )}
    </>
  );
}
