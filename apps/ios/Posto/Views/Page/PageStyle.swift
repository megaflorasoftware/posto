import UIKit

/// How a page is written and framed. The colors and what a theme changes come
/// from the design system (docs/design-system.md); the sizes are those of a
/// phone, in the proportions that the desktop has.
struct PageStyle {
    struct Text {
        var font: UIFont
        var color: UIColor
        var line: CGFloat

        func with(size: CGFloat) -> Text {
            var text = self
            text.font = font.withSize(size)
            return text
        }
    }

    struct Edge { var width: CGFloat; var color: UIColor }

    struct Frame {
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
    var boldColor: UIColor?
    var italicColor: UIColor?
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
            boldColor: nil,
            italicColor: nil,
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
}
