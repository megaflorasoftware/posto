import SwiftUI

struct PageSheetView: View {
    let sheet: PageSheet
    let model: PageModel
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        switch sheet {
        case .insert:
            InsertSheet(model: model).presentationDetents([.medium, .large])
        case .link(let href):
            LinkSheet(model: model, href: href).presentationDetents([.height(210)])
        case .media:
            BodyMediaPicker(repo: model.document.repo) { pick in Task { await model.insert(pick) } }
        case .components(let place, let inside):
            ComponentSheet(model: model, place: place, inside: inside).presentationDetents([.medium, .large])
        case .node(let id):
            NodeSheet(model: model, id: id).presentationDetents([.medium, .large])
        case .image(let image):
            ImageSheet(model: model, image: image)
        case .picture(let id, let prop):
            PictureSheet(model: model, id: id, prop: prop)
        case .details:
            DetailsSheet(document: model.document)
        }
    }
}

// MARK: Inserting

/// Everything that can be put in the page, as "/" offers it.
private struct InsertSheet: View {
    let model: PageModel
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""

    var body: some View {
        NavigationStack {
            let items = model.insertables(query)
            ThemedList { ForEach(items) { item in
                Button {
                    dismiss()
                    // Another sheet may follow, once this one is gone.
                    Task { try? await Task.sleep(for: .milliseconds(350)); model.pick(item) }
                } label: { InsertableRow(item: item) }
                    .buttonStyle(.plain)
                    .listRowInsets(.init(top: 0, leading: 16, bottom: 0, trailing: 16))
            } }
            .overlay { if items.isEmpty { ContentUnavailableView.search(text: query) } }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always))
            .navigationTitle("Insert")
            .inlineNavigationTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { CloseButton { dismiss() } } }
        }
    }
}

private struct ComponentSheet: View {
    let model: PageModel
    let place: PagePlace?
    let inside: String?
    @Environment(\.dismiss) private var dismiss
    @State private var query = ""
    @State private var choices: [ComponentChoice] = []

    var body: some View {
        NavigationStack {
            let shown = choices.filter { query.isEmpty || $0.component.name.localizedCaseInsensitiveContains(query) }
            ThemedList { ForEach(shown) { choice in
                Button {
                    dismiss()
                    Task { try? await Task.sleep(for: .milliseconds(350)); model.add(choice.component, at: place) }
                } label: {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(choice.component.name)
                        Text(choice.description).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .contentShape(.rect)
                }
                .buttonStyle(.plain)
            } }
            .overlay {
                if choices.isEmpty {
                    ContentUnavailableView("No components found", systemImage: "square.stack.3d.up.slash")
                } else if shown.isEmpty {
                    ContentUnavailableView.search(text: query)
                }
            }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always))
            .navigationTitle("Add Component")
            .inlineNavigationTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { CloseButton { dismiss() } } }
            .onAppear { choices = model.components(inside: inside) }
        }
    }
}

private struct LinkSheet: View {
    let model: PageModel
    let had: Bool
    @State private var href: String
    @FocusState private var focused: Bool
    @Environment(\.dismiss) private var dismiss

    init(model: PageModel, href: String) {
        self.model = model
        had = !href.isEmpty
        _href = State(initialValue: href)
    }

    var body: some View {
        NavigationStack {
            ThemedForm {
                TextField("https://example.com/", text: $href)
                    .keyboardType(.URL)
                    .textContentType(.URL)
                    .autocorrectionDisabled()
                    .noAutocapitalization()
                    .focused($focused)
                    .submitLabel(.done)
                    .onSubmit { save(href) }
            }
            .navigationTitle("Link")
            .inlineNavigationTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { CloseButton { dismiss() } }
                if had {
                    ToolbarItem(placement: .destructiveAction) { Button("Remove", role: .destructive) { save("") } }
                }
                ToolbarItem(placement: .confirmationAction) { Button("Done") { save(href) } }
            }
            .onAppear { focused = true }
        }
    }

    private func save(_ href: String) {
        model.ask("setLink", ["href": .string(href.trimmingCharacters(in: .whitespaces))])
        dismiss()
    }
}

// MARK: Components

/// The props of a component, or the source that a chip stands for. What's
/// edited is in the page at once, as on desktop.
private struct NodeSheet: View {
    let model: PageModel
    let id: Int
    @Environment(\.dismiss) private var dismiss
    @State private var shown: NodeForm?
    @State private var form: MetadataFormModel?
    @State private var source = ""
    @State private var sent = ""
    @State private var slots: [String] = []

    var body: some View {
        NavigationStack {
            ThemedForm {
                if let shown {
                    if shown.fixed {
                        Section {
                            Text(source)
                                .font(.system(.callout, design: .monospaced))
                                .textSelection(.enabled)
                        }
                    } else if shown.source != nil {
                        Section {
                            TextEditor(text: $source)
                                .font(.system(.callout, design: .monospaced))
                                .frame(minHeight: 160)
                                .autocorrectionDisabled()
                                .noAutocapitalization()
                                .onChange(of: source) { _, next in
                                    guard next != sent else { return }
                                    sent = next
                                    model.ask("setForm", ["id": id.json, "source": .string(next)])
                                }
                        }
                    }
                    if let form, let state = form.formState() {
                        FieldSections(sink: form, state: state, fields: form.fields, document: model.document)
                    }
                    ForEach(slots.indices, id: \.self) { index in
                        Section(shown.slots[index].first.flatMap { $0 } ?? "Children") {
                            TextField("Markdown", text: $slots[index], axis: .vertical)
                                .lineLimit(1...12)
                                .onChange(of: slots[index]) { saveSlots(shown) }
                        }
                    }
                    if let unknown = shown.unknown, shown.source == nil {
                        Section { Text(unknown).font(.footnote).foregroundStyle(.secondary) }
                    }
                }
            }
            .navigationTitle(shown?.name ?? "")
            .inlineNavigationTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Delete", systemImage: "trash", role: .destructive) {
                        dismiss()
                        model.ask("act", ["id": id.json, "act": "delete"])
                    }
                    .tint(.red)
                }
                ToolbarItem(placement: .closeTrailing) { CloseButton("Done") { dismiss() } }
            }
            .taskOnce {
                guard let opened = model.form(id) else { return dismiss() }
                source = opened.source ?? ""
                sent = source
                slots = opened.slots.map { $0.last.flatMap { $0 } ?? "" }
                form = await model.fields(of: opened, id: id)
                shown = opened
            }
        }
    }

    private func saveSlots(_ shown: NodeForm) {
        let pairs = zip(shown.slots, slots).map { slot, text in JSONValue.array([JSONValue(slot.first.flatMap { $0 }), .string(text)]) }
        model.ask("setForm", ["id": id.json, "slots": .array(pairs)])
    }
}

private extension Int {
    var json: JSONValue { .number(Double(self)) }
}

extension PageModel {
    /// The form for a component's props. Every edit goes into the page.
    func fields(of shown: NodeForm, id: Int) async -> MetadataFormModel? {
        guard shown.fields.arrayValue?.isEmpty == false else { return nil }
        struct Opened: Decodable {
            let fields: [FieldView]
            let values: JSONValue
            let errors: [String: String]
            let dates: [String: DateControl]
        }
        let engine = document.engine
        let given: JSONValue = .object([
            "fields": shown.fields, "values": shown.values,
            "placeholders": .object(shown.placeholders.mapValues(JSONValue.string)),
            "readOnly": .array(shown.readOnly.map(JSONValue.string)), "required": .array(shown.required.map(JSONValue.string)),
        ])
        guard let opened: Opened = try? await engine.call("components.form", ["form": given]) else { return nil }
        let form = MetadataFormModel(engine: engine, target: "component", fields: opened.fields, values: opened.values, errors: opened.errors, dates: opened.dates)
        form.onEdit = { [weak self] in
            guard let values: JSONValue = try? await engine.call("components.values") else { return }
            self?.ask("setForm", ["id": .number(Double(id)), "values": values])
        }
        return form
    }
}

/// Picks another picture for a component's prop.
private struct PictureSheet: View {
    let model: PageModel
    let id: Int
    let prop: String
    @Environment(\.dismiss) private var dismiss
    @State private var form: MetadataFormModel?

    var body: some View {
        let path: [PathKey] = [.key(prop)]
        Group {
            if let form, let field = form.fields.first(where: { $0.name == prop }) {
                let value = form.values[prop]?.stringValue ?? ""
                if let library = field.imageLibrary {
                    MediaPickerSheet(repo: model.document.repo, title: library, library: library, imagesOnly: true) { item, _ in
                        if let entry = item.entryId { Task { await form.edit(path, .string(entry)) } }
                    }
                } else {
                    ImageFieldPicker(sink: form, repo: model.document.repo, path: path, value: value, onError: { model.document.renameError = $0 }) { picked in
                        Task { await form.edit(path, picked.map(JSONValue.string)) }
                    }
                }
            } else {
                ProgressView()
            }
        }
        .taskOnce {
            guard let shown = model.form(id), let form = await model.fields(of: shown, id: id) else { return dismiss() }
            self.form = form
        }
    }
}

// MARK: Images

/// The image-library entry a body image shows (`body.imageAsset`).
private struct BodyLibraryAsset: Decodable {
    let library: String
    let asset: LibraryAsset
}

/// A picture in the page: its alt text and source, or another one instead. One
/// from an image library opens that library's editor too.
private struct ImageSheet: View {
    let model: PageModel
    let image: PageImage
    @Environment(\.dismiss) private var dismiss
    @State private var alt: String
    @State private var src: String
    @State private var picked: BodyMediaPick?
    @State private var replacing = false
    @State private var found: BodyLibraryAsset?
    @State private var details: LibraryDetails?

    init(model: PageModel, image: PageImage) {
        self.model = model
        self.image = image
        _alt = State(initialValue: image.alt)
        _src = State(initialValue: image.src)
    }

    var body: some View {
        NavigationStack {
            ThemedForm {
                Section {
                    Button { replacing = true } label: {
                        Thumbnail(path: path?.hasPrefix("http") == true ? nil : path, url: path?.hasPrefix("http") == true ? path : nil, maxPixels: 1200)
                            .frame(maxWidth: .infinity)
                            .frame(height: 230)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Replace image")
                    .listRowInsets(EdgeInsets())
                }
                Section("Alt text") {
                    TextField("Alt text", text: $alt, axis: .vertical).lineLimit(1...4)
                }
                Section("Source") {
                    TextField("Path or URL", text: $src)
                        .font(.system(.callout, design: .monospaced))
                        .autocorrectionDisabled()
                        .noAutocapitalization()
                }
                Section {
                    Button("Replace Image…", systemImage: "photo.on.rectangle") { replacing = true }
                    if let found {
                        Button("Edit in \(found.library)…", systemImage: "photo.stack") { Task { await editInLibrary(found) } }
                    }
                }
            }
            .navigationTitle("Image")
            .inlineNavigationTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { CloseButton { dismiss() } }
                ToolbarItem(placement: .destructiveAction) {
                    Button("Delete", systemImage: "trash", role: .destructive) {
                        dismiss()
                        model.ask("act", ["id": .number(Double(image.id)), "act": "delete"])
                    }
                    .tint(.red)
                }
                ToolbarItem(placement: .confirmationAction) {
                    Button("Save") {
                        model.ask("setImage", ["id": .number(Double(image.id)), "src": .string(src.trimmingCharacters(in: .whitespaces)), "alt": .string(alt)])
                        dismiss()
                    }
                    .disabled(src.trimmingCharacters(in: .whitespaces).isEmpty || src == image.src && alt == image.alt)
                }
            }
            .sheet(isPresented: $replacing) {
                BodyMediaPicker(repo: model.document.repo, title: "Replace Image", imagesOnly: true) { pick in
                    Task {
                        if let url = pick.url {
                            src = url
                        } else if let path = pick.path, let value = await model.document.bodyMediaValue(for: path) {
                            src = value
                        } else { return }
                        picked = pick
                        if alt.isEmpty { alt = pick.defaultAlt }
                    }
                }
            }
            // A rename there rewrites this page.
            .sheet(item: $details, onDismiss: { Task { await model.document.reload(); dismiss() } }) {
                AssetEditorSheet(media: $0.media, item: $0.item)
            }
            .taskOnce {
                if !image.src.isEmpty { found = try? await model.document.engine.call("body.imageAsset", ["src": .string(image.src)]) }
            }
        }
    }

    private var path: String? {
        if let picked { return picked.url ?? picked.path }
        return src == image.src ? image.path : src.hasPrefix("http") ? src : nil
    }

    /// The page's text is saved first, since a rename changes it on disk.
    private func editInLibrary(_ found: BodyLibraryAsset) async {
        await model.document.flush()
        let media = MediaModel(repo: model.document.repo)
        media.selectTabWithoutLoading(found.library)
        let asset = found.asset
        details = LibraryDetails(
            media: media,
            item: MediaItem(id: asset.metadataPath, name: asset.name, imagePath: asset.imagePath, imageUrl: asset.imageUrl, kind: "image", problem: nil)
        )
    }
}

// MARK: Details

/// The file's name and fields.
private struct DetailsSheet: View {
    let document: DocumentModel
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            ThemedForm { FileFields(document: document) }
                .scrollDismissesKeyboard(.interactively)
                .navigationTitle("Details")
                .inlineNavigationTitle()
                .toolbar { ToolbarItem(placement: .closeTrailing) { CloseButton("Done") { dismiss() } } }
                .errorAlert(Binding(get: { document.renameError }, set: { document.renameError = $0 }))
        }
    }
}
