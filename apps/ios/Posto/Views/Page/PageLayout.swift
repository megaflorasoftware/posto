import UIKit

/// The text of one paragraph, heading or code block, set in lines.
///
/// Its characters are those that the system counts, where a picture or a line
/// break is one character. `place` and `offset` go between them and the
/// document's own places, which count text by its bytes.
final class PageLeaf {
    /// Where its text starts, from the start of its section, and how long it is.
    var at: Int
    let size: Int
    let text: NSString
    let isCode: Bool
    let isHeading: Bool
    let storage: NSTextStorage
    let layout = NSLayoutManager()
    let container: NSTextContainer
    /// In its section.
    var origin = CGPoint.zero
    let height: CGFloat
    let line: CGFloat
    /// The document's place before each character, unless they're all one byte.
    private let places: [Int]?
    /// Red lines under words, in characters. Filled in later.
    var misspelled: [NSRange] = []
    /// The characters that the system checker reads: code isn't prose.
    let codeRanges: [NSRange]
    let atoms: [(offset: Int, run: PageRun)]
    fileprivate var set: LeafSetting?

    init(block: PageBlock, string: NSAttributedString, atoms: [(offset: Int, run: PageRun)], width: CGFloat, line: CGFloat) {
        at = block.at + 1
        size = block.size - 2
        isCode = block.kind == .code
        isHeading = block.kind == .heading
        text = string.string as NSString
        storage = NSTextStorage(attributedString: string)
        container = NSTextContainer(size: CGSize(width: width, height: .greatestFiniteMagnitude))
        container.lineFragmentPadding = 0
        layout.usesFontLeading = false
        layout.addTextContainer(container)
        storage.addLayoutManager(layout)
        layout.ensureLayout(for: container)
        self.line = line
        self.atoms = atoms
        height = max(line, layout.usedRect(for: container).maxY.rounded(.up))

        var codes: [NSRange] = []
        string.enumerateAttribute(.pageCode, in: NSRange(location: 0, length: string.length)) { value, range, _ in
            if value != nil { codes.append(range) }
        }
        codeRanges = codes

        if size == text.length {
            places = nil
        } else {
            var places: [Int] = []
            places.reserveCapacity(text.length + 1)
            var place = 0
            var nextAtom = 0
            for scalar in string.string.unicodeScalars {
                let units = UTF16.width(scalar)
                let isAtom = nextAtom < atoms.count && atoms[nextAtom].offset == places.count
                if isAtom { nextAtom += 1 }
                for _ in 0..<units { places.append(place) }
                place += isAtom ? 1 : UTF8.width(scalar)
            }
            places.append(place)
            self.places = places
        }
    }

    /// The text with what stands for pictures and chips in words.
    var spoken: String {
        var spoken = ""
        var from = 0
        for atom in atoms {
            spoken += text.substring(with: NSRange(location: from, length: atom.offset - from))
            spoken += atom.run.ends == true ? " " : atom.run.image?.alt ?? atom.run.chip?.label ?? ""
            from = atom.offset + 1
        }
        return spoken + text.substring(from: min(from, text.length))
    }

    /// The document's place at a character, from the start of the text.
    func place(_ offset: Int) -> Int {
        guard let places else { return min(max(offset, 0), size) }
        return places[min(max(offset, 0), places.count - 1)]
    }

    /// The character at one of the document's places.
    func offset(_ place: Int) -> Int {
        guard let places else { return min(max(place, 0), text.length) }
        var low = 0
        var high = places.count - 1
        while low < high {
            let middle = (low + high) / 2
            if places[middle] < place { low = middle + 1 } else { high = middle }
        }
        return low
    }

    func isSpace(_ offset: Int) -> Bool {
        UnicodeScalar(text.character(at: offset)).map(CharacterSet.whitespacesAndNewlines.contains) == true
    }

    /// Where the caret is before a character, in the leaf. `endsLine`: at the end of
    /// the line above, which is the same place in the text.
    func caret(_ offset: Int, endsLine: Bool = false) -> CGRect {
        let length = text.length
        guard length > 0 else { return emptyCaret }
        if endsLine, offset > 0 {
            let glyph = layout.glyphIndexForCharacter(at: min(offset, length) - 1)
            let fragment = layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
            let bounds = layout.boundingRect(forGlyphRange: NSRange(location: glyph, length: 1), in: container)
            let x = isRightToLeft(at: min(offset, length) - 1) ? bounds.minX : bounds.maxX
            return CGRect(x: min(x, max(container.size.width - 2, 0)), y: fragment.minY, width: 2, height: fragment.height)
        }
        // After a line break at the very end there's one more, empty line.
        if offset >= length, layout.extraLineFragmentTextContainer != nil {
            let rect = layout.extraLineFragmentRect
            return CGRect(x: rect.minX, y: rect.minY, width: 2, height: line)
        }
        let glyph = layout.glyphIndexForCharacter(at: min(offset, length - 1))
        let fragment = layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
        let bounds = layout.boundingRect(forGlyphRange: NSRange(location: glyph, length: 1), in: container)
        let isRight = isRightToLeft(at: min(offset, length - 1))
        let after = offset >= length
        let x = after != isRight ? bounds.maxX : bounds.minX
        return CGRect(x: min(x, max(container.size.width - 2, 0)), y: fragment.minY, width: 2, height: fragment.height)
    }

    private var emptyCaret: CGRect {
        let style = storage.length > 0 ? storage.attribute(.paragraphStyle, at: 0, effectiveRange: nil) as? NSParagraphStyle : nil
        let x: CGFloat = style?.alignment == .center ? container.size.width / 2 : 0
        return CGRect(x: x, y: 0, width: 2, height: line)
    }

    private func isRightToLeft(at offset: Int) -> Bool {
        let glyph = layout.glyphIndexForCharacter(at: offset)
        var level: UInt8 = 0
        layout.getGlyphs(in: NSRange(location: glyph, length: 1), glyphs: nil, properties: nil, characterIndexes: nil, bidiLevels: &level)
        return level % 2 == 1
    }

    /// Whether the text goes to the left at a character.
    func isMirrored(at offset: Int) -> Bool { text.length > 0 && isRightToLeft(at: min(offset, text.length - 1)) }

    /// The characters on the same line as one.
    func line(of offset: Int) -> NSRange {
        let length = text.length
        guard length > 0 else { return NSRange(location: 0, length: 0) }
        if offset >= length, layout.extraLineFragmentTextContainer != nil { return NSRange(location: length, length: 0) }
        var glyphs = NSRange()
        layout.lineFragmentRect(forGlyphAt: layout.glyphIndexForCharacter(at: min(offset, length - 1)), effectiveRange: &glyphs)
        return layout.characterRange(forGlyphRange: glyphs, actualGlyphRange: nil)
    }

    /// The character nearest to a point in the leaf, and whether that's the end of the
    /// line, not the start of the next.
    func character(at point: CGPoint) -> (offset: Int, endsLine: Bool) {
        guard text.length > 0 else { return (0, false) }
        if layout.extraLineFragmentTextContainer != nil, point.y >= layout.extraLineFragmentRect.minY { return (text.length, false) }
        var fraction: CGFloat = 0
        let index = layout.characterIndex(for: point, in: container, fractionOfDistanceBetweenInsertionPoints: &fraction)
        let range = text.rangeOfComposedCharacterSequence(at: min(index, text.length - 1))
        // The end of a line that wraps is the start of the next, which is
        // somewhere else on the screen. Before its space is the same to the eye.
        let glyph = layout.glyphIndexForCharacter(at: range.location)
        var lineRange = NSRange()
        layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: &lineRange)
        let characters = layout.characterRange(forGlyphRange: lineRange, actualGlyphRange: nil)
        let next = NSMaxRange(range)
        if fraction > 0.5 {
            let isLast = next == NSMaxRange(characters) && next < text.length
            return isLast && isSpace(range.location) ? (range.location, false) : (next, isLast)
        }
        return (range.location, false)
    }

    /// The parts of lines that a range covers, in the leaf.
    func rects(_ range: NSRange) -> [CGRect] {
        guard range.length > 0, text.length > 0 else { return [] }
        let glyphs = layout.glyphRange(forCharacterRange: range, actualCharacterRange: nil)
        var rects: [CGRect] = []
        layout.enumerateEnclosingRects(forGlyphRange: glyphs, withinSelectedGlyphRange: NSRange(location: NSNotFound, length: 0), in: container) { rect, _ in
            rects.append(rect)
        }
        return rects
    }
}

extension NSAttributedString.Key {
    /// Text that's code among other text, which gets a pill behind it.
    static let pageCode = NSAttributedString.Key("posto.code")
}

/// All that decides how a leaf is set.
private struct LeafSetting: Hashable {
    let runs: [PageRun]
    let kind: PageBlock.Kind
    let width: CGFloat
    let font: UIFont
    let color: UIColor
    let align: Int
    /// Of the pictures in it, which may only be known later.
    let sizes: [CGSize?]

    func hash(into hasher: inout Hasher) {
        hasher.combine(runs)
        hasher.combine(width)
    }
}

/// Something drawn in a section. Those with the same key are drawn by the same
/// view when a section is set again.
struct PageItem {
    enum Content {
        case text(PageLeaf, placeholder: String?)
        case marker(String, PageStyle.Text)
        /// With the task's place, from the start of its section.
        case checkbox(Bool, at: Int)
        case frame(PageStyle.Frame)
        case image(PageImage)
        case chip(PageChip)
        case pill(id: Int?, symbol: String, label: String)
        case source(id: Int?, text: String)
        case table(PageTable, widths: [CGFloat], heights: [CGFloat])
        case component(id: Int, PageComponent, line: CGFloat)
        case slotName(String)
        case adders(id: Int, slot: Int, [SiteComponent])
    }

    let key: String
    var rect: CGRect
    let content: Content
}

/// One of the blocks at the top of the page, set in lines and boxes.
final class PageSection {
    let block: PageBlock
    let width: CGFloat
    /// Stays the same while it's edited, and so do its views.
    let name: Int
    private static var names = 0
    private(set) var items: [PageItem] = []
    private(set) var leaves: [PageLeaf] = []
    private(set) var height: CGFloat = 0
    /// Above it, unless it's the first.
    private(set) var gap: CGFloat
    /// Where it's in the page, which changes with what's above it.
    var y: CGFloat = 0
    var start = 0
    /// Where nodes are, by their names, for dragging them.
    private(set) var nodes: [Int: (rect: CGRect, at: Int, size: Int)] = [:]
    /// Places between blocks, from the section's start, and how high they are.
    private(set) var seams: [(at: Int, y: CGFloat, x: CGFloat, width: CGFloat)] = []

    private let style: PageStyle
    private let sizes: (String) -> CGSize?
    /// Text as it was set before this, to use again where it's the same.
    private var known: [LeafSetting: [PageLeaf]] = [:]

    /// `sizes` says how large a picture is, once that's known. `before` is what
    /// this takes the place of, if it's in the same style.
    init(block: PageBlock, width: CGFloat, style: PageStyle, isOnly: Bool, before: PageSection? = nil, sizes: @escaping (String) -> CGSize?) {
        for leaf in before?.leaves.reversed() ?? [] {
            if let set = leaf.set { known[set, default: []].append(leaf) }
        }
        if before == nil { Self.names += 1 }
        name = before?.name ?? Self.names
        self.block = block
        self.width = width
        self.style = style
        self.sizes = sizes
        gap = Self.gap(before: block, style: style, usual: style.gap)
        let placeholder = isOnly && block.kind == .paragraph && block.runs == nil ? "Start writing…" : nil
        height = set(block, x: 0, y: 0, width: width, text: style.body, placeholder: placeholder)
        seams.append((0, -gap / 2, 0, width))
        known = [:]
    }

    var bounds: CGRect { CGRect(x: 0, y: y, width: width, height: height) }

    private static func gap(before block: PageBlock, style: PageStyle, usual: CGFloat) -> CGFloat {
        block.kind == .heading ? max(usual, style.headingGaps[(block.level ?? 1) - 1]) : usual
    }

    private func add(_ kind: String, _ block: PageBlock, _ rect: CGRect, _ content: PageItem.Content) {
        // Nodes keep their names while they move, so their views do too.
        let name = block.id.map { "n\($0)" } ?? "\(block.at)"
        items.append(PageItem(key: "\(kind)-\(name)", rect: rect, content: content))
    }

    /// Sets blocks below each other. Returns how high they are.
    private func stack(_ blocks: [PageBlock], x: CGFloat, y: CGFloat, width: CGFloat, text: PageStyle.Text, gap: CGFloat, placeholder: String? = nil) -> CGFloat {
        var top = y
        for (index, block) in blocks.enumerated() {
            if index > 0 { top += Self.gap(before: block, style: style, usual: gap) }
            top += set(block, x: x, y: top, width: width, text: text, placeholder: placeholder)
        }
        return top - y
    }

    private func set(_ block: PageBlock, x: CGFloat, y: CGFloat, width: CGFloat, text: PageStyle.Text, placeholder: String? = nil) -> CGFloat {
        let start = y
        switch block.kind {
        case .paragraph:
            return leaf(block, x: x, y: y, width: width, text: text, placeholder: placeholder)
        case .heading:
            let index = (block.level ?? 1) - 1
            return framed(style.headingFrames[index], block, x: x, y: y, width: width) { x, y, width in
                leaf(block, x: x, y: y, width: width, text: style.headings[index], align: style.headingAligns[index])
            }
        case .code:
            return framed(style.codeFrame, block, x: x, y: y, width: width) { x, y, width in
                leaf(block, x: x, y: y, width: width, text: style.codeBlock)
            }
        case .quote:
            return framed(style.quoteFrame, block, x: x, y: y, width: width) { x, y, width in
                stack(block.children ?? [], x: x, y: y, width: width, text: style.quote, gap: style.gap)
            }
        case .bulletList, .orderedList:
            return list(block, x: x, y: y, width: width, text: text)
        case .rule:
            let height: CGFloat = 25
            var frame = PageStyle.Frame()
            frame.background = style.rule.color
            add("rule", block, CGRect(x: x, y: y + (height - style.rule.width) / 2, width: width, height: style.rule.width), .frame(frame))
            return height
        case .image:
            guard let image = block.image else { return 0 }
            let size = Self.fit(image.path.flatMap(sizes), width: width)
            let rect = CGRect(x: x, y: y, width: size.width, height: size.height)
            add("image", block, rect, .image(image))
            nodes[image.id] = (rect, block.at, block.size)
            return size.height
        case .component:
            return component(block, x: x, y: y, width: width, text: text, alone: true)
        case .html, .import:
            let label = block.label ?? "HTML"
            let symbol = block.kind == .html ? "chevron.left.forwardslash.chevron.right" : "arrow.down.right.square"
            let wide = (label as NSString).size(withAttributes: [.font: style.mono(13)]).width + 44
            let rect = CGRect(x: x, y: y, width: min(wide, width), height: max(32, chip + 8))
            add("pill", block, rect, .pill(id: block.id, symbol: symbol, label: label))
            if let id = block.id { nodes[id] = (rect, block.at, block.size) }
            return rect.height
        case .raw:
            return source(block, x: x, y: y, width: width)
        case .table:
            guard let table = block.table else { return source(block, x: x, y: y, width: width) }
            return self.table(table, block, x: x, y: y, width: width)
        case .listItem, .group:
            return stack(block.children ?? [], x: x, y: start, width: width, text: text, gap: style.gap)
        }
    }

    private func framed(_ frame: PageStyle.Frame, _ block: PageBlock, x: CGFloat, y: CGFloat, width: CGFloat, content: (CGFloat, CGFloat, CGFloat) -> CGFloat) -> CGFloat {
        let insets = frame.insets
        let index = items.count
        let inner = content(x + insets.left, y + insets.top, max(width - insets.left - insets.right, 40))
        let height = inner + insets.top + insets.bottom
        if frame.background != nil || frame.left != nil || frame.border != nil || frame.bottom != nil {
            let item = PageItem(key: "frame-\(block.at)", rect: CGRect(x: x, y: y, width: width, height: height), content: .frame(frame))
            items.insert(item, at: index)
        }
        return height
    }

    private func source(_ block: PageBlock, x: CGFloat, y: CGFloat, width: CGFloat) -> CGFloat {
        let text = block.source ?? ""
        let size = (text as NSString).boundingRect(with: CGSize(width: width - 24, height: .greatestFiniteMagnitude), options: [.usesLineFragmentOrigin], attributes: [.font: style.mono(13)], context: nil)
        let rect = CGRect(x: x, y: y, width: width, height: size.height.rounded(.up) + 20)
        add("source", block, rect, .source(id: block.id, text: text))
        if let id = block.id { nodes[id] = (rect, block.at, block.size) }
        return rect.height
    }

    // MARK: Text

    private func leaf(_ block: PageBlock, x: CGFloat, y: CGFloat, width: CGFloat, text: PageStyle.Text, align: NSTextAlignment = .natural, placeholder: String? = nil) -> CGFloat {
        let runs = block.runs ?? []
        func make() -> PageLeaf {
            let paragraph = NSMutableParagraphStyle()
            paragraph.minimumLineHeight = text.line
            // A picture needs a line as high as it is.
            if !runs.contains(where: { $0.image != nil }) { paragraph.maximumLineHeight = text.line }
            paragraph.alignment = align
            paragraph.lineBreakStrategy = .standard
            let result = NSMutableAttributedString()
            var atoms: [(offset: Int, run: PageRun)] = []
            for run in runs {
                var attributes: [NSAttributedString.Key: Any] = [
                    .paragraphStyle: paragraph,
                    .font: text.font,
                    .foregroundColor: text.color,
                    .baselineOffset: (text.line - text.font.lineHeight) / 2,
                ]
                if run.ends == true {
                    atoms.append((result.length, run))
                    result.append(NSAttributedString(string: "\u{2028}", attributes: attributes))
                    continue
                }
                if run.image != nil || run.chip != nil {
                    atoms.append((result.length, run))
                    let attachment = NSTextAttachment()
                    attachment.image = UIImage()
                    if let image = run.image {
                        attachment.bounds = CGRect(origin: .zero, size: Self.fit(image.path.flatMap(sizes), width: width))
                        attributes[.baselineOffset] = 0
                    } else if let chip = run.chip {
                        let wide = (chip.label as NSString).size(withAttributes: [.font: style.mono(13)]).width + 46
                        attachment.bounds = CGRect(x: 0, y: text.font.descender, width: min(wide, width), height: min(text.line - 2, self.chip))
                    }
                    let string = NSMutableAttributedString(attachment: attachment)
                    string.addAttributes(attributes, range: NSRange(location: 0, length: string.length))
                    result.append(string)
                    continue
                }
                decorate(&attributes, run, text)
                // Markdown takes a line that ends in its source as a space.
                let text = run.text ?? ""
                result.append(NSAttributedString(string: block.kind == .code ? text : text.replacingOccurrences(of: "\n", with: " "), attributes: attributes))
            }
            return PageLeaf(block: block, string: result, atoms: atoms, width: width, line: text.line)
        }
        let set = LeafSetting(
            runs: runs, kind: block.kind, width: width, font: text.font, color: text.color, align: align.rawValue,
            sizes: runs.compactMap { $0.image.map { $0.path.flatMap(sizes) } }
        )
        let leaf = known[set]?.popLast() ?? make()
        leaf.set = set
        leaf.at = block.at + 1
        leaf.origin = CGPoint(x: x, y: y)
        leaves.append(leaf)
        add("text", block, CGRect(x: x, y: y, width: width, height: leaf.height), .text(leaf, placeholder: placeholder))
        var place = leaf.at
        for run in runs {
            let size = run.text.map(\.utf8.count) ?? 1
            defer { place += size }
            guard let id = run.image?.id ?? run.chip?.id else { continue }
            let offset = leaf.offset(place - leaf.at)
            let glyph = leaf.layout.glyphIndexForCharacter(at: offset)
            let bounds = leaf.layout.boundingRect(forGlyphRange: NSRange(location: glyph, length: 1), in: leaf.container)
            let line = leaf.layout.lineFragmentRect(forGlyphAt: glyph, effectiveRange: nil)
            let attachment = leaf.storage.attribute(.attachment, at: offset, effectiveRange: nil) as? NSTextAttachment
            let own = attachment?.bounds.size ?? bounds.size
            let rect = CGRect(x: x + bounds.minX, y: y + line.midY - own.height / 2, width: own.width, height: own.height)
            if let image = run.image {
                items.append(PageItem(key: "image-n\(id)", rect: rect, content: .image(image)))
            } else if let chip = run.chip {
                items.append(PageItem(key: "chip-n\(id)", rect: rect.insetBy(dx: 2, dy: 0), content: .chip(chip)))
            }
            nodes[id] = (rect, place, 1)
        }
        return leaf.height
    }

    private func decorate(_ attributes: inout [NSAttributedString.Key: Any], _ run: PageRun, _ text: PageStyle.Text) {
        var font = text.font
        var color = text.color
        if run.code == true {
            font = style.codeFont.withSize(text.font.pointSize * style.codeFont.pointSize / style.body.font.pointSize)
            color = text.code ?? style.codeColor
            attributes[.pageCode] = true
        }
        if run.bold == true {
            font = style.boldFont(font)
            color = text.bold ?? color
        }
        if run.italic == true {
            font = style.italicFont(font)
            color = text.italic ?? color
        }
        if run.strike == true { attributes[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
        if run.link != nil {
            color = text.link ?? style.linkColor
            if style.underlinesLinks {
                attributes[.underlineStyle] = NSUnderlineStyle.single.rawValue
                attributes[.underlineColor] = color.withAlphaComponent(0.4)
            }
        }
        attributes[.font] = font
        attributes[.foregroundColor] = color
    }

    /// Pictures are as wide as the page at most, and of a size that's still easy
    /// to scroll past.
    static func fit(_ natural: CGSize?, width: CGFloat) -> CGSize {
        guard let natural, natural.width > 0, natural.height > 0 else { return CGSize(width: width, height: min(width * 0.6, 220)) }
        let scale = min(1, width / natural.width, 520 / natural.height)
        return CGSize(width: (natural.width * scale).rounded(), height: (natural.height * scale).rounded())
    }

    // MARK: Lists

    private func list(_ block: PageBlock, x: CGFloat, y: CGFloat, width: CGFloat, text: PageStyle.Text) -> CGFloat {
        let children = block.children ?? []
        let first = block.first ?? 1
        let digits = CGFloat(String(first + children.count).count)
        let indent = block.kind == .orderedList ? max(28, text.font.pointSize * (digits * 0.65 + 0.9)) : 28
        var top = y
        for (index, item) in children.enumerated() {
            if index > 0 { top += 6 }
            var own = text
            if let checked = item.checked {
                if checked, let done = style.doneColor { own.color = done }
                add("check", item, CGRect(x: x - 13, y: top + (text.line - 44) / 2, width: 44, height: 44), .checkbox(checked, at: item.at))
            } else {
                let marker = block.kind == .orderedList ? "\(first + index)." : "•"
                var written = text
                written.color = style.markerColor
                add("marker", item, CGRect(x: x, y: top, width: indent - 8, height: text.line), .marker(marker, written))
            }
            top += max(stack(item.children ?? [], x: x + indent, y: top, width: width - indent, text: own, gap: 6), text.line)
        }
        return top - y
    }

    // MARK: Tables

    private func table(_ table: PageTable, _ block: PageBlock, x: CGFloat, y: CGFloat, width: CGFloat) -> CGFloat {
        let count = max(table.columns.count, 1)
        let font = style.interface(15, .regular)
        let bold = style.interface(15, .medium)
        func size(_ text: String, _ font: UIFont, _ width: CGFloat) -> CGSize {
            (text as NSString).boundingRect(with: CGSize(width: width, height: .greatestFiniteMagnitude), options: [.usesLineFragmentOrigin], attributes: [.font: font], context: nil).size
        }
        // As wide as they need within reason. The table scrolls sideways if that
        // isn't enough.
        var widths = (0..<count).map { column in
            let cells = table.rows.map { $0.indices.contains(column) ? size($0[column], font, 220).width : 0 }
            let header = table.header.indices.contains(column) ? size(table.header[column], bold, 220).width : 0
            return (max(header, cells.max() ?? 0) + 24).rounded(.up)
        }
        let total = widths.reduce(0, +)
        if total < width { widths = widths.map { $0 + (width - total) / CGFloat(count) } }
        let heights = ([table.header] + table.rows).enumerated().map { index, row in
            let cells = row.prefix(count).enumerated().map { size($0.element, index == 0 ? bold : font, widths[$0.offset] - 24).height }
            return ((cells.max() ?? 0) + 18).rounded(.up)
        }
        let height = heights.reduce(0, +)
        add("table", block, CGRect(x: x, y: y, width: width, height: height), .table(table, widths: widths, heights: heights))
        return height
    }

    // MARK: Components

    // As high as their text, which follows the size set in Settings.
    private var line: CGFloat { max(26, (style.interface(16, .semibold).lineHeight + 6).rounded(.up)) }
    private var values: CGFloat { max(19, (style.interface(13, .regular).lineHeight + 3).rounded(.up)) }
    private var chip: CGFloat { max(24, (style.mono(13).lineHeight + 6).rounded(.up)) }
    private var adder: CGFloat { max(34, (style.interface(14, .medium).lineHeight + 16).rounded(.up)) }
    private static let picture = CGSize(width: 72, height: 54)

    /// `alone` in the page, a component has a card of its own.
    private func component(_ block: PageBlock, x: CGFloat, y: CGFloat, width: CGFloat, text: PageStyle.Text, alone: Bool) -> CGFloat {
        guard let component = block.component else { return 0 }
        if component.container { return holder(block, component, x: x, y: y, width: width) }
        return card(x: x, y: y, width: width, key: "card-\(block.at)") { y in
            row(block, component, x: x, y: y, width: width)
        }
    }

    private func card(x: CGFloat, y: CGFloat, width: CGFloat, key: String, content: (CGFloat) -> CGFloat) -> CGFloat {
        let index = items.count
        let height = content(y)
        let frame = PageStyle.Frame(background: style.background, radius: style.radius, border: .init(width: 1, color: style.border))
        items.insert(PageItem(key: key, rect: CGRect(x: x, y: y, width: width, height: height), content: .frame(frame)), at: index)
        return height
    }

    /// One that says what it is, and opens to its props.
    private func row(_ block: PageBlock, _ component: PageComponent, x: CGFloat, y: CGFloat, width: CGFloat) -> CGFloat {
        let index = items.count
        let inset: CGFloat = 12
        var left = x + inset
        if component.picture != nil { left += Self.picture.width + 12 }
        let menu: CGFloat = 40
        // Without a name or a label, its text is what it's known by.
        let headed = component.named || component.label != nil || component.slots.isEmpty
        var top = y + 10
        if headed {
            top += line
            if !component.values.isEmpty { top += values }
        }
        for (number, slot) in component.slots.enumerated() {
            if headed || number > 0 { top += 6 }
            top += self.slot(slot, in: component, x: left, y: top, width: x + width - left - (headed ? inset : menu))
        }
        let least = component.picture == nil ? 48 : Self.picture.height + 20
        let rect = CGRect(x: x, y: y, width: width, height: max(top + 10 - y, least))
        items.insert(PageItem(key: "component-n\(block.id ?? 0)", rect: rect, content: .component(id: block.id ?? 0, component, line: headed ? line : 0)), at: index)
        if let id = block.id { nodes[id] = (rect, block.at, block.size) }
        return rect.height
    }

    /// One that's there for others: its name, and a list of what it holds.
    private func holder(_ block: PageBlock, _ component: PageComponent, x: CGFloat, y: CGFloat, width: CGFloat) -> CGFloat {
        let index = items.count
        let header = line + (component.values.isEmpty ? 14 : values + 11)
        let left = x + 14
        var top = y + header
        for (number, slot) in component.slots.enumerated() {
            if number > 0 { top += 12 }
            top += self.slot(slot, in: component, x: left, y: top, width: x + width - left)
            top += 8
            let adders = CGRect(x: left, y: top, width: x + width - left, height: adder)
            items.append(PageItem(key: "adders-n\(block.id ?? 0)-\(number)", rect: adders, content: .adders(id: block.id ?? 0, slot: number, component.usual ?? [])))
            top += adders.height
        }
        var rule = PageStyle.Frame()
        rule.background = style.border
        items.insert(PageItem(key: "hold-n\(block.id ?? 0)", rect: CGRect(x: x + 3, y: y + header, width: 1.5, height: top - y - header), content: .frame(rule)), at: index)
        let rect = CGRect(x: x, y: y, width: width, height: header)
        items.insert(PageItem(key: "component-n\(block.id ?? 0)", rect: rect, content: .component(id: block.id ?? 0, component, line: line)), at: index)
        if let id = block.id { nodes[id] = (CGRect(x: x, y: y, width: width, height: top - y), block.at, block.size) }
        return top - y
    }

    /// Text as text, and components next to each other as a list.
    private func slot(_ slot: PageComponent.Slot, in component: PageComponent, x: CGFloat, y: CGFloat, width: CGFloat) -> CGFloat {
        var top = y
        if let name = slot.name {
            items.append(PageItem(key: "slot-\(slot.at)", rect: CGRect(x: x, y: top, width: width, height: 18), content: .slotName(name)))
            top += 22
        }
        let children = slot.children
        guard children.contains(where: { $0.kind == .component }) else {
            let placeholder = slot.empty == true ? "Add text or components" : nil
            let inner = stack(children, x: x, y: top, width: width, text: style.body, gap: 10, placeholder: placeholder)
            seams.append((slot.at + 1, top, x, width))
            return top + inner - y
        }
        var index = 0
        while index < children.count {
            if index > 0 { top += 10 }
            let child = children[index]
            guard let own = child.component, !own.container else {
                seams.append((child.at, top - 5, x, width))
                top += set(child, x: x, y: top, width: width, text: style.body)
                index += 1
                continue
            }
            let first = index
            top += card(x: x, y: top, width: width, key: "card-\(child.at)") { y in
                var top = y
                while index < children.count, let component = children[index].component, !component.container {
                    seams.append((children[index].at, top, x, width))
                    if index > first {
                        var line = PageStyle.Frame()
                        line.background = style.border
                        items.append(PageItem(key: "between-\(children[index].at)", rect: CGRect(x: x + 12, y: top, width: width - 12, height: 1), content: .frame(line)))
                    }
                    top += row(children[index], component, x: x, y: top, width: width)
                    index += 1
                }
                return top - y
            }
        }
        if let last = children.last { seams.append((last.at + last.size, top, x, width)) }
        return top - y
    }
}
