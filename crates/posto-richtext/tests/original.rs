//! Saving changes what was edited and leaves the rest of the file alone.

use posto_richtext::document::LoadedBody;
use posto_richtext::markdown::BodySyntax;
use posto_richtext::model::Node;
use posto_richtext::state::{EditorConfig, EditorState};
use std::sync::Arc;

struct Editor {
    body: LoadedBody,
    state: EditorState,
}

impl Editor {
    fn open(markdown: &str, syntax: BodySyntax) -> Self {
        let body = LoadedBody::load(markdown, syntax);
        let config = EditorConfig {
            syntax,
            ..EditorConfig::default()
        };
        let state = EditorState::new(body.doc.clone(), config);
        Self { body, state }
    }

    /// Where `text` is in the document.
    fn position(&self, text: &str) -> usize {
        let mut found = None;
        let doc = &self.state.doc;
        doc.nodes_between(0, doc.content_size(), |node, at, _, _| {
            if let Some(index) = node.text.as_deref().and_then(|own| own.find(text)) {
                found.get_or_insert(at + index);
            }
            true
        });
        found.unwrap_or_else(|| panic!("{text:?} isn't in the document"))
    }

    fn replace(&mut self, text: &str, with: &str) -> &mut Self {
        let from = self.position(text);
        let mut tr = self.state.tr();
        tr.insert_text(with, Some((from, from + text.len())))
            .unwrap();
        self.state = self.state.apply(tr);
        self
    }

    fn set_blocks(&mut self, change: impl Fn(&mut Vec<Arc<Node>>)) -> &mut Self {
        let mut doc = Node::clone(&self.state.doc);
        change(&mut doc.content);
        self.state = self.state.reset_doc(Arc::new(doc));
        self
    }

    fn save(&mut self) -> String {
        self.body.compose(&self.state.doc.clone())
    }
}

#[track_caller]
fn edit(markdown: &str, text: &str, with: &str, expected: &str) {
    for syntax in [BodySyntax::MARKDOWN, BodySyntax::MDX] {
        let saved = Editor::open(markdown, syntax).replace(text, with).save();
        assert_eq!(saved, expected);
    }
}

/// Only the edited word changes.
#[track_caller]
fn keeps_around(markdown: &str) {
    assert!(markdown.matches("EDIT").count() == 1);
    edit(
        markdown,
        "EDIT",
        "edited",
        &markdown.replace("EDIT", "edited"),
    );
}

#[test]
fn blocks_that_were_not_edited() {
    keeps_around("Title\n=====\ntext\n\n\n\n* a\n\n* b\n+ c\n\n1) one\n2) two\n\n***\n\nEDIT\n");
    keeps_around("# A #\nEDIT\n\n~~~js\na\n~~~\n\n    code\n\nb  \nc\\\nd __e__ _f_ &amp; \\& https://a.b\n\n");
    keeps_around("\n\nEDIT\n\n[a]: /b 'c'\n[a]: /d\n\nSee [a] and [b][a].\n\n[e]: </f g>");
    keeps_around("| a |\n|---|\n| b |\n\nEDIT after");
    keeps_around("<div>\n\n*a*\n\n</div>\n\nEDIT\n\n</section>\n\n<br>\n");
}

#[test]
fn the_rest_of_an_edited_block() {
    keeps_around("* a\n\n* b EDIT\n\n  __c__ [d][e]\n\n[e]: /f");
    keeps_around(
        "Some \\[text\\] at https://a.b/c_d, <https://e.f>, _EDIT_ &amp; more\\\nof *it*.",
    );
    keeps_around("> [!NOTE]\n> a EDIT\n> \\(x\\)\n\nb");
    keeps_around("Setext EDIT\n---\nb");
    keeps_around("1) a\n1) EDIT\n   * b\n1) c");
}

#[test]
fn several_edits() {
    let markdown = "* a\n* b\n\nOne __two__ three\n\n+ c\n\nfour\nfive\n";
    let mut editor = Editor::open(markdown, BodySyntax::MARKDOWN);
    editor
        .replace("a", "ax")
        .replace("One", "1")
        .replace("three", "3")
        .replace("five", "5");
    assert_eq!(
        editor.save(),
        "* ax\n* b\n\n1 __two__ 3\n\n+ c\n\nfour\n5\n"
    );
    // Back to what it was.
    editor
        .replace("ax", "a")
        .replace("1", "One")
        .replace("3", "three")
        .replace("5", "five");
    assert_eq!(editor.save(), markdown);
}

#[test]
fn undo_restores_the_file() {
    let markdown = "* a\n\n__b__\n";
    let mut editor = Editor::open(markdown, BodySyntax::MARKDOWN);
    editor.replace("b", "c");
    assert_eq!(editor.save(), "* a\n\n__c__\n");
    let undo = posto_richtext::history::undo(&editor.state).unwrap();
    editor.state = editor.state.apply(undo);
    assert_eq!(editor.save(), markdown);
}

#[test]
fn moved_removed_and_added_blocks() {
    let markdown = "# A\ntext\n\n* one\n\n[r]: /u\n\n__two__ [x][r]\n\n\n\nthree\n";
    let change = |change: &dyn Fn(&mut Vec<Arc<Node>>)| {
        Editor::open(markdown, BodySyntax::MARKDOWN)
            .set_blocks(change)
            .save()
    };
    assert_eq!(change(&|_| {}), markdown);
    assert_eq!(
        change(&|blocks| drop(blocks.remove(2))),
        "# A\ntext\n\n[r]: /u\n\n__two__ [x][r]\n\n\n\nthree\n"
    );
    assert_eq!(
        change(&|blocks| blocks.swap(2, 3)),
        "# A\ntext\n\n__two__ [x][r]\n\n* one\n\n[r]: /u\n\n\n\nthree\n"
    );
    assert_eq!(
        change(&|blocks| blocks.insert(1, blocks[3].clone())),
        "# A\n\n__two__ [x][r]\n\ntext\n\n* one\n\n[r]: /u\n\n__two__ [x][r]\n\n\n\nthree\n"
    );
    assert_eq!(change(&|blocks| blocks.truncate(1)), "# A\n\n[r]: /u\n");
    assert_eq!(change(&|blocks| blocks.clear()), "");
}

/// Blocks that mean something else somewhere else are written anew there.
#[test]
fn blocks_that_need_their_place() {
    let markdown = "a\n\n    code\n\nb\n\n```\nopen";
    let mut editor = Editor::open(markdown, BodySyntax::MARKDOWN);
    editor.set_blocks(|blocks| {
        let list = LoadedBody::load("- item", BodySyntax::MARKDOWN).doc;
        blocks.insert(1, list.content[0].clone());
        blocks.push(blocks[0].clone());
    });
    assert_eq!(
        editor.save(),
        "a\n\n- item\n\n```\ncode\n```\n\nb\n\n```\nopen\n```\n\na"
    );
}

#[test]
fn line_endings() {
    let markdown = "* a\r\n* b\r\n\r\n{{< x\r\n  y >}}\r\n\r\nEDIT\r\nc\r\n";
    let mut editor = Editor::open(markdown, BodySyntax::MARKDOWN);
    assert_eq!(editor.save(), markdown);
    assert_eq!(
        editor.replace("EDIT", "d").save(),
        markdown.replace("EDIT", "d")
    );
    editor.set_blocks(|blocks| blocks.insert(1, blocks[0].clone()));
    assert!(!editor.save().replace("\r\n", "").contains('\n'));
    // A file that has both keeps both.
    keeps_around("a\r\nb\n\nc\r\n\nEDIT\n");
}

#[test]
fn imports() {
    let markdown =
        "import A from \"./A.astro\"\n\nimport B from \"./B.astro\"\n\n\n<A />\n<B/>\n\nEDIT\n";
    let mut editor = Editor::open(markdown, BodySyntax::MDX);
    assert_eq!(
        editor.replace("EDIT", "x").save(),
        markdown.replace("EDIT", "x")
    );
    editor.set_blocks(|blocks| drop(blocks.remove(1)));
    assert_eq!(editor.save(), "import A from \"./A.astro\"\n\n<A />\n\nx\n");
    let crlf =
        "import A from \"./A.astro\"\r\nimport B from \"./B.astro\"\r\n\r\n<A />\r\n\r\n<B />\r\n";
    let mut editor = Editor::open(crlf, BodySyntax::MDX);
    assert_eq!(editor.save(), crlf);
    editor.set_blocks(|blocks| drop(blocks.remove(1)));
    assert_eq!(
        editor.save(),
        "import A from \"./A.astro\"\r\n\r\n<A />\r\n"
    );
}

#[test]
fn empty_bodies() {
    for markdown in ["", "\n", "\n\n", "<!-- a -->\n", "[a]: /b\n"] {
        let mut editor = Editor::open(markdown, BodySyntax::MARKDOWN);
        assert_eq!(editor.save(), markdown);
    }
    let mut editor = Editor::open("", BodySyntax::MARKDOWN);
    let mut tr = editor.state.tr();
    tr.insert_text("a", Some((1, 1))).unwrap();
    editor.state = editor.state.apply(tr);
    assert_eq!(editor.save(), "a");
}

#[test]
fn what_cannot_be_written_anew() {
    let loss = |markdown, syntax| LoadedBody::load(markdown, syntax).loss();
    // Less-than signs start a tag in MDX, so Posto escapes them.
    let markdown = "import A from \"./A.astro\"\n\n<A />\n\n* a\n* I <3 b\n";
    let found = loss(markdown, BodySyntax::MDX).unwrap();
    assert_eq!((found.line, found.source.as_str()), (6, "* I <3 b"));
    // Editing around it keeps it all the same.
    let saved = Editor::open(markdown, BodySyntax::MDX)
        .replace("a", "c")
        .save();
    assert_eq!(saved, markdown.replace("* a", "* c"));

    for markdown in [
        "* a\n\n* b\n+ c",
        "_a_ __b__ `` c `` &amp; \\& \\[d\\] **`e`** [f][g] <https://h.i>\n\n[g]: /j",
        "0. a\n1. b\n\nSetext\n===\n\n\tcode\n\n***",
        "| a |\n|-|\n\n<br>\n</div>\n\n<!-- c -->",
    ] {
        assert_eq!(loss(markdown, BodySyntax::MARKDOWN), None, "{markdown}");
    }
}
