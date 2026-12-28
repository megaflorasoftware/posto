import SwiftUI

/// The app's media picker, wherever media is chosen: inserting into the
/// body, replacing a body image, image fields and image-library references.
/// It is the Media screen's browser (image libraries, `src`, `public`, with
/// folders and Import) picking one item, as the desktop app's library
/// picker dialogs are.
struct MediaPickerSheet: View {
    let repo: RepoModel
    var title = "Choose Media"
    /// Keeps to this image library (an image-library reference).
    var library: String? = nil
    /// Opens at this folder on disk (an image field's media folder).
    var folder: String? = nil
    /// A CDN the image may come from instead (image fields stored there).
    var cdnSource: JSONValue? = nil
    /// Empties the field.
    var onClear: (() -> Void)? = nil
    /// Only images can be picked (image fields and references).
    var imagesOnly = false
    /// The item, and the alt text of a library image just imported.
    let onPick: (MediaItem, String?) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var media: MediaModel?
    @State private var browsingCdn = false

    var body: some View {
        NavigationStack {
            Group {
                if let media {
                    MediaBrowser(media: media, mode: .pick { item, alt in
                        onPick(item, alt)
                        dismiss()
                    }, imagesOnly: imagesOnly)
                } else {
                    ProgressView()
                }
            }
            .navigationTitle(title)
            .inlineNavigationTitle()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { CloseButton { dismiss() } }
                if let onClear {
                    ToolbarItem(placement: .destructiveAction) {
                        Button("Clear", role: .destructive) {
                            onClear()
                            dismiss()
                        }
                    }
                }
                if let cdnSource {
                    ToolbarItem(placement: .bottomControls) {
                        Button {
                            browsingCdn = true
                        } label: {
                            Label("Browse \(cdnSource["label"]?.stringValue ?? cdnSource["name"]?.stringValue ?? "CDN")", systemImage: "icloud")
                        }
                    }
                }
            }
            .navigationDestination(isPresented: $browsingCdn) {
                if let cdnSource {
                    CdnBrowser(engine: repo.engine, source: cdnSource) { url in
                        onPick(MediaItem(id: url, name: url.lastPathComponent, imagePath: nil, imageUrl: url, kind: "image", problem: nil), nil)
                        dismiss()
                    }
                    .navigationTitle(cdnSource["label"]?.stringValue ?? cdnSource["name"]?.stringValue ?? "CDN")
                    .inlineNavigationTitle()
                }
            }
        }
        .task {
            let model = MediaModel(repo: repo)
            await model.start(only: library, at: folder)
            media = model
        }
    }
}

/// Media picked for the body: a file in the site, or a CDN image.
struct BodyMediaPick {
    let path: String?
    let url: String?
    /// The alt text of a library image just imported.
    let alt: String?
    let name: String
    let kind: String

    /// The alt text a picked image starts with: the import's, else the
    /// file's name.
    var defaultAlt: String { alt ?? (name as NSString).deletingPathExtension }

    /// The engine's `doc.bodyMediaPick` arguments.
    var snippetArgs: [String: JSONValue] {
        var args: [String: JSONValue] = ["kind": .string(kind), "label": .string(name)]
        if let path { args["absolutePath"] = .string(path) }
        if let url { args["url"] = .string(url) }
        if let alt { args["alt"] = .string(alt) }
        return args
    }
}

/// Picks media to insert into the body (the rich-text editor's media
/// dialog), or to replace a body image with: the app media picker.
struct BodyMediaPicker: View {
    let repo: RepoModel
    var title = "Insert Media"
    var imagesOnly = false
    let onPick: (BodyMediaPick) -> Void

    var body: some View {
        MediaPickerSheet(repo: repo, title: title, imagesOnly: imagesOnly) { item, libraryAlt in
            onPick(BodyMediaPick(
                path: item.imagePath,
                url: item.imagePath == nil ? item.imageUrl : nil,
                alt: libraryAlt,
                name: item.name,
                kind: item.kind
            ))
        }
    }
}
