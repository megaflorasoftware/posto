import Foundation

// What `posto_engine::body` hands out to draw (crates/posto-engine/src/body).
// Places are counted as the document counts them: text by its UTF-8 bytes, and
// one for each end of a block.

struct PageBlock: Decodable, Equatable {
    enum Kind: String, Decodable {
        case paragraph, heading, code, quote, bulletList, orderedList, listItem
        case rule, image, component, html, raw, `import`, table, group
    }

    /// From the start of the block at the top of the page that it's in.
    let at: Int
    let size: Int
    let kind: Kind
    let id: Int?
    let level: Int?
    let first: Int?
    let checked: Bool?
    let runs: [PageRun]?
    let children: [PageBlock]?
    let image: PageImage?
    let label: String?
    let source: String?
    let table: PageTable?
    let component: PageComponent?
}

struct PageRun: Decodable, Hashable {
    let text: String?
    let bold: Bool?
    let italic: Bool?
    let strike: Bool?
    let code: Bool?
    let link: String?
    let ends: Bool?
    let image: PageImage?
    let chip: PageChip?
}

struct PageImage: Decodable, Hashable {
    let id: Int
    let src: String
    let alt: String
    /// Its file, or its address on the web.
    let path: String?
}

struct PageChip: Decodable, Hashable {
    enum Kind: String, Decodable { case component, source, html }
    let id: Int
    let kind: Kind
    let label: String
}

struct PageTable: Decodable, Equatable {
    let columns: [String]
    let header: [String]
    let rows: [[String]]
}

struct PageComponent: Decodable, Equatable {
    struct Picture: Decodable, Equatable {
        let prop: String
        let path: String
        let picks: Bool
    }

    struct Slot: Decodable, Equatable {
        let name: String?
        let at: Int
        let size: Int
        let empty: Bool?
        let children: [PageBlock]
    }

    let name: String
    let label: String?
    let title: String
    let values: String
    let picture: Picture?
    let hasProps: Bool
    let container: Bool
    let named: Bool
    let usual: [SiteComponent]?
    let slots: [Slot]
}

/// A component of the site, as Rust names it.
struct SiteComponent: Codable, Hashable {
    let name: String
    let path: String
    let export: String?
}

struct PageSelection: Decodable, Equatable {
    enum Kind: String, Decodable { case text, node, all, gap }
    let kind: Kind
    let anchor: Int
    let head: Int

    var from: Int { min(anchor, head) }
    var to: Int { max(anchor, head) }
    var isText: Bool { kind == .text || kind == .all }
}

struct PageFormatting: Decodable, Equatable {
    var bold = false
    var italic = false
    var strike = false
    var code = false
    var link = false
    var linkHref: String?
    var paragraph = false
    var heading: Int?
    var blockquote = false
    var bulletList = false
    var orderedList = false
    var codeBlock = false
}

/// A kind of block or a component that can be put in the page.
struct Insertable: Decodable, Hashable, Identifiable {
    let index: Int
    let label: String
    let icon: String
    var id: Int { index }

    var headingLevel: String? { icon.hasPrefix("heading") ? String(icon.suffix(1)) : nil }

    var symbol: String {
        switch icon {
        case "text": "paragraphsign"
        case "bulletList": "list.bullet"
        case "orderedList": "list.number"
        case "quote": "text.quote"
        case "code": "curlybraces"
        case "line": "minus"
        case "media": "photo"
        case "html": "chevron.left.forwardslash.chevron.right"
        default: "square.stack.3d.up"
        }
    }
}

enum PageSpot: Hashable {
    case above, below, inside(Int)

    var json: JSONValue {
        switch self {
        case .above: "above"
        case .below: "below"
        case .inside(let slot): .object(["inside": .number(Double(slot))])
        }
    }
}

struct PagePlace: Hashable {
    let id: Int
    let spot: PageSpot
    var json: JSONValue { .object(["id": .number(Double(id)), "spot": spot.json]) }
}

extension PagePlace: Decodable {
    private enum Keys: String, CodingKey { case id, spot }
    private struct Inside: Decodable { let inside: Int }

    init(from decoder: Decoder) throws {
        let values = try decoder.container(keyedBy: Keys.self)
        id = try values.decode(Int.self, forKey: .id)
        if let name = try? values.decode(String.self, forKey: .spot) {
            spot = name == "above" ? .above : .below
        } else {
            spot = .inside(try values.decode(Inside.self, forKey: .spot).inside)
        }
    }
}

struct PageEvent: Decodable {
    enum Kind: String, Decodable { case editLink, pickMedia, pickComponent, added, moved }
    let type: Kind
    let id: Int?
    let place: PagePlace?
    let inside: String?
}

struct PageUpdate: Decodable {
    struct Patch: Decodable {
        let from: Int
        let to: Int
        let with: [PageBlock]
    }

    /// Counts them. One only goes with the page that the one before it left.
    let version: Int
    let blocks: Patch?
    let selection: PageSelection
    let composing: [Int]?
    let active: PageFormatting
    let canUndo: Bool
    let canRedo: Bool
    /// The document isn't as it was before the request.
    let edited: Bool
    let slash: [Insertable]?
    let events: [PageEvent]?
    /// It has components whose source wasn't read yet.
    let unread: Bool
}

/// What a form about a component or a piece of source shows.
struct NodeForm: Decodable {
    let name: String
    let fields: JSONValue
    let values: JSONValue
    let placeholders: [String: String]
    let readOnly: [String]
    let required: [String]
    let unknown: String?
    let source: String?
    /// The source is only to be read.
    let fixed: Bool
    /// Pairs of a slot's name, if it has one, and its text.
    let slots: [[String?]]
}

struct ComponentChoice: Decodable, Hashable, Identifiable {
    let component: SiteComponent
    let description: String
    var id: SiteComponent { component }
}
