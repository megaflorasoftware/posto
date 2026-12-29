import Foundation
import PostoNative

/// An open body in Rust. Every call answers in place. Edits come from the main
/// thread; what takes a while (`open`, `read`, `setContext`) goes in the
/// background, and the body can be edited meanwhile.
final class PageCore: Sendable {
    struct Loss: Decodable {
        let line: Int
        let source: String
    }

    struct Opened: Decodable {
        let editor: Int
        let loss: Loss?
        let update: PageUpdate
    }

    private struct Answer<Value: Decodable>: Decodable {
        let ok: Value?
        let error: String?
    }

    private struct Nothing: Decodable {}
    private struct Body: Decodable { let body: String }

    private let editor: Int

    private init(editor: Int) { self.editor = editor }

    deinit {
        let editor = editor
        Task.detached { _ = try? Self.ask(["op": "close", "editor": .number(Double(editor))], as: Nothing.self) }
    }

    static func open(context: JSONValue, body: String) async throws -> (PageCore, Opened) {
        try await Task.detached(priority: .userInitiated) {
            let opened = try ask(["op": "open", "context": context, "body": .string(body)], as: Opened.self)
            guard let opened else { throw BackendError(message: "The page couldn't be opened.") }
            return (PageCore(editor: opened.editor), opened)
        }.value
    }

    /// Reads the components the body has and can have.
    func read(all: Bool) async -> PageUpdate? {
        await background("read", ["all": .bool(all)])
    }

    func setContext(_ context: JSONValue) async -> PageUpdate? {
        await background("setContext", ["context": context])
    }

    /// The text to save.
    func body() async -> String? {
        await Task.detached(priority: .userInitiated) { (try? self.ask("body", as: Body.self))?.body }.value
    }

    private func background(_ op: String, _ args: [String: JSONValue]) async -> PageUpdate? {
        await Task.detached(priority: .userInitiated) { try? self.ask(op, args, as: PageUpdate.self) }.value
    }

    func ask<Value: Decodable>(_ op: String, _ args: [String: JSONValue] = [:], as type: Value.Type = Value.self) throws -> Value? {
        var request = args
        request["op"] = .string(op)
        request["editor"] = .number(Double(editor))
        return try Self.ask(request, as: type)
    }

    private static func ask<Value: Decodable>(_ request: [String: JSONValue], as type: Value.Type) throws -> Value? {
        guard let answer = posto_editor(JSONValue.object(request).jsonString()) else { return nil }
        defer { posto_editor_free(answer) }
        let data = Data(bytesNoCopy: answer, count: strlen(answer), deallocator: .none)
        let decoded = try JSONDecoder().decode(Answer<Value>.self, from: data)
        if let error = decoded.error { throw BackendError(message: error) }
        return decoded.ok
    }
}
