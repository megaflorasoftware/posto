import UIKit

/// How a page is written and framed. The colors and what a theme changes come
/// from the design system (docs/design-system.md); the sizes are those of a
/// phone, in the proportions that the desktop has.
struct PageStyle {
    /// Styles with the same one are the same.
    var id = "standard"
    struct Text {
        var font: UIFont
        var color: UIColor
        var line: CGFloat
        /// What marks make of its color, if that isn't the same everywhere.
        var bold: UIColor?
        var italic: UIColor?
        var code: UIColor?
        var link: UIColor?
    }

    struct Edge: Equatable { var width: CGFloat; var color: UIColor }

    struct Frame: Equatable {
        var background: UIColor?
        var radius: CGFloat = 0
        var left: Edge?
        var border: Edge?
        var bottom: Edge?
        var insets = UIEdgeInsets.zero
    }

    var body: Text
    var headings: [Text]
    var headingFrames: [Frame]
    var headingGaps: [CGFloat]
    var headingAligns: [NSTextAlignment]
    var quote: Text
    var quoteFrame: Frame
    var codeBlock: Text
    var codeFrame: Frame
    var codeFont: UIFont
    var codeColor: UIColor
    var codeBackground: UIColor
    var codeRadius: CGFloat
    var boldFont: (UIFont) -> UIFont
    var italicFont: (UIFont) -> UIFont
    var linkColor: UIColor
    var underlinesLinks: Bool
    var markerColor: UIColor
    var doneColor: UIColor?
    var rule: Edge
    var gap: CGFloat
    var imageRadius: CGFloat

    // The app's own colors around the text.
    var background: UIColor
    var raised: UIColor
    var border: UIColor
    var muted: UIColor
    var faint: UIColor
    var accent: UIColor
    var error: UIColor
    var highlight: UIColor
    var radius: CGFloat
    /// The interface's own text, in rows and labels.
    var interface: (CGFloat, UIFont.Weight) -> UIFont
    var mono: (CGFloat) -> UIFont

    static func traits(_ font: UIFont, _ traits: UIFontDescriptor.SymbolicTraits) -> UIFont {
        let all = font.fontDescriptor.symbolicTraits.union(traits)
        guard let descriptor = font.fontDescriptor.withSymbolicTraits(all) else { return font }
        return UIFont(descriptor: descriptor, size: font.pointSize)
    }

    /// The page without a theme. Text follows the size set in Settings.
    static var standard: PageStyle {
        let scale = UIFontMetrics(forTextStyle: .body).scaledValue(for: 17) / 17
        let size = 17 * scale
        func text(_ size: CGFloat, _ weight: UIFont.Weight, _ line: CGFloat, _ color: UIColor = .label) -> Text {
            Text(font: .systemFont(ofSize: size * scale, weight: weight), color: color, line: (line * scale).rounded())
        }
        let border = UIColor.separator
        let raised = UIColor.secondarySystemBackground
        let mono = UIFont.monospacedSystemFont(ofSize: 14.5 * scale, weight: .regular)
        return PageStyle(
            body: text(17, .regular, 26),
            headings: [text(26, .bold, 33), text(22, .bold, 29), text(19, .bold, 26)] + Array(repeating: text(17, .bold, 25), count: 3),
            headingFrames: Array(repeating: Frame(), count: 6),
            headingGaps: Array(repeating: 24 * scale, count: 6),
            headingAligns: Array(repeating: .natural, count: 6),
            quote: text(17, .regular, 26),
            quoteFrame: Frame(left: Edge(width: 3, color: border), insets: .init(top: 0, left: 16, bottom: 0, right: 0)),
            codeBlock: Text(font: mono, color: .label, line: (21 * scale).rounded()),
            codeFrame: Frame(background: raised, radius: 10, insets: .init(top: 10, left: 12, bottom: 10, right: 12)),
            codeFont: .monospacedSystemFont(ofSize: size * 0.9, weight: .regular),
            codeColor: .label,
            codeBackground: raised,
            codeRadius: 5,
            boldFont: { traits($0, .traitBold) },
            italicFont: { traits($0, .traitItalic) },
            linkColor: .tintColor,
            underlinesLinks: true,
            markerColor: .secondaryLabel,
            doneColor: nil,
            rule: Edge(width: 1, color: border),
            gap: 15 * scale,
            imageRadius: 8,
            background: .systemBackground,
            raised: raised,
            border: border,
            muted: .secondaryLabel,
            faint: .tertiaryLabel,
            accent: .tintColor,
            error: .systemRed,
            highlight: UIColor.systemYellow.withAlphaComponent(0.35),
            radius: 12,
            interface: { .systemFont(ofSize: $0 * scale, weight: $1) },
            mono: { .monospacedSystemFont(ofSize: $0 * scale, weight: .regular) }
        )
    }

    /// The page as a theme has it, or Posto's own without one.
    static func of(_ theme: ThemeStyle?, dark: Bool, id: String) -> PageStyle {
        var style = standard
        style.id = "\(id)-\(dark)"
        guard let side = theme?.side(dark) else { return style }
        let scale = UIFontMetrics(forTextStyle: .body).scaledValue(for: 17) / 17
        let page = side.page
        let fonts = ThemeFonts(side.fonts)
        func color(_ css: String?) -> UIColor { UIColor(css: css) }
        func token(_ key: String) -> UIColor { UIColor(css: side.colors[key]) }
        func text(_ written: ThemeStyle.Written, _ part: String) -> Text {
            let look = written.text
            return Text(
                font: fonts.font([part, "page"], size: look.size * scale, weight: look.weight, italic: look.italic),
                color: color(look.color), line: (look.line * scale).rounded(),
                bold: color(written.bold.color), italic: color(written.italic.color), code: color(written.code.color), link: color(written.link.color)
            )
        }
        func frame(_ look: ThemeStyle.Frame) -> Frame {
            let (top, right, bottom, left) = (look.lines[0], look.lines[1], look.lines[2], look.lines[3])
            let line = color(look.color)
            let isAround = top > 0 && right > 0 && bottom > 0
            return Frame(
                background: look.background.map(color), radius: look.radius * scale,
                left: left > 0 && !(isAround && left <= top) ? Edge(width: left, color: line) : nil,
                border: isAround ? Edge(width: top, color: line) : nil,
                bottom: bottom > 0 && !isAround ? Edge(width: bottom, color: line) : nil,
                insets: UIEdgeInsets(top: look.padding[0], left: look.padding[3], bottom: look.padding[2], right: look.padding[1])
            )
        }
        style.body = text(page.body, "page")
        style.headings = page.headings.enumerated().map { text($0.element.written, "h\($0.offset + 1)") }
        style.headingFrames = page.headings.map { frame($0.frame) }
        style.headingGaps = page.headings.map { $0.gap * scale }
        style.headingAligns = page.headings.map { $0.align == "center" ? .center : $0.align == "right" ? .right : .natural }
        style.quote = text(page.quote, "quote")
        style.quoteFrame = frame(page.quoteFrame)
        let code = page.codeBlock
        style.codeBlock = Text(
            font: fonts.font(["code-block"], size: code.size * scale, weight: code.weight, italic: false, mono: true),
            color: color(code.color), line: (code.line * scale).rounded()
        )
        style.codeFrame = frame(page.codeFrame)
        style.codeFont = .monospacedSystemFont(ofSize: page.body.code.size * scale, weight: .regular)
        style.codeColor = color(page.body.code.color)
        style.codeBackground = color(page.pill.background)
        style.codeRadius = page.pill.radius
        style.boldFont = { fonts.marked($0, "bold", weight: page.body.bold.weight, italic: false) }
        style.italicFont = { fonts.marked($0, "italic", weight: nil, italic: page.body.italic.italic) }
        style.linkColor = color(page.body.link.color)
        style.underlinesLinks = page.underlinesLinks
        style.markerColor = color(page.marker)
        style.doneColor = page.done.map(color)
        style.rule = Edge(width: page.rule.width, color: color(page.rule.color))
        style.gap = page.gap * scale
        style.imageRadius = page.imageRadius ?? style.imageRadius
        style.background = token("background-primary")
        style.raised = token("background-primary-alt")
        style.border = token("background-modifier-border")
        style.muted = token("text-muted")
        style.faint = token("text-faint")
        style.accent = token("interactive-accent")
        style.error = token("text-error")
        style.highlight = token("highlight-background")
        // Boxes on phones are rounder, in the same proportion.
        style.radius = side.corners.controls * 2
        return style
    }
}

/// Finds a theme's fonts among those there are.
private struct ThemeFonts {
    private let families: [String: String]
    private static let installed = Dictionary(UIFont.familyNames.map { ($0.lowercased(), $0) }) { first, _ in first }
    private static let system = "-system"
    private static let serif = "-serif"
    private static let mono = "-mono"

    init(_ wanted: [String: [String]]) {
        families = wanted.compactMapValues { names in
            names.lazy.compactMap { name -> String? in
                switch name.lowercased() {
                case "sans-serif", "ui-sans-serif", "system-ui", "-apple-system", "blinkmacsystemfont": return Self.system
                case "serif", "ui-serif": return Self.serif
                case "monospace", "ui-monospace": return Self.mono
                case let name:
                    if let family = Self.installed[name] { return family }
                    // One that came with the theme isn't listed until it's asked for.
                    return UIFont.fontNames(forFamilyName: names.first { $0.lowercased() == name } ?? name).isEmpty ? nil : names.first { $0.lowercased() == name }
                }
            }.first
        }
    }

    /// The first of these parts that has a font decides.
    func font(_ parts: [String], size: CGFloat, weight: CGFloat, italic: Bool, mono: Bool = false) -> UIFont {
        let family = parts.lazy.compactMap { families[$0] }.first ?? (mono ? Self.mono : Self.system)
        return Self.make(family, size: size, weight: weight, italic: italic)
    }

    func marked(_ font: UIFont, _ part: String, weight: CGFloat?, italic: Bool) -> UIFont {
        let traits = font.fontDescriptor.object(forKey: .traits) as? [UIFontDescriptor.TraitKey: Any]
        let own = Self.css((traits?[.weight] as? NSNumber).map { CGFloat($0.doubleValue) } ?? 0)
        let isItalic = italic || font.fontDescriptor.symbolicTraits.contains(.traitItalic)
        let next = max(weight ?? own, own)
        if let family = families[part] { return Self.make(family, size: font.pointSize, weight: next, italic: isItalic) }
        let marked = Self.make(from: font.fontDescriptor, size: font.pointSize, weight: next, italic: isItalic)
        // A font that's neither bold nor slanted wouldn't show which words are.
        return marked.fontName == font.fontName && (next != own || italic)
            ? Self.make(Self.system, size: font.pointSize, weight: next, italic: isItalic) : marked
    }

    private static func make(_ family: String, size: CGFloat, weight: CGFloat, italic: Bool) -> UIFont {
        let usual = UIFont.systemFont(ofSize: size, weight: ui(weight)).fontDescriptor
        switch family {
        case system: return make(from: usual, size: size, weight: weight, italic: italic)
        case serif: return make(from: usual.withDesign(.serif) ?? usual, size: size, weight: weight, italic: italic)
        case mono: return make(from: UIFont.monospacedSystemFont(ofSize: size, weight: ui(weight)).fontDescriptor, size: size, weight: weight, italic: italic)
        default:
            let descriptor = UIFontDescriptor(fontAttributes: [.family: family, .traits: [UIFontDescriptor.TraitKey.weight: ui(weight).rawValue]])
            return make(from: descriptor, size: size, weight: weight, italic: italic, isOwn: true)
        }
    }

    private static func make(from descriptor: UIFontDescriptor, size: CGFloat, weight: CGFloat, italic: Bool, isOwn: Bool = false) -> UIFont {
        var next = descriptor
        if !isOwn { next = next.addingAttributes([.traits: [UIFontDescriptor.TraitKey.weight: ui(weight).rawValue]]) }
        if italic { next = next.withSymbolicTraits(next.symbolicTraits.union(.traitItalic)) ?? next }
        return UIFont(descriptor: next, size: size)
    }

    private static let weights: [(css: CGFloat, ui: UIFont.Weight)] = [
        (100, .ultraLight), (200, .thin), (300, .light), (400, .regular), (500, .medium), (600, .semibold), (700, .bold), (800, .heavy), (900, .black),
    ]

    private static func ui(_ css: CGFloat) -> UIFont.Weight { weights.min { abs($0.css - css) < abs($1.css - css) }!.ui }
    private static func css(_ raw: CGFloat) -> CGFloat { weights.min { abs($0.ui.rawValue - raw) < abs($1.ui.rawValue - raw) }!.css }
}
