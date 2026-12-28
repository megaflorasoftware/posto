import SwiftUI

/// Imports picked photos into an image library: one page per image with its
/// filename and the library's metadata fields, prefilled from the photo.
struct LibraryImportSheet: View {
    let media: MediaModel
    let request: ImportRequest
    /// What landed, for a picker that imported (the image to pick).
    var onImported: (([ImportedAsset]) -> Void)? = nil
    @Environment(\.dismiss) private var dismiss
    @State private var view: ImportView?
    @State private var forms: [MetadataFormModel] = []
    @State private var filenames: [String] = []
    @State private var page = 0
    @State private var error: String?

    var body: some View {
        NavigationStack {
            Group {
                if let view, !view.drafts.isEmpty {
                    TabView(selection: $page) {
                        ForEach(Array(view.drafts.enumerated()), id: \.offset) { index, draft in
                            draftPage(view: view, draft: draft, index: index)
                                .tag(index)
                                .tabItem { Text("Image \(index + 1)") }
                        }
                    }
                    .pagedTabViewStyle(showsIndex: view.drafts.count > 1)
                } else {
                    ProgressView()
                }
            }
            .navigationTitle(title)
            .inlineNavigationTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    CloseButton {
                        Task { try? await media.engine.run("media.cancelImport") }
                        dismiss()
                    }
                }
                ToolbarItem(placement: .confirmationAction) {
                    AsyncButton {
                        await runImport()
                    } label: {
                        Text(forms.count > 1 ? "Import \(forms.count)" : "Import").bold()
                    }
                    .disabled(!canImport)
                }
            }
            // Once: a long select's options push over the form, and
            // starting the import again would reset the drafts.
            .taskOnce { await start() }
            .errorAlert($error)
        }
    }

    private var title: String {
        guard let view else { return "Import" }
        return "Import into \(view.library)"
    }

    private var canImport: Bool {
        !forms.isEmpty && forms.allSatisfy(\.valid) && filenames.allSatisfy { !$0.trimmingCharacters(in: .whitespaces).isEmpty }
    }

    private func draftPage(view: ImportView, draft: ImportDraftView, index: Int) -> some View {
        ThemedForm {
            Section {
                Thumbnail(path: draft.sourceImagePath, maxPixels: 900)
                    .aspectRatio(4 / 3, contentMode: .fit)
                    .clipShape(.rect(cornerRadius: 10))
                    .listRowInsets(EdgeInsets())
            }
            Section {
                HStack(spacing: 4) {
                    TextField("Filename", text: Binding(
                        get: { filenames.indices.contains(index) ? filenames[index] : "" },
                        set: { next in
                            guard filenames.indices.contains(index) else { return }
                            filenames[index] = next
                            Task { _ = try? await media.engine.call("media.updateDraft", ["index": .number(Double(index)), "filename": .string(next)], as: JSONValue.self) }
                        }
                    ))
                    .placeholderOnly()
                    .noAutocapitalization()
                    .autocorrectionDisabled()
                    Text(".\(draft.extension)").foregroundStyle(.secondary)
                }
                if view.metadataExtensions.count > 1 {
                    Picker("Metadata format", selection: Binding(
                        get: { draft.metadataExtension ?? "" },
                        set: { next in
                            Task {
                                self.view = try? await media.engine.call("media.updateDraft", ["index": .number(Double(index)), "metadataExtension": .string(next)])
                            }
                        }
                    )) {
                        ForEach(view.metadataExtensions, id: \.self) { Text($0).tag($0) }
                    }
                }
            } header: {
                Text("Filename (framework ID)")
            } footer: {
                Text(view.folder.isEmpty ? "Importing at the library root." : "Importing into \(view.folder).")
            }
            if forms.indices.contains(index), let state = forms[index].formState() {
                FieldSections(sink: forms[index], state: state, fields: forms[index].fields)
            }
        }
    }

    private func start() async {
        do {
            let started: ImportView = try await media.engine.call("media.startImport", [
                "tab": .string(request.tab),
                "folder": .string(request.folder),
                "sources": .array(request.sources.map(JSONValue.string)),
            ])
            view = started
            forms = started.drafts.enumerated().map { index, draft in
                MetadataFormModel(engine: media.engine, target: "import:\(index)", fields: started.fields, values: draft.values, errors: draft.errors, dates: draft.dates)
            }
            filenames = started.drafts.map(\.filename)
        } catch {
            self.error = error.localizedDescription
        }
    }

    private func runImport() async {
        do {
            let imported: [ImportedAsset] = try await media.engine.call("media.executeImport")
            await media.load(reload: true)
            dismiss()
            onImported?(imported)
        } catch {
            self.error = error.localizedDescription
            // Drafts that landed were dropped; show what's left.
            if let remaining: ImportView = try? await media.engine.call("media.importView") {
                view = remaining
                forms = remaining.drafts.enumerated().map { index, draft in
                    MetadataFormModel(engine: media.engine, target: "import:\(index)", fields: remaining.fields, values: draft.values, errors: draft.errors, dates: draft.dates)
                }
                filenames = remaining.drafts.map(\.filename)
                page = 0
            }
        }
    }
}

/// Edits one library image: its filename (renaming updates references) and
/// metadata, or deletes it.
struct AssetEditorSheet: View {
    let media: MediaModel
    let item: MediaItem
    @Environment(\.dismiss) private var dismiss
    @State private var asset: AssetEditorView?
    @State private var form: MetadataFormModel?
    @State private var filename = ""
    @State private var confirmingDelete = false
    @State private var question: MediaQuestion?
    @State private var error: String?
    /// The files it's in, once they're found.
    @State private var documents: [TreeFile]?

    var body: some View {
        NavigationStack {
            ThemedForm {
                if let asset {
                    Section {
                        Thumbnail(path: asset.imagePath, url: asset.imagePath == nil ? asset.imageUrl : nil, maxPixels: 900)
                            .aspectRatio(4 / 3, contentMode: .fit)
                            .clipShape(.rect(cornerRadius: 10))
                            .listRowInsets(EdgeInsets())
                    }
                    Section {
                        if asset.filename != nil {
                            TextField("Filename", text: $filename)
                                .placeholderOnly()
                                .noAutocapitalization()
                                .autocorrectionDisabled()
                        } else if let url = asset.imageUrl {
                            LabeledContent("CDN URL") {
                                Text(url).font(.caption).textSelection(.enabled).lineLimit(2)
                            }
                        }
                    } header: {
                        Text(asset.entryId)
                    } footer: {
                        if asset.filename != nil {
                            Text("Renaming updates everything on the site that uses this image.")
                        }
                    }
                    if let form, let state = form.formState() {
                        FieldSections(sink: form, state: state, fields: form.fields)
                    }
                    if let documents, !documents.isEmpty {
                        Section("Used in") {
                            ForEach(documents) { file in
                                Button { open(file) } label: {
                                    Label(file.label, systemImage: "doc.text").frame(maxWidth: .infinity, alignment: .leading).contentShape(.rect)
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                    Section {
                        Button("Delete Image", role: .destructive) { confirmingDelete = true }.foregroundStyle(.red)
                    }
                }
            }
            .overlay { if asset == nil { ProgressView() } }
            .navigationTitle("Edit Image")
            .inlineNavigationTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { CloseButton { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    AsyncButton {
                        await save()
                    } label: {
                        Text("Save").bold()
                    }
                    .disabled(form?.valid != true)
                }
            }
            .confirmationDialog("Delete this image?", isPresented: $confirmingDelete, titleVisibility: .visible) {
                Button("Delete Image", role: .destructive) {
                    Task {
                        do {
                            try await media.engine.run("media.deleteAsset")
                            await media.load(reload: true)
                            dismiss()
                        } catch {
                            self.error = error.localizedDescription
                        }
                    }
                }
            } message: {
                Text("This cannot be undone in Posto.")
            }
            // Once: a long select's options push over the form, and opening
            // the asset again would reset its fields.
            .taskOnce {
                do {
                    let opened: AssetEditorView = try await media.engine.call("media.openAsset", ["tab": .string(media.tab), "id": .string(item.id)])
                    asset = opened
                    filename = opened.filename ?? ""
                    form = MetadataFormModel(engine: media.engine, target: "asset", fields: opened.fields, values: opened.values, errors: opened.errors, dates: opened.dates)
                    if let paths: [String] = try? await media.engine.call("media.assetDocuments") {
                        documents = paths.compactMap { path in media.repo?.files.first { $0.path == path } }
                    }
                } catch {
                    self.error = error.localizedDescription
                }
            }
            .errorAlert($error)
            .mediaQuestion($question) { await save(agreed: $0) }
        }
        // On the stack, not its page, which also disappears under a pushed
        // page: the asset closes when the sheet does.
        .onDisappear { Task { try? await media.engine.run("media.closeAsset") } }
    }

    private func open(_ file: TreeFile) {
        dismiss()
        media.repo?.settingsOpen = false
        media.repo?.selectedKey = file.key
    }

    private func save(agreed: [String] = []) async {
        do {
            question = try await media.engine.call("media.saveAsset", [
                "filename": asset?.filename == nil ? .null : .string(filename), "agreed": .array(agreed.map(JSONValue.string)),
            ], as: MediaQuestion?.self)
            guard question == nil else { return }
            await media.load(reload: true)
            dismiss()
        } catch {
            self.error = error.localizedDescription
        }
    }
}

/// Renames or deletes a static file; renaming rewrites references.
struct PublicFileSheet: View {
    let media: MediaModel
    let item: MediaItem
    @Environment(\.dismiss) private var dismiss
    @State private var filename = ""
    @State private var confirmingDelete = false
    @State private var question: MediaQuestion?
    @State private var error: String?

    var body: some View {
        NavigationStack {
            ThemedForm {
                Section {
                    Group {
                        if item.kind == "image" {
                            Thumbnail(path: item.imagePath, maxPixels: 900)
                        } else {
                            ZStack {
                                Rectangle().fill(.quaternary)
                                Image(systemName: mediaSymbol(for: item.kind, name: item.name)).font(.system(size: 48)).foregroundStyle(.secondary)
                            }
                        }
                    }
                    .aspectRatio(4 / 3, contentMode: .fit)
                    .clipShape(.rect(cornerRadius: 10))
                    .listRowInsets(EdgeInsets())
                }
                Section {
                    TextField("Filename", text: $filename)
                        .placeholderOnly()
                        .noAutocapitalization()
                        .autocorrectionDisabled()
                } footer: {
                    Text("Renaming updates everything on the site that uses this file.")
                }
                Section {
                    Button("Delete File", role: .destructive) { confirmingDelete = true }.foregroundStyle(.red)
                }
            }
            .navigationTitle("Edit \(item.name)")
            .inlineNavigationTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { CloseButton { dismiss() } }
                ToolbarItem(placement: .confirmationAction) {
                    AsyncButton {
                        await rename()
                    } label: {
                        Text("Save").bold()
                    }
                }
            }
            .confirmationDialog("Delete \(item.name)?", isPresented: $confirmingDelete, titleVisibility: .visible) {
                Button("Delete File", role: .destructive) {
                    Task {
                        await media.deletePublic(item)
                        dismiss()
                    }
                }
            }
            .onAppear { filename = item.name }
            .errorAlert($error)
            .mediaQuestion($question) { await rename(agreed: $0) }
        }
        .presentationDetents([.medium, .large])
    }

    private func rename(agreed: [String] = []) async {
        do {
            question = try await media.renamePublic(item, to: filename, agreed: agreed)
            if question == nil { dismiss() }
        } catch {
            self.error = error.localizedDescription
        }
    }
}

/// Picks the folder selected media moves into.
struct MoveSheet: View {
    let media: MediaModel
    @Environment(\.dismiss) private var dismiss
    @State private var targets: [String]?
    @State private var target = ""
    @State private var question: MediaQuestion?

    var body: some View {
        NavigationStack {
            ThemedList { ForEach(targets ?? [], id: \.self) { target in
                Button {
                    self.target = target
                    Task { await move() }
                } label: {
                    Label(target.isEmpty ? "Top level" : target, systemImage: target.isEmpty ? "tray" : "folder")
                        .foregroundStyle(.primary)
                }
                .disabled(target == media.directory)
            } }
            .overlay { if targets == nil { ProgressView() } }
            .navigationTitle("Move To")
            .inlineNavigationTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { CloseButton { dismiss() } }
            }
            .task { targets = await media.moveTargets() }
            .mediaQuestion($question) { await move(agreed: $0) }
        }
        .presentationDetents([.medium, .large])
    }

    private func move(agreed: [String] = []) async {
        question = await media.moveSelection(to: target, agreed: agreed)
        if question == nil { dismiss() }
    }
}
