import SwiftUI

enum PageSheet: Identifiable {
    case insert
    case link(String)
    case media
    case components(PagePlace?, inside: String?)
    case node(Int)
    case image(PageImage)
    /// Another picture for a component's prop.
    case picture(Int, prop: String)
    case details

    var id: String {
        switch self {
        case .insert: "insert"
        case .link: "link"
        case .media: "media"
        case .components: "components"
        case .node(let id): "node-\(id)"
        case .image(let image): "image-\(image.id)"
        case .picture(let id, let prop): "picture-\(id)-\(prop)"
        case .details: "details"
        }
    }
}

/// An open page: its body in Rust, what the bars show of it, and saving it with
/// the rest of the file.
@MainActor
@Observable
final class PageModel {
    let document: DocumentModel
    private(set) var formatting = PageFormatting()
    private(set) var canUndo = false
    private(set) var canRedo = false
    private(set) var slash: [Insertable]?
    private(set) var isEditing = false
    private(set) var isOpen = false
    /// Why the body can only be edited as text.
    private(set) var problem: String?
    var sheet: PageSheet?
    var finding: String?
    private(set) var matches: [ClosedRange<Int>] = []
    private(set) var match = 0

    @ObservationIgnored private(set) var core: PageCore?
    @ObservationIgnored weak var canvas: PageCanvas? { didSet { if canvas !== oldValue { start() } } }
    @ObservationIgnored private var saving: Task<Void, Never>?
    @ObservationIgnored private var unsaved = false
    @ObservationIgnored private var reading = false
    /// Shows its props once its source has been read.
    @ObservationIgnored private var added: Int?
    @ObservationIgnored private var resumes = false
    /// The path and the document's revision that the page was last brought up to.
    @ObservationIgnored private var path = ""
    @ObservationIgnored private var revision = -1
    /// The revision that the body here was made from. The engine puts what's typed in
    /// an older one together with what has changed since.
    @ObservationIgnored private var textRevision = 0
    /// The body on its way to the engine.
    @ObservationIgnored private var sending: Task<Void, Never>?
    /// Of the last update that's shown.
    @ObservationIgnored private var version = 0
    /// Another body waits until nobody is in this one.
    @ObservationIgnored private var isOutdated = false

    init(document: DocumentModel) {
        self.document = document
    }

    // MARK: Opening and saving

    private func start() {
        guard canvas != nil, core == nil else { return }
        Task { await open() }
    }

    private struct Opening: Decodable {
        let context: JSONValue
        let body: String
        let revision: Int
        let textRevision: Int
    }

    private func open() async {
        path = document.view.path
        do {
            let opening: Opening = try await document.engine.call("doc.bodyContext")
            revision = opening.revision
            textRevision = opening.textRevision
            let (core, opened) = try await PageCore.open(context: opening.context, body: opening.body)
            if let loss = opened.loss {
                problem = "Editing this file visually could change the formatting on line \(loss.line)."
                return
            }
            self.core = core
            isOpen = true
            show(opened.update)
            await read(all: true)
            // It can have changed since.
            await documentChanged()
        } catch {
            problem = error.localizedDescription
        }
    }

    private func read(all: Bool = false) async {
        guard !reading, let core else { return }
        reading = true
        let update = await core.read(all: all)
        reading = false
        if let update { show(update) }
        if let added {
            self.added = nil
            if canvas?.rect(ofNode: added) != nil { openForm(added, ifAny: true) }
        }
    }

    /// The file changed outside of this editor, or moved.
    func documentChanged() async {
        guard core != nil, document.view.revision > revision || document.view.path != path else { return }
        path = document.view.path
        await update()
    }

    private func update() async {
        guard let core, let opening: Opening = try? await document.engine.call("doc.bodyContext"),
              opening.revision >= revision else { return }
        revision = opening.revision
        // Typing goes on in the body it began in, which the engine merges with this one.
        isOutdated = opening.textRevision != textRevision
        if isOutdated, !isBusy {
            isOutdated = false
            textRevision = opening.textRevision
            if let update = try? core.ask("setBody", ["body": .string(opening.body)], as: PageUpdate.self) { show(update) }
        }
        if let update = await core.setContext(opening.context) { show(update) }
    }

    /// Whether the body has to stay as it is: someone is in it or in a sheet about
    /// a part of it, or the engine doesn't have all of it yet.
    private var isBusy: Bool {
        unsaved || sending != nil || sheet != nil || resumes || added != nil
            || canvas?.isFirstResponder == true || canvas?.isDragging == true
    }

    /// Shows the body that had to wait.
    private func catchUp() {
        guard isOutdated, !isBusy else { return }
        Task { if isOutdated, !isBusy { await update() } }
    }

    private func scheduleSave() {
        unsaved = true
        // Keeps the page until its text is saved, even if it's left right away.
        document.takesBody = { await self.save() }
        document.bodyIsChanging()
        saving?.cancel()
        saving = Task {
            try? await Task.sleep(for: .milliseconds(300))
            guard !Task.isCancelled else { return }
            await save()
        }
    }

    /// Hands the body to the file, which writes it. Returns once the file has all
    /// that was typed before this, also what was on its way already.
    func save() async {
        while let sending { await sending.value }
        guard unsaved, let core else { return }
        unsaved = false
        let sending = Task {
            if let body = await core.body() { await document.saveBody(body, revision: textRevision) }
            self.sending = nil
            if !unsaved { document.takesBody = nil }
        }
        self.sending = sending
        await sending.value
        catchUp()
    }

    // MARK: Asking

    /// Does something to the page and shows what became of it.
    func ask(_ op: String, _ args: [String: JSONValue] = [:]) {
        guard let core, let update = try? core.ask(op, args, as: PageUpdate.self) else { return }
        show(update, animated: ["act", "move"].contains(op))
    }

    private func show(_ update: PageUpdate, animated: Bool = false) {
        // What was read in the background can arrive after a key that came later.
        guard update.version > version else { return }
        var shown = update.version
        if update.version == version + 1 {
            version = shown
            canvas?.show(update, animated: animated)
        } else {
            // One that this goes with isn't here yet, so take all of the page.
            guard let whole = try? core?.ask("draw", as: PageUpdate.self) else { return }
            shown = whole.version
            version = shown
            canvas?.show(whole, isWhole: true)
        }
        // The keyboard can have made an edit of its own meanwhile.
        if version == shown {
            if formatting != update.active { formatting = update.active }
            if canUndo != update.canUndo { canUndo = update.canUndo }
            if canRedo != update.canRedo { canRedo = update.canRedo }
            canvas?.isChoosing = update.slash?.isEmpty == false
            if slash != update.slash { withAnimation(.snappy(duration: 0.2)) { slash = update.slash } }
        }
        if update.edited {
            scheduleSave()
            if finding != nil { find(finding ?? "", keeping: true) }
        }
        for event in update.events ?? [] { handle(event) }
        if update.unread { Task { await read() } }
        if isEditing || animated, sheet == nil, let canvas, canvas.followsSelection, let rect = canvas.focusRect {
            canvas.delegate?.canvas(canvas, reveals: rect)
        }
    }

    private func handle(_ event: PageEvent) {
        switch event.type {
        case .editLink: editLink()
        case .pickMedia: present(.media)
        case .pickComponent: present(.components(event.place, inside: event.inside))
        case .added:
            guard let id = event.id else { return }
            added = id
            // Known already, unless its import is new.
            if !reading { Task { await Task.yield(); if added == id, !reading { added = nil; openForm(id, ifAny: true) } } }
        case .moved: UIImpactFeedbackGenerator(style: .soft).impactOccurred()
        }
    }

    func press(_ key: String) { ask("key", ["key": .string(key)]) }

    func run(_ name: String, _ args: [JSONValue] = []) {
        ask("run", ["commands": .array([.object(["name": .string(name), "args": .array(args)])])])
    }

    func pick(_ item: Insertable) { ask("pick", ["index": .number(Double(item.index))]) }

    private struct Items: Decodable { let items: [Insertable] }

    func insertables(_ query: String) -> [Insertable] {
        (try? core?.ask("insertables", ["query": .string(query)], as: Items.self))?.items ?? []
    }

    private struct Choices: Decodable { let choices: [ComponentChoice] }

    func components(inside: String?) -> [ComponentChoice] {
        let args: [String: JSONValue] = inside.map { ["inside": .string($0)] } ?? [:]
        return (try? core?.ask("components", args, as: Choices.self))?.choices ?? []
    }

    func add(_ component: SiteComponent, at place: PagePlace?) {
        guard let json = try? JSONValue(encoding: component) else { return }
        if let place {
            ask("add", ["place": place.json, "component": json])
        } else {
            ask("insertComponent", ["component": json])
        }
    }

    // MARK: Sheets

    /// The keyboard goes while a sheet is open, and comes back after.
    func present(_ next: PageSheet) {
        resumes = resumes || canvas?.isFirstResponder == true
        _ = canvas?.resignFirstResponder()
        sheet = next
    }

    func sheetClosed() {
        guard sheet == nil else { return }
        guard resumes else { return catchUp() }
        resumes = false
        _ = canvas?.becomeFirstResponder()
    }

    func editLink() { present(.link(formatting.linkHref ?? "")) }

    func openForm(_ id: Int, ifAny: Bool = false) {
        guard let form = form(id) else { return }
        if ifAny, form.source == nil, form.fields.arrayValue?.isEmpty != false, form.slots.isEmpty { return }
        resumes = false
        present(.node(id))
        resumes = false
    }

    func form(_ id: Int) -> NodeForm? { try? core?.ask("form", ["id": .number(Double(id))], as: NodeForm.self) }

    func insert(_ pick: BodyMediaPick) async {
        guard let media: JSONValue = try? await document.engine.call("doc.bodyMediaPick", pick.snippetArgs) else { return }
        ask("insertMedia", ["picks": .array([media])])
    }

    // MARK: Finding

    private struct Ranges: Decodable { let ranges: [[Int]] }

    func find(_ query: String, keeping: Bool = false) {
        finding = query
        let found = (try? core?.ask("find", ["query": .string(query)], as: Ranges.self))?.ranges ?? []
        matches = found.map { $0[0]...$0[1] }
        match = keeping ? min(match, max(matches.count - 1, 0)) : 0
        showMatch(scrolls: !keeping)
    }

    func findNext(_ step: Int) {
        guard !matches.isEmpty else { return }
        match = (match + step + matches.count) % matches.count
        showMatch(scrolls: true)
    }

    func showMatch(scrolls: Bool) {
        canvas?.matches = matches
        canvas?.currentMatch = matches.isEmpty ? nil : match
        if scrolls, matches.indices.contains(match), let canvas {
            canvas.delegate?.canvas(canvas, reveals: canvas.rect(of: matches[match]))
        }
    }

    func stopFinding() {
        finding = nil
        matches = []
        canvas?.matches = []
        canvas?.currentMatch = nil
    }

    fileprivate func focusChanged() {
        let now = canvas?.isFirstResponder == true
        if isEditing != now { isEditing = now }
        // A sheet that takes the keyboard away isn't there yet.
        if !now { Task { catchUp() } }
    }
}

extension PageModel: PageCanvasDelegate {
    func canvas(_ canvas: PageCanvas, asks op: String, _ args: [String: JSONValue]) { ask(op, args) }
    func canvasFocusChanged(_ canvas: PageCanvas) { focusChanged() }
    func canvasEndedDrag(_ canvas: PageCanvas) { catchUp() }
    func canvas(_ canvas: PageCanvas, opens id: Int) { openForm(id) }
    func canvas(_ canvas: PageCanvas, opensImage image: PageImage) { present(.image(image)) }
    func canvas(_ canvas: PageCanvas, picksPictureOf id: Int, prop: String) { present(.picture(id, prop: prop)) }

    func canvas(_ canvas: PageCanvas, placesFor id: Int) -> [Int] {
        struct Places: Decodable { let places: [Int] }
        return (try? core?.ask("places", ["id": .number(Double(id))], as: Places.self))?.places ?? []
    }

    func canvasClip(_ canvas: PageCanvas) -> (text: String, html: String)? {
        struct Clip: Decodable { let text: String; let html: String }
        return (try? core?.ask("copy", as: Clip.self)).map { ($0.text, $0.html) }
    }

    func canvasChooses(_ canvas: PageCanvas) { if let first = slash?.first { pick(first) } }
    func canvasEditsLink(_ canvas: PageCanvas) { editLink() }
    func canvas(_ canvas: PageCanvas, reveals rect: CGRect) { controller?.reveal(rect) }

    private var controller: PageController? {
        var responder: UIResponder? = canvas
        while let next = responder?.next {
            if let controller = next as? PageController { return controller }
            responder = next
        }
        return nil
    }
}
