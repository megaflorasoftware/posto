import CoreText
import SwiftUI
import UIKit

// What `posto_engine::mobile` says of themes (crates/posto-engine/src/mobile/themes.rs).

struct ThemeEntry: Decodable, Hashable, Identifiable {
    struct Swatch: Decodable, Hashable {
        let page: String
        let around: String
        let text: String
        let accent: String
    }

    let id: String
    let name: String
    let author: String
    /// `owner/name` on GitHub.
    let repository: String?
    let installed: Bool
    let light: Swatch?
    let dark: Swatch?
}

struct FoundTheme: Decodable, Hashable, Identifiable {
    let repo: String
    let name: String
    let author: String
    let screenshot: String?
    let light: Bool
    let dark: Bool
    let downloads: String?
    let included: Bool
    let installed: Bool
    var id: String { repo }
}

struct ThemeStyle: Decodable, Equatable {
    struct Line: Decodable, Equatable {
        let width: CGFloat
        let color: String
    }

    struct Frame: Decodable, Equatable {
        let background: String?
        let radius: CGFloat
        /// Top, right, bottom and left.
        let lines: [CGFloat]
        let color: String?
        let padding: [CGFloat]
    }

    struct Text: Decodable, Equatable {
        let size: CGFloat
        let line: CGFloat
        let weight: CGFloat
        let italic: Bool
        let color: String
    }

    struct Written: Decodable, Equatable {
        let text: Text
        let bold: Text
        let italic: Text
        let code: Text
        let link: Text
    }

    struct Heading: Decodable, Equatable {
        let text: Text
        let bold: Text
        let italic: Text
        let code: Text
        let link: Text
        let frame: Frame
        let gap: CGFloat
        let align: String?
        var written: Written { Written(text: text, bold: bold, italic: italic, code: code, link: link) }
    }

    struct Pill: Decodable, Equatable {
        let background: String
        let radius: CGFloat
        let line: Line?
    }

    struct Page: Decodable, Equatable {
        let body: Written
        let headings: [Heading]
        let quote: Written
        let quoteFrame: Frame
        let codeBlock: Text
        let codeFrame: Frame
        let pill: Pill
        let underlinesLinks: Bool
        let marker: String
        let done: String?
        let rule: Line
        let gap: CGFloat
        let imageRadius: CGFloat?
    }

    struct Corners: Decodable, Equatable {
        let small: CGFloat
        let controls: CGFloat
        let rows: CGFloat
        let large: CGFloat
    }

    struct Side: Decodable, Equatable {
        let colors: [String: String]
        let onAccent: String
        let onError: String
        let corners: Corners
        /// The families to look for, by the part they're for.
        let fonts: [String: [String]]
        let page: Page
    }

    /// Posto's own, which is drawn in the system's colors.
    let own: Bool
    let light: Side?
    let dark: Side?
    let fontFiles: [String]

    private enum CodingKeys: String, CodingKey { case own, light, dark, fontFiles = "font_files" }

    func side(_ dark: Bool) -> Side? { (dark ? self.dark : light) ?? self.dark ?? light }
}

/// The app's themes, and the one in use. They're the desktop's: kept in the same
/// form, installed from the same list, and read by the same code.
@MainActor
@Observable
final class ThemeStore {
    static let shared = ThemeStore()

    enum Appearance: String, Codable, CaseIterable, Identifiable {
        case system, light, dark
        var id: String { rawValue }
        var label: String { rawValue.capitalized }
    }

    private struct Themes: Decodable {
        let themes: [ThemeEntry]
        let chosen: String
        let appearance: Appearance
        let style: ThemeStyle
    }

    private(set) var list: [ThemeEntry] = []
    private(set) var chosen = ""
    private(set) var appearance = Appearance.system
    private(set) var palette = Palette.system
    /// Nothing for Posto's own.
    private(set) var style: ThemeStyle?
    /// Counts the styles, as an update of a theme has the same name.
    private(set) var version = 0

    // Reads the theme before anything is drawn, with or without an account.
    @ObservationIgnored private let backend = try? RustBackend()
    @ObservationIgnored private var registered: Set<String> = []

    var current: ThemeEntry? { list.first { $0.id == chosen } }

    /// A theme that's only light or only dark always is.
    var onlySide: Appearance? {
        guard let current, current.light == nil || current.dark == nil else { return nil }
        return current.dark == nil ? .light : .dark
    }

    func call<T: Decodable>(_ command: String, _ args: [String: JSONValue] = [:], as type: T.Type = T.self) async throws -> T {
        guard let backend else { throw BackendError(message: "Themes aren't available.") }
        let answer = await backend.invoke(command, argsJSON: JSONValue.object(args).jsonString())
        return try decodeEnvelope(answer, as: T.self)
    }

    func load() async { try? await change("list_themes") }
    func choose(_ id: String) async throws { try await change("choose_theme", ["id": .string(id)]) }
    func remove(_ id: String) async throws { try await change("remove_theme", ["id": .string(id)]) }
    func install(_ repo: String) async throws { try await change("install_theme", ["repo": .string(repo)]) }

    func setAppearance(_ next: Appearance) async throws {
        appearance = next
        applyAppearance()
        try await change("choose_theme", ["appearance": .string(next.rawValue)])
    }

    private func change(_ command: String, _ args: [String: JSONValue] = [:]) async throws {
        let themes: Themes = try await call(command, args)
        for path in themes.style.fontFiles where registered.insert(path).inserted {
            CTFontManagerRegisterFontsForURL(URL(fileURLWithPath: path) as CFURL, .process, nil)
        }
        list = themes.themes
        chosen = themes.chosen
        appearance = themes.appearance
        let next = themes.style.own ? nil : themes.style
        if next != style {
            style = next
            version += 1
            palette = next.map(Palette.init) ?? .system
        }
        applyAppearance()
    }

    /// Windows rather than views, so that sheets and the keyboard follow.
    func applyAppearance() {
        let side = onlySide ?? appearance
        let interface: UIUserInterfaceStyle = side == .system ? .unspecified : side == .dark ? .dark : .light
        for window in UIApplication.shared.connectedScenes.compactMap({ $0 as? UIWindowScene }).flatMap(\.windows) {
            if window.overrideUserInterfaceStyle != interface { window.overrideUserInterfaceStyle = interface }
            window.tintColor = palette.uiAccent
        }
    }
}

/// The colors of the app around a page. Each is one of the design system's
/// (docs/design-system.md); Posto's own theme leaves them to the system.
struct Palette: Equatable {
    let isSystem: Bool
    /// Behind lists and forms, and their rows.
    let around: Color?
    let surface: Color?
    let raised: Color?
    let text: Color?
    let muted: Color
    let accent: Color
    let onAccent: Color
    let error: Color
    let warning: Color
    let success: Color
    let border: Color
    let uiAccent: UIColor?

    static let system = Palette(
        isSystem: true, around: nil, surface: nil, raised: nil, text: nil, muted: .secondary, accent: .accentColor,
        onAccent: .white, error: .red, warning: .orange, success: .green, border: Color(uiColor: .separator), uiAccent: nil
    )

    static func == (left: Palette, right: Palette) -> Bool { left.isSystem == right.isSystem && left.uiAccent == right.uiAccent && left.around == right.around && left.text == right.text }
}

extension Palette {
    init(_ style: ThemeStyle) {
        func color(_ key: String) -> UIColor {
            let (light, dark) = (UIColor(css: style.side(false)?.colors[key]), UIColor(css: style.side(true)?.colors[key]))
            return UIColor { $0.userInterfaceStyle == .dark ? dark : light }
        }
        func named(_ key: String) -> Color { Color(uiColor: color(key)) }
        let on = [false, true].map { UIColor(css: style.side($0)?.onAccent) }
        let accent = color("interactive-accent")
        self.init(
            isSystem: false,
            around: named("background-secondary"),
            surface: named("background-primary"),
            raised: named("modal-background"),
            text: named("text-normal"),
            muted: named("text-muted"),
            accent: named("text-accent"),
            onAccent: Color(uiColor: UIColor { $0.userInterfaceStyle == .dark ? on[1] : on[0] }),
            error: named("text-error"),
            warning: named("text-warning"),
            success: named("text-success"),
            border: named("background-modifier-border"),
            uiAccent: accent
        )
    }
}

extension UIColor {
    /// `#rrggbb` or `#rrggbbaa`, as themes have them.
    convenience init(css: String?) {
        let hex = (css ?? "").drop { $0 == "#" }
        let value = UInt64(hex, radix: 16) ?? 0
        let all = hex.count == 8 ? value : value << 8 | 0xff
        func part(_ shift: UInt64) -> CGFloat { CGFloat(all >> shift & 0xff) / 255 }
        self.init(red: part(24), green: part(16), blue: part(8), alpha: part(0))
    }
}
