//! marked's `Tokenizer.ts`: one method per token type, each trying its rule
//! at the start of `src`.

use super::helpers::{
    advance, expand_tabs, find_closing_bracket, first_line, first_non_space, js_slice,
    js_substring, js_trim, js_trim_end, len16, rtrim, split_cells,
};
use super::jsregex::Caps;
use super::lexer::{Lexer, PrevChar};
use super::rules::{indent_sources, list_item_source, RULES};
use super::token::{TableCell, Token};
use crate::markdown::extensions::is_tag_line;
use crate::markdown::sources::Sources;
use crate::markdown::templates;

fn text_token(kind: &str, raw: &str, text: &str) -> Token {
    Token {
        text: Some(text.to_string()),
        ..Token::new(kind, raw)
    }
}

/// marked's `indentCodeCompensation`: strips a fence's own indentation from
/// each line of its content.
fn indent_code_compensation(raw: &str, text: &str) -> String {
    let other = &RULES.other;
    let Some(indent_to_code) = other
        .indent_code_compensation
        .exec(raw)
        .and_then(|m| m.get(1))
    else {
        return text.to_string();
    };
    let indent = len16(indent_to_code);
    text.split('\n')
        .map(|node| match other.beginning_space.exec(node) {
            Some(m) if len16(m.whole()) >= indent => js_slice(node, indent as i64, None),
            _ => node,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn unescape_punctuation(s: &str) -> String {
    RULES.inline.any_punctuation.replace_all(s, "$1")
}

/// `prevChar` tested against one of marked's single-character regexes.
fn prev_matches(prev: PrevChar, re: &super::jsregex::JsRegex) -> bool {
    prev.is_some_and(|c| re.exec(c.encode_utf8(&mut [0; 4])).is_some())
}

impl Lexer {
    pub(super) fn tok_space(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.block.newline.exec(src)?;
        (!cap.whole().is_empty()).then(|| Token::new("space", cap.whole()))
    }

    pub(super) fn tok_code(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.block.code.exec(src)?;
        let text = RULES.other.code_remove_indent.replace_all(cap.whole(), "");
        Some(Token {
            code_block_style: Some("indented".into()),
            text: Some(rtrim(&text, '\n').to_string()),
            ..Token::new("code", cap.whole())
        })
    }

    pub(super) fn tok_fences(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.block.fences.exec(src)?;
        let raw = cap.whole();
        let text = indent_code_compensation(raw, cap.get(3).unwrap_or(""));
        let lang = cap.get(2).map(|lang| {
            if lang.is_empty() {
                String::new()
            } else {
                unescape_punctuation(js_trim(lang))
            }
        });
        Some(Token {
            lang,
            text: Some(text),
            ..Token::new("code", raw)
        })
    }

    pub(super) fn tok_heading(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.block.heading.exec(src)?;
        let mut text = js_trim(cap.get(2).unwrap_or("")).to_string();
        if text.ends_with('#') {
            let trimmed = rtrim(&text, '#');
            // CommonMark requires a space before trailing #s.
            if trimmed.is_empty() || trimmed.ends_with(' ') {
                text = js_trim(trimmed).to_string();
            }
        }
        let tokens = self.inline(&text);
        Some(Token {
            depth: Some(cap.get(1).map_or(0, |h| h.len() as u32)),
            tokens: Some(tokens),
            ..text_token("heading", cap.whole(), &text)
        })
    }

    pub(super) fn tok_hr(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.block.hr.exec(src)?;
        Some(Token::new("hr", rtrim(cap.whole(), '\n')))
    }

    pub(super) fn tok_blockquote(&mut self, src: &str) -> Option<Token> {
        let other = &RULES.other;
        let cap = RULES.block.blockquote.exec(src)?;
        let mut lines: Vec<String> = rtrim(cap.whole(), '\n')
            .split('\n')
            .map(str::to_string)
            .collect();
        // A template tag isn't text that goes on in the quote.
        let mut at = 0;
        let tag = lines.iter().position(|line| {
            let start = at;
            at += line.len() + 1;
            start > 0 && is_tag_line(&src[start..], self.templates)
        });
        lines.truncate(tag.unwrap_or(lines.len()));
        let mut raw = String::new();
        let mut text = String::new();
        let mut tokens: Vec<Token> = Vec::new();

        while !lines.is_empty() {
            // Take lines up to a lazy continuation.
            let mut in_blockquote = false;
            let mut current: Vec<String> = Vec::new();
            let mut i = 0;
            while i < lines.len() {
                if other.blockquote_start.test(&lines[i]) {
                    current.push(lines[i].clone());
                    in_blockquote = true;
                } else if !in_blockquote {
                    current.push(lines[i].clone());
                } else {
                    break;
                }
                i += 1;
            }
            lines.drain(..i);

            let current_raw = current.join("\n");
            // Indent setext underlines by four so they can't make a heading.
            let current_text = other.blockquote_setext_replace2.replace_all(
                &other
                    .blockquote_setext_replace
                    .replace_all(&current_raw, "\n    $1"),
                "",
            );
            raw = if raw.is_empty() {
                current_raw
            } else {
                format!("{raw}\n{current_raw}")
            };
            text = if text.is_empty() {
                current_text.clone()
            } else {
                format!("{text}\n{current_text}")
            };

            // Lex the lines as top-level blocks, merging a paragraph that a
            // lazy line continues.
            let top = self.state.top;
            self.state.top = true;
            self.block_tokens_into(&current_text, &mut tokens, true);
            self.state.top = top;

            if lines.is_empty() {
                break;
            }

            let Some(last) = tokens.last() else {
                continue;
            };
            match last.kind.as_str() {
                // A blockquote continuation can't follow a code block.
                "code" => break,
                "blockquote" => {
                    let old_raw = last.raw.clone();
                    let old_text = last.text.clone().unwrap_or_default();
                    let new_text = format!("{old_raw}\n{}", lines.join("\n"));
                    let Some(new_token) = self.tok_blockquote(&new_text) else {
                        break;
                    };
                    // marked cuts by the old token's lengths even where they
                    // don't line up with `raw`/`text`; keep its arithmetic.
                    raw = format!(
                        "{}{}",
                        js_substring(&raw, 0, Some(len16(&raw) as i64 - len16(&old_raw) as i64)),
                        new_token.raw
                    );
                    text = format!(
                        "{}{}",
                        js_substring(
                            &text,
                            0,
                            Some(len16(&text) as i64 - len16(&old_text) as i64)
                        ),
                        new_token.text.as_deref().unwrap_or("")
                    );
                    if let Some(slot) = tokens.last_mut() {
                        *slot = new_token;
                    }
                    break;
                }
                "list" => {
                    let old_raw = last.raw.clone();
                    let new_text = format!("{old_raw}\n{}", lines.join("\n"));
                    let Some(new_token) = self.tok_list(&new_text) else {
                        break;
                    };
                    raw = format!(
                        "{}{}",
                        js_substring(&raw, 0, Some(len16(&raw) as i64 - len16(&old_raw) as i64)),
                        new_token.raw
                    );
                    text = format!(
                        "{}{}",
                        js_substring(&text, 0, Some(len16(&text) as i64 - len16(&old_raw) as i64)),
                        new_token.raw
                    );
                    lines = advance(&new_text, new_token.raw.len())
                        .split('\n')
                        .map(str::to_string)
                        .collect();
                    if let Some(slot) = tokens.last_mut() {
                        *slot = new_token;
                    }
                    continue;
                }
                _ => {}
            }
        }

        Some(Token {
            tokens: Some(tokens),
            ..text_token("blockquote", &raw, &text)
        })
    }

    pub(super) fn tok_list(&mut self, src: &str) -> Option<Token> {
        let other = &RULES.other;
        let cap = RULES.block.list.exec(src)?;
        let bull = js_trim(cap.get(1).unwrap_or(""));
        let ordered = bull.len() > 1;
        let start = if ordered {
            bull[..bull.len() - 1].parse::<u64>().ok()
        } else {
            None
        };
        let bull_source = if ordered {
            format!(r"\d{{1,9}}\{}", &bull[bull.len() - 1..])
        } else {
            format!(r"\{bull}")
        };
        let item_regex = self.cached_regex(list_item_source(&bull_source), "");

        let mut src = src;
        let mut list_raw = String::new();
        let mut loose = false;
        let mut items: Vec<Token> = Vec::new();
        let mut ends_with_blank_line = false;

        while !src.is_empty() {
            let mut end_early = false;
            let Some(cap) = item_regex.exec(src) else {
                break;
            };
            // A bullet that is really a thematic break ends the list.
            if RULES.block.hr.test(src) {
                break;
            }
            let mut raw = cap.whole().to_string();
            let bullet = cap.get(1).unwrap_or("");
            let rest = cap.get(2).unwrap_or("");
            src = advance(src, raw.len());

            let mut line = expand_tabs(first_line(rest), bullet.len());
            let mut next_line = first_line(src).to_string();
            let mut blank_line = js_trim(&line).is_empty();

            let mut item_contents = String::new();
            let mut indent;
            if blank_line {
                indent = bullet.len() + 1;
            } else {
                indent = first_non_space(&line).unwrap_or(0);
                // Content indented five or more is an indented code block
                // with a one-space item indent.
                if indent > 4 {
                    indent = 1;
                }
                item_contents = line[indent..].to_string();
                indent += bullet.len();
            }

            // Items begin with at most one blank line.
            if blank_line && other.blank_line.test(&next_line) {
                raw.push_str(&next_line);
                raw.push('\n');
                src = advance(src, next_line.len() + 1);
                end_early = true;
            }

            if !end_early {
                let [next_bullet, hr, fences_begin, heading_begin, html_begin, blockquote_begin] =
                    indent_sources(indent).map(|(source, flags)| self.cached_regex(source, flags));

                // Check if following lines belong to this item.
                while !src.is_empty() {
                    let raw_line = first_line(src).to_string();
                    next_line = raw_line.clone();
                    let next_line_without_tabs = next_line.replace('\t', "    ");

                    if is_tag_line(src, self.templates)
                        || fences_begin.test(&next_line)
                        || heading_begin.test(&next_line)
                        || html_begin.test(&next_line)
                        || blockquote_begin.test(&next_line)
                        || next_bullet.test(&next_line)
                        || hr.test(&next_line)
                    {
                        break;
                    }

                    let content_indent = first_non_space(&next_line_without_tabs);
                    if content_indent.is_some_and(|i| i >= indent) || js_trim(&next_line).is_empty()
                    {
                        item_contents.push('\n');
                        item_contents.push_str(js_slice(
                            &next_line_without_tabs,
                            indent as i64,
                            None,
                        ));
                    } else {
                        // Not indented enough: only a paragraph continues
                        // lazily.
                        if blank_line {
                            break;
                        }
                        let line_without_tabs = line.replace('\t', "    ");
                        if first_non_space(&line_without_tabs).is_some_and(|i| i >= 4)
                            || fences_begin.test(&line)
                            || heading_begin.test(&line)
                            || hr.test(&line)
                        {
                            break;
                        }
                        item_contents.push('\n');
                        item_contents.push_str(&next_line);
                    }

                    blank_line = js_trim(&next_line).is_empty();
                    raw.push_str(&raw_line);
                    raw.push('\n');
                    src = advance(src, raw_line.len() + 1);
                    line = js_slice(&next_line_without_tabs, indent as i64, None).to_string();
                }
            }

            if !loose {
                // A previous item ending in a blank line makes the list loose.
                if ends_with_blank_line {
                    loose = true;
                } else if other.double_blank_line.test(&raw) {
                    ends_with_blank_line = true;
                }
            }

            let task = other.list_is_task.test(&item_contents);
            list_raw.push_str(&raw);
            items.push(Token {
                task: Some(task),
                loose: Some(false),
                tokens: Some(Vec::new()),
                ..text_token("list_item", &raw, &item_contents)
            });
        }

        // The last item doesn't keep trailing blank lines.
        let last = items.last_mut()?;
        last.raw = js_trim_end(&last.raw).to_string();
        last.text = last.text.as_deref().map(|t| js_trim_end(t).to_string());
        let list_raw = js_trim_end(&list_raw).to_string();

        // Items are lexed now that the last one is trimmed.
        for item in &mut items {
            self.state.top = false;
            let item_text = item.text.clone().unwrap_or_default();
            let mut item_tokens = self.block_tokens(&item_text);

            if item.task == Some(true) {
                // Drop the checkbox markdown from the item's text.
                item.text = Some(other.list_replace_task.replace_first(&item_text, ""));
                if let Some(first) = item_tokens
                    .first_mut()
                    .filter(|t| t.kind == "text" || t.kind == "paragraph")
                {
                    first.raw = other.list_replace_task.replace_first(&first.raw, "");
                    first.text = first
                        .text
                        .as_deref()
                        .map(|t| other.list_replace_task.replace_first(t, ""));
                    // marked edits the newest queued entry that looks like a
                    // task, which isn't always this token's.
                    if let Some(queued) = self
                        .queued_srcs_mut()
                        .rev()
                        .find(|s| other.list_is_task.test(s))
                    {
                        *queued = other.list_replace_task.replace_first(queued, "");
                    }
                }

                if let Some(checkbox_raw) = other
                    .list_task_checkbox
                    .exec(&item.raw)
                    .map(|m| m.whole().to_string())
                {
                    let checked = checkbox_raw != "[ ]";
                    let checkbox = Token {
                        checked: Some(checked),
                        ..Token::new("checkbox", format!("{checkbox_raw} "))
                    };
                    item.checked = Some(checked);
                    if loose {
                        match item_tokens.first_mut() {
                            Some(first)
                                if (first.kind == "paragraph" || first.kind == "text")
                                    && first.tokens.is_some() =>
                            {
                                first.raw = format!("{}{}", checkbox.raw, first.raw);
                                first.text = Some(format!(
                                    "{}{}",
                                    checkbox.raw,
                                    first.text.as_deref().unwrap_or("")
                                ));
                                if let Some(tokens) = &mut first.tokens {
                                    tokens.insert(0, checkbox);
                                }
                            }
                            _ => {
                                let raw = checkbox.raw.clone();
                                item_tokens.insert(
                                    0,
                                    Token {
                                        tokens: Some(vec![checkbox]),
                                        ..text_token("paragraph", &raw, &raw)
                                    },
                                );
                            }
                        }
                    } else {
                        item_tokens.insert(0, checkbox);
                    }
                }
            }

            if !loose {
                // Blank lines between an item's blocks make the list loose.
                loose = item_tokens
                    .iter()
                    .filter(|t| t.kind == "space")
                    .any(|t| other.any_line.test(&t.raw));
            }
            item.tokens = Some(item_tokens);
        }

        if loose {
            for item in &mut items {
                item.loose = Some(true);
                for token in item.tokens.iter_mut().flatten() {
                    if token.kind == "text" {
                        token.kind = "paragraph".into();
                    }
                }
            }
        }

        Some(Token {
            ordered: Some(ordered),
            start,
            loose: Some(loose),
            items: Some(items),
            ..Token::new("list", list_raw)
        })
    }

    pub(super) fn tok_html(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.block.html.exec(src)?;
        // The raw-text tag name sits in one of groups 1-4 (see rules.rs);
        // marked compares it case-sensitively.
        let name = (1..=4).find_map(|i| cap.get(i));
        let pre = matches!(name, Some("pre" | "script" | "style"));
        Some(Token {
            block: Some(true),
            pre: Some(pre),
            ..text_token("html", cap.whole(), cap.whole())
        })
    }

    /// A definition, whose address can have templates in it.
    pub(super) fn tok_def(&mut self, src: &str) -> Option<Token> {
        if let Some(token) = self.plain_def(src) {
            return Some(token);
        }
        if !src.trim_start_matches(' ').starts_with('[') {
            return None;
        }
        let text = &src[..src.find("\n\n").unwrap_or(src.len())];
        let mut sources = Sources::default();
        let masked = templates::mask(text, self.templates, &mut sources)?;
        let mut token = self.plain_def(&masked)?;
        for text in [&mut token.tag, &mut token.href, &mut token.title] {
            *text = text.take().map(|text| sources.unmask(text));
        }
        let raw = sources.unmask(std::mem::take(&mut token.raw));
        // The empty lines below it are part of it.
        let below = &src[raw.len()..];
        let end = below.len() - below.trim_start_matches('\n').len();
        token.raw = src[..raw.len() + end].to_string();
        Some(token)
    }

    fn plain_def(&mut self, src: &str) -> Option<Token> {
        let other = &RULES.other;
        let cap = RULES.block.def.exec(src)?;
        let tag = other
            .multiple_space_global
            .replace_all(&cap.get(1).unwrap_or("").to_lowercase(), " ");
        let href = match cap.truthy(2) {
            Some(href) => unescape_punctuation(&other.href_brackets.replace_first(href, "$1")),
            None => String::new(),
        };
        let title = cap
            .truthy(3)
            .map(|t| unescape_punctuation(js_substring(t, 1, Some(len16(t) as i64 - 1))));
        Some(Token {
            tag: Some(tag),
            href: Some(href),
            title,
            ..Token::new("def", cap.whole())
        })
    }

    pub(super) fn tok_table(&mut self, src: &str) -> Option<Token> {
        let other = &RULES.other;
        let cap = RULES.block.table.exec(src)?;
        let delimiter_row = cap.get(2).unwrap_or("");
        // Without a pipe or colon the delimiter row is a setext underline.
        if !other.table_delimiter.test(delimiter_row) {
            return None;
        }

        let headers = split_cells(cap.get(1).unwrap_or(""), None);
        let stripped = other.table_align_chars.replace_all(delimiter_row, "");
        let aligns: Vec<&str> = stripped.split('|').collect();
        let rows: Vec<String> = match cap.get(3) {
            Some(rows) if !js_trim(rows).is_empty() => other
                .table_row_blank_line
                .replace_first(rows, "")
                .split('\n')
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        };

        // Header and delimiter rows must have the same number of cells.
        if headers.len() != aligns.len() {
            return None;
        }

        let align: Vec<Option<String>> = aligns
            .iter()
            .map(|a| {
                if other.table_align_right.test(a) {
                    Some("right".to_string())
                } else if other.table_align_center.test(a) {
                    Some("center".to_string())
                } else if other.table_align_left.test(a) {
                    Some("left".to_string())
                } else {
                    None
                }
            })
            .collect();

        let header: Vec<TableCell> = headers
            .iter()
            .enumerate()
            .map(|(i, text)| TableCell {
                text: text.clone(),
                tokens: self.inline(text),
                header: true,
                align: align.get(i).cloned().flatten(),
            })
            .collect();

        let mut body = Vec::with_capacity(rows.len());
        for row in &rows {
            let cells = split_cells(row, Some(header.len()))
                .into_iter()
                .enumerate()
                .map(|(i, text)| TableCell {
                    tokens: self.inline(&text),
                    text,
                    header: false,
                    align: align.get(i).cloned().flatten(),
                })
                .collect();
            body.push(cells);
        }

        Some(Token {
            header: Some(header),
            align: Some(align),
            rows: Some(body),
            ..Token::new("table", cap.whole())
        })
    }

    pub(super) fn tok_lheading(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.block.lheading.exec(src)?;
        let text = js_trim(cap.get(1).unwrap_or("")).to_string();
        let depth = if cap.get(2).is_some_and(|u| u.starts_with('=')) {
            1
        } else {
            2
        };
        let tokens = self.inline(&text);
        Some(Token {
            depth: Some(depth),
            tokens: Some(tokens),
            ..text_token("heading", cap.whole(), &text)
        })
    }

    pub(super) fn tok_paragraph(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.block.paragraph.exec(src)?;
        let body = cap.get(1).unwrap_or("");
        let text = body.strip_suffix('\n').unwrap_or(body);
        let tokens = self.inline(text);
        Some(Token {
            tokens: Some(tokens),
            ..text_token("paragraph", cap.whole(), text)
        })
    }

    pub(super) fn tok_text(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.block.text.exec(src)?;
        let tokens = self.inline(cap.whole());
        Some(Token {
            tokens: Some(tokens),
            ..text_token("text", cap.whole(), cap.whole())
        })
    }

    pub(super) fn tok_escape(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.inline.escape.exec(src)?;
        Some(text_token("escape", cap.whole(), cap.get(1).unwrap_or("")))
    }

    pub(super) fn tok_tag(&mut self, src: &str) -> Option<Token> {
        let other = &RULES.other;
        let cap = RULES.inline.tag.exec(src)?;
        let raw = cap.whole();
        if !self.state.in_link && other.start_a_tag.test(raw) {
            self.state.in_link = true;
        } else if self.state.in_link && other.end_a_tag.test(raw) {
            self.state.in_link = false;
        }
        if !self.state.in_raw_block && other.start_pre_script_tag.test(raw) {
            self.state.in_raw_block = true;
        } else if self.state.in_raw_block && other.end_pre_script_tag.test(raw) {
            self.state.in_raw_block = false;
        }
        Some(Token {
            in_link: Some(self.state.in_link),
            in_raw_block: Some(self.state.in_raw_block),
            block: Some(false),
            ..text_token("html", raw, raw)
        })
    }

    /// marked's `outputLink`.
    fn output_link(
        &mut self,
        raw: &str,
        label: &str,
        href: String,
        title: Option<String>,
    ) -> Token {
        let text = RULES.other.output_link_replace.replace_all(label, "$1");
        self.state.in_link = true;
        let tokens = self.nested_inline_tokens(&text);
        self.state.in_link = false;
        let kind = if raw.starts_with('!') {
            "image"
        } else {
            "link"
        };
        Token {
            href: Some(href),
            title: title.filter(|t| !t.is_empty()),
            tokens: Some(tokens),
            ..text_token(kind, raw, &text)
        }
    }

    pub(super) fn tok_link(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.inline.link.exec(src)?;
        let mut whole = cap.whole().to_string();
        let label = cap.get(1).unwrap_or("");
        let mut href = cap.get(2).unwrap_or("").to_string();
        let mut title_cap = cap.get(3).map(str::to_string);

        let trimmed_url = js_trim(&href).to_string();
        if trimmed_url.starts_with('<') {
            // CommonMark requires matching angle brackets...
            if !trimmed_url.ends_with('>') {
                return None;
            }
            // ...and the closing one can't be escaped.
            let without_close = js_slice(&trimmed_url, 0, Some(-1));
            let slashes = len16(without_close) - len16(rtrim(without_close, '\\'));
            if (slashes + 1).is_multiple_of(2) {
                return None;
            }
        } else {
            let last_paren = find_closing_bracket(&href, '(', ')');
            if last_paren == -2 {
                // More open parens than closed.
                return None;
            }
            if last_paren > -1 {
                let start = if whole.starts_with('!') { 5 } else { 4 };
                let link_len = start + len16(label) as i64 + last_paren;
                href = js_substring(&href, 0, Some(last_paren)).to_string();
                whole = js_trim(js_substring(&whole, 0, Some(link_len))).to_string();
                title_cap = Some(String::new());
            }
        }

        let title = match title_cap.as_deref() {
            Some(t) if !t.is_empty() => js_slice(t, 1, Some(-1)).to_string(),
            _ => String::new(),
        };
        let mut href = js_trim(&href).to_string();
        if href.starts_with('<') {
            href = js_slice(&href, 1, Some(-1)).to_string();
        }
        let href = if href.is_empty() {
            href
        } else {
            unescape_punctuation(&href)
        };
        let title = if title.is_empty() {
            title
        } else {
            unescape_punctuation(&title)
        };
        let label = label.to_string();
        Some(self.output_link(&whole, &label, href, Some(title)))
    }

    pub(super) fn tok_reflink(&mut self, src: &str) -> Option<Token> {
        let inline = &RULES.inline;
        let cap: Caps<'_> = inline
            .reflink
            .exec(src)
            .or_else(|| inline.nolink.exec(src))?;
        let link_string = cap.truthy(2).or_else(|| cap.get(1)).unwrap_or("");
        let key = RULES
            .other
            .multiple_space_global
            .replace_all(link_string, " ")
            .to_lowercase();
        let Some(link) = self.link(&key).cloned() else {
            let first = cap
                .whole()
                .chars()
                .next()
                .map(String::from)
                .unwrap_or_default();
            return Some(text_token("text", &first, &first));
        };
        let label = cap.get(1).unwrap_or("").to_string();
        let whole = cap.whole().to_string();
        Some(self.output_link(&whole, &label, link.href, link.title))
    }

    pub(super) fn tok_em_strong(
        &mut self,
        src: &str,
        masked_src: &str,
        prev_char: PrevChar,
    ) -> Option<Token> {
        let inline = &RULES.inline;
        let lmatch = inline.em_strong_l_delim.exec(src)?;
        if (1..=4).all(|i| lmatch.truthy(i).is_none()) {
            return None;
        }
        // An underscore can't open between two alphanumerics.
        if lmatch.truthy(4).is_some() && prev_matches(prev_char, &RULES.other.unicode_alpha_numeric)
        {
            return None;
        }
        let next_char = lmatch.truthy(1).or_else(|| lmatch.truthy(3));
        if !(next_char.is_none()
            || prev_char.is_none()
            || prev_matches(prev_char, &inline.punctuation))
        {
            return None;
        }

        let l_length = lmatch.whole().chars().count() as i64 - 1;
        let mut delim_total = l_length;
        let mut mid_delim_total = 0i64;
        let end_reg = if lmatch.whole().starts_with('*') {
            &inline.em_strong_r_delim_ast
        } else {
            &inline.em_strong_r_delim_und
        };
        // The masked source clipped to the same section as `src`, counted
        // in UTF-16 as marked does.
        let masked = js_slice(masked_src, -(len16(src) as i64) + l_length, None);

        let mut pos = 0;
        while let Some(m) = end_reg.exec_at(masked, pos) {
            pos = next_pos(masked, &m);
            let Some(r_delim) = (1..=6).find_map(|i| m.truthy(i)) else {
                // A lone `*` inside `__abc*abc__`.
                continue;
            };
            let mut r_length = r_delim.chars().count() as i64;

            if m.truthy(3).is_some() || m.truthy(4).is_some() {
                // Another left delimiter.
                delim_total += r_length;
                continue;
            } else if (m.truthy(5).is_some() || m.truthy(6).is_some())
                && l_length % 3 != 0
                && (l_length + r_length) % 3 == 0
            {
                // CommonMark emphasis rules 9 and 10.
                mid_delim_total += r_length;
                continue;
            }

            delim_total -= r_length;
            if delim_total > 0 {
                continue;
            }

            // Drop extra delimiters: *a*** -> *a*
            r_length = r_length.min(r_length + delim_total + mid_delim_total);
            let last_char_length = m.whole().chars().next().map_or(0, char::len_utf16) as i64;
            let index = len16(&masked[..m.start()]) as i64;
            let raw = js_slice(src, 0, Some(l_length + index + last_char_length + r_length));

            // The smaller delimiter run decides: odd is em, even is strong.
            let (kind, cut) = if l_length.min(r_length) % 2 != 0 {
                ("em", 1)
            } else {
                ("strong", 2)
            };
            let text = js_slice(raw, cut, Some(-cut)).to_string();
            let tokens = self.nested_inline_tokens(&text);
            return Some(Token {
                tokens: Some(tokens),
                ..text_token(kind, raw, &text)
            });
        }
        None
    }

    pub(super) fn tok_codespan(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.inline.code.exec(src)?;
        let mut text = cap.get(2).unwrap_or("").replace('\n', " ");
        let has_non_space = text.contains(|c| c != ' ');
        if has_non_space && text.starts_with(' ') && text.ends_with(' ') {
            text = text[1..text.len() - 1].to_string();
        }
        Some(text_token("codespan", cap.whole(), &text))
    }

    pub(super) fn tok_br(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.inline.br.exec(src)?;
        Some(Token::new("br", cap.whole()))
    }

    pub(super) fn tok_del(
        &mut self,
        src: &str,
        masked_src: &str,
        prev_char: PrevChar,
    ) -> Option<Token> {
        let inline = &RULES.inline;
        let lmatch = inline.del_l_delim.exec(src)?;
        let next_char = lmatch.truthy(1);
        if !(next_char.is_none()
            || prev_char.is_none()
            || prev_matches(prev_char, &inline.punctuation))
        {
            return None;
        }

        let l_length = lmatch.whole().chars().count() as i64 - 1;
        let mut delim_total = l_length;
        let masked = js_slice(masked_src, -(len16(src) as i64) + l_length, None);

        let mut pos = 0;
        while let Some(m) = inline.del_r_delim.exec_at(masked, pos) {
            pos = next_pos(masked, &m);
            let Some(r_delim) = (1..=6).find_map(|i| m.truthy(i)) else {
                continue;
            };
            let mut r_length = r_delim.chars().count() as i64;
            if r_length != l_length {
                continue;
            }
            if m.truthy(3).is_some() || m.truthy(4).is_some() {
                delim_total += r_length;
                continue;
            }
            delim_total -= r_length;
            if delim_total > 0 {
                continue;
            }
            r_length = r_length.min(r_length + delim_total);
            let last_char_length = m.whole().chars().next().map_or(0, char::len_utf16) as i64;
            let index = len16(&masked[..m.start()]) as i64;
            let raw = js_slice(src, 0, Some(l_length + index + last_char_length + r_length));
            let text = js_slice(raw, l_length, Some(-l_length)).to_string();
            let tokens = self.nested_inline_tokens(&text);
            return Some(Token {
                tokens: Some(tokens),
                ..text_token("del", raw, &text)
            });
        }
        None
    }

    pub(super) fn tok_autolink(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.inline.autolink.exec(src)?;
        let text = cap.get(1).unwrap_or("");
        let href = if cap.get(2) == Some("@") {
            format!("mailto:{text}")
        } else {
            text.to_string()
        };
        Some(Token {
            href: Some(href),
            tokens: Some(vec![text_token("text", text, text)]),
            ..text_token("link", cap.whole(), text)
        })
    }

    pub(super) fn tok_url(&mut self, src: &str) -> Option<Token> {
        let inline = &RULES.inline;
        let cap = inline.url.exec(src)?;
        let (raw, text, href) = if cap.get(2) == Some("@") {
            let text = cap.whole().to_string();
            (text.clone(), text.clone(), format!("mailto:{text}"))
        } else {
            // Extended autolink path validation: trim trailing punctuation
            // until stable.
            let mut current = cap.whole().to_string();
            loop {
                let next = inline
                    .backpedal
                    .exec(&current)
                    .map_or(String::new(), |m| m.whole().to_string());
                if next == current {
                    break;
                }
                current = next;
            }
            let href = if cap.get(1) == Some("www.") {
                format!("http://{current}")
            } else {
                current.clone()
            };
            (current.clone(), current, href)
        };
        Some(Token {
            href: Some(href),
            tokens: Some(vec![text_token("text", &text, &text)]),
            ..text_token("link", &raw, &text)
        })
    }

    pub(super) fn tok_inline_text(&mut self, src: &str) -> Option<Token> {
        let cap = RULES.inline.text.exec(src)?;
        Some(Token {
            escaped: Some(self.state.in_raw_block),
            ..text_token("text", cap.whole(), cap.whole())
        })
    }
}

/// Where a `g` regex's next `exec` starts after `m` (`lastIndex`).
fn next_pos(text: &str, m: &Caps<'_>) -> usize {
    if m.end() > m.start() {
        m.end()
    } else {
        m.end() + text[m.end()..].chars().next().map_or(1, char::len_utf8)
    }
}
