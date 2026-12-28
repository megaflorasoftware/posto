/**
 * Smaller screens' logic: deployment status, developer-mode collection
 * settings and order, and the props of components in the body.
 */
import type { WorkflowRun } from "@posto/ipc";
import { computeDeploymentRing } from "@posto/core/github/deployment";
import { cdnObjectUrl, type CdnSource } from "@posto/core/media/sources";
import type { MediaCredential } from "@posto/ipc";
import { markdownMediaKind } from "../../../../packages/editor/src/markdownMedia";
import { listMediaObjects, saveMediaCredential } from "./ipc";
import {
  expandFieldTemplate,
  namesInKey,
  type Collection,
  type Field,
  type FieldTemplateSchema,
} from "@posto/core/site/config";
import { LABEL_SORT } from "@posto/core/posto/config";
import {
  loadCollectionPreferences,
  saveCollectionOrder as saveOrder,
  saveCollectionPreferences,
  saveFieldTemplate as saveTemplate,
} from "../../../../packages/editor/src/project";
import { dateControls, type DateControl } from "./dates";
import { fieldViews, shownValues, type FieldView } from "./fieldViews";
import { errorMessage, invoke } from "./host";
import { MetadataForm } from "./metadataForm";
import type { RepoSession } from "./repo";
import { siteUrl } from "./site";

// --- Deployments -----------------------------------------------------------

function deploymentRun(run: WorkflowRun) {
  return {
    workflowId: run.workflow_id,
    status: run.status,
    conclusion: run.conclusion,
    runStartedAt: run.run_started_at,
    updatedAt: run.updated_at,
    createdAt: run.created_at,
  };
}

/** The deployment ring and the links around it. Listing runs can fail
 * (offline, rate-limited, Actions disabled) without taking the links with
 * it: the failure comes back as `error`, beside the site and Actions URLs,
 * as the Tauri apps show them independently. */
export async function deploymentStatus(repo: RepoSession) {
  const identity = repo.repo;
  if (!identity) throw new Error("No repository is connected.");
  const branch = repo.branches.branch ?? identity.defaultBranch;
  const [listed, site] = await Promise.all([
    invoke<WorkflowRun[]>("list_workflow_runs", {
      owner: identity.owner,
      name: identity.name,
      branch,
    }).then(
      (runs) => ({ runs, error: null as string | null }),
      (error: unknown) => ({ runs: [] as WorkflowRun[], error: errorMessage(error) }),
    ),
    siteUrl(repo).catch(() => null),
  ]);
  const latest = listed.runs[0] ?? null;
  const runs = listed.runs.map(deploymentRun);
  return {
    owner: identity.owner,
    name: identity.name,
    branch,
    running: latest !== null && latest.status !== "completed",
    ring: computeDeploymentRing(runs, Date.now()),
    runs,
    /** What a publish compares against to spot the run it started. */
    latestRun: latest
      ? { id: latest.id, createdAt: latest.created_at, url: latest.html_url }
      : null,
    error: listed.error,
    siteUrl: site,
    actionsUrl: `https://github.com/${identity.owner}/${identity.name}/actions`,
  };
}

/** Recomputes the ring between polls so a running deploy keeps filling. */
export function deploymentRing(
  runs: Parameters<typeof computeDeploymentRing>[0],
): ReturnType<typeof computeDeploymentRing> {
  return computeDeploymentRing(runs, Date.now());
}

// --- Collection settings ---------------------------------------------------

function collection(repo: RepoSession, name: string): Collection {
  const entry = repo.config.content.find((candidate) => candidate.name === name);
  if (!entry) throw new Error(`Unknown collection ${name}`);
  return entry;
}

export async function collectionSettings(repo: RepoSession, name: string) {
  const entry = collection(repo, name);
  const settings = await loadCollectionPreferences(repo.root, entry.name);
  const node = repo.files.sidebar.nodes.find(({ collection: own }) => own?.name === entry.name);
  return {
    name: entry.name,
    label: entry.label ?? entry.name,
    displayName: settings.displayName ?? "",
    entryName: settings.entryName ?? "",
    sortBy: settings.sort?.by ?? null,
    sortDirection: settings.sort?.direction ?? "desc",
    pinned: settings.pinned ?? [],
    sortOptions: [
      { value: LABEL_SORT, label: "Entry label" },
      ...entry.fields
        .filter((field) => field.type !== "object" && !field.list && field.name !== "body")
        .map((field) => ({
          value: `fields.${field.name}`,
          label: typeof field.label === "string" ? field.label : field.name,
        })),
    ],
    fileNames: node?.files.map((file) => file.name) ?? [],
  };
}

export async function saveCollectionSettings(
  repo: RepoSession,
  input: {
    name: string;
    displayName: string;
    entryName: string;
    sortBy: string | null;
    sortDirection: "asc" | "desc";
    pinned: string[];
  },
): Promise<void> {
  const entry = collection(repo, input.name);
  await saveCollectionPreferences(repo.root, entry.name, {
    displayName: input.displayName.trim() || undefined,
    entryName: input.entryName.trim() || undefined,
    sort: input.sortBy ? { by: input.sortBy, direction: input.sortDirection } : undefined,
    pinned: input.pinned.length > 0 ? input.pinned : undefined,
  });
  await repo.refreshContent();
}

export function collectionOrder(repo: RepoSession) {
  return repo.files.sidebar.collections;
}

export async function saveCollectionOrder(repo: RepoSession, order: string[]): Promise<void> {
  await saveOrder(repo.root, order);
  await repo.refreshContent();
}

/** Developer mode: saves (or removes) a field's template or row count in
 * the open document's collection settings, then applies a controlled
 * template right away, as the desktop dialogs do. Entries of data
 * collections have them too, except the filename (they have none). */
export async function saveFieldTemplate(
  repo: RepoSession,
  fieldName: string,
  schema: FieldTemplateSchema | null,
): Promise<string | null> {
  const document = repo.requireDocument();
  const entry = document.entry;
  if (!entry) throw new Error("Only collection entries have field templates.");
  if (document.dataEntry && fieldName === "filename")
    throw new Error("Data collection entries have no filename template.");
  await saveTemplate(repo.root, entry.name, fieldName, schema);
  await repo.refreshContent();
  if (!schema?.template || schema.editBehavior !== "controlled") return null;
  if (fieldName === "filename") return repo.refreshFilename();
  const value = expandFieldTemplate(schema.template, document.formValues);
  if (value !== null) document.edit(namesInKey(fieldName), value);
  return null;
}

// --- CDN browsing ----------------------------------------------------------

/** One folder of a CDN source's images, or a request for its password. */
export async function listCdnImages(source: CdnSource, prefix: string | null) {
  const root = source.prefix ?? "";
  const current = prefix ?? root;
  if (!(await invoke<boolean>("media_credential_exists", { source }))) {
    return { needsCredential: true, root, prefix: current, directories: [], images: [] };
  }
  const listing = await listMediaObjects(source, current);
  return {
    needsCredential: false,
    root,
    prefix: current,
    directories: listing.directories.map((directory) => ({
      key: directory,
      name: directory.slice(directory.lastIndexOf("/") + 1),
    })),
    images: listing.objects
      .filter((object) => markdownMediaKind(object.key) === "image")
      .map((object) => ({
        key: object.key,
        name: object.key.slice(object.key.lastIndexOf("/") + 1),
        url: cdnObjectUrl(source, object.key),
      })),
  };
}

export function saveCdnCredential(source: CdnSource, credential: MediaCredential): Promise<void> {
  return saveMediaCredential(source, credential, source.prefix ?? "");
}

// --- Components in the body ------------------------------------------------

/** What Rust says a component's form has (`NodeForm`): its props as fields, and
 * what to say of them. */
interface PropsForm {
  fields: Field[];
  values: Record<string, unknown>;
  /** What to show in an empty field: the type it's declared with. */
  placeholders: Record<string, string>;
  readOnly: string[];
  required: string[];
}

let propsForm: { form: MetadataForm; given: PropsForm; repo: RepoSession } | null = null;

/** Opens the form for a component's props. Rust makes the props of its values
 * (`components.values`) after each edit. */
export function openPropsForm(repo: RepoSession, given: PropsForm) {
  propsForm = { form: new MetadataForm(given.fields, given.values), given, repo };
  return propsFormView();
}

export function propsFormView(): {
  fields: FieldView[];
  values: Record<string, unknown>;
  errors: Record<string, string>;
  dates: Record<string, DateControl>;
} {
  const { form, given, repo } = requirePropsForm();
  const { entryIds } = repo.project.capabilities;
  return {
    fields: fieldViews(form.fields, null, repo.config, entryIds, []).map((field) => ({
      ...field,
      placeholder: given.placeholders[field.name] ?? field.placeholder,
      required: given.required.includes(field.name),
      locked: field.locked || given.readOnly.includes(field.name),
    })),
    values: shownValues(form.fields, form.values()) as Record<string, unknown>,
    errors: Object.fromEntries(form.errors()),
    dates: dateControls(form.fields, form.values()),
  };
}

function requirePropsForm() {
  if (!propsForm) throw new Error("No component is being edited");
  return propsForm;
}

export function propsFormStore(): MetadataForm {
  return requirePropsForm().form;
}

export { fieldViews };
