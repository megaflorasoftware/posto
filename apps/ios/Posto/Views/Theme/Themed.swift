import SwiftUI

extension EnvironmentValues {
    @Entry var palette = Palette.system
}

/// The theme around the whole app: its colors, and the page's look.
struct ThemedRoot: ViewModifier {
    @State private var themes = ThemeStore.shared
    @Environment(\.colorScheme) private var scheme
    @Environment(\.dynamicTypeSize) private var size

    func body(content: Content) -> some View {
        let palette = themes.palette
        content
            .environment(\.palette, palette)
            .environment(\.pageStyle, PageStyle.of(themes.style, dark: scheme == .dark, id: "\(themes.chosen)-\(themes.version)-\(size)"))
            .tint(palette.isSystem ? nil : palette.accent)
            .task {
                await themes.load()
            }
            .onAppear { themes.applyAppearance() }
    }
}

/// A form in the theme's colors. Every form in the app is one of these, and
/// every list a `ThemedList`.
struct ThemedForm<Content: View>: View {
    @ViewBuilder let content: () -> Content

    var body: some View {
        Form { ThemedRows(content: content) }.modifier(ThemedBackground())
    }
}

struct ThemedList<Selection: Hashable, Content: View>: View {
    private let selection: Binding<Selection?>?
    private let content: () -> Content

    init(selection: Binding<Selection?>?, @ViewBuilder content: @escaping () -> Content) {
        self.selection = selection
        self.content = content
    }

    var body: some View {
        List(selection: selection) { ThemedRows(content: content) }.modifier(ThemedBackground())
    }
}

extension ThemedList where Selection == Never {
    init(@ViewBuilder content: @escaping () -> Content) {
        selection = nil
        self.content = content
    }
}

private struct ThemedRows<Content: View>: View {
    let content: () -> Content
    @Environment(\.palette) private var palette

    var body: some View {
        if let surface = palette.surface, let text = palette.text {
            Group(content: content)
                .listRowBackground(surface)
                .listRowSeparatorTint(palette.border)
                .foregroundStyle(text)
        } else {
            content()
        }
    }
}

struct ThemedBackground: ViewModifier {
    @Environment(\.palette) private var palette

    func body(content: Content) -> some View {
        content
            .scrollContentBackground(palette.isSystem ? .automatic : .hidden)
            .background { if let around = palette.around { around.ignoresSafeArea() } }
    }
}
