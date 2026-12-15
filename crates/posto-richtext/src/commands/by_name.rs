//! Commands by TipTap name with JSON arguments, as the golden fixtures
//! record them (a bare position argument is written `{"pos": n}`).

use super::{AttrTarget, Command, Content, InsertOptions};
use crate::model::{Attrs, MarkKind, NodeKind};
use serde_json::Value;

fn object(value: Option<&Value>) -> Attrs {
    match value {
        Some(Value::Object(map)) => map.clone(),
        _ => Attrs::new(),
    }
}

fn node_kind(value: Option<&Value>) -> Result<NodeKind, String> {
    let name = value.and_then(Value::as_str).ok_or("missing node type")?;
    NodeKind::from_name(name).ok_or_else(|| format!("unknown node type {name}"))
}

fn mark_kind(value: Option<&Value>) -> Result<MarkKind, String> {
    let name = value.and_then(Value::as_str).ok_or("missing mark type")?;
    MarkKind::from_name(name).ok_or_else(|| format!("unknown mark type {name}"))
}

fn position(value: Option<&Value>, key: &str) -> Result<usize, String> {
    value
        .and_then(|v| v.get(key))
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .ok_or_else(|| format!("missing {key}"))
}

fn content(value: Option<&Value>) -> Content {
    match value {
        Some(Value::String(html)) => Content::Html(html.clone()),
        Some(other) => Content::Json(other.clone()),
        None => Content::Html(String::new()),
    }
}

fn insert_options(value: Option<&Value>) -> InsertOptions {
    InsertOptions {
        update_selection: value
            .and_then(|v| v.get("updateSelection"))
            .and_then(Value::as_bool)
            .unwrap_or(true),
    }
}

impl Command {
    /// The command TipTap calls `name`, with its arguments.
    pub fn from_json(name: &str, args: &[Value]) -> Result<Command, String> {
        use Command::*;
        let arg = |index: usize| args.get(index);
        let extend = |index: usize| {
            arg(index)
                .and_then(|v| v.get("extendEmptyMarkRange"))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        Ok(match name {
            "toggleMark" => ToggleMark {
                mark: mark_kind(arg(0))?,
                attrs: object(arg(1)),
                extend_empty_mark_range: extend(2),
            },
            "setMark" => SetMark {
                mark: mark_kind(arg(0))?,
                attrs: object(arg(1)),
            },
            "unsetMark" => UnsetMark {
                mark: mark_kind(arg(0))?,
                extend_empty_mark_range: extend(1),
            },
            "unsetAllMarks" => UnsetAllMarks,
            "extendMarkRange" => ExtendMarkRange {
                mark: mark_kind(arg(0))?,
                attrs: arg(1).map(|v| object(Some(v))),
            },
            "toggleBold" => ToggleBold,
            "toggleItalic" => ToggleItalic,
            "toggleStrike" => ToggleStrike,
            "toggleCode" => ToggleCode,
            "setLink" => SetLink {
                attrs: object(arg(0)),
            },
            "toggleLink" => ToggleLink {
                attrs: object(arg(0)),
            },
            "unsetLink" => UnsetLink,
            "setNode" => SetNode {
                node: node_kind(arg(0))?,
                attrs: object(arg(1)),
            },
            "toggleNode" => ToggleNode {
                node: node_kind(arg(0))?,
                toggle: node_kind(arg(1))?,
                attrs: object(arg(2)),
            },
            "setParagraph" => SetParagraph,
            "setHeading" | "toggleHeading" => {
                let level = arg(0)
                    .and_then(|v| v.get("level"))
                    .and_then(Value::as_u64)
                    .ok_or("missing level")?;
                let level = u8::try_from(level).unwrap_or(0);
                if name == "setHeading" {
                    SetHeading { level }
                } else {
                    ToggleHeading { level }
                }
            }
            "setCodeBlock" => SetCodeBlock {
                attrs: object(arg(0)),
            },
            "toggleCodeBlock" => ToggleCodeBlock {
                attrs: object(arg(0)),
            },
            "clearNodes" => ClearNodes,
            "wrapIn" => WrapIn {
                node: node_kind(arg(0))?,
                attrs: object(arg(1)),
            },
            "toggleWrap" => ToggleWrap {
                node: node_kind(arg(0))?,
                attrs: object(arg(1)),
            },
            "lift" => Lift {
                node: node_kind(arg(0))?,
                attrs: object(arg(1)),
            },
            "setBlockquote" => SetBlockquote,
            "toggleBlockquote" => ToggleBlockquote,
            "unsetBlockquote" => UnsetBlockquote,
            "toggleList" => ToggleList {
                list: node_kind(arg(0))?,
                item: node_kind(arg(1))?,
                keep_marks: arg(2).and_then(Value::as_bool).unwrap_or(false),
                attrs: object(arg(3)),
            },
            "toggleBulletList" => ToggleBulletList,
            "toggleOrderedList" => ToggleOrderedList,
            "wrapInList" => WrapInList {
                list: node_kind(arg(0))?,
                attrs: object(arg(1)),
            },
            "liftListItem" => LiftListItem,
            "sinkListItem" => SinkListItem,
            "splitListItem" => SplitListItem {
                attrs: object(arg(1)),
            },
            "deleteSelection" => DeleteSelection,
            "joinBackward" => JoinBackward,
            "joinForward" => JoinForward,
            "joinUp" => JoinUp,
            "joinDown" => JoinDown,
            "joinTextblockBackward" => JoinTextblockBackward,
            "joinTextblockForward" => JoinTextblockForward,
            "joinItemBackward" => JoinItemBackward,
            "joinItemForward" => JoinItemForward,
            "selectNodeBackward" => SelectNodeBackward,
            "selectNodeForward" => SelectNodeForward,
            "splitBlock" => SplitBlock {
                keep_marks: arg(0)
                    .and_then(|v| v.get("keepMarks"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
            },
            "liftEmptyBlock" => LiftEmptyBlock,
            "createParagraphNear" => CreateParagraphNear,
            "newlineInCode" => NewlineInCode,
            "exitCode" => ExitCode,
            "selectAll" => SelectAll,
            "selectParentNode" => SelectParentNode,
            "selectTextblockStart" => SelectTextblockStart,
            "selectTextblockEnd" => SelectTextblockEnd,
            "deleteCurrentNode" => DeleteCurrentNode,
            "deleteNode" => DeleteNode {
                node: node_kind(arg(0))?,
            },
            "deleteRange" => DeleteRange {
                from: position(arg(0), "from")?,
                to: position(arg(0), "to")?,
            },
            "undoInputRule" => UndoInputRule,
            "insertContent" => InsertContent {
                content: content(arg(0)),
                options: insert_options(arg(1)),
            },
            "insertContentAt" => {
                let (from, to) = match arg(0) {
                    Some(v) if v.get("pos").is_some() => {
                        let pos = position(arg(0), "pos")?;
                        (pos, pos)
                    }
                    _ => (position(arg(0), "from")?, position(arg(0), "to")?),
                };
                InsertContentAt {
                    from,
                    to,
                    content: content(arg(1)),
                    options: insert_options(arg(2)),
                }
            }
            "setHardBreak" => SetHardBreak,
            "setHorizontalRule" => SetHorizontalRule,
            "setTextSelection" => {
                let (from, to) = match arg(0) {
                    Some(v) if v.get("pos").is_some() => {
                        let pos = position(arg(0), "pos")?;
                        (pos, pos)
                    }
                    _ => (position(arg(0), "from")?, position(arg(0), "to")?),
                };
                SetTextSelection { from, to }
            }
            "setNodeSelection" => SetNodeSelection {
                pos: position(arg(0), "pos")?,
            },
            "focus" => Focus {
                pos: arg(0)
                    .and_then(|v| v.get("pos"))
                    .and_then(Value::as_u64)
                    .map(|n| n as usize),
            },
            "updateAttributes" => {
                let name = arg(0).and_then(Value::as_str).ok_or("missing type")?;
                let target = if let Some(kind) = NodeKind::from_name(name) {
                    AttrTarget::Node(kind)
                } else if let Some(kind) = MarkKind::from_name(name) {
                    AttrTarget::Mark(kind)
                } else {
                    return Err(format!("unknown type {name}"));
                };
                UpdateAttributes {
                    target,
                    attrs: object(arg(1)),
                }
            }
            "undo" => Undo,
            "redo" => Redo,
            other => return Err(format!("unknown command {other}")),
        })
    }
}
