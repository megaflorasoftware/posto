import SwiftUI

/// A page and everything around it.
struct PageScreen: View {
    let document: DocumentModel
    @State private var model: PageModel
    @Environment(\.pageStyle) private var style

    init(document: DocumentModel) {
        self.document = document
        _model = State(initialValue: PageModel(document: document))
    }

    var body: some View {
        PageView(model: model, style: style)
            .ignoresSafeArea(edges: .vertical)
            .overlay { if !model.isOpen, model.problem == nil { ProgressView() } }
            .overlay(alignment: .bottom) {
                if let slash = model.slash, !slash.isEmpty, model.isEditing {
                    SlashPanel(items: slash) { model.pick($0) }
                        .padding(.bottom, 4)
                        .transition(.move(edge: .bottom).combined(with: .opacity))
                } else if model.finding != nil {
                    FindBar(model: model).padding(.bottom, 8)
                }
            }
            .sheet(item: $model.sheet, onDismiss: model.sheetClosed) { PageSheetView(sheet: $0, model: model) }
            .focusedSceneValue(\.page, model)
            .onChange(of: document.view.revision) { Task { await model.documentChanged() } }
            .onChange(of: document.view.path) { Task { await model.documentChanged() } }
            .onAppear { document.findsInPage = { [model] in model.find("") } }
            .onDisappear { document.findsInPage = nil }
    }
}

extension EnvironmentValues {
    @Entry var pageStyle = PageStyle.standard
}

extension FocusedValues {
    @Entry var page: PageModel?
}

/// The file's fields at a glance. Opens the form that edits them.
struct PageHeader: View {
    let model: PageModel

    private struct Detail: Identifiable {
        let id: String
        let label: String
        let value: String
        let failed: Bool
    }

    private var document: DocumentModel { model.document }
    // It's in the page's scroll view, which has none of the app's surroundings.
    private var palette: Palette { ThemeStore.shared.palette }

    private var details: [Detail] {
        guard let form = document.view.form, form.parseError == nil else { return [] }
        return form.fields.compactMap { field in
            guard field.isShown(in: form.values) else { return nil }
            let failed = form.errors.keys.contains { $0 == field.name || $0.hasPrefix("\(field.name).") }
            guard let value = field.summary(form.values[field.name]) ?? (failed ? "Needs a value" : nil) else { return nil }
            return Detail(id: field.name, label: field.label, value: value, failed: failed)
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            if let notice = model.problem ?? document.view.configError ?? document.view.formUnavailableMessage {
                Label(notice, systemImage: "exclamationmark.triangle.fill")
                    .font(.footnote)
                    .foregroundStyle(palette.warning)
            }
            Button { model.present(.details) } label: {
                VStack(spacing: 0) {
                    row("Filename", document.view.filename.value, failed: false)
                    ForEach(details.prefix(5)) { detail in
                        Divider()
                        row(detail.label, detail.value, failed: detail.failed)
                    }
                    if details.count > 5 {
                        Divider()
                        row("\(details.count - 5) more", "", failed: details.dropFirst(5).contains(where: \.failed))
                    }
                }
                .padding(.horizontal, 14)
                .background(.quaternary.opacity(0.35), in: .rect(cornerRadius: 14, style: .continuous))
                .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Details")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func row(_ label: String, _ value: String, failed: Bool) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 12) {
            Text(label).foregroundStyle(palette.muted)
            Spacer(minLength: 0)
            Text(value).foregroundStyle(failed ? palette.error : palette.text ?? .primary).lineLimit(1)
        }
        .font(.subheadline)
        .frame(minHeight: 38)
    }
}

extension FieldView {
    /// The value on one line, or nothing when there's none.
    func summary(_ value: JSONValue?) -> String? {
        guard let value, !value.isNull else { return nil }
        if value.keptText != nil { return "Kept as it is" }
        if let items = value.arrayValue {
            let names = items.compactMap(\.stringValue)
            if items.isEmpty { return nil }
            return names.count == items.count && names.count <= 4 ? names.joined(separator: ", ") : "\(items.count) items"
        }
        if let on = value.boolValue { return on ? "On" : "Off" }
        if value.objectValue != nil {
            let inside = fields.compactMap { $0.summary(value[$0.name]) }
            return inside.isEmpty ? nil : inside.joined(separator: ", ")
        }
        guard let text = value.stringValue, !text.isEmpty else { return nil }
        if type == "select" { return selectValues.first { $0.value == text }?.label ?? text }
        if type == "image" { return (text as NSString).lastPathComponent }
        return text.replacingOccurrences(of: "\n", with: " ")
    }
}
