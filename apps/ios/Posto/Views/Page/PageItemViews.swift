import SwiftUI
import UIKit

/// Draws one of a section's items. Views are kept while what they draw is on
/// the screen, so an edit elsewhere leaves them alone.
class PageItemView: UIView {
    /// The text it draws, or the node it's of.
    fileprivate(set) var leaf: PageLeaf?
    fileprivate(set) var node: Int?

    private static func kind(for content: PageItem.Content) -> PageItemView.Type {
        switch content {
        case .text: PageTextView.self
        case .marker, .slotName: PageLabelView.self
        case .checkbox: PageCheckView.self
        case .frame: PageFrameView.self
        case .image: PagePictureView.self
        case .chip, .pill: PageChipView.self
        case .source: PageSourceView.self
        case .table: PageTableView.self
        case .component: PageComponentView.self
        case .adders: PageAddersView.self
        }
    }

    static func make(for content: PageItem.Content) -> PageItemView { kind(for: content).init(frame: .zero) }

    override required init(frame: CGRect) { super.init(frame: frame) }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    func takes(_ content: PageItem.Content) -> Bool { Self.kind(for: content) == type(of: self) }
    func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {}
}

private final class PageTextView: PageItemView {
    private weak var section: PageSection?
    private weak var canvas: PageCanvas?
    private var placeholder: String?
    private var wasComposed = false

    required init(frame: CGRect) {
        super.init(frame: frame)
        isOpaque = false
        backgroundColor = .clear
        contentMode = .redraw
        isUserInteractionEnabled = false
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        guard case .text(let leaf, let placeholder) = content else { return }
        self.section = section
        self.canvas = canvas
        let isComposed = canvas.composed(in: leaf, of: section) != nil
        if isComposed || wasComposed { setNeedsDisplay() }
        wasComposed = isComposed
        guard leaf !== self.leaf || placeholder != self.placeholder else { return }
        self.leaf = leaf
        self.placeholder = placeholder
        isAccessibilityElement = true
        accessibilityTraits = leaf.isHeading ? [.staticText, .header] : .staticText
        accessibilityLabel = leaf.text.length > 0 ? leaf.spoken : placeholder ?? "Empty paragraph"
        setNeedsDisplay()
    }

    /// VoiceOver's double tap: write here.
    override func accessibilityActivate() -> Bool {
        guard let canvas, let section, let leaf else { return false }
        canvas.write(at: section.start + leaf.at + leaf.size)
        return true
    }

    override func draw(_ rect: CGRect) {
        guard let leaf, let canvas, let section else { return }
        let style = canvas.style
        if leaf.text.length == 0 {
            guard let placeholder else { return }
            let text = style.body
            let y = (leaf.line - text.font.lineHeight) / 2
            (placeholder as NSString).draw(at: CGPoint(x: 0, y: y), withAttributes: [.font: text.font, .foregroundColor: style.faint])
            return
        }
        style.codeBackground.setFill()
        for range in leaf.codeRanges {
            for part in leaf.rects(range) {
                let pill = part.insetBy(dx: -3, dy: max((part.height - style.codeFont.lineHeight - 5) / 2, 0))
                UIBezierPath(roundedRect: pill, cornerRadius: style.codeRadius).fill()
            }
        }
        for (range, isCurrent) in canvas.matches(in: leaf, of: section) {
            style.highlight.withAlphaComponent(style.highlight.cgColor.alpha * (isCurrent ? 1 : 0.4)).setFill()
            leaf.rects(range).forEach { UIBezierPath(roundedRect: $0, cornerRadius: 3).fill() }
        }
        if let composed = canvas.composed(in: leaf, of: section) {
            style.body.color.setFill()
            for part in leaf.rects(composed) {
                UIRectFill(CGRect(x: part.minX, y: (part.midY + style.body.font.pointSize * 0.62).rounded(), width: part.width, height: 1))
            }
        }
        let glyphs = leaf.layout.glyphRange(for: leaf.container)
        leaf.layout.drawBackground(forGlyphRange: glyphs, at: .zero)
        leaf.layout.drawGlyphs(forGlyphRange: glyphs, at: .zero)
        // Not the word that's still being typed.
        let caret = canvas.caretOffset(in: leaf)
        style.error.setStroke()
        for word in leaf.misspelled where NSMaxRange(word) <= leaf.text.length {
            if let caret, caret >= word.location, caret <= NSMaxRange(word) { continue }
            for part in leaf.rects(word) {
                let line = UIBezierPath()
                let y = part.midY + style.body.font.pointSize * 0.62
                line.move(to: CGPoint(x: part.minX + 1, y: y))
                line.addLine(to: CGPoint(x: part.maxX - 1, y: y))
                line.lineWidth = 2
                line.lineCapStyle = .round
                line.setLineDash([0.1, 4], count: 2, phase: 0)
                line.stroke()
            }
        }
    }
}

private final class PageLabelView: PageItemView {
    private let label = UILabel()

    required init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        addSubview(label)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() { label.frame = bounds }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        switch content {
        case .marker(let text, let style):
            label.text = text
            label.font = style.font
            label.textColor = style.color
            label.textAlignment = .right
        case .slotName(let name):
            label.text = name
            label.font = canvas.style.mono(12)
            label.textColor = canvas.style.muted
            label.textAlignment = .natural
        default: break
        }
    }
}

private final class PageCheckView: PageItemView {
    private let button = UIButton(type: .system)

    required init(frame: CGRect) {
        super.init(frame: frame)
        addSubview(button)
        button.accessibilityLabel = "Done"
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() { button.frame = bounds }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        guard case .checkbox(let checked, let at) = content else { return }
        let configuration = UIImage.SymbolConfiguration(pointSize: 18, weight: .regular)
        button.setImage(UIImage(systemName: checked ? "checkmark.circle.fill" : "circle", withConfiguration: configuration), for: .normal)
        button.tintColor = checked ? canvas.style.accent : canvas.style.faint
        button.accessibilityValue = checked ? "On" : "Off"
        button.removeTarget(nil, action: nil, for: .allEvents)
        button.removeAction(identifiedBy: .init("check"), for: .touchUpInside)
        button.addAction(UIAction(identifier: .init("check")) { [weak canvas, weak section] _ in
            guard let canvas, let section else { return }
            UIImpactFeedbackGenerator(style: .light).impactOccurred()
            canvas.ask("checkTask", ["position": .number(Double(section.start + at)), "checked": .bool(!checked)])
        }, for: .touchUpInside)
    }
}

final class PageFrameView: PageItemView {
    private var shape: PageStyle.Frame?

    required init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        isOpaque = false
        backgroundColor = .clear
        contentMode = .redraw
        registerForTraitChanges([UITraitUserInterfaceStyle.self]) { (view: PageFrameView, _) in view.setNeedsDisplay() }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        guard case .frame(let shape) = content else { return }
        self.shape = shape
        setNeedsDisplay()
    }

    override func draw(_ rect: CGRect) {
        guard let shape else { return }
        let width = shape.border?.width ?? 0
        let radius = min(shape.radius, bounds.height / 2)
        let path = UIBezierPath(roundedRect: bounds.insetBy(dx: width / 2, dy: width / 2), cornerRadius: radius)
        if let background = shape.background {
            background.setFill()
            path.fill()
        }
        if let border = shape.border, border.width > 0 {
            border.color.setStroke()
            path.lineWidth = border.width
            path.stroke()
        }
        if let left = shape.left, left.width > 0 {
            left.color.setFill()
            UIBezierPath(roundedRect: CGRect(x: 0, y: 0, width: left.width, height: bounds.height), cornerRadius: left.width / 2).fill()
        }
        if let bottom = shape.bottom, bottom.width > 0 {
            bottom.color.setFill()
            UIRectFill(CGRect(x: 0, y: bounds.maxY - bottom.width, width: bounds.width, height: bottom.width))
        }
    }
}

/// Loads a picture into an image view, and says how large it is.
@MainActor
private final class PictureLoader {
    private var task: Task<Void, Never>?
    private(set) var path: String?

    func load(_ path: String?, into view: UIImageView, pixels: Int, missing: @escaping () -> Void, done: @escaping (CGSize) -> Void = { _ in }) {
        guard path != self.path else { return }
        self.path = path
        task?.cancel()
        guard let path else {
            view.image = nil
            return missing()
        }
        task = Task {
            let image = path.hasPrefix("http")
                ? await ThumbnailCache.shared.image(url: path, maxPixels: pixels)
                : await ThumbnailCache.shared.image(path: path, maxPixels: pixels)
            guard !Task.isCancelled else { return }
            guard let image else {
                view.image = nil
                return missing()
            }
            view.image = UIImage(cgImage: image)
            done(CGSize(width: image.width, height: image.height))
        }
    }
}

private final class PagePictureView: PageItemView {
    private let picture = UIImageView()
    private let label = UILabel()
    private let loader = PictureLoader()
    private var opens: (() -> Void)?

    required init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        picture.contentMode = .scaleAspectFill
        addSubview(picture)
        label.textAlignment = .center
        label.numberOfLines = 2
        addSubview(label)
        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped)))
        isAccessibilityElement = true
        accessibilityTraits = [.image, .button]
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        picture.frame = bounds
        label.frame = bounds.insetBy(dx: 12, dy: 8)
    }

    @objc private func tapped() { opens?() }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        guard case .image(let image) = content else { return }
        node = image.id
        opens = { [weak canvas] in canvas.map { $0.delegate?.canvas($0, opensImage: image) } }
        layer.cornerRadius = canvas.style.imageRadius
        layer.cornerCurve = .continuous
        accessibilityLabel = image.alt.isEmpty ? "Image" : image.alt
        label.font = canvas.style.interface(14, .regular)
        label.textColor = canvas.style.muted
        let isSelected = canvas.isSelected(image.id)
        layer.borderWidth = isSelected ? 2 : 0
        layer.borderColor = canvas.style.accent.resolvedColor(with: canvas.traitCollection).cgColor
        if image.path != loader.path { backgroundColor = canvas.style.raised }
        loader.load(image.path, into: picture, pixels: 1600) { [weak self] in
            self?.label.text = image.alt.isEmpty ? (image.src as NSString).lastPathComponent : image.alt
        } done: { [weak self, weak canvas] size in
            self?.label.text = nil
            self?.backgroundColor = .clear
            if let path = image.path { canvas?.pictureLoaded(path, size) }
        }
    }
}

private final class PageChipView: PageItemView {
    private let button = UIButton(type: .system)

    required init(frame: CGRect) {
        super.init(frame: frame)
        addSubview(button)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() { button.frame = bounds }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        let symbol: String
        let title: String
        var opens = true
        switch content {
        case .chip(let chip):
            node = chip.id
            title = chip.label
            symbol = chip.kind == .component ? "square.stack.3d.up" : chip.kind == .source ? "curlybraces" : "chevron.left.forwardslash.chevron.right"
        case .pill(let id, let name, let label):
            node = id
            title = label
            symbol = name
            opens = id != nil
        default: return
        }
        var configuration = UIButton.Configuration.plain()
        configuration.image = UIImage(systemName: symbol, withConfiguration: UIImage.SymbolConfiguration(pointSize: 10, weight: .medium))
        configuration.imagePadding = 4
        configuration.contentInsets = .init(top: 0, leading: 8, bottom: 0, trailing: 8)
        configuration.background.backgroundColor = canvas.style.raised
        configuration.background.cornerRadius = bounds.height / 2
        configuration.background.strokeColor = canvas.style.border
        configuration.background.strokeWidth = 1
        configuration.baseForegroundColor = canvas.style.muted
        var text = AttributedString(title)
        text.font = canvas.style.mono(13)
        text.foregroundColor = canvas.style.body.color
        configuration.attributedTitle = text
        configuration.titleLineBreakMode = .byTruncatingTail
        button.configuration = configuration
        button.isUserInteractionEnabled = opens
        button.removeAction(identifiedBy: .init("open"), for: .touchUpInside)
        button.addAction(UIAction(identifier: .init("open")) { [weak self, weak canvas] _ in
            guard let canvas, let id = self?.node else { return }
            canvas.delegate?.canvas(canvas, opens: id)
        }, for: .touchUpInside)
    }
}

private final class PageSourceView: PageItemView {
    private let label = UILabel()
    private weak var canvas: PageCanvas?

    required init(frame: CGRect) {
        super.init(frame: frame)
        label.numberOfLines = 0
        addSubview(label)
        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped)))
        layer.cornerCurve = .continuous
        layer.borderWidth = 1
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() { label.frame = bounds.insetBy(dx: 12, dy: 10) }

    @objc private func tapped() {
        if let canvas, let node { canvas.delegate?.canvas(canvas, opens: node) }
    }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        guard case .source(let id, let text) = content else { return }
        self.canvas = canvas
        node = id
        label.text = text
        label.font = canvas.style.mono(13)
        label.textColor = canvas.style.muted
        backgroundColor = canvas.style.raised
        layer.cornerRadius = canvas.style.radius
        layer.borderColor = canvas.style.border.resolvedColor(with: canvas.traitCollection).cgColor
    }
}

private final class PageTableView: PageItemView {
    private let scroll = UIScrollView()
    private let grid = GridView()

    private final class GridView: UIView {
        var table: PageTable?
        var widths: [CGFloat] = []
        var heights: [CGFloat] = []
        var style: PageStyle?

        override func draw(_ rect: CGRect) {
            guard let table, let style else { return }
            let shape = UIBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), cornerRadius: style.radius)
            shape.addClip()
            style.raised.setFill()
            UIRectFill(CGRect(x: 0, y: 0, width: bounds.width, height: heights.first ?? 0))
            var y: CGFloat = 0
            for (index, row) in ([table.header] + table.rows).enumerated() {
                var x: CGFloat = 0
                for (column, width) in widths.enumerated() {
                    let paragraph = NSMutableParagraphStyle()
                    let align = table.columns.indices.contains(column) ? table.columns[column] : "left"
                    paragraph.alignment = align == "center" ? .center : align == "right" ? .right : .natural
                    let text = row.indices.contains(column) ? row[column] : ""
                    (text as NSString).draw(
                        with: CGRect(x: x + 12, y: y + 9, width: width - 24, height: heights[index] - 18),
                        options: [.usesLineFragmentOrigin],
                        attributes: [.font: style.interface(15, index == 0 ? .medium : .regular), .foregroundColor: style.body.color, .paragraphStyle: paragraph],
                        context: nil
                    )
                    x += width
                    style.border.setFill()
                    if column < widths.count - 1 { UIRectFill(CGRect(x: x, y: y, width: 1, height: heights[index])) }
                }
                y += heights[index]
                if index < heights.count - 1 { UIRectFill(CGRect(x: 0, y: y, width: bounds.width, height: 1)) }
            }
            style.border.setStroke()
            shape.lineWidth = 1
            shape.stroke()
        }
    }

    required init(frame: CGRect) {
        super.init(frame: frame)
        grid.backgroundColor = .clear
        grid.contentMode = .redraw
        scroll.showsHorizontalScrollIndicator = false
        scroll.addSubview(grid)
        addSubview(scroll)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        scroll.frame = bounds
        grid.frame = CGRect(x: 0, y: 0, width: grid.widths.reduce(0, +), height: bounds.height)
        scroll.contentSize = grid.bounds.size
        scroll.isScrollEnabled = grid.bounds.width > bounds.width + 1
    }

    /// The cells for VoiceOver, each with what its column is called.
    private func cells(_ table: PageTable, _ widths: [CGFloat], _ heights: [CGFloat]) -> [UIAccessibilityElement] {
        var cells: [UIAccessibilityElement] = []
        var y: CGFloat = 0
        for (index, row) in ([table.header] + table.rows).enumerated() where heights.indices.contains(index) {
            var x: CGFloat = 0
            for (column, width) in widths.enumerated() {
                let cell = UIAccessibilityElement(accessibilityContainer: grid)
                let text = row.indices.contains(column) ? row[column] : ""
                let name = index > 0 && table.header.indices.contains(column) ? table.header[column] : ""
                cell.accessibilityLabel = [name, text.isEmpty ? "Empty" : text].filter { !$0.isEmpty }.joined(separator: ", ")
                cell.accessibilityTraits = index == 0 ? [.staticText, .header] : .staticText
                cell.accessibilityFrameInContainerSpace = CGRect(x: x, y: y, width: width, height: heights[index])
                cells.append(cell)
                x += width
            }
            y += heights[index]
        }
        return cells
    }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        guard case .table(let table, let widths, let heights) = content else { return }
        grid.table = table
        grid.widths = widths
        grid.heights = heights
        grid.style = canvas.style
        grid.setNeedsDisplay()
        grid.accessibilityElements = cells(table, widths, heights)
        setNeedsLayout()
    }
}

/// A component's name, what tells it from others, its picture and its menu.
/// What's in it is drawn over this by its own views.
private final class PageComponentView: PageItemView {
    private let title = UILabel()
    private let name = UILabel()
    private let values = UILabel()
    private let picture = UIImageView()
    private let menu = UIButton(type: .system)
    private let loader = PictureLoader()
    private weak var canvas: PageCanvas?
    private var component: PageComponent?
    private var line: CGFloat = 0
    private let tint = UIView()
    private lazy var opener = Opener(accessibilityContainer: self)

    /// The component itself, for VoiceOver.
    private final class Opener: UIAccessibilityElement {
        weak var canvas: PageCanvas?
        var node: Int?

        override func accessibilityActivate() -> Bool {
            guard let canvas, let node else { return false }
            canvas.delegate?.canvas(canvas, opens: node)
            return true
        }
    }

    required init(frame: CGRect) {
        super.init(frame: frame)
        tint.isUserInteractionEnabled = false
        tint.layer.cornerCurve = .continuous
        [tint, title, name, values, picture, menu].forEach(addSubview)
        picture.contentMode = .scaleAspectFill
        picture.clipsToBounds = true
        picture.layer.cornerRadius = 8
        picture.layer.cornerCurve = .continuous
        picture.isUserInteractionEnabled = true
        picture.addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(pictureTapped)))
        addGestureRecognizer(UITapGestureRecognizer(target: self, action: #selector(tapped)))
        menu.setImage(UIImage(systemName: "ellipsis", withConfiguration: UIImage.SymbolConfiguration(pointSize: 15, weight: .medium)), for: .normal)
        menu.showsMenuAsPrimaryAction = true
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        guard let component else { return }
        let inset: CGFloat = component.container ? 0 : 12
        let top: CGFloat = component.container ? 7 : 10
        tint.frame = component.container ? bounds.insetBy(dx: -6, dy: 0) : bounds
        menu.frame = CGRect(x: bounds.maxX - 44, y: top - 9, width: 44, height: 44)
        var x = inset
        if component.picture != nil {
            picture.frame = CGRect(x: x, y: 10, width: 72, height: 54)
            x += 84
        }
        opener.accessibilityFrameInContainerSpace = CGRect(x: 0, y: 0, width: menu.frame.minX, height: max(line + top, 44))
        guard line > 0 else { return }
        let room = menu.frame.minX - x
        let named = !name.isHidden
        let nameWidth = named ? name.intrinsicContentSize.width : 0
        let titleWidth = title.isHidden ? 0 : min(title.intrinsicContentSize.width, max(room - (named ? nameWidth + 8 : 0), room * 0.4))
        title.frame = CGRect(x: x, y: top, width: titleWidth, height: line)
        let after = title.isHidden ? x : title.frame.maxX + 8
        name.frame = CGRect(x: after, y: top, width: max(min(nameWidth, menu.frame.minX - after), 0), height: line)
        values.frame = CGRect(x: x, y: top + line - 2, width: room, height: max(19, values.font.lineHeight + 3))
    }

    @objc private func tapped() {
        guard let canvas, let node, component?.hasProps == true else { return }
        canvas.delegate?.canvas(canvas, opens: node)
    }

    @objc private func pictureTapped() {
        guard let canvas, let node, let picture = component?.picture else { return }
        guard picture.picks else { return tapped() }
        canvas.delegate?.canvas(canvas, picksPictureOf: node, prop: picture.prop)
    }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesBegan(touches, with: event)
        if component?.hasProps == true { press(true) }
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesEnded(touches, with: event)
        press(false)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesCancelled(touches, with: event)
        press(false)
    }

    private func press(_ isPressed: Bool) {
        guard let canvas, let node else { return }
        let selected = canvas.isSelected(node)
        UIView.animate(withDuration: isPressed ? 0.05 : 0.25) {
            self.tint.backgroundColor = isPressed ? canvas.style.raised : selected ? canvas.style.accent.withAlphaComponent(0.08) : .clear
        }
    }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        guard case .component(let id, let component, let line) = content else { return }
        let style = canvas.style
        self.canvas = canvas
        self.component = component
        self.line = line
        node = id
        title.text = component.label
        title.font = style.interface(16, .semibold)
        title.textColor = style.body.color
        title.isHidden = component.label == nil || line == 0
        name.text = component.name
        name.font = style.mono(component.label == nil ? 14 : 12.5)
        name.textColor = component.label == nil ? style.body.color : style.muted
        name.isHidden = line == 0 || !component.named && !component.container && component.label != nil
        values.text = component.values
        values.font = style.interface(13, .regular)
        values.textColor = style.muted
        values.isHidden = line == 0
        menu.tintColor = style.muted
        menu.accessibilityLabel = "Actions for \(component.title)"
        picture.isHidden = component.picture == nil
        picture.backgroundColor = style.raised
        loader.load(component.picture?.path, into: picture, pixels: 320, missing: {})
        let isSelected = canvas.isSelected(id)
        tint.layer.cornerRadius = style.radius
        tint.backgroundColor = isSelected ? style.accent.withAlphaComponent(0.08) : .clear
        tint.layer.borderWidth = isSelected ? 1.5 : 0
        tint.layer.borderColor = style.accent.resolvedColor(with: canvas.traitCollection).cgColor
        menu.menu = Self.menu(id, component, canvas)
        // Its text is in views of its own, over this.
        title.isAccessibilityElement = false
        name.isAccessibilityElement = false
        values.isAccessibilityElement = false
        opener.canvas = canvas
        opener.node = component.hasProps ? id : nil
        opener.accessibilityLabel = [component.title, component.name].reduce(into: [String]()) { if !$0.contains($1) { $0.append($1) } }.joined(separator: ", ")
        opener.accessibilityValue = component.values
        opener.accessibilityTraits = component.hasProps ? .button : .staticText
        accessibilityElements = [opener, menu]
        setNeedsLayout()
    }

    /// What can be done without dragging.
    private static func menu(_ id: Int, _ component: PageComponent, _ canvas: PageCanvas) -> UIMenu {
        func add(_ title: String, _ symbol: String, _ spot: PageSpot) -> UIAction {
            UIAction(title: title, image: UIImage(systemName: symbol)) { [weak canvas] _ in
                canvas?.ask("add", ["place": PagePlace(id: id, spot: spot).json])
            }
        }
        func act(_ title: String, _ symbol: String, _ act: String, _ attributes: UIMenuElement.Attributes = []) -> UIAction {
            UIAction(title: title, image: UIImage(systemName: symbol), attributes: attributes) { [weak canvas] _ in
                canvas?.ask("act", ["id": .number(Double(id)), "act": .string(act)])
            }
        }
        var adds = [add("Add Above…", "arrow.up.to.line", .above)]
        if !component.slots.isEmpty { adds.append(add("Add Inside…", "plus", .inside(0))) }
        adds.append(add("Add Below…", "arrow.down.to.line", .below))
        var groups: [UIMenuElement] = [
            UIMenu(options: .displayInline, children: adds),
            UIMenu(options: .displayInline, children: [act("Move Up", "arrow.up", "moveUp"), act("Move Down", "arrow.down", "moveDown"), act("Duplicate", "plus.square.on.square", "duplicate")]),
            UIMenu(options: .displayInline, children: [act("Delete", "trash", "delete", .destructive)]),
        ]
        if component.hasProps {
            groups.insert(UIAction(title: "Edit", image: UIImage(systemName: "slider.horizontal.3")) { [weak canvas] _ in
                canvas.map { $0.delegate?.canvas($0, opens: id) }
            }, at: 0)
        }
        return UIMenu(children: groups)
    }
}

/// Adds to the end of a slot: what's usual there, or any component.
private final class PageAddersView: PageItemView {
    private let scroll = UIScrollView()
    private var buttons: [UIButton] = []

    required init(frame: CGRect) {
        super.init(frame: frame)
        scroll.showsHorizontalScrollIndicator = false
        scroll.clipsToBounds = false
        addSubview(scroll)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    override func layoutSubviews() {
        scroll.frame = bounds
        var x: CGFloat = 0
        for button in buttons {
            let width = button.intrinsicContentSize.width
            button.frame = CGRect(x: x, y: 0, width: width, height: bounds.height)
            x += width + 8
        }
        scroll.contentSize = CGSize(width: max(x - 8, 0), height: bounds.height)
    }

    override func show(_ content: PageItem.Content, in section: PageSection, canvas: PageCanvas) {
        guard case .adders(let id, let slot, let usual) = content else { return }
        buttons.forEach { $0.removeFromSuperview() }
        let place = PagePlace(id: id, spot: .inside(slot)).json
        func button(_ title: String, _ component: SiteComponent?) -> UIButton {
            var configuration = UIButton.Configuration.plain()
            configuration.image = UIImage(systemName: "plus", withConfiguration: UIImage.SymbolConfiguration(pointSize: 11, weight: .semibold))
            configuration.imagePadding = 5
            configuration.contentInsets = .init(top: 0, leading: 11, bottom: 0, trailing: 12)
            configuration.background.backgroundColor = canvas.style.raised
            configuration.background.cornerRadius = bounds.height / 2
            configuration.baseForegroundColor = canvas.style.body.color
            var text = AttributedString(title)
            text.font = canvas.style.interface(14, .medium)
            configuration.attributedTitle = text
            return UIButton(configuration: configuration, primaryAction: UIAction { [weak canvas] _ in
                var args: [String: JSONValue] = ["place": place]
                if let component, let json = try? JSONValue(encoding: component) { args["component"] = json }
                canvas?.ask("add", args)
            })
        }
        buttons = usual.prefix(3).map { button($0.name, $0) } + [button("Component…", nil)]
        buttons.forEach(scroll.addSubview)
        setNeedsLayout()
    }
}
