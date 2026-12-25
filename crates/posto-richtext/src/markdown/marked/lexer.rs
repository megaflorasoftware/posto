//! marked's `Lexer.ts`: the block and inline loops, the deferred inline
//! queue, and extensions.

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use super::helpers::{advance, byte16, len16};
use super::jsregex::JsRegex;
use super::rules::RULES;
use super::token::{TableCell, Token};
use crate::markdown::sources::Sources;
use crate::markdown::templates;
use posto_core::TemplateSyntax;

/// Which loop an extension's tokenizer runs in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Level {
    Block,
    Inline,
}

/// A marked tokenizer extension (`marked.use({ extensions: [...] })`).
pub trait TokenizerExtension: Send + Sync {
    fn name(&self) -> &str;
    fn level(&self) -> Level;
    /// marked's `start(src)`: byte index of a possible match, or `None` for
    /// -1. Paragraphs (block) and text runs (inline) stop just before it.
    fn start(&self, src: &str) -> Option<usize>;
    /// marked's `tokenizer(src, tokens)` with `this.lexer`. Returning a token
    /// consumes `token.raw.len()` bytes of `src`.
    fn tokenize(&self, src: &str, lexer: &mut Lexer) -> Option<Token>;
    /// The parts of `src` in which `*`, `_` and `~` don't format text, in
    /// order. marked only knows its own, such as code.
    fn verbatim(&self, _src: &str) -> Vec<Range<usize>> {
        Vec::new()
    }
}

/// marked's `lexer.state`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LexerState {
    pub in_link: bool,
    pub in_raw_block: bool,
    pub top: bool,
}

impl Default for LexerState {
    fn default() -> Self {
        LexerState {
            in_link: false,
            in_raw_block: false,
            top: true,
        }
    }
}

/// A link reference definition (`tokens.links[tag]`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkDef {
    pub href: String,
    /// `None` where marked's title is `undefined` (no title given).
    pub title: Option<String>,
}

#[derive(Clone, Debug)]
struct Queued {
    id: usize,
    src: String,
}

/// The JavaScript character marked keeps as `prevChar` between inline
/// tokens. marked takes the last UTF-16 unit of a text run, so after an
/// astral character it holds a lone low surrogate, which is neither
/// punctuation, space nor alphanumeric. U+FFFF stands in for it: it's in
/// none of those classes either.
pub(super) type PrevChar = Option<char>;

const LONE_SURROGATE: char = '\u{FFFF}';

/// A port of marked's lexer with its default options (GFM, not pedantic,
/// no `breaks`).
pub struct Lexer {
    pub state: LexerState,
    /// Template syntax to read as the `template` tokens marked doesn't have.
    pub(crate) templates: TemplateSyntax,
    /// Leave the empty lines below a definition that turns out to be text.
    pub(crate) keeps_empty_lines: bool,
    pub(super) links: HashMap<String, LinkDef>,
    /// Definitions from elsewhere, for when the source is part of a longer one.
    pub(crate) known_links: Arc<HashMap<String, LinkDef>>,
    /// Block tokenizers newest first, as marked unshifts them.
    block_exts: Vec<Arc<dyn TokenizerExtension>>,
    inline_exts: Vec<Arc<dyn TokenizerExtension>>,
    /// Start functions in registration order.
    block_starts: Vec<Arc<dyn TokenizerExtension>>,
    inline_starts: Vec<Arc<dyn TokenizerExtension>>,
    queue: Vec<Queued>,
    next_id: usize,
    regex_cache: HashMap<(String, &'static str), Arc<JsRegex>>,
}

impl Lexer {
    /// `extensions` in registration order (marked's `use()` order).
    pub fn new(extensions: Vec<Arc<dyn TokenizerExtension>>) -> Self {
        let of_level = |level: Level| -> Vec<Arc<dyn TokenizerExtension>> {
            extensions
                .iter()
                .filter(|e| e.level() == level)
                .cloned()
                .collect()
        };
        let block_starts = of_level(Level::Block);
        let inline_starts = of_level(Level::Inline);
        Lexer {
            state: LexerState::default(),
            templates: TemplateSyntax::NONE,
            keeps_empty_lines: false,
            links: HashMap::new(),
            known_links: Arc::default(),
            block_exts: block_starts.iter().rev().cloned().collect(),
            inline_exts: inline_starts.iter().rev().cloned().collect(),
            block_starts,
            inline_starts,
            queue: Vec::new(),
            next_id: 0,
            regex_cache: HashMap::new(),
        }
    }

    /// marked's `lexer.lex(src)` on a fresh lexer: normalizes line endings,
    /// runs the block pass, then the deferred inline pass. Link definitions
    /// and state from an earlier call are cleared first.
    pub fn lex(&mut self, src: &str) -> Vec<Token> {
        self.links.clear();
        self.state = LexerState::default();
        self.queue.clear();
        let src = RULES.other.carriage_return.replace_all(src, "\n");
        let mut tokens = Vec::new();
        self.block_tokens_into(&src, &mut tokens, false);
        self.flush_inline(&mut tokens);
        tokens
    }

    /// The link reference definitions found by the last `lex`
    /// (`tokens.links`), keyed by normalized label.
    pub fn links(&self) -> &HashMap<String, LinkDef> {
        &self.links
    }

    pub(super) fn link(&self, label: &str) -> Option<&LinkDef> {
        self.links
            .get(label)
            .or_else(|| self.known_links.get(label))
    }

    /// `lexer.blockTokens(src)` with a fresh token list. Inline lexing of the
    /// result is deferred to the end of `lex`, as marked's `inlineQueue`
    /// does: until then, lists awaiting it hold a placeholder token
    /// (`Token::is_pending_inline`).
    pub fn block_tokens(&mut self, src: &str) -> Vec<Token> {
        let mut tokens = Vec::new();
        self.block_tokens_into(src, &mut tokens, false);
        tokens
    }

    /// `lexer.inlineTokens(src)`, run immediately.
    pub fn inline_tokens(&mut self, src: &str) -> Vec<Token> {
        let mut sources = Sources::default();
        let Some(masked) = templates::mask(src, self.templates, &mut sources) else {
            return self.nested_inline_tokens(src);
        };
        let mut tokens = self.nested_inline_tokens(&masked);
        templates::unmask(&mut tokens, &sources);
        tokens
    }

    /// The same for part of a text whose templates are out of the way.
    pub(super) fn nested_inline_tokens(&mut self, src: &str) -> Vec<Token> {
        let mut tokens = Vec::new();
        self.inline_tokens_into(src, &mut tokens);
        tokens
    }

    /// `lexer.inline(src)`: queues `src` for the deferred inline pass and
    /// returns the list that pass will fill.
    pub fn inline(&mut self, src: &str) -> Vec<Token> {
        let id = self.next_id;
        self.next_id += 1;
        self.queue.push(Queued {
            id,
            src: src.to_string(),
        });
        vec![Token::pending_inline(id)]
    }

    /// Sets the source of the newest queued inline entry
    /// (`inlineQueue.at(-1).src = ...`).
    pub(super) fn set_last_queued_src(&mut self, src: &str) {
        if let Some(last) = self.queue.last_mut() {
            last.src = src.to_string();
        }
    }

    pub(super) fn pop_queued(&mut self) {
        self.queue.pop();
    }

    /// Mutable access to queued sources, newest last, for the task-list
    /// checkbox cleanup.
    pub(super) fn queued_srcs_mut(&mut self) -> impl DoubleEndedIterator<Item = &mut String> {
        self.queue.iter_mut().map(|q| &mut q.src)
    }

    pub(super) fn cached_regex(&mut self, source: String, flags: &'static str) -> Arc<JsRegex> {
        self.regex_cache
            .entry((source, flags))
            .or_insert_with_key(|(source, flags)| Arc::new(JsRegex::new(source, flags)))
            .clone()
    }

    /// Runs the queued inline work in queue order (entries added while it
    /// runs are processed too, as marked's loop re-reads the length), then
    /// puts each result where its placeholder sits.
    fn flush_inline(&mut self, tokens: &mut Vec<Token>) {
        let mut done: HashMap<usize, Vec<Token>> = HashMap::new();
        let mut i = 0;
        while i < self.queue.len() {
            let Queued { id, src } = self.queue[i].clone();
            let inline = self.inline_tokens(&src);
            done.insert(id, inline);
            i += 1;
        }
        self.queue.clear();
        resolve_list(tokens, &mut done);
    }

    fn try_extensions(&mut self, src: &str, level: Level) -> Option<Token> {
        let exts = match level {
            Level::Block => self.block_exts.clone(),
            Level::Inline => self.inline_exts.clone(),
        };
        for ext in exts {
            if let Some(token) = ext.tokenize(src, self) {
                // marked would loop forever on an empty match; skip it.
                if !token.raw.is_empty() {
                    return Some(token);
                }
            }
        }
        None
    }

    /// Clips `src` before the earliest extension start, so a paragraph or
    /// text run doesn't swallow an extension's syntax.
    fn cut_for_extensions<'s>(&self, src: &'s str, level: Level) -> &'s str {
        let starts = match level {
            Level::Block => &self.block_starts,
            Level::Inline => &self.inline_starts,
        };
        if starts.is_empty() {
            return src;
        }
        let first = src.chars().next().map_or(0, char::len_utf8);
        let temp = &src[first..];
        // A paragraph never goes past an empty line, so neither does this.
        let temp = match level {
            Level::Block => &temp[..temp.find("\n\n").map_or(temp.len(), |end| end + 1)],
            Level::Inline => temp,
        };
        let start = starts.iter().filter_map(|ext| ext.start(temp)).min();
        match start {
            Some(index) => {
                let mut end = (first + index).min(src.len());
                while !src.is_char_boundary(end) {
                    end -= 1;
                }
                &src[..end]
            }
            None => src,
        }
    }

    /// Adds a line of text, to the text before it if there is any.
    fn push_text(&mut self, token: Token, tokens: &mut Vec<Token>) {
        match tokens.last_mut() {
            Some(last) if last.kind == "text" => {
                append_line(&mut last.raw, &token.raw);
                let text = last.text.get_or_insert_with(String::new);
                text.push('\n');
                text.push_str(token.text.as_deref().unwrap_or(""));
                let text = text.clone();
                self.pop_queued();
                self.set_last_queued_src(&text);
            }
            _ => tokens.push(token),
        }
    }

    pub(super) fn block_tokens_into(
        &mut self,
        src: &str,
        tokens: &mut Vec<Token>,
        mut last_paragraph_clipped: bool,
    ) {
        let mut src = src;
        while !src.is_empty() {
            if !self.block_exts.is_empty() && continues_text(tokens, src) {
                if let Some(token) = self.tok_text(src) {
                    src = advance(src, token.raw.len());
                    self.push_text(token, tokens);
                    continue;
                }
            }

            if let Some(token) = self.try_extensions(src, Level::Block) {
                src = advance(src, token.raw.len());
                tokens.push(token);
                continue;
            }

            if let Some(token) = self.tok_space(src) {
                src = advance(src, token.raw.len());
                match tokens.last_mut() {
                    // A lone "\n" ends the previous line rather than
                    // separating blocks, so it joins the previous token.
                    Some(last) if len16(&token.raw) == 1 => last.raw.push('\n'),
                    _ => tokens.push(token),
                }
                continue;
            }

            if let Some(token) = self.tok_code(src) {
                src = advance(src, token.raw.len());
                match tokens.last_mut() {
                    // An indented code block cannot interrupt a paragraph.
                    Some(last) if last.kind == "paragraph" || last.kind == "text" => {
                        append_line(&mut last.raw, &token.raw);
                        let text = last.text.get_or_insert_with(String::new);
                        text.push('\n');
                        text.push_str(token.text.as_deref().unwrap_or(""));
                        let text = text.clone();
                        self.set_last_queued_src(&text);
                    }
                    _ => tokens.push(token),
                }
                continue;
            }

            let simple = [
                Lexer::tok_fences,
                Lexer::tok_heading,
                Lexer::tok_hr,
                Lexer::tok_blockquote,
                Lexer::tok_list,
                Lexer::tok_html,
            ];
            if let Some(token) = simple.iter().find_map(|tok| tok(self, src)) {
                src = advance(src, token.raw.len());
                tokens.push(token);
                continue;
            }

            if let Some(mut token) = self.tok_def(src) {
                // Below text it's only more text. marked also takes the empty
                // line after it, and what comes next with that.
                let in_text = tokens
                    .last()
                    .is_some_and(|last| last.kind == "paragraph" || last.kind == "text");
                if in_text && self.keeps_empty_lines {
                    token.raw.truncate(token.raw.trim_end_matches('\n').len());
                }
                src = advance(src, token.raw.len());
                match tokens.last_mut() {
                    Some(last) if last.kind == "paragraph" || last.kind == "text" => {
                        append_line(&mut last.raw, &token.raw);
                        let text = last.text.get_or_insert_with(String::new);
                        text.push('\n');
                        text.push_str(&token.raw);
                        let text = text.clone();
                        self.set_last_queued_src(&text);
                    }
                    _ => {
                        // The first definition of a label wins; later ones
                        // are dropped entirely, token and all.
                        let tag = token.tag.clone().unwrap_or_default();
                        if let Entry::Vacant(slot) = self.links.entry(tag) {
                            slot.insert(LinkDef {
                                href: token.href.clone().unwrap_or_default(),
                                title: token.title.clone(),
                            });
                            tokens.push(token);
                        }
                    }
                }
                continue;
            }

            if let Some(token) = self.tok_table(src).or_else(|| self.tok_lheading(src)) {
                src = advance(src, token.raw.len());
                tokens.push(token);
                continue;
            }

            let cut_src = self.cut_for_extensions(src, Level::Block);
            if self.state.top {
                if let Some(token) = self.tok_paragraph(cut_src) {
                    let raw_len = token.raw.len();
                    match tokens.last_mut() {
                        Some(last) if last_paragraph_clipped && last.kind == "paragraph" => {
                            append_line(&mut last.raw, &token.raw);
                            let text = last.text.get_or_insert_with(String::new);
                            text.push('\n');
                            text.push_str(token.text.as_deref().unwrap_or(""));
                            let text = text.clone();
                            self.pop_queued();
                            self.set_last_queued_src(&text);
                        }
                        _ => tokens.push(token),
                    }
                    last_paragraph_clipped = cut_src.len() != src.len();
                    src = advance(src, raw_len);
                    continue;
                }
            }

            if let Some(token) = self.tok_text(src) {
                src = advance(src, token.raw.len());
                self.push_text(token, tokens);
                continue;
            }

            // marked throws "Infinite loop on byte" here; nothing matches
            // only on input no rule can consume, so stop instead.
            break;
        }
        self.state.top = true;
    }

    pub(super) fn inline_tokens_into(&mut self, src: &str, tokens: &mut Vec<Token>) {
        let masked = self.mask(src);
        let mut src = src;
        let mut keep_prev_char = false;
        let mut prev_char: PrevChar = None;
        while !src.is_empty() {
            if !keep_prev_char {
                prev_char = None;
            }
            keep_prev_char = false;

            if let Some(token) = self.try_extensions(src, Level::Inline) {
                src = advance(src, token.raw.len());
                tokens.push(token);
                continue;
            }

            let first = [Lexer::tok_escape, Lexer::tok_tag, Lexer::tok_link];
            if let Some(token) = first.iter().find_map(|tok| tok(self, src)) {
                src = advance(src, token.raw.len());
                tokens.push(token);
                continue;
            }

            if let Some(token) = self.tok_reflink(src) {
                src = advance(src, token.raw.len());
                match tokens.last_mut() {
                    Some(last) if token.kind == "text" && last.kind == "text" => {
                        last.raw.push_str(&token.raw);
                        last.text
                            .get_or_insert_with(String::new)
                            .push_str(token.text.as_deref().unwrap_or(""));
                    }
                    _ => tokens.push(token),
                }
                continue;
            }

            if let Some(token) = self.tok_em_strong(src, &masked, prev_char) {
                src = advance(src, token.raw.len());
                tokens.push(token);
                continue;
            }

            if let Some(token) = self.tok_codespan(src).or_else(|| self.tok_br(src)) {
                src = advance(src, token.raw.len());
                tokens.push(token);
                continue;
            }

            if let Some(token) = self.tok_del(src, &masked, prev_char) {
                src = advance(src, token.raw.len());
                tokens.push(token);
                continue;
            }

            if let Some(token) = self.tok_autolink(src) {
                src = advance(src, token.raw.len());
                tokens.push(token);
                continue;
            }

            if !self.state.in_link {
                if let Some(token) = self.tok_url(src) {
                    src = advance(src, token.raw.len());
                    tokens.push(token);
                    continue;
                }
            }

            let cut_src = self.cut_for_extensions(src, Level::Inline);
            if let Some(token) = self.tok_inline_text(cut_src) {
                src = advance(src, token.raw.len());
                // Track the character before a run of underscores started.
                if !token.raw.ends_with('_') {
                    prev_char = token.raw.chars().next_back().map(|c| {
                        if c.len_utf16() > 1 {
                            LONE_SURROGATE
                        } else {
                            c
                        }
                    });
                }
                keep_prev_char = true;
                match tokens.last_mut() {
                    Some(last) if last.kind == "text" => {
                        last.raw.push_str(&token.raw);
                        last.text
                            .get_or_insert_with(String::new)
                            .push_str(token.text.as_deref().unwrap_or(""));
                    }
                    _ => tokens.push(token),
                }
                continue;
            }

            break;
        }
    }

    /// marked's `maskedSrc`: `src` with reference links, escapes, links,
    /// code spans and tags blanked out so emphasis delimiters inside them
    /// are ignored. It keeps the UTF-16 length of `src` (bar marked's own
    /// slip on escaped astral symbols), because the emphasis tokenizers
    /// index it by `src`'s UTF-16 length.
    fn mask(&self, src: &str) -> String {
        let inline = &RULES.inline;
        let mut masked = src.to_string();

        for ext in &self.inline_exts {
            for range in ext.verbatim(src).into_iter().rev() {
                let fill = len16(&src[range.clone()]).saturating_sub(2);
                masked.replace_range(range, &format!("[{}]", "a".repeat(fill)));
            }
        }

        if !self.links.is_empty() || !self.known_links.is_empty() {
            let mut pos = 0;
            while let Some(m) = inline.reflink_search.exec_at(&masked, pos) {
                let whole = m.whole();
                let (start, end) = (m.start(), m.end());
                let label_start = whole.rfind('[').map_or(0, |i| i + 1);
                let label = whole
                    .get(label_start..whole.len().saturating_sub(1))
                    .unwrap_or("");
                if self.link(label).is_some() {
                    let fill = len16(whole).saturating_sub(2);
                    masked = format!(
                        "{}[{}]{}",
                        &masked[..start],
                        "a".repeat(fill),
                        &masked[end..]
                    );
                    pos = start + fill + 2;
                } else {
                    pos = end;
                }
            }
        }

        let mut pos = 0;
        while let Some(m) = inline.any_punctuation.exec_at(&masked, pos) {
            let start = m.start();
            let last_index16 = len16(&masked[..start]) + len16(m.whole());
            masked = format!("{}++{}", &masked[..start], &masked[m.end()..]);
            // marked keeps `lastIndex` where the old match ended. After an
            // escaped astral symbol (three units replaced by two) that is one
            // unit past the "++"; this follows it there.
            pos = byte16(&masked, last_index16);
        }

        let mut pos = 0;
        while let Some(m) = inline.block_skip.exec_at(&masked, pos) {
            let offset = m.get(2).map_or(0, str::len);
            let start = m.start() + offset;
            let fill = len16(m.whole()).saturating_sub(offset + 2);
            masked = format!(
                "{}[{}]{}",
                &masked[..start],
                "a".repeat(fill),
                &masked[m.end()..]
            );
            pos = start + fill + 2;
        }

        masked
    }
}

/// Appends `raw` as a new line, as marked's merges do.
fn append_line(target: &mut String, raw: &str) {
    if !target.ends_with('\n') {
        target.push('\n');
    }
    target.push_str(raw);
}

fn resolve_list(tokens: &mut Vec<Token>, done: &mut HashMap<usize, Vec<Token>>) {
    while let Some(at) = tokens.iter().position(Token::is_pending_inline) {
        let placeholder = tokens.remove(at);
        // marked's inline pass appends to whatever the list already holds.
        if let Some(filled) = placeholder.pending_id().and_then(|id| done.remove(&id)) {
            tokens.extend(filled);
        }
    }
    for token in tokens.iter_mut() {
        resolve_token(token, done);
    }
}

fn resolve_token(token: &mut Token, done: &mut HashMap<usize, Vec<Token>>) {
    if let Some(tokens) = &mut token.tokens {
        resolve_list(tokens, done);
    }
    if let Some(items) = &mut token.items {
        resolve_list(items, done);
    }
    if let Some(header) = &mut token.header {
        resolve_cells(header, done);
    }
    if let Some(rows) = &mut token.rows {
        for row in rows {
            resolve_cells(row, done);
        }
    }
    for list in &mut token.nested {
        resolve_list(list, done);
    }
}

fn resolve_cells(cells: &mut [TableCell], done: &mut HashMap<usize, Vec<Token>>) {
    for cell in cells {
        resolve_list(&mut cell.tokens, done);
    }
}

/// Whether `src` is a line like "1986. A year" right below an item's text.
/// Only a list starting at 1 can interrupt text, which marked forgets inside
/// of items. The TypeScript editor makes a list of it.
fn continues_text(tokens: &[Token], src: &str) -> bool {
    let below_text = tokens
        .last()
        .is_some_and(|last| last.kind == "text" && last.raw.ends_with('\n'));
    let line = src.trim_start_matches(' ');
    let number = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
    let digits = &line[..line.len() - number.len()];
    below_text && !digits.is_empty() && digits != "1" && number.starts_with(['.', ')'])
}
