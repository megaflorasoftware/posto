// Runs the real stack on macOS: the app's RustBackend (the Rust bridge
// built with `build-native.sh --host`) under the engine in JavaScriptCore,
// against a throwaway git copy of a site. Built by scripts/native-smoke.sh.
import Foundation

@main
struct NativeSmoke {
    static func main() async throws {
        let arguments = CommandLine.arguments
        guard arguments.count >= 4 else {
            print("usage: native-smoke <engine.js> <git repo of a site> <formatter.js>")
            exit(64)
        }
        let script = try String(contentsOfFile: arguments[1], encoding: .utf8)
        let repoRoot = arguments[2]
        var failures = 0
        func expect(_ condition: Bool, _ message: String) {
            print(condition ? "  ok   \(message)" : "  FAIL \(message)")
            if !condition { failures += 1 }
        }

        let backend = try RustBackend(formatter: URL(fileURLWithPath: arguments[3]))
        let engine = try Engine(script: script, backend: backend) { _, _ in }

        let exists = try await backend.call("path_exists", ["path": .string(repoRoot), "kind": "directory"], as: Bool.self)
        expect(exists, "Rust path_exists through the C ABI")

        let opened = try await engine.call("repo.open", ["repoRoot": .string(repoRoot), "developerMode": true], as: JSONValue.self)
        expect(opened["error"]?.isNull != false, "repo opens (\(opened["error"]?.displayString ?? ""))")
        let type = opened["projectType"]?.stringValue ?? ""
        expect(type == "astro", "detects the Astro project: \(type)")
        let tree = opened["tree"]?.arrayValue ?? []
        let labels = tree.compactMap { $0["label"]?.stringValue }
        expect(!labels.isEmpty, "file tree from list_files: \(labels.prefix(6))")
        try await Task.sleep(for: .milliseconds(500))
        let later = try await engine.call("repo.view", as: JSONValue.self)
        expect(later["branch"]?.stringValue == "main", "current branch: \(later["branch"]?.displayString ?? "nil")")

        func firstMarkdown(_ nodes: [JSONValue]) -> String? {
            for node in nodes {
                if let file = node["files"]?.arrayValue?.first(where: { ($0["name"]?.stringValue ?? "").hasSuffix(".md") || ($0["name"]?.stringValue ?? "").hasSuffix(".mdx") }) {
                    return file["key"]?.stringValue
                }
                if let nested = firstMarkdown(node["children"]?.arrayValue ?? []) { return nested }
            }
            return nil
        }
        guard let key = firstMarkdown(tree) else {
            expect(false, "found a markdown file")
            exit(1)
        }
        let document = try await engine.call("doc.open", ["key": .string(key)], as: JSONValue.self)
        let fields = document["form"]?["fields"]?.arrayValue?.compactMap { $0["name"]?.stringValue } ?? []
        expect(!fields.isEmpty || document["body"] != nil, "opens \((key as NSString).lastPathComponent) with fields \(fields.prefix(5))")

        let original = try await backend.call("read_text_file", ["path": .string(key)], as: String.self)
        _ = try await engine.call("doc.setBody", ["text": "Edited by the native smoke test.\n"], as: JSONValue.self)
        try await engine.run("doc.flush")
        let saved = try await backend.call("read_text_file", ["path": .string(key)], as: String.self)
        expect(saved.contains("Edited by the native smoke test.") && saved != original, "autosave writes through Rust")

        let changes = try await engine.call("git.loadChanges", as: JSONValue.self)
        let changed = changes["changes"]?.arrayValue?.compactMap { $0["path"]?.stringValue } ?? []
        expect(changed.contains { key.hasSuffix($0) }, "git2 sees the change: \(changed)")

        let reverted = try await engine.call("git.revert", ["file": changes["changes"]?[0] ?? .null], as: JSONValue.self)
        expect((reverted["changes"]?.arrayValue ?? []).isEmpty, "revert restores the file")
        let restored = try await backend.call("read_text_file", ["path": .string(key)], as: String.self)
        expect(restored == original, "file content restored")

        let tabs = try await engine.call("media.tabs", as: JSONValue.self)
        expect(tabs.arrayValue?.isEmpty == false, "media tabs: \(tabs.arrayValue?.compactMap { $0["label"]?.stringValue } ?? [])")

        let (image, page) = ("\(repoRoot)/public/smoke.png", "\(repoRoot)/src/content/docs/smoke.md")
        for (path, content) in [(image, "image"), (page, "---\ntitle: Smoke\n---\n![](/smoke.png)\n")] {
            try Data(content.utf8).write(to: URL(fileURLWithPath: path))
        }
        let question = try await engine.call("media.renamePublic", [
            "tab": "__posto_public__", "path": .string(image), "filename": "smoked.png",
        ], as: JSONValue.self)
        let followed = try String(contentsOfFile: page, encoding: .utf8)
        expect(question.isNull && followed.contains("![](/smoked.png)"), "Rust renames media with what mentions it")

        // A page in a folder of media is asked about, and follows it when open.
        let folder = "\(repoRoot)/public/trips"
        try FileManager.default.createDirectory(atPath: folder, withIntermediateDirectories: true)
        for (name, content) in [("a.png", "image"), ("page.md", "One.\n")] {
            try Data(content.utf8).write(to: URL(fileURLWithPath: "\(folder)/\(name)"))
        }
        let deletion: [String: JSONValue] = ["tab": "__posto_public__", "ids": [], "folders": [.string(folder)]]
        let asked = try await engine.call("media.deleteItems", deletion, as: JSONValue.self)
        expect(asked["files"]?.arrayValue?.first?.stringValue == "trips/page.md", "deleting media asks about pages")
        _ = try await engine.call("doc.open", ["key": .string("\(folder)/page.md")], as: JSONValue.self)
        try await engine.run("media.createFolder", ["tab": "__posto_public__", "directory": "", "name": "old"])
        _ = try await engine.call("media.moveItems", [
            "tab": "__posto_public__", "ids": [], "folders": [.string(folder)], "destination": "old",
        ], as: JSONValue.self)
        _ = try await engine.call("doc.setBody", ["text": "Two.\n"], as: JSONValue.self)
        try await engine.run("doc.flush")
        let moved = try String(contentsOfFile: "\(repoRoot)/public/old/trips/page.md", encoding: .utf8)
        expect(moved == "Two.\n" && !FileManager.default.fileExists(atPath: folder), "an open page follows its folder")

        // Prettier formats the file, and the text that's edited stays as it was typed.
        let options = #"{ "proseWrap": "always", "printWidth": 20 }"#
        try Data(options.utf8).write(to: URL(fileURLWithPath: "\(repoRoot)/.prettierrc"))
        try Data("---\ntitle:  'A'\n---\n\nOne.\n".utf8).write(to: URL(fileURLWithPath: page))
        _ = try await engine.call("doc.open", ["key": .string(page)], as: JSONValue.self)
        for (text, formatted) in [
            ("* a __b__\n", "- a **b**\n"),
            ("* a __b__\n* Some more words to wrap\n", "- a **b**\n- Some more words to\n  wrap\n"),
        ] {
            _ = try await engine.call("doc.setBody", ["text": .string(text)], as: JSONValue.self)
            try await engine.run("doc.flush")
            let written = try String(contentsOfFile: page, encoding: .utf8)
            expect(written == "---\ntitle: \"A\"\n---\n\n\(formatted)", "a save is formatted: \(written.debugDescription)")
            let shown = try await engine.call("doc.view", as: JSONValue.self)
            expect(shown["body"]?["text"]?.stringValue == text, "the editor keeps the text as it was typed")
        }
        try await backend.run("set_format_on_save", ["enabled": false])
        _ = try await engine.call("doc.setBody", ["text": "* c\n"], as: JSONValue.self)
        try await engine.run("doc.flush")
        let plain = try String(contentsOfFile: page, encoding: .utf8)
        expect(plain.hasSuffix("\n* c\n"), "nothing is formatted when that's off: \(plain.debugDescription)")
        try await backend.run("set_format_on_save", ["enabled": true])

        try await engine.run("repo.close")
        print(failures == 0 ? "native smoke: all checks passed" : "native smoke: \(failures) failed")
        exit(failures == 0 ? 0 : 1)
    }
}
