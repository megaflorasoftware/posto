import SwiftUI
import UIKit

/// The page as one scrolling sheet: the file's details, then its body.
struct PageView: UIViewControllerRepresentable {
    let model: PageModel
    let style: PageStyle

    func makeUIViewController(context: Context) -> PageController { PageController(model: model, style: style) }

    func updateUIViewController(_ controller: PageController, context: Context) {
        controller.setStyle(style)
    }
}

final class PageController: UIViewController, UIScrollViewDelegate {
    private let model: PageModel
    private let scroll = UIScrollView()
    private let canvas: PageCanvas
    private let header: UIHostingController<PageHeader>
    private let bar: PageBarHost
    private var height: NSLayoutConstraint!
    private var keyboard: CGFloat = 0
    private static let margin: CGFloat = 20
    private static let widest: CGFloat = 720

    init(model: PageModel, style: PageStyle) {
        self.model = model
        canvas = PageCanvas(style: style)
        header = UIHostingController(rootView: PageHeader(model: model))
        bar = PageBarHost(model: model)
        super.init(nibName: nil, bundle: nil)
        canvas.delegate = model
        canvas.accessory = bar
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError() }

    func setStyle(_ style: PageStyle) {
        view.backgroundColor = style.background
        canvas.tintColor = style.accent
        if style.id != canvas.style.id { canvas.style = style }
    }

    override func viewDidLoad() {
        super.viewDidLoad()
        scroll.delegate = self
        scroll.alwaysBounceVertical = true
        scroll.keyboardDismissMode = .interactive
        scroll.delaysContentTouches = false
        view.addSubview(scroll)
        addChild(header)
        header.sizingOptions = .intrinsicContentSize
        header.view.backgroundColor = .clear
        header.safeAreaRegions = []
        scroll.addSubview(header.view)
        header.didMove(toParent: self)
        scroll.addSubview(canvas)
        for view in [scroll, header.view!, canvas] { view.translatesAutoresizingMaskIntoConstraints = false }
        height = canvas.heightAnchor.constraint(equalToConstant: 200)
        let wide = canvas.widthAnchor.constraint(equalTo: scroll.frameLayoutGuide.widthAnchor, constant: -2 * Self.margin)
        wide.priority = .defaultHigh
        NSLayoutConstraint.activate([
            scroll.topAnchor.constraint(equalTo: view.topAnchor),
            scroll.bottomAnchor.constraint(equalTo: view.bottomAnchor),
            scroll.leadingAnchor.constraint(equalTo: view.leadingAnchor),
            scroll.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            header.view.topAnchor.constraint(equalTo: scroll.contentLayoutGuide.topAnchor, constant: 8),
            header.view.leadingAnchor.constraint(equalTo: canvas.leadingAnchor),
            header.view.trailingAnchor.constraint(equalTo: canvas.trailingAnchor),
            canvas.topAnchor.constraint(equalTo: header.view.bottomAnchor, constant: 22),
            canvas.centerXAnchor.constraint(equalTo: scroll.frameLayoutGuide.centerXAnchor),
            canvas.widthAnchor.constraint(lessThanOrEqualToConstant: Self.widest),
            canvas.leadingAnchor.constraint(greaterThanOrEqualTo: scroll.contentLayoutGuide.leadingAnchor),
            wide,
            canvas.bottomAnchor.constraint(equalTo: scroll.contentLayoutGuide.bottomAnchor, constant: -60),
            height,
        ])
        canvas.onHeight = { [weak self] in self?.fit($0) }
        NotificationCenter.default.addObserver(self, selector: #selector(keyboardMoved(_:)), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
    }

    override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        // The canvas has to know how wide it is before it sets any text.
        if canvas.bounds.width > 0 { model.canvas = canvas }
        fit(canvas.contentHeight)
        scrollViewDidScroll(scroll)
    }

    /// At least down to the bottom of the screen, so that a tap there writes.
    private func fit(_ content: CGFloat) {
        let room = view.bounds.height - view.safeAreaInsets.top - canvas.frame.minY - 60 - max(keyboard, view.safeAreaInsets.bottom)
        let next = max(content + 40, room, 120)
        if abs(height.constant - next) > 0.5 { height.constant = next }
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        canvas.visible = canvas.convert(scroll.bounds, from: scroll)
    }

    @objc private func keyboardMoved(_ note: Notification) {
        guard let frame = note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect, let window = view.window else { return }
        let local = view.convert(frame, from: window.screen.coordinateSpace)
        // One that floats, or that fades away, takes no room at the bottom.
        let isDocked = !frame.isEmpty && local.maxY >= view.bounds.maxY - 1
        keyboard = isDocked ? max(view.bounds.maxY - local.minY, 0) : 0
        // Some of it may be counted as the safe area already.
        let inset = max(keyboard - (scroll.adjustedContentInset.bottom - scroll.contentInset.bottom), 0)
        scroll.contentInset.bottom = inset
        scroll.verticalScrollIndicatorInsets.bottom = inset
        guard keyboard > 0 else { return }
        if canvas.isFirstResponder, let rect = canvas.focusRect { reveal(rect) } else { model.showMatch(scrolls: true) }
    }

    /// Scrolls no more than it takes to see a part of the canvas.
    func reveal(_ rect: CGRect) {
        view.layoutIfNeeded()
        let target = scroll.convert(rect, from: canvas).insetBy(dx: 0, dy: -14)
        let panel: CGFloat = model.slash != nil ? 240 : model.finding != nil ? 64 : 0
        let top = scroll.contentOffset.y + scroll.adjustedContentInset.top
        let bottom = scroll.contentOffset.y + scroll.bounds.height - max(scroll.adjustedContentInset.bottom, keyboard) - panel
        var y = scroll.contentOffset.y
        if target.maxY > bottom { y += min(target.maxY - bottom, target.minY - top) }
        else if target.minY < top { y -= top - target.minY }
        else { return }
        scroll.setContentOffset(CGPoint(x: 0, y: max(y, -scroll.adjustedContentInset.top)), animated: true)
    }
}
