import SwiftUI

/// Chooses the app's theme.
struct ThemesView: View {
    @State private var themes = ThemeStore.shared
    @State private var installing = false
    @State private var error: String?

    var body: some View {
        ThemedForm {
            Section {
                if let side = themes.onlySide, let name = themes.current?.name {
                    Label("\(name) is always \(side.rawValue)", systemImage: side == .dark ? "moon" : "sun.max")
                        .foregroundStyle(.secondary)
                } else {
                    Picker("Appearance", selection: Binding(get: { themes.appearance }, set: { next in run { try await themes.setAppearance(next) } })) {
                        ForEach(ThemeStore.Appearance.allCases) { Text($0.label).tag($0) }
                    }
                    .pickerStyle(.segmented)
                    .listRowInsets(.init(top: 8, leading: 8, bottom: 8, trailing: 8))
                }
            }
            Section {
                ForEach(themes.list) { theme in
                    Button { run { try await themes.choose(theme.id) } } label: { ThemeRow(theme: theme, isOn: theme.id == themes.chosen) }
                        .buttonStyle(.plain)
                        .swipeActions {
                            if theme.installed {
                                Button("Delete", systemImage: "trash", role: .destructive) { run { try await themes.remove(theme.id) } }
                            }
                        }
                        .contextMenu {
                            if let repository = theme.repository {
                                NavigationLink { ThemeCredits(theme: theme, repository: repository) } label: { Label("Credits", systemImage: "info.circle") }
                            }
                            if theme.installed {
                                Button("Delete", systemImage: "trash", role: .destructive) { run { try await themes.remove(theme.id) } }
                            }
                        }
                }
            }
            Section {
                Button("Install Theme…", systemImage: "arrow.down.circle") { installing = true }.foregroundStyle(.tint)
            }
        }
        .navigationTitle("Themes")
        .inlineNavigationTitle()
        .sheet(isPresented: $installing) { InstallThemeView().modifier(ThemedRoot()) }
        .errorAlert($error)
    }

    private func run(_ change: @escaping () async throws -> Void) {
        Task {
            do { try await change() } catch { self.error = error.localizedDescription }
        }
    }
}

/// What a row in the settings says.
struct ThemesLink: View {
    @State private var themes = ThemeStore.shared

    var body: some View {
        NavigationLink { ThemesView() } label: {
            LabeledContent { Text(themes.current?.name ?? "") } label: { Label("Theme", systemImage: "paintpalette") }
        }
    }
}

private struct ThemeRow: View {
    let theme: ThemeEntry
    let isOn: Bool
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        HStack(spacing: 14) {
            swatch
            VStack(alignment: .leading, spacing: 1) {
                Text(theme.name)
                if !theme.author.isEmpty { Text(theme.author).font(.caption).foregroundStyle(.secondary) }
            }
            Spacer(minLength: 0)
            if isOn { Image(systemName: "checkmark").fontWeight(.semibold).foregroundStyle(.tint) }
        }
        .padding(.vertical, 2)
        .contentShape(.rect)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isOn ? [.isButton, .isSelected] : .isButton)
    }

    @ViewBuilder
    private var swatch: some View {
        if let colors = (scheme == .dark ? theme.dark ?? theme.light : theme.light ?? theme.dark) {
            HStack(spacing: 0) {
                color(colors.around).frame(width: 13)
                ZStack {
                    color(colors.page)
                    VStack(alignment: .leading, spacing: 4) {
                        Capsule().fill(color(colors.accent)).frame(width: 17, height: 4)
                        Capsule().fill(color(colors.text)).frame(width: 23, height: 3)
                        Capsule().fill(color(colors.text).opacity(0.6)).frame(width: 19, height: 3)
                    }
                }
            }
            .frame(width: 50, height: 36)
            .clipShape(.rect(cornerRadius: 8, style: .continuous))
            .overlay { RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(.primary.opacity(0.12)) }
            .accessibilityHidden(true)
        }
    }

    private func color(_ css: String) -> Color { Color(uiColor: UIColor(css: css)) }
}

/// Searches Obsidian's community themes, or takes a GitHub repository.
private struct InstallThemeView: View {
    @Environment(\.dismiss) private var dismiss
    @State private var themes = ThemeStore.shared
    @State private var query = ""
    @State private var found: [FoundTheme]?
    @State private var problem: String?
    @State private var error: String?
    @State private var installing: String?

    var body: some View {
        NavigationStack {
            ThemedList {
                ForEach(found ?? []) { theme in
                    HStack(spacing: 12) {
                        ThemePicture(url: theme.screenshot)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(theme.name).lineLimit(1)
                            HStack(spacing: 6) {
                                Text(theme.author).lineLimit(1)
                                if theme.light { Image(systemName: "sun.max").accessibilityLabel("Light") }
                                if theme.dark { Image(systemName: "moon").accessibilityLabel("Dark") }
                            }
                            .font(.caption)
                            .foregroundStyle(.secondary)
                            if let downloads = theme.downloads {
                                Text("\(downloads) downloads").font(.caption).foregroundStyle(.secondary)
                            }
                        }
                        Spacer(minLength: 0)
                        if installing == theme.repo {
                            ProgressView().frame(width: 70)
                        } else {
                            Button(theme.included ? "Included" : theme.installed ? "Update" : "Install") { install(theme) }
                                .buttonStyle(.bordered)
                                .buttonBorderShape(.capsule)
                                .font(.subheadline.weight(.medium))
                                .disabled(theme.included || installing != nil)
                                .accessibilityLabel("Install \(theme.name)")
                        }
                    }
                }
            }
            .overlay {
                if let problem {
                    ContentUnavailableView {
                        Label("Couldn't list themes", systemImage: "wifi.slash")
                    } description: { Text(problem) } actions: {
                        Button("Try Again") { Task { await search() } }
                    }
                } else if found == nil {
                    ProgressView()
                } else if found?.isEmpty == true {
                    ContentUnavailableView.search(text: query)
                }
            }
            .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .always), prompt: "Name or GitHub repository")
            .autocorrectionDisabled()
            .noAutocapitalization()
            .navigationTitle("Install Theme")
            .inlineNavigationTitle()
            .toolbar { ToolbarItem(placement: .cancellationAction) { CloseButton { dismiss() } } }
            .task(id: query) {
                if found != nil { try? await Task.sleep(for: .milliseconds(150)) }
                if !Task.isCancelled { await search() }
            }
            .errorAlert($error)
        }
    }

    private func search() async {
        problem = nil
        do {
            let next: [FoundTheme] = try await themes.call("search_themes", ["query": .string(query)])
            if !Task.isCancelled { found = next }
        } catch {
            problem = error.localizedDescription
        }
    }

    private func install(_ theme: FoundTheme) {
        installing = theme.repo
        Task {
            do {
                try await themes.install(theme.repo)
                dismiss()
            } catch {
                self.error = "Could not install \(theme.name). \(error.localizedDescription)"
            }
            installing = nil
        }
    }
}

private struct ThemePicture: View {
    let url: String?
    @State private var path: String?

    var body: some View {
        Thumbnail(path: path, maxPixels: 280, placeholder: "paintpalette")
            .frame(width: 84, height: 54)
            .clipShape(.rect(cornerRadius: 8, style: .continuous))
            .task(id: url) {
                if let url { path = try? await ThemeStore.shared.call("theme_picture", ["url": .string(url)]) }
            }
    }
}

/// Whose a theme is, and what one may do with it.
private struct ThemeCredits: View {
    let theme: ThemeEntry
    let repository: String
    @State private var license: [String]?
    @State private var problem: String?

    var body: some View {
        ThemedForm {
            Section {
                LabeledContent("Author", value: theme.author)
                if let url = URL(string: "https://github.com/\(repository)") { Link("github.com/\(repository)", destination: url) }
            }
            Section("License") {
                if let problem {
                    Text(problem).foregroundStyle(.secondary)
                } else if let license {
                    if license.isEmpty { Text("No license file found.").foregroundStyle(.secondary) }
                    ForEach(license, id: \.self) { Text($0).font(.footnote).foregroundStyle(.secondary) }
                } else {
                    ProgressView()
                }
            }
        }
        .navigationTitle(theme.name)
        .inlineNavigationTitle()
        .task {
            do { license = try await ThemeStore.shared.call("theme_license", ["id": .string(theme.id)]) } catch { problem = error.localizedDescription }
        }
    }
}
