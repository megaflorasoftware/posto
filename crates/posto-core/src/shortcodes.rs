//! Components written as tags in Markdown: Hugo's shortcodes,
//! `{{< name a="b" >}}…{{< /name >}}`, and the ones an Eleventy site adds,
//! `{% name "a", b %}…{% endname %}`.
//!
//! They're components like those in MDX: a name, props and content. Props
//! without a name are called by their position, `0` and up. What a site doesn't
//! have, and what can't be read, isn't a component here.

use crate::body_syntax::BodySyntax;
use crate::mdx::{parse_props, scan_jsx_block, JsxBlock, MdxProp, MdxPropKind};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How a component's tag is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TagForm {
    /// `<Name a="b">`
    #[default]
    Jsx,
    /// `{{< name a="b" >}}`
    Angle,
    /// `{{% name a="b" %}}`, whose content and output are Markdown.
    Percent,
    /// `{% name "a", b %}`
    Tag,
}

/// What a component does with what's between its tags.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Content {
    /// It has no closing tag.
    #[default]
    None,
    Markdown,
    /// Something else, such as code.
    Verbatim,
}

/// The shortcodes a site has, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Shortcodes(BTreeMap<String, Content>);

impl FromIterator<(String, Content)> for Shortcodes {
    fn from_iter<T: IntoIterator<Item = (String, Content)>>(shortcodes: T) -> Self {
        Self(shortcodes.into_iter().collect())
    }
}

/// A component's tags in a text, with what's between them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentTag {
    pub block: JsxBlock,
    pub form: TagForm,
    /// Never [`Content::None`] for one that can have content, even if it's
    /// empty.
    pub content: Content,
}

/// One tag.
struct Tag<'a> {
    name: &'a str,
    form: TagForm,
    /// It's the one after the content.
    closes: bool,
    /// It ends in `/`, so nothing comes after it.
    empty: bool,
    params: &'a str,
    length: usize,
}

fn is_name(ch: char) -> bool {
    ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/')
}

/// The length of the string that `source` starts with, quotes included.
fn string_length(source: &str, form: TagForm) -> Option<usize> {
    let quote = source.chars().next()?;
    let mut escaped = false;
    for (at, ch) in source.char_indices().skip(1) {
        match ch {
            _ if escaped => escaped = false,
            '\\' if form == TagForm::Tag => escaped = true,
            // Hugo has no other escapes.
            '\\' if quote == '"' && source[at + 1..].starts_with('"') => escaped = true,
            '\n' if quote != '`' => return None,
            ch if ch == quote => return Some(at + 1),
            _ => {}
        }
    }
    None
}

fn is_quote(ch: char, form: TagForm) -> bool {
    match form {
        TagForm::Tag => matches!(ch, '"' | '\''),
        _ => matches!(ch, '"' | '`'),
    }
}

/// The tag at the start of `source`.
fn scan_tag(source: &str) -> Option<Tag<'_>> {
    let (form, open, close) = [
        (TagForm::Angle, "{{<", ">}}"),
        (TagForm::Percent, "{{%", "%}}"),
        (TagForm::Tag, "{%", "%}"),
    ]
    .into_iter()
    .find(|(_, open, _)| source.starts_with(open))?;
    let inner = &source[open.len()..];
    // `{%-` and `-%}` leave out the space around a tag.
    let inner = match form {
        TagForm::Tag => inner.strip_prefix('-').unwrap_or(inner),
        _ => inner,
    };
    let mut at = inner.len() - inner.trim_start().len();
    let closes = form != TagForm::Tag && inner[at..].starts_with('/');
    if closes {
        at += 1;
        at += inner[at..].len() - inner[at..].trim_start().len();
    }
    let name = &inner[at..];
    let name = &name[..name.find(|ch| !is_name(ch)).unwrap_or(name.len())];
    let name = match form {
        TagForm::Tag => name.trim_end_matches('-'),
        _ => name,
    };
    if name.is_empty() || name.starts_with(['/', '-']) || name.ends_with('/') {
        return None;
    }
    let start = at + name.len();
    at = start;
    loop {
        let rest = &inner[at..];
        let trims = form == TagForm::Tag && rest.starts_with("-%}");
        if let Some(after) = rest[usize::from(trims)..].strip_prefix(close) {
            let params = &inner[start..at];
            let empty = params.trim_end().ends_with('/') && form != TagForm::Tag;
            return Some(Tag {
                name,
                form,
                closes,
                empty,
                params: match empty {
                    true => params.trim_end().trim_end_matches('/'),
                    false => params,
                },
                length: source.len() - after.len(),
            });
        }
        let ch = rest.chars().next()?;
        at += match is_quote(ch, form) {
            true => string_length(rest, form)?,
            false => ch.len_utf8(),
        };
    }
}

impl Shortcodes {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether `source` starts with the first tag of one the site has.
    pub fn starts(&self, source: &str) -> bool {
        source.starts_with('{')
            && scan_tag(source).is_some_and(|tag| !tag.closes && self.0.contains_key(tag.name))
    }

    /// The component at the start of `source`. One that needs content but isn't
    /// closed, or the other way around, wouldn't build.
    pub fn scan(&self, source: &str) -> Option<ComponentTag> {
        let tag = scan_tag(source).filter(|tag| !tag.closes)?;
        let content = match (self.0.get(tag.name)?, tag.form) {
            (Content::Verbatim, TagForm::Percent) => Content::Markdown,
            (content, _) => *content,
        };
        let (length, children) = match (content, tag.empty) {
            (Content::None, true) => return None,
            (Content::None, false) | (_, true) => (tag.length, None),
            _ => {
                let (end, length) = closing_tag(&source[tag.length..], &tag)?;
                let children = &source[tag.length..tag.length + end];
                (tag.length + length, Some(children.to_string()))
            }
        };
        Some(ComponentTag {
            block: JsxBlock {
                raw: source[..length].to_string(),
                name: tag.name.to_string(),
                props_source: tag.params.to_string(),
                children,
            },
            form: tag.form,
            content,
        })
    }

    /// The first tag of a component, without its content.
    pub fn scan_tag(&self, source: &str) -> Option<ComponentTag> {
        let tag = scan_tag(source).filter(|tag| !tag.closes && !tag.empty)?;
        self.0.get(tag.name)?;
        Some(ComponentTag {
            block: JsxBlock {
                raw: source[..tag.length].to_string(),
                name: tag.name.to_string(),
                props_source: tag.params.to_string(),
                children: None,
            },
            form: tag.form,
            content: Content::None,
        })
    }
}

/// The component that `source`, among text, is. In JSX it can have content, but
/// each tag of a shortcode is on its own there.
pub fn inline_component(source: &str, syntax: &BodySyntax) -> Option<ComponentTag> {
    if let Some(shortcodes) = syntax.shortcodes() {
        let tag = shortcodes.scan_tag(source);
        return tag.filter(|tag| tag.block.raw == source.trim());
    }
    let block = scan_jsx_block(source).filter(|_| syntax.is_mdx())?;
    Some(ComponentTag {
        block,
        form: TagForm::Jsx,
        content: Content::Markdown,
    })
}

/// The props in a component's tag, or `None` when they can't be read.
pub fn component_params(source: &str, form: TagForm) -> Option<Vec<MdxProp>> {
    match form {
        TagForm::Jsx => parse_props(source),
        form => parse_params(source, form),
    }
}

/// Where the content after `opening` ends, and the tag that closes it.
fn closing_tag(source: &str, opening: &Tag) -> Option<(usize, usize)> {
    let end_name = format!("end{}", opening.name);
    let mut depth = 0usize;
    let mut at = 0;
    while let Some(next) = source[at..].find('{').map(|next| at + next) {
        let Some(tag) = scan_tag(&source[next..]) else {
            at = next + 1;
            continue;
        };
        let closes = match opening.form {
            TagForm::Tag => tag.name == end_name,
            _ => tag.closes && tag.name == opening.name,
        };
        at = next + tag.length;
        if closes {
            match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return Some((next, at)),
            }
        } else if tag.name == opening.name && !tag.empty {
            depth += 1;
        }
    }
    None
}

/// The value at the start of `source` with its length: a string, or a number or
/// word without quotes.
fn scan_value(source: &str, form: TagForm) -> Option<(MdxPropKind, String, usize)> {
    let first = source.chars().next()?;
    if is_quote(first, form) {
        let length = string_length(source, form)?;
        let text = &source[1..length - 1];
        let text = match form {
            TagForm::Tag => unescape(text),
            _ if first == '"' => text.replace("\\\"", "\""),
            _ => text.to_string(),
        };
        return Some((MdxPropKind::String, text, length));
    }
    let ends = |ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                '"' | '`' | '\'' | '=' | ',' | '{' | '}' | '(' | '[' | '|'
            )
    };
    let length = source.find(ends).unwrap_or(source.len());
    (length > 0).then(|| {
        (
            MdxPropKind::Expression,
            source[..length].to_string(),
            length,
        )
    })
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.extend(chars.next().map(|ch| if ch == 'n' { '\n' } else { ch })),
            ch => out.push(ch),
        }
    }
    out
}

/// A component's props as its tag has them. `None` when they can't be read.
pub fn parse_params(source: &str, form: TagForm) -> Option<Vec<MdxProp>> {
    let mut props: Vec<MdxProp> = Vec::new();
    let mut rest = source.trim_start();
    let mut positions = 0;
    while !rest.is_empty() {
        let name = &rest[..rest.find(|ch| !is_name(ch)).unwrap_or(rest.len())];
        let value = rest[name.len()..].trim_start().strip_prefix('=');
        let name = match value.filter(|_| !name.is_empty()) {
            Some(value) => {
                rest = value.trim_start();
                name.to_string()
            }
            None => {
                positions += 1;
                (positions - 1).to_string()
            }
        };
        let (kind, value, length) = scan_value(rest, form)?;
        props.push(MdxProp { name, value, kind });
        rest = rest[length..].trim_start();
        if form == TagForm::Tag {
            rest = rest.strip_prefix(',').unwrap_or(rest).trim_start();
        }
    }
    // Hugo takes only one or the other.
    let mixed = positions > 0 && positions < props.len();
    (!mixed).then_some(props)
}

/// The position of a prop without a name.
pub fn position(name: &str) -> Option<usize> {
    name.parse().ok().filter(|_| !name.starts_with('+'))
}

fn write_value(prop: &MdxProp, form: TagForm) -> String {
    let value = &prop.value;
    let bare = !value.is_empty()
        && value
            .chars()
            .all(|ch| is_name(ch) || matches!(ch, '+' | '@' | ':'));
    if prop.kind != MdxPropKind::String && bare && !value.ends_with('/') {
        return value.clone();
    }
    if form == TagForm::Tag {
        let escaped = value.replace('\\', "\\\\").replace('\n', "\\n");
        return match value.contains('"') && !value.contains('\'') {
            true => format!("'{escaped}'"),
            false => format!("\"{}\"", escaped.replace('"', "\\\"")),
        };
    }
    let quotable = !value.contains('\n') && !value.ends_with('\\') && !value.contains("\\\"");
    match quotable || value.contains('`') {
        true => {
            // In quotes there's no way to write these.
            let line = value.replace('\n', " ");
            format!("\"{}\"", line.trim_end_matches('\\').replace('"', "\\\""))
        }
        false => format!("`{value}`"),
    }
}

fn write_params(props: &[MdxProp], form: TagForm) -> String {
    let positional = props
        .iter()
        .filter_map(|prop| Some((position(&prop.name)?, prop)));
    let mut positional: Vec<_> = positional
        .filter(|(_, prop)| !prop.value.is_empty())
        .collect();
    positional.sort_by_key(|(at, _)| *at);
    let between = if form == TagForm::Tag { ", " } else { " " };
    let mut params: Vec<String> = Vec::new();
    for (at, prop) in positional {
        // Those that are left out still have a place.
        params.resize(at.max(params.len()), "\"\"".to_string());
        params.push(write_value(prop, form));
    }
    let named = props.iter().filter(|prop| position(&prop.name).is_none());
    let named = named.filter(|prop| !prop.value.is_empty());
    params.extend(named.map(|prop| format!("{}={}", prop.name, write_value(prop, form))));
    params.join(between)
}

/// A component's tags, around `children` if it has content. `props` is `None`
/// when they couldn't be read, which leaves `props_source` as it is.
pub fn write_shortcode(
    name: &str,
    form: TagForm,
    props: Option<&[MdxProp]>,
    props_source: &str,
    takes_content: bool,
    children: Option<&str>,
) -> String {
    let (open, close) = match form {
        TagForm::Percent => ("{{%", "%}}"),
        TagForm::Tag => ("{%", "%}"),
        _ => ("{{<", ">}}"),
    };
    let params = match props {
        Some(props) => write_params(props, form),
        None => props_source.trim().to_string(),
    };
    let space = if params.is_empty() { "" } else { " " };
    let tag = format!("{open} {name}{space}{params}");
    let end = match form {
        TagForm::Tag => format!("{open} end{name} {close}"),
        _ => format!("{open} /{name} {close}"),
    };
    match children {
        Some(children) => format!("{tag} {close}{children}{end}"),
        None if takes_content && form == TagForm::Tag => format!("{tag} {close}{end}"),
        None if takes_content => format!("{tag} /{close}"),
        None => format!("{tag} {close}"),
    }
}

/// The tags to put a component among text with: one, or two for the text it
/// takes to go between.
pub fn inline_tags(name: &str, form: TagForm, takes_content: bool) -> Vec<String> {
    let tag = match form {
        TagForm::Jsx => format!("<{name} />"),
        _ => write_shortcode(name, form, Some(&[]), "", false, None),
    };
    let close = match form {
        TagForm::Angle => format!("{{{{< /{name} >}}}}"),
        TagForm::Percent => format!("{{{{% /{name} %}}}}"),
        TagForm::Tag => format!("{{% end{name} %}}"),
        TagForm::Jsx => return vec![tag],
    };
    let close = takes_content.then_some(close);
    std::iter::once(tag).chain(close).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn site() -> Shortcodes {
        let shortcodes = [
            ("figure", Content::None),
            ("note", Content::Markdown),
            ("ui/code", Content::Verbatim),
        ];
        shortcodes
            .map(|(name, content)| (name.to_string(), content))
            .into_iter()
            .collect()
    }

    fn props(source: &str, form: TagForm) -> Option<Vec<(String, String, MdxPropKind)>> {
        let props = parse_params(source, form)?;
        Some(
            props
                .into_iter()
                .map(|p| (p.name, p.value, p.kind))
                .collect(),
        )
    }

    #[test]
    fn reads_tags_and_their_content() {
        let scan = |source: &str| {
            let tag = site().scan(source)?;
            Some((
                tag.block.raw.len(),
                tag.block.children,
                tag.form,
                tag.content,
            ))
        };
        assert_eq!(
            scan("{{< figure src=\">}}\" >}} b"),
            Some((24, None, TagForm::Angle, Content::None))
        );
        assert_eq!(
            scan("{{<note>}}a{{< note >}}b{{< /note >}}{{</ note >}} c"),
            Some((
                50,
                Some("a{{< note >}}b{{< /note >}}".into()),
                TagForm::Angle,
                Content::Markdown
            ))
        );
        let code = "{{% ui/code %}}\n{{< figure >}}\n{{% /ui/code %}}";
        assert_eq!(
            scan(code),
            Some((
                code.len(),
                Some("\n{{< figure >}}\n".into()),
                TagForm::Percent,
                Content::Markdown
            ))
        );
        assert_eq!(
            scan("{{< note />}}"),
            Some((13, None, TagForm::Angle, Content::Markdown))
        );
        // Not the site's, not closed, closed twice, or not one at all.
        for source in [
            "{{< other >}}",
            "{{< note >}} a",
            "{{< figure />}}",
            "{{< /note >}}",
            "{{</* note */>}}",
            "{{< figure src=\"a >}}",
            "{{ note }}",
            "{{< >}}",
        ] {
            assert_eq!(scan(source), None, "{source}");
        }
    }

    #[test]
    fn reads_tags_that_trim_space() {
        for source in [
            "{%- note 'a' -%} b {%- endnote -%}",
            "{% note 'a' %} b {%- endnote %}",
            "{%-note 'a'-%} b {%-endnote-%}",
        ] {
            let tag = site().scan(source).expect(source);
            assert_eq!(tag.block.raw, source);
            assert_eq!(tag.block.children.as_deref(), Some(" b "));
            assert_eq!(tag.block.props_source.trim(), "'a'");
        }
    }

    #[test]
    fn reads_and_writes_params() {
        use MdxPropKind::{Expression, String as Text};
        let prop = |name: &str, value: &str, kind| (name.to_string(), value.to_string(), kind);
        assert_eq!(
            props(" src=\"a \\\"b\\\"\" w=1.5 x = `c\"\n` ", TagForm::Angle),
            Some(vec![
                prop("src", "a \"b\"", Text),
                prop("w", "1.5", Expression),
                prop("x", "c\"\n", Text)
            ])
        );
        assert_eq!(
            props(" \"a b\" 2 c/d", TagForm::Angle),
            Some(vec![
                prop("0", "a b", Text),
                prop("1", "2", Expression),
                prop("2", "c/d", Expression)
            ])
        );
        assert_eq!(
            props(" 'a', page.url b=\"c\\\"\"", TagForm::Tag),
            None,
            "named and positional"
        );
        assert_eq!(
            props(" 'a\\'b', page.url", TagForm::Tag),
            Some(vec![
                prop("0", "a'b", Text),
                prop("1", "page.url", Expression)
            ])
        );
        for source in ["'a'", "a=", "\"a", "\"a\" b=c", "a=(1)"] {
            assert_eq!(props(source, TagForm::Angle), None, "{source}");
        }

        for source in [
            "{{< a >}}",
            "{{< a b=\"c \\\"d\\\"\" e=1 f=true >}}",
            "{{< a \"b\" 2 \"\" x.y >}}",
            "{{< a b=`c\nd` e=`f\\` >}}",
        ] {
            let params = &source[5..source.len() - 3];
            let read = parse_params(params, TagForm::Angle).unwrap();
            let written = write_shortcode("a", TagForm::Angle, Some(&read), "", false, None);
            assert_eq!(written, source);
        }
    }

    #[test]
    fn writes_tags_that_build() {
        let write = |form, props: &[(&str, &str)], content, children| {
            let props = props.iter().map(|(name, value)| MdxProp {
                name: name.to_string(),
                value: value.to_string(),
                kind: MdxPropKind::String,
            });
            let props: Vec<_> = props.collect();
            write_shortcode("x", form, Some(&props), "", content, children)
        };
        assert_eq!(write(TagForm::Angle, &[], true, None), "{{< x />}}");
        assert_eq!(
            write(
                TagForm::Percent,
                &[("a", "b"), ("c", "")],
                true,
                Some("\nd\n")
            ),
            "{{% x a=\"b\" %}}\nd\n{{% /x %}}"
        );
        // A place that's left out before one that isn't.
        assert_eq!(
            write(TagForm::Angle, &[("2", "c"), ("0", "")], false, None),
            "{{< x \"\" \"\" \"c\" >}}"
        );
        assert_eq!(
            write(TagForm::Tag, &[("0", "a"), ("1", "b \"c\"")], false, None),
            "{% x \"a\", 'b \"c\"' %}"
        );
        assert_eq!(write(TagForm::Tag, &[], true, None), "{% x %}{% endx %}");
        assert_eq!(
            inline_tags("x", TagForm::Angle, true),
            ["{{< x >}}", "{{< /x >}}"]
        );
        assert_eq!(
            inline_tags("x", TagForm::Tag, true),
            ["{% x %}", "{% endx %}"]
        );
        assert_eq!(inline_tags("x", TagForm::Percent, false), ["{{% x %}}"]);
        assert_eq!(inline_tags("X", TagForm::Jsx, true), ["<X />"]);
    }
}
