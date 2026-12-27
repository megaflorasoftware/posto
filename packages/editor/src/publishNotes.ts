import type { PublishStage } from "./hooks/useGitSync";

export function plural(count: number, one: string, many: string): string {
  return `${count} ${count === 1 ? one : many}`;
}

export function publishStageLabel(stage: PublishStage): string {
  switch (stage.stage) {
    case "planning":
      return "Checking images…";
    case "credentials":
      return "Waiting for storage credentials…";
    case "uploading":
      return `Uploading ${plural(stage.total, "image", "images")} (${stage.completed} done)…`;
    case "applying":
    case "committing":
      return "Saving changes…";
    case "pushing":
      return "Publishing…";
    case "finishing":
      return "Finishing…";
  }
}
