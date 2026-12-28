import UIKit

/// What the canvas can't do by itself.
@MainActor
protocol PageCanvasDelegate: AnyObject {
    func canvas(_ canvas: PageCanvas, asks op: String, _ args: [String: JSONValue])
    func canvasFocusChanged(_ canvas: PageCanvas)
    func canvasEndedDrag(_ canvas: PageCanvas)
    /// Opens a component's props, or what's behind a chip or a picture.
    func canvas(_ canvas: PageCanvas, opens id: Int)
    func canvas(_ canvas: PageCanvas, opensImage image: PageImage)
    func canvas(_ canvas: PageCanvas, picksPictureOf id: Int, prop: String)
    func canvas(_ canvas: PageCanvas, placesFor id: Int) -> [Int]
    func canvasClip(_ canvas: PageCanvas) -> (text: String, html: String)?
    func canvasEditsLink(_ canvas: PageCanvas)
    func canvas(_ canvas: PageCanvas, reveals rect: CGRect)
}

/// A place in the page's text as the system counts it: all paragraphs with a
/// line break between them, in UTF-16.
private final class PagePosition: UITextPosition {
    let offset: Int
    init(_ offset: Int) { self.offset = offset }
}

private final class PageRange: UITextRange {
    let from: Int
    let to: Int

    init(_ from: Int, _ to: Int) {
        self.from = min(from, to)
        self.to = max(from, to)
    }

    override var start: UITextPosition { PagePosition(from) }
    override var end: UITextPosition { PagePosition(to) }
    override var isEmpty: Bool { from == to }
}

/// Knows where lines end, which the system's own can't.
private final class PageTokenizer: UITextInputStringTokenizer {
    private weak var canvas: PageCanvas?

    init(canvas: PageCanvas) {
        self.canvas = canvas
        super.init(textInput: canvas)
    }

    private func line(of position: UITextPosition) -> (at: Int, range: PageRange, whole: PageRange)? {
        guard let position = position as? PagePosition, let canvas else { return nil }
        return (position.offset, canvas.lineRange(at: position.offset), canvas.wholeLine(at: position.offset))
    }

    private func isForward(_ direction: UITextDirection) -> Bool {
        direction == .storage(.forward) || direction == .layout(.right) || direction == .layout(.down)
    }

    override func rangeEnclosingPosition(_ position: UITextPosition, with granularity: UITextGranularity, inDirection direction: UITextDirection) -> UITextRange? {
        guard granularity == .line, let line = line(of: position) else {
            return super.rangeEnclosingPosition(position, with: granularity, inDirection: direction)
        }
        // At the end of one the next counts, or the one before. The system goes
        // from line to line by that, until there's none.
        if isForward(direction) {
            return line.at < line.whole.to ? line.whole : nil
        }
        guard line.at <= line.whole.from else { return line.whole }
        return line.at > 0 ? canvas?.wholeLine(at: line.at - 1) : nil
    }

    override func isPosition(_ position: UITextPosition, atBoundary granularity: UITextGranularity, inDirection direction: UITextDirection) -> Bool {
        guard granularity == .line, let line = line(of: position) else {
            return super.isPosition(position, atBoundary: granularity, inDirection: direction)
        }
        return line.at == (isForward(direction) ? line.range.to : line.range.from)
    }

    override func isPosition(_ position: UITextPosition, withinTextUnit granularity: UITextGranularity, inDirection direction: UITextDirection) -> Bool {
        guard granularity == .line, let line = line(of: position) else {
            return super.isPosition(position, withinTextUnit: granularity, inDirection: direction)
        }
        return isForward(direction) ? line.at < line.range.to : line.at > line.range.from
    }

    override func position(from position: UITextPosition, toBoundary granularity: UITextGranularity, inDirection direction: UITextDirection) -> UITextPosition? {
        guard granularity == .line, let line = line(of: position) else {
            return super.position(from: position, toBoundary: granularity, inDirection: direction)
        }
        return PagePosition(isForward(direction) ? line.range.to : line.range.from)
    }
}

private final class PageSelectionRect: UITextSelectionRect {
    private let area: CGRect
    private let first: Bool
    private let last: Bool

    init(_ area: CGRect, first: Bool, last: Bool) {
        self.area = area
        self.first = first
        self.last = last
    }

    override var rect: CGRect { area }
    override var writingDirection: NSWritingDirection { .natural }
    override var containsStart: Bool { first }
    override var containsEnd: Bool { last }
    override var isVertical: Bool { false }
}

/// The body of a page, drawn and edited in place. The document is in Rust
/// (`PageCore`): the canvas turns what the system's keyboard, selection and
/// drags want into requests, and draws what comes back. Only what's on the
/// screen has views.
final class PageCanvas: UIView, UITextInput {
    weak var delegate: PageCanvasDelegate?
    var style: PageStyle { didSet { restyle() } }
    private(set) var sections: [PageSection] = []
    private(set) var selection = PageSelection(kind: .text, anchor: 0, head: 0)
    private var composing: Range<Int>?
    /// The part of the canvas that's on the screen.
    var visible = CGRect.zero { didSet { if visible != oldValue { tile() } } }
    var accessory: UIView?
    var onHeight: ((CGFloat) -> Void)?
    /// What a search found, in the document's places.
    var matches: [ClosedRange<Int>] = [] { didSet { views.values.forEach { $0.setNeedsDisplay() } } }
    var currentMatch: Int? { didSet { views.values.forEach { $0.setNeedsDisplay() } } }

    private struct Line {
        let section: PageSection
        let leaf: PageLeaf
        /// Of its first character, as the system counts.
        let offset: Int
        var place: Int { section.start + leaf.at }
    }

    private var lines: [Line] = []
    private let content = UIView()
    private var views: [String: PageItemView] = [:]
    private var sizes: [String: CGSize] = [:]
    private var unknownSizes: Set<String> = []
    private let interaction = UITextInteraction(for: .editable)
    private let dropLine = UIView()
    private var dragged: Int?
    var isDragging: Bool { dragged != nil }
    private var dropPlaces: [Int] = []
    private var spellTask: Task<Void, Never>?
    private var spelled: [String: [NSRange]] = [:]

    init(style: PageStyle) {
        self.style = style
        super.init(frame: .zero)
        backgroundColor = .clear
        clipsToBounds = false
        content.frame = bounds
        addSubview(content)
        interaction.textInput = self
        interaction.delegate = self
        addInteraction(interaction)
        let drag = UIDragInteraction(delegate: self)
        drag.isEnabled = true
        addInteraction(drag)
        addInteraction(UIDropInteraction(delegate: self))
        dropLine.isHidden = true
        dropLine.isUserInteractionEnabled = false
        dropLine.layer.cornerRadius = 1.5
        addSubview(dropLine)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    // MARK: What to show

    func show(_ update: PageUpdate, animated: Bool = false, tellsInput: Bool = true) {
        if tellsInput {
            if update.blocks != nil { inputDelegate?.textWillChange(self) }
            inputDelegate?.selectionWillChange(self)
        }
        if let patch = update.blocks {
            let isOnly = sections.count - (patch.to - patch.from) + patch.with.count == 1
            // An edit within blocks leaves as many as there were.
            let isWithin = patch.to - patch.from == patch.with.count
            let next = patch.with.enumerated().map { index, block in
                set(block, isOnly: isOnly, before: isWithin ? sections[patch.from + index] : nil)
            }
            sections.replaceSubrange(patch.from..<patch.to, with: next)
            settle()
            checkSpelling()
        }
        let moved = selection != update.selection
        selection = update.selection
        composing = update.composing.map { $0[0]..<$0[1] }
        if update.blocks != nil || moved {
            if animated {
                UIView.animate(withDuration: 0.28, delay: 0, usingSpringWithDamping: 0.9, initialSpringVelocity: 0) { self.tile(all: true) }
            } else {
                tile(all: true)
            }
        }
        if tellsInput {
            if update.blocks != nil { inputDelegate?.textDidChange(self) }
            inputDelegate?.selectionDidChange(self)
        }
    }

    private func set(_ block: PageBlock, isOnly: Bool, before: PageSection? = nil) -> PageSection {
        PageSection(block: block, width: bounds.width, style: style, isOnly: isOnly, before: before) { [weak self] in self?.size(of: $0) }
    }

    /// Sets everything again, for another width or look.
    private func restyle() {
        guard bounds.width > 0 else { return }
        sections = sections.map { set($0.block, isOnly: sections.count == 1) }
        settle()
        views.values.forEach { $0.removeFromSuperview() }
        views = [:]
        tile(all: true)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        content.frame = bounds
        if let first = sections.first, first.width != bounds.width {
            restyle()
            inputDelegate?.selectionWillChange(self)
            inputDelegate?.selectionDidChange(self)
        }
    }

    private(set) var contentHeight: CGFloat = 0

    /// Gives every section its place.
    private func settle() {
        var y: CGFloat = 0
        var start = 0
        var offset = 0
        lines = []
        for (index, section) in sections.enumerated() {
            if index > 0 { y += section.gap }
            section.y = y
            section.start = start
            y += section.height
            start += section.block.size
            for leaf in section.leaves {
                lines.append(Line(section: section, leaf: leaf, offset: offset))
                offset += leaf.text.length + 1
            }
        }
        if y != contentHeight {
            contentHeight = y
            onHeight?(y)
        }
    }

    private func tile(all: Bool = false) {
        let area = visible.insetBy(dx: -bounds.width, dy: -max(visible.height * 0.6, 300))
        var shown: [String: PageItemView] = [:]
        var order: [PageItemView] = []
        var isNew = false
        for section in sections where section.y <= area.maxY && section.y + section.height >= area.minY {
            for item in section.items {
                let rect = item.rect.offsetBy(dx: 0, dy: section.y)
                guard rect.maxY >= area.minY, rect.minY <= area.maxY else { continue }
                var key = item.key.contains("-n") ? item.key : "\(section.start)/\(item.key)"
                while shown[key] != nil { key += "'" }
                let view: PageItemView
                if let known = views[key], known.takes(item.content) {
                    view = known
                    if all { view.show(item.content, in: section, canvas: self) }
                    if view.frame != rect { view.frame = rect }
                } else {
                    view = PageItemView.make(for: item.content)
                    UIView.performWithoutAnimation {
                        view.frame = rect
                        view.show(item.content, in: section, canvas: self)
                    }
                    isNew = true
                }
                shown[key] = view
                order.append(view)
            }
        }
        for (key, view) in views where shown[key] !== view { view.removeFromSuperview() }
        views = shown
        if isNew || content.subviews.count != order.count {
            for (index, view) in order.enumerated() where content.subviews.count <= index || content.subviews[index] !== view {
                content.insertSubview(view, at: index)
            }
        }
    }

    // MARK: Pictures

    /// How large a picture is. The size is in the file's first bytes, or for one
    /// on the web and drawings known once it's loaded.
    private func size(of path: String) -> CGSize? {
        if let size = sizes[path] { return size }
        guard !path.hasPrefix("http"), !unknownSizes.contains(path),
              let source = CGImageSourceCreateWithURL(URL(fileURLWithPath: path) as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary),
              let properties = CGImageSourceCopyPropertiesAtIndex(source, 0, nil) as? [CFString: Any],
              let width = properties[kCGImagePropertyPixelWidth] as? CGFloat,
              let height = properties[kCGImagePropertyPixelHeight] as? CGFloat
        else {
            unknownSizes.insert(path)
            return nil
        }
        let turned = (properties[kCGImagePropertyOrientation] as? Int ?? 1) >= 5
        let size = turned ? CGSize(width: height, height: width) : CGSize(width: width, height: height)
        sizes[path] = size
        return size
    }

    func pictureLoaded(_ path: String, _ size: CGSize) {
        guard unknownSizes.contains(path) || path.hasPrefix("http"), sizes[path] == nil else { return }
        sizes[path] = size
        func shows(_ block: PageBlock) -> Bool {
            block.image?.path == path
                || block.runs?.contains { $0.image?.path == path } == true
                || block.children?.contains(where: shows) == true
                || block.component?.slots.contains { $0.children.contains(where: shows) } == true
        }
        for (index, section) in sections.enumerated() where shows(section.block) {
            sections[index] = set(section.block, isOnly: false)
        }
        settle()
        tile(all: true)
    }

    // MARK: Places

    private func line(atOffset offset: Int) -> Line? {
        guard !lines.isEmpty else { return nil }
        var low = 0
        var high = lines.count - 1
        while low < high {
            let middle = (low + high + 1) / 2
            if lines[middle].offset <= offset { low = middle } else { high = middle - 1 }
        }
        return lines[low]
    }

    private func line(atPlace place: Int) -> Line? {
        guard !lines.isEmpty else { return nil }
        var low = 0
        var high = lines.count - 1
        while low < high {
            let middle = (low + high + 1) / 2
            if lines[middle].place <= place { low = middle } else { high = middle - 1 }
        }
        return lines[low]
    }

    private var length: Int { lines.last.map { $0.offset + $0.leaf.text.length } ?? 0 }

    private func place(_ offset: Int) -> Int {
        guard let line = line(atOffset: offset) else { return 0 }
        return line.place + line.leaf.place(offset - line.offset)
    }

    private func offset(_ place: Int) -> Int {
        guard let line = line(atPlace: place) else { return 0 }
        return line.offset + line.leaf.offset(place - line.place)
    }

    /// The line on the screen that a character is on, without the space it may
    /// wrap at.
    fileprivate func lineRange(at offset: Int) -> PageRange {
        guard let line = line(atOffset: offset) else { return PageRange(0, 0) }
        let range = line.leaf.line(of: offset - line.offset)
        let end = NSMaxRange(range)
        let wraps = end < line.leaf.text.length && range.length > 0
        return PageRange(line.offset + range.location, line.offset + (wraps ? end - 1 : end))
    }

    /// The same up to where the next line starts.
    fileprivate func wholeLine(at offset: Int) -> PageRange {
        guard let line = line(atOffset: offset) else { return PageRange(0, 0) }
        let range = line.leaf.line(of: offset - line.offset)
        let end = NSMaxRange(range)
        return PageRange(line.offset + range.location, min(line.offset + (end == line.leaf.text.length ? end + 1 : end), length))
    }

    private func caret(_ offset: Int) -> CGRect {
        guard let line = line(atOffset: offset) else { return CGRect(x: 0, y: 0, width: 2, height: style.body.line) }
        let caret = line.leaf.caret(offset - line.offset)
        return caret.offsetBy(dx: line.leaf.origin.x, dy: line.section.y + line.leaf.origin.y)
    }

    /// Where the caret is on the screen, or what's selected.
    var focusRect: CGRect? {
        if selection.kind == .node { return node(at: selection.from)?.rect }
        return caret(offset(selection.head))
    }

    private func node(at place: Int) -> (id: Int, rect: CGRect)? {
        for section in sections where section.start <= place && place < section.start + section.block.size {
            for (id, node) in section.nodes where section.start + node.at == place {
                return (id, node.rect.offsetBy(dx: 0, dy: section.y))
            }
        }
        return nil
    }

    func rect(ofNode id: Int) -> CGRect? {
        for section in sections {
            if let node = section.nodes[id] { return node.rect.offsetBy(dx: 0, dy: section.y) }
        }
        return nil
    }

    func rect(of range: ClosedRange<Int>) -> CGRect { caret(offset(range.lowerBound)) }

    func isSelected(_ id: Int) -> Bool {
        selection.kind == .node && node(at: selection.from)?.id == id
    }

    /// The text under a point, which is nearly as wide as its column.
    private func text(at point: CGPoint) -> Line? {
        lines.first { line in
            let rect = CGRect(origin: line.leaf.origin, size: CGSize(width: line.leaf.container.size.width, height: line.leaf.height))
            return rect.offsetBy(dx: 0, dy: line.section.y).insetBy(dx: -4, dy: -4).contains(point)
        }
    }

    private func node(under point: CGPoint) -> Int? {
        for section in sections where section.bounds.insetBy(dx: -20, dy: 0).contains(point) {
            let here = section.nodes.filter { $0.value.rect.offsetBy(dx: 0, dy: section.y).contains(point) }
            // The innermost: what's in a component before the component.
            return here.min { $0.value.rect.height * $0.value.rect.width < $1.value.rect.height * $1.value.rect.width }?.key
        }
        return nil
    }

    private var isOnAtom: (CGPoint) -> Bool {
        { [self] point in
            guard let id = node(under: point), let rect = rect(ofNode: id) else { return false }
            // Pictures and chips that are part of a line, not what holds text.
            return text(at: point) == nil || rect.height < 60 && views["chip-n\(id)"] != nil || views["image-n\(id)"] != nil
        }
    }

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        guard let hit, hit !== self, hit.isDescendant(of: content) else { return hit }
        // The text in a component is text.
        if text(at: point) != nil, !isOnAtom(point), !(hit is UIButton) { return self }
        return hit
    }

    // MARK: VoiceOver

    /// What's on the screen, from top to bottom. A view that takes text would
    /// otherwise hide what's in it.
    override var isAccessibilityElement: Bool { get { false } set {} }
    override var accessibilityElements: [Any]? {
        get { content.subviews.filter { !($0 is PageFrameView) } }
        set {}
    }

    func write(at place: Int) {
        _ = becomeFirstResponder()
        ask("select", ["anchor": .number(Double(place)), "head": .number(Double(place))])
    }

    // MARK: Asking

    func ask(_ op: String, _ args: [String: JSONValue] = [:]) { delegate?.canvas(self, asks: op, args) }

    // MARK: The keyboard

    override var canBecomeFirstResponder: Bool { true }
    override var inputAccessoryView: UIView? { accessory }

    override func becomeFirstResponder() -> Bool {
        let became = super.becomeFirstResponder()
        if became { delegate?.canvasFocusChanged(self) }
        return became
    }

    override func resignFirstResponder() -> Bool {
        let resigned = super.resignFirstResponder()
        if resigned {
            if composing != nil { ask("endComposing") }
            ask("closeSlash")
            delegate?.canvasFocusChanged(self)
        }
        return resigned
    }

    var autocorrectionType: UITextAutocorrectionType { get { isInCode ? .no : .default } set {} }
    var autocapitalizationType: UITextAutocapitalizationType { get { isInCode ? .none : .sentences } set {} }
    var spellCheckingType: UITextSpellCheckingType { get { isInCode ? .no : .yes } set {} }
    // They'd change what Markdown and code mean.
    var smartQuotesType: UITextSmartQuotesType { get { .no } set {} }
    var smartDashesType: UITextSmartDashesType { get { .no } set {} }
    var keyboardDismissMode: UIScrollView.KeyboardDismissMode { .interactive }

    private var isInCode: Bool { line(atPlace: selection.head)?.leaf.isCode == true }

    var hasText: Bool { length > 0 }

    func insertText(_ text: String) {
        switch text {
        case "\n": ask("key", ["key": "Enter"])
        case "\t": ask("key", ["key": "Tab"])
        case _ where text.contains("\n"): ask("paste", ["text": .string(text), "plain": true])
        default: ask("insert", ["text": .string(text), "typed": true])
        }
    }

    func deleteBackward() { ask("key", ["key": "Backspace"]) }

    override var keyCommands: [UIKeyCommand]? {
        let keys: [(String, UIKeyModifierFlags, String, String)] = [
            ("b", .command, "Mod-b", "Bold"), ("i", .command, "Mod-i", "Italic"), ("e", .command, "Mod-e", "Code"),
            ("k", .command, "Mod-k", "Link"), ("s", [.command, .shift], "Mod-Shift-s", "Strikethrough"),
            ("z", .command, "Mod-z", "Undo"), ("z", [.command, .shift], "Mod-Shift-z", "Redo"),
            ("\r", .shift, "Shift-Enter", "Line Break"), ("\r", .command, "Mod-Enter", "Leave Block"),
            ("\t", .shift, "Shift-Tab", "Outdent"),
            ("7", [.command, .shift], "Mod-Shift-7", "Ordered List"), ("8", [.command, .shift], "Mod-Shift-8", "Bullet List"),
            ("b", [.command, .shift], "Mod-Shift-b", "Quote"),
        ]
        return keys.map { input, flags, key, title in
            let command = UIKeyCommand(title: title, action: #selector(pressed(_:)), input: input, modifierFlags: flags, propertyList: key)
            command.wantsPriorityOverSystemBehavior = true
            return command
        }
    }

    @objc private func pressed(_ command: UIKeyCommand) {
        if let key = command.propertyList as? String { ask("key", ["key": .string(key)]) }
    }

    // MARK: UITextInput

    weak var inputDelegate: UITextInputDelegate?
    lazy var tokenizer: UITextInputTokenizer = PageTokenizer(canvas: self)
    var markedTextStyle: [NSAttributedString.Key: Any]?
    var beginningOfDocument: UITextPosition { PagePosition(0) }
    var endOfDocument: UITextPosition { PagePosition(length) }

    var selectedTextRange: UITextRange? {
        get { selection.isText ? PageRange(offset(selection.anchor), offset(selection.head)) : nil }
        set {
            guard let range = newValue as? PageRange else { return }
            let (from, to) = (place(range.from), place(range.to))
            guard !selection.isText || (from, to) != (selection.from, selection.to) else { return }
            ask("select", ["anchor": .number(Double(from)), "head": .number(Double(to))])
        }
    }

    var markedTextRange: UITextRange? {
        composing.map { PageRange(offset($0.lowerBound), offset($0.upperBound)) }
    }

    func text(in range: UITextRange) -> String? {
        guard let range = range as? PageRange else { return nil }
        var text = ""
        for line in lines where line.offset <= range.to && line.offset + line.leaf.text.length >= range.from {
            let from = max(range.from - line.offset, 0)
            let to = min(range.to - line.offset, line.leaf.text.length)
            if from <= to { text += line.leaf.text.substring(with: NSRange(location: from, length: to - from)) }
            if range.to > line.offset + line.leaf.text.length { text += "\n" }
        }
        return text
    }

    func replace(_ range: UITextRange, withText text: String) {
        guard let range = range as? PageRange else { return }
        ask("insert", ["range": .array([.number(Double(place(range.from))), .number(Double(place(range.to)))]), "text": .string(text)])
    }

    func setMarkedText(_ markedText: String?, selectedRange: NSRange) {
        let text = markedText ?? ""
        let string = text as NSString
        func bytes(_ offset: Int) -> JSONValue { .number(Double(string.substring(to: min(max(offset, 0), string.length)).utf8.count)) }
        ask("compose", ["text": .string(text), "selected": .array([bytes(selectedRange.location), bytes(NSMaxRange(selectedRange))])])
    }

    func unmarkText() { if composing != nil { ask("endComposing") } }

    func textRange(from: UITextPosition, to: UITextPosition) -> UITextRange? {
        guard let from = from as? PagePosition, let to = to as? PagePosition else { return nil }
        return PageRange(from.offset, to.offset)
    }

    func position(from position: UITextPosition, offset: Int) -> UITextPosition? {
        guard let position = position as? PagePosition else { return nil }
        let next = position.offset + offset
        return (0...length).contains(next) ? PagePosition(next) : nil
    }

    func position(from position: UITextPosition, in direction: UITextLayoutDirection, offset: Int) -> UITextPosition? {
        guard let from = position as? PagePosition else { return nil }
        switch direction {
        case .left: return step(from.offset, by: -offset)
        case .right: return step(from.offset, by: offset)
        case .up, .down:
            var at = from.offset
            for _ in 0..<max(offset, 1) {
                let caret = caret(at)
                let y = direction == .up ? caret.minY - 4 : caret.maxY + 4
                guard let next = nearest(CGPoint(x: caret.minX, y: y), beyond: caret, up: direction == .up) else {
                    return PagePosition(direction == .up ? 0 : length)
                }
                at = next
            }
            return PagePosition(at)
        @unknown default: return nil
        }
    }

    /// Whole characters, however many units they take.
    private func step(_ offset: Int, by count: Int) -> UITextPosition? {
        var offset = offset
        for _ in 0..<abs(count) {
            guard let line = line(atOffset: offset) else { return nil }
            let within = offset - line.offset
            if count < 0 {
                guard offset > 0 else { return PagePosition(0) }
                offset = within == 0 ? offset - 1 : line.offset + line.leaf.text.rangeOfComposedCharacterSequence(at: within - 1).location
            } else {
                guard offset < length else { return PagePosition(length) }
                offset = within >= line.leaf.text.length ? offset + 1 : line.offset + NSMaxRange(line.leaf.text.rangeOfComposedCharacterSequence(at: within))
            }
        }
        return PagePosition(offset)
    }

    /// The text above or below a line, past whatever else is between.
    private func nearest(_ point: CGPoint, beyond caret: CGRect, up: Bool) -> Int? {
        let here = lines.filter { line in
            let top = line.section.y + line.leaf.origin.y
            return up ? top < caret.minY - 1 : top + line.leaf.height > caret.maxY + 1
        }
        guard let line = up ? here.last : here.first else { return nil }
        let origin = CGPoint(x: line.leaf.origin.x, y: line.section.y + line.leaf.origin.y)
        let y = min(max(point.y - origin.y, 1), line.leaf.height - 1)
        return line.offset + line.leaf.character(at: CGPoint(x: point.x - origin.x, y: y))
    }

    func compare(_ position: UITextPosition, to other: UITextPosition) -> ComparisonResult {
        guard let a = position as? PagePosition, let b = other as? PagePosition else { return .orderedSame }
        return a.offset < b.offset ? .orderedAscending : a.offset > b.offset ? .orderedDescending : .orderedSame
    }

    func offset(from: UITextPosition, to: UITextPosition) -> Int {
        guard let from = from as? PagePosition, let to = to as? PagePosition else { return 0 }
        return to.offset - from.offset
    }

    func position(within range: UITextRange, farthestIn direction: UITextLayoutDirection) -> UITextPosition? {
        direction == .left || direction == .up ? range.start : range.end
    }

    func characterRange(byExtending position: UITextPosition, in direction: UITextLayoutDirection) -> UITextRange? {
        self.position(from: position, in: direction, offset: 1).flatMap { textRange(from: position, to: $0) }
    }

    func baseWritingDirection(for position: UITextPosition, in direction: UITextStorageDirection) -> NSWritingDirection { .natural }
    func setBaseWritingDirection(_ writingDirection: NSWritingDirection, for range: UITextRange) {}

    func firstRect(for range: UITextRange) -> CGRect {
        guard let range = range as? PageRange else { return .null }
        return rects(range).first ?? caret(range.from)
    }

    func caretRect(for position: UITextPosition) -> CGRect {
        guard let position = position as? PagePosition else { return .zero }
        return caret(position.offset)
    }

    private func rects(_ range: PageRange) -> [CGRect] {
        var rects: [CGRect] = []
        for line in lines where line.offset < range.to && line.offset + line.leaf.text.length >= range.from {
            let from = max(range.from - line.offset, 0)
            let to = min(range.to - line.offset, line.leaf.text.length)
            let origin = CGPoint(x: line.leaf.origin.x, y: line.section.y + line.leaf.origin.y)
            let own = from < to ? line.leaf.rects(NSRange(location: from, length: to - from)) : [CGRect(x: 0, y: 0, width: 8, height: line.leaf.line)]
            rects += own.map { $0.offsetBy(dx: origin.x, dy: origin.y) }
        }
        return rects
    }

    func selectionRects(for range: UITextRange) -> [UITextSelectionRect] {
        guard let range = range as? PageRange, !range.isEmpty else { return [] }
        let rects = rects(range)
        return rects.enumerated().map { PageSelectionRect($0.element, first: $0.offset == 0, last: $0.offset == rects.count - 1) }
    }

    private func closest(_ point: CGPoint) -> Int {
        func distance(_ line: Line) -> CGFloat {
            let top = line.section.y + line.leaf.origin.y
            return max(top - point.y, point.y - top - line.leaf.height, 0)
        }
        guard let line = lines.min(by: { distance($0) < distance($1) }) else { return 0 }
        let y = point.y - line.section.y - line.leaf.origin.y
        return line.offset + line.leaf.character(at: CGPoint(x: point.x - line.leaf.origin.x, y: min(max(y, 0), line.leaf.height - 1)))
    }

    func closestPosition(to point: CGPoint) -> UITextPosition? { PagePosition(closest(point)) }

    func closestPosition(to point: CGPoint, within range: UITextRange) -> UITextPosition? {
        guard let range = range as? PageRange else { return nil }
        return PagePosition(min(max(closest(point), range.from), range.to))
    }

    func characterRange(at point: CGPoint) -> UITextRange? {
        guard let line = text(at: point), line.leaf.text.length > 0 else { return nil }
        let within = min(closest(point) - line.offset, line.leaf.text.length - 1)
        let range = line.leaf.text.rangeOfComposedCharacterSequence(at: max(within, 0))
        return PageRange(line.offset + range.location, line.offset + NSMaxRange(range))
    }

    // MARK: The edit menu

    override func canPerformAction(_ action: Selector, withSender sender: Any?) -> Bool {
        let hasSelection = selection.isText && selection.anchor != selection.head || selection.kind == .node
        switch action {
        case #selector(copy(_:)), #selector(cut(_:)): return hasSelection
        case #selector(paste(_:)), #selector(pasteAndMatchStyle(_:)): return UIPasteboard.general.hasStrings
        case #selector(select(_:)): return hasText && !hasSelection
        case #selector(selectAll(_:)): return hasText
        case #selector(pressed(_:)): return true
        default: return false
        }
    }

    private func writeClip() {
        guard let clip = delegate?.canvasClip(self) else { return }
        UIPasteboard.general.setItems([["public.utf8-plain-text": clip.text, "public.html": clip.html]])
    }

    override func copy(_ sender: Any?) { writeClip() }

    override func cut(_ sender: Any?) {
        writeClip()
        ask("cut")
    }

    private func paste(plain: Bool) {
        let board = UIPasteboard.general
        var args: [String: JSONValue] = ["plain": .bool(plain)]
        if let text = board.string { args["text"] = .string(text) }
        if let data = board.data(forPasteboardType: "public.html"), let html = String(data: data, encoding: .utf8) { args["html"] = .string(html) }
        ask("paste", args)
    }

    override func paste(_ sender: Any?) { paste(plain: false) }
    override func pasteAndMatchStyle(_ sender: Any?) { paste(plain: true) }

    override func selectAll(_ sender: Any?) {
        ask("select", ["anchor": .number(Double(place(0))), "head": .number(Double(place(length)))])
    }

    override func select(_ sender: Any?) {
        let caret = PagePosition(offset(selection.head))
        let word = tokenizer.rangeEnclosingPosition(caret, with: .word, inDirection: .storage(.backward))
            ?? tokenizer.rangeEnclosingPosition(caret, with: .word, inDirection: .storage(.forward))
        if let word { selectedTextRange = word }
    }

    func editMenu(for textRange: UITextRange, suggestedActions: [UIMenuElement]) -> UIMenu? {
        guard let range = textRange as? PageRange else { return nil }
        var children = suggestedActions
        if let (line, word) = misspelling(range) {
            let guesses = UITextChecker().guesses(forWordRange: word, in: line.leaf.text as String, language: Self.language) ?? []
            let actions = guesses.prefix(3).map { guess in
                UIAction(title: guess) { [weak self] _ in
                    self?.replace(PageRange(line.offset + word.location, line.offset + NSMaxRange(word)), withText: guess)
                }
            }
            children.insert(UIMenu(options: .displayInline, children: actions), at: 0)
        }
        if !range.isEmpty {
            func key(_ title: String, _ symbol: String, _ key: String) -> UIAction {
                UIAction(title: title, image: UIImage(systemName: symbol)) { [weak self] _ in self?.ask("key", ["key": .string(key)]) }
            }
            let link = UIAction(title: "Link", image: UIImage(systemName: "link")) { [weak self] _ in
                self.map { $0.delegate?.canvasEditsLink($0) }
            }
            children.append(UIMenu(options: .displayInline, children: [key("Bold", "bold", "Mod-b"), key("Italic", "italic", "Mod-i"), link]))
        }
        return UIMenu(children: children)
    }

    // MARK: Spelling

    private static let language = UITextChecker.availableLanguages.first { Locale.preferredLanguages.first?.hasPrefix($0.prefix(2)) == true } ?? "en_US"

    private func misspelling(_ range: PageRange) -> (Line, NSRange)? {
        guard let line = line(atOffset: range.from) else { return nil }
        let within = NSRange(location: range.from - line.offset, length: range.to - range.from)
        let word = line.leaf.misspelled.first { NSLocationInRange(within.location, NSRange(location: $0.location, length: $0.length + 1)) && NSMaxRange(within) <= NSMaxRange($0) }
        return word.map { (line, $0) }
    }

    /// Marks misspelled words once typing pauses.
    private func checkSpelling() {
        spellTask?.cancel()
        spellTask = Task { [weak self] in
            try? await Task.sleep(for: .milliseconds(500))
            let checker = UITextChecker()
            for line in self?.lines ?? [] {
                guard !Task.isCancelled, let self else { return }
                let leaf = line.leaf
                let text = leaf.text as String
                guard !leaf.isCode, !text.isEmpty else { continue }
                let found: [NSRange]
                if let known = self.spelled[text] {
                    found = known
                } else {
                    var ranges: [NSRange] = []
                    var from = 0
                    while from < leaf.text.length {
                        let range = checker.rangeOfMisspelledWord(in: text, range: NSRange(location: 0, length: leaf.text.length), startingAt: from, wrap: false, language: Self.language)
                        guard range.location != NSNotFound else { break }
                        if !leaf.codeRanges.contains(where: { NSIntersectionRange($0, range).length > 0 }) { ranges.append(range) }
                        from = NSMaxRange(range)
                    }
                    found = ranges
                    self.spelled[text] = ranges
                    await Task.yield()
                }
                if leaf.misspelled != found {
                    leaf.misspelled = found
                    self.views.values.first { $0.leaf === leaf }?.setNeedsDisplay()
                }
            }
        }
    }

    /// Of a leaf's characters, where the caret is now.
    func caretOffset(in leaf: PageLeaf) -> Int? {
        guard isFirstResponder, selection.isText, let line = line(atPlace: selection.head), line.leaf === leaf else { return nil }
        return line.leaf.offset(selection.head - line.place)
    }

    /// What a search found in a leaf, and whether it's the one it's at.
    func matches(in leaf: PageLeaf, of section: PageSection) -> [(NSRange, Bool)] {
        let start = section.start + leaf.at
        return matches.enumerated().compactMap { index, match in
            guard match.lowerBound >= start, match.upperBound <= start + leaf.size else { return nil }
            let from = leaf.offset(match.lowerBound - start)
            return (NSRange(location: from, length: leaf.offset(match.upperBound - start) - from), index == currentMatch)
        }
    }
}

extension PageCanvas: UITextInteractionDelegate {
    func interactionShouldBegin(_ interaction: UITextInteraction, at point: CGPoint) -> Bool {
        if isOnAtom(point) { return false }
        // Between two components there's no text, until someone writes there.
        if text(at: point) == nil, let place = gap(at: point) {
            ask("writeAt", ["position": .number(Double(place))])
        }
        return true
    }

    private func gap(at point: CGPoint) -> Int? {
        for (index, section) in sections.enumerated() where index > 0 {
            let above = sections[index - 1]
            let isBetween = point.y > above.y + above.height && point.y < section.y
            if isBetween, above.leaves.isEmpty || above.block.kind == .component, section.leaves.isEmpty || section.block.kind == .component {
                return section.start
            }
        }
        return nil
    }
}

// MARK: Dragging

/// A node of this page on its way to another place in it.
private struct DraggedNode { let id: Int }

extension PageCanvas: UIDragInteractionDelegate, UIDropInteractionDelegate {
    func dragInteraction(_ interaction: UIDragInteraction, itemsForBeginning session: UIDragSession) -> [UIDragItem] {
        let point = session.location(in: self)
        guard let id = node(under: point), isOnAtom(point) else { return [] }
        let item = UIDragItem(itemProvider: NSItemProvider(object: "" as NSString))
        item.localObject = DraggedNode(id: id)
        return [item]
    }

    func dragInteraction(_ interaction: UIDragInteraction, previewForLifting item: UIDragItem, session: UIDragSession) -> UITargetedDragPreview? {
        guard let node = item.localObject as? DraggedNode, let rect = rect(ofNode: node.id) else { return nil }
        let shown = rect.intersection(visible)
        guard !shown.isEmpty, let snapshot = content.resizableSnapshotView(from: shown, afterScreenUpdates: false, withCapInsets: .zero) else { return nil }
        let parameters = UIDragPreviewParameters()
        parameters.backgroundColor = style.background
        parameters.visiblePath = UIBezierPath(roundedRect: snapshot.bounds, cornerRadius: style.radius)
        return UITargetedDragPreview(view: snapshot, parameters: parameters, target: UIDragPreviewTarget(container: self, center: CGPoint(x: shown.midX, y: shown.midY)))
    }

    func dragInteraction(_ interaction: UIDragInteraction, sessionWillBegin session: UIDragSession) {
        guard let node = session.items.first?.localObject as? DraggedNode else { return }
        dragged = node.id
        dropPlaces = delegate?.canvas(self, placesFor: node.id) ?? []
        for view in views.values where view.node == node.id { view.alpha = 0.4 }
    }

    func dragInteraction(_ interaction: UIDragInteraction, session: UIDragSession, didEndWith operation: UIDropOperation) {
        dragged = nil
        dropPlaces = []
        dropLine.isHidden = true
        views.values.forEach { $0.alpha = 1 }
        delegate?.canvasEndedDrag(self)
    }

    func dragInteraction(_ interaction: UIDragInteraction, sessionIsRestrictedToDraggingApplication session: UIDragSession) -> Bool { true }

    func dropInteraction(_ interaction: UIDropInteraction, canHandle session: UIDropSession) -> Bool {
        session.localDragSession?.items.first?.localObject is DraggedNode
    }

    /// The nearest place between blocks that takes what's dragged. Of those as
    /// near, the one deepest in, whose line is the shortest.
    private func seam(at point: CGPoint) -> (place: Int, rect: CGRect)? {
        var best: (place: Int, rect: CGRect, distance: CGFloat)?
        func offer(_ place: Int, _ rect: CGRect) {
            guard dropPlaces.contains(place) else { return }
            let beside = max(rect.minX - point.x, point.x - rect.maxX, 0)
            let distance = abs(rect.midY - point.y) + beside * 2
            if best == nil || distance < best!.distance - 0.5 || abs(distance - best!.distance) <= 0.5 && rect.width < best!.rect.width {
                best = (place, rect, distance)
            }
        }
        for section in sections {
            for seam in section.seams {
                offer(section.start + seam.at, CGRect(x: seam.x, y: section.y + seam.y - 1.5, width: seam.width, height: 3))
            }
        }
        if let last = sections.last {
            offer(last.start + last.block.size, CGRect(x: 0, y: last.y + last.height + 4, width: bounds.width, height: 3))
        }
        return best.map { ($0.place, $0.rect) }
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidUpdate session: UIDropSession) -> UIDropProposal {
        guard dragged != nil, let seam = seam(at: session.location(in: self)) else {
            dropLine.isHidden = true
            return UIDropProposal(operation: .cancel)
        }
        dropLine.backgroundColor = style.accent
        bringSubviewToFront(dropLine)
        if dropLine.isHidden || dropLine.frame != seam.rect {
            if !dropLine.isHidden { UISelectionFeedbackGenerator().selectionChanged() }
            dropLine.frame = seam.rect
            dropLine.isHidden = false
        }
        return UIDropProposal(operation: .move)
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidExit session: UIDropSession) { dropLine.isHidden = true }

    func dropInteraction(_ interaction: UIDropInteraction, performDrop session: UIDropSession) {
        guard let dragged, let seam = seam(at: session.location(in: self)) else { return }
        dropLine.isHidden = true
        ask("move", ["id": .number(Double(dragged)), "to": .number(Double(seam.place))])
    }
}
