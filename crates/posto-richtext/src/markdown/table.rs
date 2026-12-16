//! Reading a table's source for display. The document keeps tables as their
//! Markdown, so saving never rewrites one.

use super::extensions;
use super::json::JNode;
use super::marked::{Lexer, TableCell};
use super::parse::Parser;
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColumnAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub columns: Vec<ColumnAlign>,
    pub header: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

/// The table `source` describes, its cells as text without formatting.
pub fn read_table(source: &str) -> Option<Table> {
    let mut lexer = Lexer::new(extensions::registered(false));
    let token = lexer
        .lex(source)
        .into_iter()
        .find(|token| token.kind == "table")?;
    let header = token.header.unwrap_or_default();
    let columns = header
        .iter()
        .map(|cell| match cell.align.as_deref() {
            Some("center") => ColumnAlign::Center,
            Some("right") => ColumnAlign::Right,
            _ => ColumnAlign::Left,
        })
        .collect();
    let mut parser = Parser { lexer: &mut lexer };
    let mut texts = |cells: &[TableCell]| -> Vec<String> {
        let text = |cell: &TableCell| parser.parse_inline(&cell.tokens).iter().map(text).collect();
        cells.iter().map(text).collect()
    };
    Some(Table {
        columns,
        header: texts(&header),
        rows: token
            .rows
            .unwrap_or_default()
            .iter()
            .map(|row| texts(row))
            .collect(),
    })
}

/// What a reader sees of an inline node, as text.
fn text(node: &JNode) -> String {
    let attr = |name: &str| {
        let value = node.attrs.as_ref().and_then(|attrs| attrs.get(name));
        value
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    match node.kind.as_str() {
        "text" => node.text.clone().unwrap_or_default(),
        "image" => attr("alt"),
        "hardBreak" => "\n".into(),
        "htmlInline" if attr("source").starts_with("<br") => "\n".into(),
        "htmlInline" if attr("source").starts_with("<!--") => String::new(),
        _ => attr("source"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_are_text() {
        let table = read_table(
            "| Name | *Size* | |\n|:--|--:|:-:|\n| `a\\|b` | **1** [kb](/u) | ![pic](i.png) |\n| c |",
        )
        .unwrap();
        assert_eq!(
            table.columns,
            [ColumnAlign::Left, ColumnAlign::Right, ColumnAlign::Center]
        );
        assert_eq!(table.header, ["Name", "Size", ""]);
        assert_eq!(table.rows, [["a|b", "1 kb", "pic"], ["c", "", ""]]);
        assert_eq!(read_table("no table"), None);
    }
}
