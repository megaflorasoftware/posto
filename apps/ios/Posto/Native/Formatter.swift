import Foundation
import JavaScriptCore

/// Prettier (`formatter.js`), in a JavaScript engine and on a thread of its own, so typing
/// never waits for it. Texts are formatted one after the other.
final class Formatter: @unchecked Sendable {
    private let script: URL
    private let answer: @Sendable (String) -> Void
    private let condition = NSCondition()
    private var requests: [String] = []
    private var isRunning = false

    /// How long the engine is kept for the next text. It takes tens of megabytes.
    private static let patience: TimeInterval = 60
    /// Prettier goes as deep as a page does, which is more than most threads have room for.
    private static let stackSize = 8 << 20

    /// - Parameter answer: gets the arguments of the command `answer_formatter`, as JSON.
    init(script: URL, answer: @escaping @Sendable (String) -> Void) {
        self.script = script
        self.answer = answer
    }

    /// Formats what the event "format" asks for.
    func format(_ request: String) {
        condition.lock()
        defer { condition.unlock() }
        requests.append(request)
        condition.signal()
        guard !isRunning else { return }
        isRunning = true
        let thread = Thread { [self] in run() }
        thread.name = "posto.formatter"
        thread.qualityOfService = .userInitiated
        thread.stackSize = Self.stackSize
        thread.start()
    }

    /// The next text, or nil when there hasn't been one for a while. Then the thread ends.
    private func next() -> String? {
        condition.lock()
        defer { condition.unlock() }
        let end = Date(timeIntervalSinceNow: Self.patience)
        while requests.isEmpty, condition.wait(until: end) {}
        guard requests.isEmpty else { return requests.removeFirst() }
        isRunning = false
        return nil
    }

    private func run() {
        let format = load()
        while let request = next() {
            autoreleasepool {
                // Promises are done when the call returns, as nothing here waits.
                var isAnswered = false
                let done: @convention(block) (String) -> Void = { [answer] given in
                    isAnswered = true
                    answer(given)
                }
                format?.call(withArguments: [request, JSValue(object: done, in: format?.context) as Any])
                if !isAnswered { answer(Self.failure(for: request)) }
            }
        }
    }

    private func load() -> JSValue? {
        guard let source = try? String(contentsOf: script, encoding: .utf8), let context = JSContext() else { return nil }
        context.name = "Posto Formatter"
        context.exceptionHandler = { _, exception in
            NSLog("[formatter] %@", exception?.toString() ?? "unknown")
        }
        context.evaluateScript(source, withSourceURL: URL(string: "posto://formatter.js"))
        return context.objectForKeyedSubscript("postoFormat").flatMap { $0.isObject ? $0 : nil }
    }

    private static func failure(for request: String) -> String {
        struct Request: Decodable { let id: Int }
        let id = (try? JSONDecoder().decode(Request.self, from: Data(request.utf8)))?.id ?? 0
        return #"{"id":\#(id),"text":null,"error":"Prettier couldn't run"}"#
    }
}
