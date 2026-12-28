import SwiftUI

/// The open file: a page with its body and details, a form for files that have
/// only fields, or the raw file in developer mode.
struct EditorView: View {
    @Bindable var document: DocumentModel
    @State private var confirmingDelete = false
    @State private var deletion: EntryDeletion?
    @State private var siteSheet: SiteSheet?

    var body: some View {
        let view = document.view
        Group {
            if view.tab == "raw" {
                RawTextView(text: document.rawText, onChange: document.rawChanged) { document.isEditingRaw = $0 }
                    .ignoresSafeArea(.container, edges: .bottom)
            } else if view.body?.isMarkdown == true, view.form?.parseError == nil {
                PageScreen(document: document).id(view.session)
            } else {
                ThemedForm { FileFields(document: document) }
                    .scrollDismissesKeyboard(.interactively)
            }
        }
        .editorTitle(view.name, saveState: view.saveState)
        .inlineNavigationTitle()
        .toolbar {
            ToolbarItem(placement: .barTrailing) {
                SiteMenu(document: document, endEditing: endEditingBeforeSheet) { siteSheet = $0 }
            }
        }
        .toolbar {
            ToolbarItemGroup(placement: .secondaryAction) {
                if let find = document.findsInPage {
                    Button("Find in Page", systemImage: "magnifyingglass", action: find)
                }
                if view.tabs.contains("content") && view.tabs.contains("raw") {
                    Button {
                        Task { await document.setTab(view.tab == "raw" ? "content" : "raw") }
                    } label: {
                        Label(
                            view.tab == "raw" ? "Show Visual Editor" : "Show Raw File",
                            systemImage: view.tab == "raw" ? "doc.richtext" : "chevron.left.forwardslash.chevron.right"
                        )
                    }
                }
                Button(role: .destructive) {
                    Task {
                        deletion = await document.repo.deletion(of: document.key)
                        confirmingDelete = deletion != nil
                    }
                } label: {
                    Label("Delete \(view.name)", systemImage: "trash")
                }
            }
        }
        .deletionDialog(isPresented: $confirmingDelete, deletion, title: "Delete \(view.name)?") { deletion in
            Button("Delete File", role: .destructive) {
                Task { await document.repo.deleteFile(document.key, deletion) }
            }
        } message: {
            Text("This file will be permanently deleted.")
        }
        .sheet(item: $siteSheet) { SiteSheetView(sheet: $0, repo: document.repo) }
        .onDisappear { Task { await document.flush() } }
        .errorAlert($document.renameError)
    }
}

/// The file's name and fields, as sections of a form.
struct FileFields: View {
    let document: DocumentModel

    var body: some View {
        let view = document.view
        if let configError = view.configError {
            Section {
                NoticeRow(message: configError, systemImage: "exclamationmark.triangle.fill", tint: .orange)
            }
        }
        if let form = view.form {
            if let message = view.formUnavailableMessage {
                Section {
                    NoticeRow(message: message, systemImage: "exclamationmark.triangle.fill", tint: .orange)
                }
            } else if form.missing == true {
                Section {
                    NoticeRow(message: "This entry no longer exists in its data file.", systemImage: "questionmark.folder", tint: .orange)
                }
            } else {
                if let readOnly = form.readOnly {
                    Section {
                        NoticeRow(message: readOnly, systemImage: "lock", tint: .secondary)
                    }
                    Section { FilenameRow(document: document) }
                }
                FieldSections(
                    sink: document,
                    state: form,
                    fields: form.fields,
                    document: document,
                    header: form.readOnly == nil ? AnyView(FilenameRow(document: document)) : nil
                )
                .disabled(form.readOnly != nil)
            }
        } else {
            Section { FilenameRow(document: document) }
        }
    }
}

/// The whole file as text.
struct RawTextView: UIViewRepresentable {
    let text: String
    let onChange: (String) -> Void
    /// Someone goes into the text, or leaves it.
    let onEditing: (Bool) -> Void
    @Environment(\.pageStyle) private var style

    func makeCoordinator() -> Coordinator { Coordinator() }

    func makeUIView(context: Context) -> UITextView {
        let view = UITextView()
        view.font = UIFontMetrics(forTextStyle: .callout).scaledFont(for: .monospacedSystemFont(ofSize: 15, weight: .regular))
        view.adjustsFontForContentSizeCategory = true
        view.alwaysBounceVertical = true
        view.keyboardDismissMode = .interactive
        view.autocorrectionType = .no
        view.autocapitalizationType = .none
        view.smartQuotesType = .no
        view.smartDashesType = .no
        view.smartInsertDeleteType = .no
        view.isFindInteractionEnabled = true
        view.textContainerInset = .init(top: 12, left: 14, bottom: 40, right: 14)
        view.delegate = context.coordinator
        view.text = text
        return view
    }

    func updateUIView(_ view: UITextView, context: Context) {
        context.coordinator.onChange = onChange
        context.coordinator.onEditing = onEditing
        view.backgroundColor = style.background
        view.textColor = style.body.color
        guard view.text != text, view.markedTextRange == nil else { return }
        let selection = view.selectedRange
        view.text = text
        let length = (text as NSString).length
        view.selectedRange = NSRange(location: min(selection.location, length), length: 0)
    }

    static func dismantleUIView(_ view: UITextView, coordinator: Coordinator) {
        coordinator.onEditing(false)
    }

    final class Coordinator: NSObject, UITextViewDelegate {
        var onChange: (String) -> Void = { _ in }
        var onEditing: (Bool) -> Void = { _ in }
        func textViewDidBeginEditing(_ view: UITextView) { onEditing(true) }
        func textViewDidEndEditing(_ view: UITextView) { onEditing(false) }
        func textViewDidChange(_ view: UITextView) { onChange(view.text) }
    }
}

/// The filename as the first form row; read-only when a template controls
/// it, with a regenerate button for manual templates.
struct FilenameRow: View {
    let document: DocumentModel
    @State private var draft = ""
    @FocusState private var focused: Bool
    @State private var editingTemplate = false

    var body: some View {
        let filename = document.view.filename
        LabeledField(label: "Filename") {
            HStack {
                if filename.readOnly {
                    Text(filename.value)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                } else {
                    TextField("Filename", text: $draft)
                        .placeholderOnly()
                        .noAutocapitalization()
                        .autocorrectionDisabled()
                        .focused($focused)
                        .submitLabel(.done)
                        .onSubmit(commit)
                        .onChange(of: focused) { _, isFocused in if !isFocused { commit() } }
                }
                if filename.refreshTemplate != nil {
                    Button {
                        Task { await document.refreshFilename() }
                    } label: {
                        Image(systemName: "arrow.clockwise")
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("Regenerate filename from template")
                }
            }
        }
        .onAppear { draft = filename.value }
        .onChange(of: filename.value) { _, next in if !focused { draft = next } }
        .contextMenu {
            if document.repo.app.developerMode, !document.view.isData, document.view.collectionLabel != nil {
                Button {
                    endEditingBeforeSheet()
                    editingTemplate = true
                } label: {
                    Label("Filename Template…", systemImage: "wand.and.stars")
                }
            }
        }
        .sheet(isPresented: $editingTemplate) {
            Group {
                FieldTemplateSheet(
                    document: document,
                    fieldName: "filename",
                    label: "Filename",
                    current: filename.template.map { FieldTemplate(template: $0, controlled: filename.controlled, rows: nil) }
                )
            }
            .macSheetSizing()
        }
    }

    private func commit() {
        let next = draft.trimmingCharacters(in: .whitespaces)
        let current = document.view.filename.value
        guard next != current else { return }
        guard !next.isEmpty, !next.contains("/"), next != ".", next != ".." else {
            draft = current
            return
        }
        Task {
            await document.rename(to: next)
            if document.renameError != nil { draft = document.view.filename.value }
        }
    }
}
