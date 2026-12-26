import { useEffect, useMemo, useState, type ReactNode } from "react";
import { ActionIcon, Alert, TextInput } from "@mantine/core";
import { Code2, Maximize2, RefreshCw, X } from "lucide-react";
import type { RunChange } from "../fileChanges";
import type { FileEntry, FileGroup } from "@posto/ipc";
import { dataDocumentFormat } from "@posto/core/project/dataDocument";
import type { Collection } from "@posto/core/site/config";
import type { KnownEntry } from "@posto/core/project/project";
import { FormEditor } from "./FormEditor";
import { DataFormEditor } from "./DataFormEditor";
import type { FieldContext } from "./FieldEditor";
import { entryFilename, filenameRules } from "../entryNames";
import type { SaveState } from "../hooks/useCurrentFile";
import { FieldTemplateActions } from "./FieldTemplateActions";
import type { LoadedProject } from "../project";
import { editorTabsForFile, resolveEditorTab, type EditorTab } from "../editorTabs";

export {
  defaultEditorTabForFile,
  editorTabsForFile,
  resolveEditorTab,
  type EditorTab,
} from "../editorTabs";

/** The editor pane's content: file header with save state, and the
 * continuous fields/body editor or the developer-only raw textarea. */
export function EditorPane(props: {
  root: string;
  filePath: string | null;
  /** The folder that is all of the open entry. */
  folder?: string | null;
  /** Which opening of a file this is: another after every other file, and the
   * same after a rename. */
  session?: number;
  fileContent: string;
  saveState: SaveState;
  entry: Collection | null;
  dataEntry?: FileEntry["dataEntry"];
  /** Where that is in `fileContent`, and why it can't be found any more. */
  knownEntry?: KnownEntry | null;
  missingEntry?: string | null;
  project: LoadedProject;
  componentSchemaVersion?: number;
  groups: FileGroup[];
  editorTab: EditorTab;
  onTabChange: (tab: EditorTab) => void;
  onEdit: (content: string) => void;
  onFormEdit: (content: string, valid: boolean) => void;
  onRenameFile: (filename: string) => Promise<boolean>;
  onRefreshFilename: (template: string) => void;
  onPostoSaved: () => void;
  onReferenceCreated?: FieldContext["onReferenceCreated"];
  onMediaChange?: RunChange;
  onMediaChanged?: (options?: { silent?: boolean }) => void;
  /** Reveals controls that write repository-level Posto configuration. */
  developerMode?: boolean;
  /** Whether the form only shows some value, which the raw file can change. */
  needsRaw?: boolean;
  onNeedsRaw?: (needs: boolean) => void;
  /** Opens the desktop editor in its distraction-free workspace. */
  onFullscreen?: () => void;
  /** Closes the open file, rendered after the fullscreen button. */
  onClose?: () => void;
  /** Control rendered before the filename, used by the fullscreen header. */
  headerLeading?: ReactNode;
  /** Control rendered after the editor actions, used by the fullscreen header. */
  headerTrailing?: ReactNode;
  hideHeader?: boolean;
  filenamePlacement?: "header" | "fields";
}) {
  const { filePath, fileContent, entry, editorTab, dataEntry } = props;
  const developerMode = props.developerMode === true;

  const fileName = filePath
    ? entryFilename({ path: filePath, folder: props.folder, dataEntry })
    : "";
  const filename = filenameRules(entry, dataEntry, fileName);
  const [filenameDraft, setFilenameDraft] = useState(fileName);
  useEffect(() => setFilenameDraft(fileName), [fileName]);

  async function commitFilename() {
    const next = filenameDraft.trim();
    if (next === fileName) return;
    if (next === "" || next.includes("/") || next === "." || next === "..") {
      setFilenameDraft(fileName);
      return;
    }
    if (!(await props.onRenameFile(next))) setFilenameDraft(fileName);
  }

  const tabs = useMemo(
    () =>
      editorTabsForFile({
        filePath,
        fileContent,
        entry,
        dataEntry,
        developerMode,
        needsRaw: props.needsRaw,
      }),
    [filePath, fileContent, entry, dataEntry, developerMode, props.needsRaw],
  );
  const activeTab = resolveEditorTab(tabs, editorTab);
  const showForm = activeTab !== "raw";
  const dataFormat = filePath
    ? (props.knownEntry?.entry.format ?? dataDocumentFormat(filePath))
    : null;
  const fullscreenAction = props.onFullscreen ? (
    <ActionIcon
      size={26}
      variant="default"
      title="Open fullscreen editor"
      aria-label="Open fullscreen editor"
      onClick={props.onFullscreen}
    >
      <Maximize2 size={13} />
    </ActionIcon>
  ) : null;
  const closeAction = props.onClose ? (
    <ActionIcon
      size={26}
      variant="default"
      title="Close editor"
      aria-label="Close editor"
      onClick={props.onClose}
    >
      <X size={13} />
    </ActionIcon>
  ) : null;

  if (!filePath) {
    return (
      <>
        {!props.hideHeader && (
          <div className="pane-header" data-tauri-drag-region>
            {props.headerLeading}
            <span className="pane-title">Editor</span>
            <div className="pane-header-actions">
              {fullscreenAction}
              {props.headerTrailing}
            </div>
          </div>
        )}
        <div className="pane-placeholder">Select a file to edit</div>
      </>
    );
  }

  const rawEditor = (
    <textarea
      className="editor"
      aria-label="File content"
      spellCheck={false}
      value={fileContent}
      onChange={(e) => props.onEdit(e.currentTarget.value)}
    />
  );

  // Edits that aren't in the file yet stay when it's renamed. Images beside it
  // are found through its folder.
  const documentKey = `${props.session ?? ""}:${filePath.slice(0, filePath.lastIndexOf("/"))}`;
  const filenameInput = (
    <TextInput
      className="pane-filename-input"
      size="xs"
      aria-label="Filename"
      value={filenameDraft}
      readOnly={filename.readOnly}
      rightSection={
        filename.regenerate !== null ? (
          <ActionIcon
            variant="subtle"
            color="gray"
            size="sm"
            title="Regenerate Filename from its template"
            aria-label="Regenerate Filename from its template"
            onClick={() => props.onRefreshFilename(filename.regenerate!)}
          >
            <RefreshCw size={15} />
          </ActionIcon>
        ) : undefined
      }
      rightSectionPointerEvents="all"
      onChange={(event) => setFilenameDraft(event.currentTarget.value)}
      onBlur={() => void commitFilename()}
      onKeyDown={(event) => {
        if (event.key === "Enter") event.currentTarget.blur();
        if (event.key === "Escape") {
          setFilenameDraft(fileName);
          event.currentTarget.blur();
        }
      }}
    />
  );
  const filenameActions =
    developerMode && entry?.type === "collection" && !dataEntry ? (
      <FieldTemplateActions
        root={props.root}
        collection={entry}
        fieldName="filename"
        label="Filename"
        schema={filename.schema}
        onPostoSaved={props.onPostoSaved}
        onGenerate={props.onRefreshFilename}
      />
    ) : null;
  const filenameField = (
    <div className="form-field pane-filename-field">
      <div className="field-label-row">
        <span className="field-label">Filename</span>
        {filenameActions}
      </div>
      {filenameInput}
    </div>
  );
  return (
    <>
      {!props.hideHeader && (props.filenamePlacement ?? "header") === "header" && (
        <div className="pane-header" data-tauri-drag-region>
          {props.headerLeading}
          <div className="pane-filename-header-control">
            {filename.readOnly ? (
              <div className="pane-filename-text">{fileName}</div>
            ) : (
              filenameInput
            )}
            {filenameActions}
          </div>
          <div className="pane-header-actions">
            {developerMode && showForm && (
              <ActionIcon
                size={26}
                variant="default"
                title="Show raw file"
                aria-label="Show raw file"
                onClick={() => props.onTabChange("raw")}
              >
                <Code2 size={13} />
              </ActionIcon>
            )}
            {developerMode && !showForm && tabs.includes("content") && (
              <ActionIcon
                size={26}
                variant="default"
                title="Show visual editor"
                aria-label="Show visual editor"
                onClick={() => props.onTabChange("content")}
              >
                <Code2 size={13} />
              </ActionIcon>
            )}
            {fullscreenAction}
            {closeAction}
            {props.headerTrailing}
          </div>
        </div>
      )}
      {props.project.error && (
        <Alert color="yellow" className="config-error">
          {`Schema configuration issue${props.project.hasDerived ? " (using the last available schemas)" : ""} — ${props.project.error}`}
        </Alert>
      )}
      <div className="pane-content">
        {!showForm ? (
          rawEditor
        ) : dataFormat && entry ? (
          <DataFormEditor
            key={documentKey}
            path={filePath}
            content={fileContent}
            entry={entry}
            dataEntry={props.knownEntry ?? null}
            format={dataFormat}
            missing={props.missingEntry ?? null}
            config={props.project.config}
            root={props.root}
            groups={props.groups}
            project={props.project}
            fieldsHeader={
              (props.filenamePlacement ?? "header") === "fields" ? filenameField : undefined
            }
            onChange={props.onFormEdit}
            onNeedsRaw={props.onNeedsRaw}
            onPostoSaved={developerMode ? props.onPostoSaved : undefined}
            onReferenceCreated={props.onReferenceCreated}
          />
        ) : (
          // One FormEditor owns fields and body so edits round-trip through
          // the same parsed document.
          <FormEditor
            key={documentKey}
            path={filePath}
            content={fileContent}
            entry={entry}
            config={props.project.config}
            root={props.root}
            groups={props.groups}
            project={props.project}
            componentSchemaVersion={props.componentSchemaVersion}
            fieldsHeader={
              (props.filenamePlacement ?? "header") === "fields" ? filenameField : undefined
            }
            onChange={props.onFormEdit}
            onNeedsRaw={props.onNeedsRaw}
            onPostoSaved={developerMode ? props.onPostoSaved : undefined}
            onReferenceCreated={props.onReferenceCreated}
            onMediaChange={props.onMediaChange}
            onMediaChanged={props.onMediaChanged}
          />
        )}
      </div>
    </>
  );
}
