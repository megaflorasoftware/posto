import { useEffect, useId, useMemo, useState, type ReactNode } from "react";
import { ActionIcon, Alert, Button, NumberInput, Switch, Textarea, TextInput } from "@mantine/core";
import { Check, GripVertical, Image, Pencil, Plus, RefreshCw, X } from "lucide-react";
import { SortableContext, useSortable, verticalListSortingStrategy } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import { Document, stringify } from "yaml";

import { fileAtAddress, layoutOf } from "@posto/core/media/layout";
import { isRemoteMediaUrl } from "@posto/core/media/sources";
import type { Collection, Field, MediaEntry, SiteConfig } from "@posto/core/site/config";
import {
  entryFilenamePattern,
  expandFieldTemplate,
  fieldKey,
  fieldApplies,
  mediaInputPath,
  mediaOutputPath,
  newEntryValues,
  resolveMedia,
  resolveMediaForValue,
  UNSUPPORTED,
} from "@posto/core/site/config";
import { isLockedField } from "@posto/core/posto/annotations";
import {
  dateControlValue,
  dateTimeControlValue,
  dateTimeValueFromControl,
  dateValueFromControl,
  hasTimeOfDay,
} from "../dateValues";
import { serializeFile, type ValuePath } from "@posto/core/site/frontmatter";
import { listItems, misfits, type Errors } from "@posto/core/site/validate";
import type { FileGroup } from "@posto/ipc";
import { FrontmatterForm, type FormStore } from "../forms";
import { useFileForm } from "../hooks/useFileForm";
import {
  createReferencedEntry,
  EMPTY_PROJECT,
  referenceChoices,
  storesEntryId,
  type LoadedProject,
} from "../project";
import { CachedImage } from "./CachedImage";
import { ImagePicker } from "./ImagePicker";
import { ImageLibraryReferenceField } from "./ImageLibraryReferenceField";
import { FieldRowsAction, FieldTemplateActions } from "./FieldTemplateActions";
import { AdaptiveSelect } from "./AdaptiveSelect";
import { Dialog } from "./Dialog";
import { useMediaDropZone, type PostoListDragData } from "./MediaDragDrop";
import {
  asString,
  controlValue,
  fieldOfBlock,
  inheritedNote,
  newItemValue,
  placeholderOf,
  selectValues,
  type SelectValue,
} from "../formModel";

export interface FieldContext {
  config: SiteConfig;
  root: string;
  /** Collection entry the edited file belongs to; scopes media resolution. */
  entry: Collection | null;
  /** Absolute path of the document that owns relative Astro image values. */
  documentPath?: string;
  groups: FileGroup[];
  /** What Rust says about the site, for references. */
  project?: LoadedProject;
  errors: () => Errors;
  /** Current top-level frontmatter used to expand per-entry settings. */
  templateValues: () => Record<string, unknown>;
  /** Current value at a frontmatter path. */
  value: (path: ValuePath) => unknown;
  edit: (path: ValuePath, value: unknown) => void;
  listAppend: (path: ValuePath, value: unknown) => void;
  listRemove: (path: ValuePath, index: number) => void;
  listMove: (path: ValuePath, from: number, to: number) => void;
  /** Reloads the effective collection config after an item-level template edit. */
  onPostoSaved?: () => void;
  /** Refreshes collection data after creating an item from a reference field. */
  onReferenceCreated?: (collection: Collection, notices: string[]) => Promise<void> | void;
}

/** A form's fields. When its file can't be edited here they're only shown. */
export function FieldList(props: { form: FormStore; ctx: FieldContext; header?: ReactNode }) {
  const values = props.form.values();
  return (
    <div className="form-fields">
      {props.header}
      {props.form.readOnly && <Alert color="yellow">{props.form.readOnly}</Alert>}
      <fieldset className="form-fieldset" disabled={props.form.readOnly !== null}>
        {props.form.fields
          .filter((field) => fieldApplies(field, values))
          .map((field) => (
            <FieldEditor key={field.name} field={field} path={[field.name]} ctx={props.ctx} />
          ))}
      </fieldset>
    </div>
  );
}

/** The same field tree used by ordinary frontmatter forms, over a new entry
 * that isn't a file until the dialog's single Save action is used. */
function ReferenceEntryDraft(props: {
  collection: Collection;
  field: Field;
  path: ValuePath;
  ctx: FieldContext;
  onClose: () => void;
}) {
  const { collection, ctx } = props;
  const project = ctx.project ?? EMPTY_PROJECT;
  const [content, setContent] = useState(() => {
    const doc = new Document(newEntryValues(entryFilenamePattern(collection), collection));
    return serializeFile({ doc, body: "", hadFrontmatter: true });
  });
  const folder = project.newEntryFolders[collection.name] ?? collection.path;
  const provisionalPath = collection.dataFile
    ? `${ctx.root}/${collection.dataFile.path}`
    : `${ctx.root}/${folder}/untitled.md`;
  const { form, values, context } = useFileForm({
    root: ctx.root,
    path: provisionalPath,
    content,
    entry: collection,
    create: (text, fields, currentEntry) => new FrontmatterForm(text, fields, currentEntry),
    onChange: setContent,
  });
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const valid = form !== null && form.errors().size === 0;
  const draftCtx: FieldContext = {
    ...ctx,
    ...context,
    entry: collection,
    documentPath: provisionalPath,
  };

  async function save() {
    if (!valid || saving) return;
    setSaving(true);
    setSaveError(null);
    try {
      const created = await createReferencedEntry({
        root: ctx.root,
        project,
        collection: collection.name,
        field: props.field,
        values,
      });
      await ctx.onReferenceCreated?.(collection, created.notices);
      if (props.field.list) ctx.listAppend(props.path, created.value);
      else ctx.edit(props.path, created.value);
      props.onClose();
    } catch (error) {
      setSaveError(error instanceof Error ? error.message : String(error));
      setSaving(false);
    }
  }

  return (
    <>
      {saveError && <Alert color="red">{saveError}</Alert>}
      <div className="reference-entry-form">{form && <FieldList form={form} ctx={draftCtx} />}</div>
      <div className="reference-entry-dialog-footer">
        <Button disabled={!valid} loading={saving} onClick={() => void save()}>
          Save
        </Button>
      </div>
    </>
  );
}

function CreateReferenceAction(props: { field: Field; path: ValuePath; ctx: FieldContext }) {
  const [opened, setOpened] = useState(false);
  const collection = props.ctx.config.content.find(
    (entry) => entry.type === "collection" && entry.name === props.field.options?.collection,
  );
  const collectionName =
    typeof props.field.options?.collection === "string" ? props.field.options.collection : "item";
  const label = collection?.label ?? collection?.name ?? collectionName;
  const title = collection ? `Create ${label}` : "Reference collection is unavailable";
  return (
    <>
      <ActionIcon
        className="create-reference-action"
        variant="subtle"
        color="gray"
        size="xs"
        title={title}
        aria-label={title}
        disabled={!collection}
        onClick={() => setOpened(true)}
      >
        <Plus size={14} />
      </ActionIcon>
      {collection && (
        <Dialog opened={opened} onClose={() => setOpened(false)} title={`New ${label}`} size="lg">
          {opened && (
            <ReferenceEntryDraft
              collection={collection}
              field={props.field}
              path={props.path}
              ctx={props.ctx}
              onClose={() => setOpened(false)}
            />
          )}
        </Dialog>
      )}
    </>
  );
}

export function FieldEditor(props: {
  field: Field;
  path: ValuePath;
  ctx: FieldContext;
  /** It's in a block, whose fields have no templates. */
  inBlock?: boolean;
}) {
  if (props.field.hidden) return null;
  const shown =
    props.field.type === UNSUPPORTED || misfits(props.field, props.ctx.value(props.path));
  return props.field.list && !shown ? (
    <ListField field={props.field} path={props.path} ctx={props.ctx} />
  ) : (
    <SingleField field={props.field} path={props.path} ctx={props.ctx} inBlock={props.inBlock} />
  );
}

const KEPT = "It's kept as it is. Edit it in the raw file.";
const KEPT_UNSUPPORTED = "Posto has no control for this kind of value. Edit it in the raw file.";

/** The fields of the branch that an object's values pick. */
function applicable(fields: Field[], value: unknown): Field[] {
  const record = value && typeof value === "object" ? (value as Record<string, unknown>) : {};
  return fields.filter((field) => fieldApplies(field, record));
}

/** Text-like fields with an image-ish name get a "Choose image" CTA even
 * though their type isn't `image` (Astro props and inferred frontmatter
 * declare image paths as plain strings). */
const IMAGE_NAME = /^(src|image|img|imgsrc)$/i;

function imagePickable(field: Field): boolean {
  return (
    !field.list && (field.type === "string" || field.type === "text") && IMAGE_NAME.test(field.name)
  );
}

/** The CDN source an image field's picks belong to, from its schema annotation
 * or a media source named after one. */
function fieldCdnSource(config: SiteConfig, field: Field, media: MediaEntry) {
  const name =
    typeof field.options?.mediaSource === "string" ? field.options.mediaSource : media.name;
  return config.cdnSources?.find((source) => source.name === name);
}

/** Right-aligned text button across from the label; opens the media picker
 * and writes the picked image's output path as the field's value. */
function PickImageCta(props: { field: Field; path: ValuePath; ctx: FieldContext }) {
  const [open, setOpen] = useState(false);
  const values = props.ctx.templateValues();
  const currentValue = props.ctx.value(props.path);
  const media =
    typeof currentValue === "string" && currentValue !== ""
      ? resolveMediaForValue(props.ctx.config, props.field, currentValue, values)
      : resolveMedia(props.ctx.config, props.field, values);
  if (!media) return null;
  return (
    <>
      <button type="button" className="pick-image-cta" onClick={() => setOpen(true)}>
        Choose image
      </button>
      {open && (
        <ImagePicker
          root={props.ctx.root}
          media={media}
          documentPath={props.ctx.documentPath}
          cdnSource={fieldCdnSource(props.ctx.config, props.field, media)}
          onClose={() => setOpen(false)}
          onPick={(outputPath) => {
            setOpen(false);
            props.ctx.edit(props.path, outputPath);
          }}
        />
      )}
    </>
  );
}

/** Label + description + control + inline error, shared by all field kinds. */
function FieldShell(props: {
  field: Field;
  path: ValuePath;
  ctx: FieldContext;
  children: ReactNode;
  actions?: ReactNode;
}) {
  const error = props.ctx.errors().get(props.path.join("."));
  const inherited = inheritedNote(props.field, props.ctx.value(props.path));
  return (
    <div className={`form-field${error ? " invalid" : ""}`}>
      {props.field.label !== false && (
        <div className="field-label-row">
          <div className="field-label">
            {typeof props.field.label === "string" ? props.field.label : props.field.name}
            {props.field.required && <span className="field-required">*</span>}
          </div>
          {imagePickable(props.field) && (
            <PickImageCta field={props.field} path={props.path} ctx={props.ctx} />
          )}
          {props.actions}
        </div>
      )}
      {props.children}
      {inherited && <div className="field-description">{inherited}</div>}
      {props.field.description && (
        <div className="field-description">{props.field.description}</div>
      )}
      {error && <div className="field-error">{error}</div>}
    </div>
  );
}

function SingleField(props: {
  field: Field;
  path: ValuePath;
  ctx: FieldContext;
  inBlock?: boolean;
}) {
  const own = props.ctx.value(props.path);
  const value = controlValue(props.field, own);
  const placeholder = placeholderOf(props.field, own);
  // Cleared text-like inputs delete the key so optional fields don't leave
  // `key: ""` litter behind in the frontmatter.
  const editText = (raw: string) => props.ctx.edit(props.path, raw === "" ? undefined : raw);
  const schemaName = fieldKey(
    props.path.filter((part): part is string => typeof part === "string"),
  );
  const templateSchema = props.ctx.entry?.fieldSchemas?.[schemaName];
  const fieldLabel = typeof props.field.label === "string" ? props.field.label : props.field.name;
  const templatable = !props.inBlock && !props.path.some((part) => typeof part === "number");
  const generate = (template: string) => {
    const expanded = expandFieldTemplate(template, props.ctx.templateValues());
    if (expanded !== null) props.ctx.edit(props.path, expanded);
  };
  const templateActions =
    templatable && props.ctx.entry && props.ctx.onPostoSaved ? (
      <span className="field-template-actions">
        <FieldTemplateActions
          root={props.ctx.root}
          collection={props.ctx.entry}
          fieldName={schemaName}
          label={fieldLabel}
          onPostoSaved={props.ctx.onPostoSaved}
          onGenerate={generate}
        />
        <FieldRowsAction
          root={props.ctx.root}
          collection={props.ctx.entry}
          fieldName={schemaName}
          label={fieldLabel}
          onPostoSaved={props.ctx.onPostoSaved}
        />
      </span>
    ) : null;
  const referenceAction =
    props.field.type === "reference" ? (
      <CreateReferenceAction field={props.field} path={props.path} ctx={props.ctx} />
    ) : null;

  // Posto sets locked (`value=`) fields itself, so they're shown read-only.
  const locked = isLockedField(props.field);
  const control = () => {
    const field = props.field;
    switch (misfits(field, value) ? UNSUPPORTED : field.type) {
      case "string": {
        const rows = templateSchema?.rows ?? 1;
        const regenerate =
          templateSchema?.template && templateSchema.editBehavior === "manual" ? (
            <ActionIcon
              variant="subtle"
              color="gray"
              size="sm"
              title={`Regenerate ${fieldLabel} from its template`}
              aria-label={`Regenerate ${fieldLabel} from its template`}
              onClick={() => generate(templateSchema.template!)}
            >
              <RefreshCw size={15} />
            </ActionIcon>
          ) : undefined;
        return rows > 1 ? (
          <Textarea
            className="templated-control"
            size="xs"
            rows={rows}
            disabled={locked || templateSchema?.editBehavior === "controlled"}
            placeholder={placeholder}
            value={asString(value)}
            rightSection={regenerate}
            rightSectionPointerEvents="all"
            onChange={(e) => editText(e.currentTarget.value)}
          />
        ) : (
          <TextInput
            className="templated-control"
            size="xs"
            disabled={locked || templateSchema?.editBehavior === "controlled"}
            placeholder={placeholder}
            value={asString(value)}
            rightSection={regenerate}
            rightSectionPointerEvents="all"
            onChange={(e) => editText(e.currentTarget.value)}
          />
        );
      }
      case "number":
        return (
          <NumberInput
            size="xs"
            disabled={locked}
            min={typeof field.options?.min === "number" ? field.options.min : undefined}
            max={typeof field.options?.max === "number" ? field.options.max : undefined}
            placeholder={placeholder}
            value={typeof value === "number" ? value : asString(value)}
            onChange={(raw) =>
              props.ctx.edit(
                props.path,
                raw === "" ? undefined : typeof raw === "number" ? raw : Number(raw),
              )
            }
          />
        );
      case "date": {
        const rawValue = asString(value);
        // A value that records a time of day, such as a photo's capture
        // time, gets a picker that shows and keeps it.
        if (!field.options?.time && !hasTimeOfDay(rawValue)) {
          const controlValue = dateControlValue(rawValue);
          const nativeControl = rawValue === "" || controlValue !== "";
          return (
            <TextInput
              size="xs"
              disabled={locked}
              type={nativeControl ? "date" : "text"}
              value={nativeControl ? controlValue : rawValue}
              onChange={(event) =>
                editText(
                  nativeControl
                    ? dateValueFromControl(event.currentTarget.value, rawValue)
                    : event.currentTarget.value,
                )
              }
            />
          );
        }
        return (
          <TextInput
            size="xs"
            disabled={locked}
            type="datetime-local"
            step={1}
            value={dateTimeControlValue(rawValue)}
            onChange={(e) => editText(dateTimeValueFromControl(e.currentTarget.value, rawValue))}
          />
        );
      }
      case "boolean":
        return (
          <Switch
            size="sm"
            checked={value === true}
            disabled={locked}
            onChange={(e) => props.ctx.edit(props.path, e.currentTarget.checked)}
          />
        );
      case "select":
        return (
          <AdaptiveSelect
            size="xs"
            aria-label={fieldLabel}
            clearable={!field.required}
            searchable
            // Large option sets (e.g. icon-name enums) would render thousands
            // of dropdown items; cap what's shown and let search narrow it.
            limit={50}
            nothingFoundMessage="No matches"
            data={selectValues(field)}
            value={asString(value) || null}
            onChange={(raw) => editText(raw ?? "")}
          />
        );
      case "image":
        return <ImageField field={field} path={props.path} ctx={props.ctx} />;
      case "reference":
        return <ReferenceField field={field} path={props.path} ctx={props.ctx} />;
      case "object":
        return (
          <div className="object-fields">
            {applicable(field.fields ?? [], value).map((child) => (
              <FieldEditor
                key={child.name}
                field={child}
                path={[...props.path, child.name]}
                ctx={props.ctx}
                inBlock={props.inBlock || field.options?.blockKey !== undefined}
              />
            ))}
          </div>
        );
      case UNSUPPORTED:
        // A shape the form can't edit, as the raw file has it.
        return (
          <>
            <Textarea
              size="xs"
              autosize
              readOnly
              value={value === undefined || value === null ? "" : stringify(value).trimEnd()}
            />
            <div className="field-description">
              {field.type === UNSUPPORTED ? KEPT_UNSUPPORTED : KEPT}
            </div>
          </>
        );
      default:
        // text and anything the form doesn't know how to render
        return (
          <Textarea
            size="xs"
            autosize
            minRows={3}
            placeholder={placeholder}
            value={asString(value)}
            onChange={(e) => editText(e.currentTarget.value)}
          />
        );
    }
  };

  return (
    <FieldShell
      field={props.field}
      path={props.path}
      ctx={props.ctx}
      actions={
        templateActions || referenceAction ? (
          <span className="field-label-actions">
            {templateActions}
            {referenceAction}
          </span>
        ) : undefined
      }
    >
      {control()}
    </FieldShell>
  );
}

/** Remaps expansion indices after an item moves from `from` to `to`. */
function remapAfterMove(expanded: Set<number>, from: number, to: number): Set<number> {
  const next = new Set<number>();
  for (const i of expanded) {
    if (i === from) next.add(to);
    else if (from < to && i > from && i <= to) next.add(i - 1);
    else if (to < from && i >= to && i < from) next.add(i + 1);
    else next.add(i);
  }
  return next;
}

function remapAfterRemove(expanded: Set<number>, removed: number): Set<number> {
  const next = new Set<number>();
  for (const i of expanded) {
    if (i === removed) continue;
    next.add(i > removed ? i - 1 : i);
  }
  return next;
}

interface ImageDescendant {
  field: Field;
  path: string[];
}

/** First visible image anywhere in an object item. Astro schemas commonly
 * wrap the preview image in a nested object, so direct-child lookup is not
 * sufficient. */
function imageDescendant(field: Field, path: string[] = []): ImageDescendant | null {
  for (const child of field.fields ?? []) {
    if (child.hidden) continue;
    const childPath = [...path, child.name];
    if (child.type === "image") return { field: child, path: childPath };
    const nested = imageDescendant(child, childPath);
    if (nested) return nested;
  }
  return null;
}

/** Read the first usable string at a descendant path. Image arrays use their
 * first item; nested object arrays use their first object. */
function descendantString(value: unknown, path: string[]): string | null {
  if (Array.isArray(value)) {
    for (const item of value) {
      const found = descendantString(item, path);
      if (found) return found;
    }
    return null;
  }
  if (path.length === 0) return typeof value === "string" && value !== "" ? value : null;
  if (!value || typeof value !== "object") return null;
  const [head, ...tail] = path;
  return descendantString((value as Record<string, unknown>)[head], tail);
}

/**
 * One list row, draggable by its handle (dnd-kit sortable, the pattern
 * Mantine's DnD examples use). Rows are identified by index: order only
 * changes at drop time, so index ids stay stable for the whole drag.
 */
function SortableRow(props: {
  groupId: string;
  itemId: string;
  index: number;
  className: string;
  onMove: (from: number, to: number) => void;
  children: ReactNode;
}) {
  const id = `${props.groupId}:${props.itemId}`;
  const { attributes, listeners, setNodeRef, transform, transition, isDragging } = useSortable({
    id,
    data: {
      kind: "posto-list-item",
      groupId: props.groupId,
      index: props.index,
      onMove: props.onMove,
    } satisfies PostoListDragData,
  });
  return (
    <div
      ref={setNodeRef}
      className={`${props.className}${isDragging ? " dragging" : ""}`}
      style={{
        transform: CSS.Transform.toString(transform),
        transition: isDragging ? undefined : transition,
      }}
    >
      <span className="drag-handle" title="Drag to reorder" {...attributes} {...listeners}>
        <GripVertical size={14} />
      </span>
      {props.children}
    </div>
  );
}

function ListField(props: { field: Field; path: ValuePath; ctx: FieldContext }) {
  const rawItems = props.ctx.value(props.path);
  const items = listItems(props.field, rawItems) ?? [];
  const limits = typeof props.field.list === "object" ? props.field.list : {};
  const itemField: Field = { ...props.field, list: undefined, label: false, required: false };
  const isObjectList = props.field.type === "object";
  const previewImage = imageDescendant(props.field);
  const sortableGroupId = `field-list:${props.ctx.root}:${props.path.join(".")}`;
  const rowIdPrefix = useId();
  const [rowIdentity, setRowIdentity] = useState(() => ({
    ids: items.map((_item, index) => `${rowIdPrefix}:${index}`),
    nextId: items.length,
  }));
  const rowIds = rowIdentity.ids;
  const itemIds = items.map((_item, index) => rowIds[index] ?? `${rowIdPrefix}:external:${index}`);
  useEffect(() => {
    if (rowIds.length === items.length) return;
    setRowIdentity((current) => {
      const ids = current.ids.slice(0, items.length);
      let nextId = current.nextId;
      while (ids.length < items.length) {
        ids.push(`${rowIdPrefix}:${nextId}`);
        nextId += 1;
      }
      return { ids, nextId };
    });
  }, [items.length, rowIdPrefix, rowIds.length]);

  // Object-list items collapse to a summary row; existing items start
  // collapsed, newly added ones open for editing.
  const [expanded, setExpanded] = useState<Set<number>>(new Set());

  function setItemExpanded(index: number, on: boolean) {
    setExpanded((current) => {
      const next = new Set(current);
      if (on) next.add(index);
      else next.delete(index);
      return next;
    });
  }

  function addItem() {
    const newIndex = items.length;
    setRowIdentity((current) => ({
      ids: [...current.ids, `${rowIdPrefix}:${current.nextId}`],
      nextId: current.nextId + 1,
    }));
    props.ctx.listAppend(props.path, newItemValue(props.field) ?? "");
    if (isObjectList) setItemExpanded(newIndex, true);
  }

  function removeItem(index: number) {
    setRowIdentity((current) => ({
      ...current,
      ids: current.ids.filter((_id, at) => at !== index),
    }));
    props.ctx.listRemove(props.path, index);
    setExpanded((current) => remapAfterRemove(current, index));
  }

  function moveItem(from: number, to: number) {
    setRowIdentity((current) => {
      const ids = [...current.ids];
      const [moved] = ids.splice(from, 1);
      if (moved !== undefined) ids.splice(to, 0, moved);
      return { ...current, ids };
    });
    props.ctx.listMove(props.path, from, to);
    setExpanded((current) => remapAfterMove(current, from, to));
  }

  function itemRecord(index: number): Record<string, unknown> {
    const item = props.ctx.value([...props.path, index]);
    return item && typeof item === "object" && !Array.isArray(item)
      ? (item as Record<string, unknown>)
      : {};
  }

  /** Which kind of block it is, and what its first value is. */
  function itemSummary(index: number): string {
    const kinds = props.field.fields?.find(({ name }) => name === props.field.options?.blockKey);
    const kind = kinds && asString(itemRecord(index)[kinds.name]);
    const text = itemText(index);
    if (!kinds || !kind) return text ?? `Item ${index + 1}`;
    const label = selectValues(kinds).find(({ value }) => value === kind)?.label ?? kind;
    return text === null ? label : `${label}: ${text}`;
  }

  function itemText(index: number): string | null {
    const record = itemRecord(index);
    const field = fieldOfBlock(props.field, record);
    const image = imageDescendant(field);
    if (image) {
      const value = descendantString(record, image.path);
      if (value) return value.split("/").pop() ?? value;
    }
    for (const child of field.fields ?? []) {
      if (child.name === props.field.options?.blockKey) continue;
      const value = record[child.name];
      if (typeof value === "string" && value.trim() !== "") {
        return child.type === "reference" ? referenceLabel(props.ctx, value) : value;
      }
      if (typeof value === "number") return String(value);
    }
    return null;
  }

  function thumbPath(index: number): string | null {
    const record = itemRecord(index);
    const image = imageDescendant(fieldOfBlock(props.field, record));
    if (!image) return null;
    const value = descendantString(record, image.path);
    if (!value) return null;
    if (isRemoteMediaUrl(value)) return value;
    const media = resolveMedia(props.ctx.config, image.field, props.ctx.templateValues());
    if (!media) return null;
    const absolute = mediaInputPath(props.ctx.root, media, value, props.ctx.documentPath);
    return absolute;
  }

  const objectRow = (index: number, itemId: string) => {
    const thumb = thumbPath(index);
    return expanded.has(index) ? (
      <SortableRow
        key={itemId}
        groupId={sortableGroupId}
        itemId={itemId}
        index={index}
        className="list-item expanded-item"
        onMove={moveItem}
      >
        <div className="list-item-body">
          <FieldEditor field={itemField} path={[...props.path, index]} ctx={props.ctx} />
        </div>
        <div className="list-item-actions">
          <ActionIcon
            variant="subtle"
            color="gray"
            size="sm"
            title="Done"
            onClick={() => setItemExpanded(index, false)}
          >
            <Check size={14} />
          </ActionIcon>
        </div>
      </SortableRow>
    ) : (
      <SortableRow
        key={itemId}
        groupId={sortableGroupId}
        itemId={itemId}
        index={index}
        className="list-item collapsed-item"
        onMove={moveItem}
      >
        {previewImage &&
          (thumb ? (
            <CachedImage
              className="thumb"
              path={thumb}
              alt=""
              thumbnailWidth={64}
              thumbnailHeight={64}
              fallback={
                <span className="thumb thumb-placeholder">
                  <Image size={16} />
                </span>
              }
            />
          ) : (
            <span className="thumb thumb-placeholder">
              <Image size={16} />
            </span>
          ))}
        <span className="item-summary">{itemSummary(index)}</span>
        <div className="list-item-actions">
          <ActionIcon
            variant="subtle"
            color="gray"
            size="sm"
            title="Edit"
            onClick={() => setItemExpanded(index, true)}
          >
            <Pencil size={14} />
          </ActionIcon>
          <ActionIcon
            variant="subtle"
            color="gray"
            size="sm"
            disabled={items.length <= (limits.min ?? 0)}
            title="Remove"
            onClick={() => removeItem(index)}
          >
            <X size={14} />
          </ActionIcon>
        </div>
      </SortableRow>
    );
  };

  const scalarRow = (index: number, itemId: string) => (
    <SortableRow
      key={itemId}
      groupId={sortableGroupId}
      itemId={itemId}
      index={index}
      className="list-item scalar-item"
      onMove={moveItem}
    >
      <div className="list-item-body">
        <FieldEditor field={itemField} path={[...props.path, index]} ctx={props.ctx} />
      </div>
      <div className="list-item-actions">
        <ActionIcon
          variant="subtle"
          color="gray"
          size="sm"
          disabled={items.length <= (limits.min ?? 0)}
          title="Remove"
          onClick={() => removeItem(index)}
        >
          <X size={14} />
        </ActionIcon>
      </div>
    </SortableRow>
  );

  return (
    <FieldShell
      field={props.field}
      path={props.path}
      ctx={props.ctx}
      actions={
        props.field.type === "reference" ? (
          <span className="field-label-actions">
            <CreateReferenceAction field={props.field} path={props.path} ctx={props.ctx} />
          </span>
        ) : undefined
      }
    >
      <div className="list-field">
        <SortableContext
          items={itemIds.map((itemId) => `${sortableGroupId}:${itemId}`)}
          strategy={verticalListSortingStrategy}
        >
          {itemIds.map((itemId, index) =>
            isObjectList ? objectRow(index, itemId) : scalarRow(index, itemId),
          )}
        </SortableContext>
        <Button
          size="xs"
          variant="default"
          disabled={limits.max !== undefined && items.length >= limits.max}
          onClick={addItem}
        >
          Add item
        </Button>
      </div>
    </FieldShell>
  );
}

function ImageField(props: { field: Field; path: ValuePath; ctx: FieldContext }) {
  const [pickerOpen, setPickerOpen] = useState(false);
  const values = props.ctx.templateValues();
  const media = resolveMedia(props.ctx.config, props.field, values);
  const value = asString(props.ctx.value(props.path));
  const valueMedia = value
    ? resolveMediaForValue(props.ctx.config, props.field, value, values)
    : null;
  const libraryMedia = (props.ctx.config.mediaLibraries ?? []).map((library) => {
    const input = library.base.replace(/^\.\//, "").replace(/^\/+|\/+$/g, "");
    return { name: `library:${library.collection}`, input, output: `/${input}` };
  });
  let decodedValue = value;
  try {
    decodedValue = decodeURIComponent(value);
  } catch {
    // Preserve malformed percent escapes so the field remains editable.
  }
  const served = fileAtAddress(layoutOf(props.ctx.config), decodedValue);
  const previewPath =
    value && isRemoteMediaUrl(value)
      ? value
      : value
        ? ([valueMedia, media, ...props.ctx.config.media, ...libraryMedia]
            .filter((candidate): candidate is NonNullable<typeof candidate> => candidate !== null)
            .map((candidate) =>
              mediaInputPath(props.ctx.root, candidate, value, props.ctx.documentPath),
            )
            .find((candidate): candidate is string => candidate !== null) ??
          (served && `${props.ctx.root}/${served}`))
        : null;

  const imageDrop = useMediaDropZone({
    id: `image-field:${props.ctx.root}:${props.path.join(".")}`,
    category: "single-image",
    onDrop: (dragged) => {
      const picked = dragged[0];
      const output =
        picked?.sourcePath && media
          ? mediaOutputPath(props.ctx.root, media, picked.sourcePath, props.ctx.documentPath)
          : picked?.outputPath;
      if (output) props.ctx.edit(props.path, output);
    },
  });

  return (
    <>
      <button
        ref={imageDrop.setNodeRef}
        type="button"
        className={`image-library-reference${imageDrop.isAccepting ? " is-drag-over" : ""}`}
        aria-label={value ? "Change image" : "Choose image"}
        aria-disabled={!media}
        onClick={() => media && setPickerOpen(true)}
      >
        <span className="image-library-reference-preview">
          <CachedImage
            path={previewPath}
            alt=""
            thumbnailWidth={160}
            thumbnailHeight={160}
            fallback={<Image size={22} />}
          />
        </span>
        <span className="image-library-reference-edit">
          <Pencil size={20} />
        </span>
      </button>
      {pickerOpen && media && (
        <ImagePicker
          root={props.ctx.root}
          media={media}
          documentPath={props.ctx.documentPath}
          cdnSource={fieldCdnSource(props.ctx.config, props.field, media)}
          onClose={() => setPickerOpen(false)}
          onClear={
            value
              ? () => {
                  props.ctx.edit(props.path, undefined);
                  setPickerOpen(false);
                }
              : undefined
          }
          onPick={(outputPath) => {
            setPickerOpen(false);
            props.ctx.edit(props.path, outputPath);
          }}
        />
      )}
    </>
  );
}

/**
 * Display label for a stored reference value (a repo-root-relative file
 * path): the target file's frontmatter title, else its filename, else the
 * raw value when the file isn't among the listed groups.
 */
function referenceLabel(ctx: FieldContext, value: string): string {
  const path = ctx.root + "/" + value;
  for (const group of ctx.groups) {
    const file = group.files.find((f) => f.path === path);
    if (file) return file.label || file.title || file.name;
  }
  return value;
}

function ReferenceField(props: { field: Field; path: ValuePath; ctx: FieldContext }) {
  const imageLibrary = props.ctx.config.mediaLibraries?.find(
    (library) => library.collection === props.field.options?.collection,
  );
  if (imageLibrary && storesEntryId(props.field, props.ctx.project ?? EMPTY_PROJECT)) {
    return <ImageLibraryReferenceField {...props} library={imageLibrary} />;
  }
  return <FileReferenceField {...props} />;
}

function FileReferenceField(props: { field: Field; path: ValuePath; ctx: FieldContext }) {
  const collection = props.ctx.config.content.find(
    (entry) => entry.type === "collection" && entry.name === props.field.options?.collection,
  );
  const [files, setFiles] = useState<SelectValue[]>([]);
  const { root, groups, project } = props.ctx;
  // List items get a new field object each time; only its options matter here.
  const field = useMemo(
    () => props.field,
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [JSON.stringify(props.field.options)],
  );
  useEffect(() => {
    if (!collection) return;
    let cancelled = false;
    void referenceChoices({ root, project: project ?? EMPTY_PROJECT, groups, collection, field })
      .catch(() => [])
      .then((choices) => {
        if (!cancelled) setFiles(choices);
      });
    return () => {
      cancelled = true;
    };
  }, [root, groups, project, collection, field]);
  const value = asString(controlValue(props.field, props.ctx.value(props.path)));
  const missing = value !== "" && !files.some((f) => f.value === value);

  return (
    <AdaptiveSelect
      size="xs"
      aria-label={typeof props.field.label === "string" ? props.field.label : props.field.name}
      clearable={!props.field.required}
      searchable
      placeholder={collection ? undefined : "Unknown collection"}
      data={missing ? [{ value, label: `${value} (missing)` }, ...files] : files}
      value={value || null}
      onChange={(raw) => props.ctx.edit(props.path, raw === null || raw === "" ? undefined : raw)}
    />
  );
}
