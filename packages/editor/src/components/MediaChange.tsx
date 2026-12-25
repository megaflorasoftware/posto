import { useState } from "react";
import { Alert, Text } from "@mantine/core";
import type { MediaQuestion } from "../mediaChanges";

/** A change to media that a dialog makes. It's asked about first when files
 * mention the media in a way that can't be updated; `run` again goes on. */
export function useMediaChange(input: {
  change: (agreed: boolean) => Promise<MediaQuestion | null>;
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
      const asked = await input.change(question !== null);
      setQuestion(asked);
      if (!asked) input.onDone();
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
