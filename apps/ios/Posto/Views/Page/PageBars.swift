import SwiftUI
import UIKit

/// The bar over the keyboard.
final class PageBarHost: UIInputView {
    private let host: UIHostingController<PageBar>

    init(model: PageModel) {
        host = UIHostingController(rootView: PageBar(model: model))
        super.init(frame: CGRect(x: 0, y: 0, width: 390, height: 60), inputViewStyle: .default)
        allowsSelfSizing = true
        backgroundColor = .clear
        host.view.backgroundColor = .clear
        host.safeAreaRegions = []
        host.view.translatesAutoresizingMaskIntoConstraints = false
        addSubview(host.view)
        NSLayoutConstraint.activate([
            host.view.topAnchor.constraint(equalTo: topAnchor),
            host.view.bottomAnchor.constraint(equalTo: bottomAnchor),
            host.view.leadingAnchor.constraint(equalTo: leadingAnchor),
            host.view.trailingAnchor.constraint(equalTo: trailingAnchor),
            heightAnchor.constraint(equalToConstant: 60),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }
}

struct PageBar: View {
    let model: PageModel

    private var format: PageFormatting { model.formatting }

    var body: some View {
        HStack(spacing: 8) {
            HStack(spacing: 0) {
                button("Insert", "plus") { model.present(.insert) }
                kinds
                ScrollView(.horizontal) {
                    HStack(spacing: 0) {
                        button("Bold", "bold", on: format.bold) { model.press("Mod-b") }
                        button("Italic", "italic", on: format.italic) { model.press("Mod-i") }
                        button("Link", "link", on: format.link) { model.editLink() }
                        button("Bullet List", "list.bullet", on: format.bulletList) { model.run("toggleBulletList") }
                        button("Ordered List", "list.number", on: format.orderedList) { model.run("toggleOrderedList") }
                        if format.bulletList || format.orderedList {
                            button("Outdent", "decrease.indent") { model.run("liftListItem") }
                            button("Indent", "increase.indent") { model.run("sinkListItem") }
                        }
                        button("Code", "chevron.left.forwardslash.chevron.right", on: format.code) { model.press("Mod-e") }
                        button("Strikethrough", "strikethrough", on: format.strike) { model.run("toggleStrike") }
                        button("Undo", "arrow.uturn.backward") { model.press("Mod-z") }.disabled(!model.canUndo)
                        button("Redo", "arrow.uturn.forward") { model.press("Mod-Shift-z") }.disabled(!model.canRedo)
                    }
                }
                .scrollIndicators(.hidden)
                .mask { RoundedRectangle(cornerRadius: 20) }
            }
            .padding(.horizontal, 4)
            .glassPanel(cornerRadius: 22, interactive: true)
            button("Hide Keyboard", "keyboard.chevron.compact.down") { _ = model.canvas?.resignFirstResponder() }
                .glassPanel(cornerRadius: 22, interactive: true)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        // In a window of the keyboard's, which has none of the app's surroundings.
        .tint(ThemeStore.shared.palette.accent)
    }

    private var kinds: some View {
        Menu {
            kind("Text", "paragraphsign", on: format.paragraph && !format.blockquote) { model.run("setParagraph") }
            ForEach(1..<5) { level in
                kind("Heading \(level)", "textformat.size", on: format.heading == level) {
                    model.run("toggleHeading", [.object(["level": .number(Double(level))])])
                }
            }
            kind("Quote", "text.quote", on: format.blockquote) { model.run("toggleBlockquote") }
            kind("Code Block", "curlybraces", on: format.codeBlock) { model.run("toggleCodeBlock") }
        } label: {
            Image(systemName: "textformat")
                .font(.system(size: 17, weight: .medium))
                .frame(width: 42, height: 44)
                .contentShape(.rect)
        }
        .tint(.primary)
        .menuOrder(.fixed)
        .accessibilityLabel("Text Style")
    }

    private func kind(_ title: String, _ symbol: String, on: Bool, action: @escaping () -> Void) -> some View {
        Toggle(isOn: Binding(get: { on }, set: { _ in action() })) { Label(title, systemImage: symbol) }
    }

    private func button(_ title: String, _ symbol: String, on: Bool = false, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: 17, weight: .medium))
                .foregroundStyle(on ? AnyShapeStyle(.tint) : AnyShapeStyle(.primary))
                .frame(width: 42, height: 44)
                .background {
                    if on { RoundedRectangle(cornerRadius: 12, style: .continuous).fill(.tint.opacity(0.16)).padding(.vertical, 5).padding(.horizontal, 2) }
                }
                .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// What "/" offers, over the keyboard.
struct SlashPanel: View {
    let items: [Insertable]
    let pick: (Insertable) -> Void

    var body: some View {
        ScrollView {
            LazyVStack(spacing: 0) {
                ForEach(items) { item in
                    Button { pick(item) } label: {
                        InsertableRow(item: item)
                            .padding(.horizontal, 14)
                            // The one that Return takes.
                            .background(item == items.first ? AnyShapeStyle(.quaternary.opacity(0.5)) : AnyShapeStyle(.clear))
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(.vertical, 6)
        }
        .frame(height: min(CGFloat(items.count) * 44 + 12, 232))
        .background(.thickMaterial, in: .rect(cornerRadius: 22, style: .continuous))
        .clipShape(.rect(cornerRadius: 22, style: .continuous))
        .shadow(color: .black.opacity(0.18), radius: 16, y: 4)
        .padding(.horizontal, 12)
        .accessibilityLabel("Insert")
    }
}

struct InsertableRow: View {
    let item: Insertable

    var body: some View {
        HStack(spacing: 12) {
            Group {
                if let level = item.headingLevel {
                    Text("H\(level)").font(.callout.weight(.semibold))
                } else {
                    Image(systemName: item.symbol)
                }
            }
            .foregroundStyle(.secondary)
            .frame(width: 26)
            Text(item.label)
            Spacer(minLength: 0)
        }
        .frame(height: 44)
        .contentShape(.rect)
    }
}

struct FindBar: View {
    @Bindable var model: PageModel
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
            TextField("Find in page", text: Binding(get: { model.finding ?? "" }, set: { model.find($0) }))
                .focused($focused)
                .submitLabel(.next)
                .autocorrectionDisabled()
                .noAutocapitalization()
                .onSubmit {
                    model.findNext(1)
                    focused = true
                }
            if model.finding?.isEmpty == false {
                Text(model.matches.isEmpty ? "None" : "\(model.match + 1) of \(model.matches.count)")
                    .font(.footnote.monospacedDigit())
                    .foregroundStyle(.secondary)
            }
            Button("Previous", systemImage: "chevron.up") { model.findNext(-1) }.disabled(model.matches.isEmpty)
            Button("Next", systemImage: "chevron.down") { model.findNext(1) }.disabled(model.matches.isEmpty)
            Button("Done", systemImage: "xmark") { model.stopFinding() }
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.borderless)
        .padding(.horizontal, 14)
        .frame(height: 48)
        .glassPanel(cornerRadius: 24, interactive: true)
        .padding(.horizontal, 12)
        .onAppear { focused = true }
    }
}
