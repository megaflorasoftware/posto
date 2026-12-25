//! A Hugo site's shortcodes: which there are, and the parameters their templates
//! ask for.

use crate::project::adapter::{
    ComponentFields, ComponentRef, ComponentSchemaSource, ProjectDiagnostic,
};
use crate::project::serving::hugo_config;
use crate::shortcodes::{position, Content, TagForm};
use crate::types::{Field, FieldOptions, Label, ProjectIo, SiteConfig};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::sync::LazyLock;

pub struct HugoShortcodes;

pub static HUGO_SHORTCODES: HugoShortcodes = HugoShortcodes;

/// Those that come with Hugo: the name, what it does with its content, and its
/// parameters as [`field`] reads them.
const BUILT_IN: &[(&str, Content, &str)] = &[
    (
        "details",
        Content::Markdown,
        "summary open:boolean class name title",
    ),
    (
        "figure",
        Content::None,
        "src! alt title caption link target rel class width:number height:number \
         loading:eager|lazy attr attrlink",
    ),
    ("highlight", Content::Verbatim, "0=language 1=options"),
    ("instagram", Content::None, "0=id"),
    ("param", Content::None, "0=name"),
    (
        "qr",
        Content::Verbatim,
        "text level:low|medium|quartile|high scale:number targetDir alt class id title \
         loading:eager|lazy",
    ),
    ("ref", Content::None, "path! lang outputFormat 0=path"),
    ("relref", Content::None, "path! lang outputFormat 0=path"),
    (
        "vimeo",
        Content::None,
        "id! title class loading:eager|lazy allowFullScreen:boolean=true 0=id",
    ),
    ("x", Content::None, "user! id!"),
    (
        "youtube",
        Content::None,
        "id! title class start:number end:number autoplay:boolean mute:boolean loop:boolean \
         controls:boolean=true allowFullScreen:boolean=true loading:eager|lazy 0=id",
    ),
];

/// A field from `name`, `name!` for a required one, `name:type`, `name:a|b` for
/// a choice, `name:boolean=true` with its default, or `0=label` for a parameter
/// without a name.
fn field(description: &str) -> Field {
    let (name, kind) = description.split_once(':').unwrap_or((description, ""));
    if let Some((at, label)) = name.split_once('=') {
        return text(at, Some(label));
    }
    let mut field = text(name.trim_end_matches('!'), None);
    field.required = name.ends_with('!').then_some(true);
    match kind.split_once('=').unwrap_or((kind, "")) {
        ("", _) => {}
        ("number", _) => field.kind = "number".into(),
        ("boolean", default) => {
            field.kind = "boolean".into();
            field.default = Some(json!(default == "true"));
            field.options.mdx_explicit = (default == "true").then_some(true);
        }
        (choices, _) => {
            field.kind = "select".into();
            let values: Vec<_> = choices.split('|').collect();
            field.options = options(json!({ "values": values }));
        }
    }
    field
}

fn options(value: Value) -> FieldOptions {
    serde_json::from_value(value).unwrap_or_default()
}

fn text(name: &str, label: Option<&str>) -> Field {
    Field {
        name: name.into(),
        kind: "string".into(),
        label: label.map(|label| Label::Text(label.into())),
        ..Field::default()
    }
}

/// The folders shortcodes are in, the ones that win first: the site's own,
/// vendored modules, then themes.
fn folders(root: &str, io: &dyn ProjectIo) -> Vec<String> {
    let mut layouts = vec![format!("{root}/layouts")];
    let vendored = io.read_text_file_optional(&format!("{root}/_vendor/modules.txt"));
    for line in vendored.ok().flatten().unwrap_or_default().lines() {
        // `# github.com/someone/theme v1.2.3`
        let module = line
            .strip_prefix("# ")
            .and_then(|line| line.split(' ').next());
        layouts.extend(module.map(|module| format!("{root}/_vendor/{module}/layouts")));
    }
    let themes = hugo_config(root, "themesDir", io);
    let themes = themes.as_ref().and_then(Value::as_str).unwrap_or("themes");
    let names = match hugo_config(root, "theme", io) {
        Some(Value::String(name)) => vec![name],
        Some(Value::Array(names)) => {
            let names = names.iter().filter_map(Value::as_str);
            names.map(str::to_string).collect()
        }
        _ => Vec::new(),
    };
    layouts.extend(
        names
            .iter()
            .map(|name| format!("{root}/{themes}/{name}/layouts")),
    );
    // The first was the only one before Hugo 0.146.
    let folders = layouts.iter().flat_map(|layouts| {
        ["_shortcodes", "shortcodes"].map(|folder| format!("{layouts}/{folder}"))
    });
    folders.collect()
}

/// What a template's actions say, `{{ … }}`, without their comments.
fn actions(template: &str) -> Vec<&str> {
    static ACTION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"\{\{-?\s*((?:"(?:\\.|[^"\\])*"|`[^`]*`|[^"`}]|\}[^}])*?)\s*-?\}\}"#).unwrap()
    });
    let actions = ACTION
        .captures_iter(template)
        .filter_map(|found| found.get(1));
    let actions = actions.map(|action| action.as_str());
    actions.filter(|action| !action.starts_with("/*")).collect()
}

/// The parameters a template asks for, in that order.
fn parameters(template: &str) -> Vec<Field> {
    // Not those of the page, or of something else with a `Get`.
    static PARAMETER: LazyLock<Regex> = LazyLock::new(|| {
        let start = r"(?:^|[\s(|,])\$?";
        let get = r#"\.Get\s+(?:"([^"]+)"|`([^`]+)`|(\d+))"#;
        let index = r#"index\s+\$?\.Params\s+(?:"([^"]+)"|`([^`]+)`|(\d+))"#;
        let isset = r#"isset\s+\$?\.Params\s+"([^"]+)""#;
        Regex::new(&format!(
            r"{start}(?:{get}|\.Params\.([A-Za-z_]\w*)|{index}|{isset})"
        ))
        .unwrap()
    });
    static ASSIGNED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\$(\w+)\s*:?=").unwrap());
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\)?\s*\|\s*int\b").unwrap());
    static DEFAULT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\)?\s*\|\s*default\s+(true|false)\b").unwrap());
    let mut fields: Vec<Field> = Vec::new();
    for action in actions(template) {
        let found: Vec<(&str, usize)> = PARAMETER
            .captures_iter(action)
            .filter_map(|found| {
                let name = found.iter().skip(1).flatten().next()?;
                Some((name.as_str(), found.get(0)?.end()))
            })
            .collect();
        let named = found
            .iter()
            .map(|(name, _)| *name)
            .find(|name| position(name).is_none());
        for (name, end) in &found {
            let label = position(name).and_then(|_| {
                // `.Get "src" | default (.Get 0)`, or `$src := .Get 0`.
                let variable = ASSIGNED.captures(action).and_then(|found| found.get(1));
                named.or(variable.map(|variable| variable.as_str()))
            });
            let at = match fields.iter().position(|field| field.name == *name) {
                Some(at) => at,
                None => {
                    fields.push(text(name, None));
                    fields.len() - 1
                }
            };
            let field = &mut fields[at];
            if let Some(label) = label.filter(|_| field.label.is_none()) {
                field.label = Some(Label::Text(label.into()));
            }
            let after = &action[*end..];
            let before = &action[..*end];
            if NUMBER.is_match(after) {
                field.kind = "number".into();
            } else if let Some(default) = DEFAULT.captures(after) {
                let default = &default[1] == "true";
                field.kind = "boolean".into();
                field.default = Some(json!(default));
                field.options.mdx_explicit = default.then_some(true);
            } else if before.starts_with("if eq") || before.contains("(eq ") {
                static TRUE: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"^\)?\s+(?:true|false)\b").unwrap());
                if TRUE.is_match(after) {
                    field.kind = "boolean".into();
                }
            }
        }
    }
    for field in &mut fields {
        if let (Some(at), None) = (position(&field.name), &field.label) {
            field.label = Some(Label::Text(format!("Parameter {}", at + 1)));
        }
    }
    let (mut positional, mut named): (Vec<_>, Vec<_>) = fields
        .into_iter()
        .partition(|field| position(&field.name).is_some());
    positional.sort_by_key(|field| position(&field.name));
    named.append(&mut positional);
    named
}

fn content(template: &str) -> Content {
    let actions = actions(template);
    let has = |word: &str| actions.iter().any(|action| action.contains(word));
    match has(".Inner") {
        false => Content::None,
        true if has("markdownify") || has("Markdownify") || has("RenderString") => {
            Content::Markdown
        }
        true => Content::Verbatim,
    }
}

/// Whether a template looks at its parameters in a way that doesn't name them.
fn has_others(template: &str) -> bool {
    static ALL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?:^|[\s(])\$?\.Params(?:$|[\s)])").unwrap());
    static NAMED: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?:index|isset)\s+\$?\.Params\s+["`\d]"#).unwrap());
    let mut actions = actions(template).into_iter();
    actions.any(|action| ALL.is_match(&NAMED.replace_all(action, "")))
}

impl ComponentSchemaSource for HugoShortcodes {
    fn form(&self) -> TagForm {
        TagForm::Angle
    }

    fn component_dirs(&self, root: &str) -> Vec<String> {
        ["_shortcodes", "shortcodes"]
            .map(|folder| format!("{root}/layouts/{folder}"))
            .to_vec()
    }

    fn list_components(&self, root: &str, io: &dyn ProjectIo) -> Result<Vec<ComponentRef>, String> {
        let mut known = HashSet::new();
        let mut components = Vec::new();
        for folder in folders(root, io) {
            let listed = io.list_dir_files_optional(&folder, &["html", "md"])?;
            for file in listed.unwrap_or_default() {
                let inside = file.path.strip_prefix(&folder).unwrap_or(&file.path);
                let inside = inside.trim_start_matches('/');
                // `figure.en.html` is the same one in English.
                let dir = inside.rfind('/').map_or(0, |at| at + 1);
                let end = inside[dir..].find('.').map_or(inside.len(), |at| dir + at);
                let name = &inside[..end];
                if known.insert(name.to_string()) {
                    components.push(ComponentRef {
                        name: name.to_string(),
                        path: file.path.clone(),
                        export: None,
                    });
                }
            }
        }
        let built_in = BUILT_IN.iter().filter(|(name, ..)| !known.contains(*name));
        components.extend(built_in.map(|(name, ..)| ComponentRef {
            name: name.to_string(),
            path: String::new(),
            export: None,
        }));
        Ok(components)
    }

    fn component_fields(
        &self,
        component: &ComponentRef,
        io: &dyn ProjectIo,
        _: Option<&SiteConfig>,
    ) -> Result<Option<ComponentFields>, String> {
        if component.path.is_empty() {
            let built_in = BUILT_IN.iter().find(|(name, ..)| *name == component.name);
            return Ok(built_in.map(|(_, content, parameters)| {
                let fields = parameters.split_whitespace().map(field).collect();
                ComponentFields::of_shortcode(fields, *content)
            }));
        }
        let Some(template) = io.read_text_file_optional(&component.path)? else {
            return Ok(None);
        };
        let mut fields = ComponentFields::of_shortcode(parameters(&template), content(&template));
        if has_others(&template) {
            fields.diagnostics.push(ProjectDiagnostic {
                feature: "component-blocks".into(),
                collection: None,
                code: "shortcode-parameters".into(),
                message: format!(
                    "The template of {} looks at all of its parameters, so there can be others \
                     than these.",
                    component.name
                ),
            });
        }
        Ok(Some(fields))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(template: &str) -> Vec<(String, String, Option<String>)> {
        let fields = parameters(template).into_iter().map(|field| {
            let label = field.label.map(|label| match label {
                Label::Text(text) => text,
                _ => String::new(),
            });
            (field.name, field.kind, label)
        });
        fields.collect()
    }

    fn row(name: &str, kind: &str, label: Option<&str>) -> (String, String, Option<String>) {
        (name.into(), kind.into(), label.map(str::to_string))
    }

    #[test]
    fn parameters_come_from_the_template() {
        let template = r#"
{{- /* .Get "comment" */ -}}
{{ $src := .Get "src" | default (.Get 0) }}
{{ $width := .Get "width" | int }}
{{ with .Get `alt` }}{{ . }}{{ end }}
{{ if (.Get "lazy" | default true) }}{{ end }}
{{ if eq (.Get "wide") true }}{{ end }}{{ if eq (.Get "size") "true" }}{{ end }}
{{ .Params.caption }} {{ .Page.Params.author }} {{ .Page.Store.Get "store" }}
{{ index .Params "link" }} {{ if isset .Params "rel" }}{{ end }}
{{ printf "}} %s" (.Get "last") }} .Get "text"
"#;
        assert_eq!(
            read(template),
            [
                row("src", "string", None),
                row("width", "number", None),
                row("alt", "string", None),
                row("lazy", "boolean", None),
                row("wide", "boolean", None),
                row("size", "string", None),
                row("caption", "string", None),
                row("link", "string", None),
                row("rel", "string", None),
                row("last", "string", None),
                row("0", "string", Some("src")),
            ]
        );
        assert_eq!(
            read("{{ $title := .Get 1 }}{{ .Get 0 }}"),
            [
                row("0", "string", Some("Parameter 1")),
                row("1", "string", Some("title"))
            ]
        );
    }

    #[test]
    fn content_is_what_the_template_makes_of_it() {
        assert_eq!(content("<b>{{ .Get 0 }}</b> .Inner"), Content::None);
        assert_eq!(content("<pre>{{ .Inner }}</pre>"), Content::Verbatim);
        assert_eq!(content("{{ .Inner | markdownify }}"), Content::Markdown);
        assert_eq!(
            content("{{ .Inner | $.Page.RenderString }}"),
            Content::Markdown
        );
        assert!(has_others("{{ range $k, $v := .Params }}{{ end }}"));
        assert!(!has_others(
            "{{ index .Params 0 }}{{ .Params.x }}{{ .Page.Params }}"
        ));
    }

    #[test]
    fn the_built_in_ones_can_be_read() {
        for (name, _, parameters) in BUILT_IN {
            for parameter in parameters.split_whitespace() {
                let field = field(parameter);
                assert!(
                    !field.name.contains(['!', ':', '=', '|']),
                    "{name}: {parameter}"
                );
            }
        }
        assert_eq!(field("loading:eager|lazy").kind, "select");
        assert_eq!(field("controls:boolean=true").default, Some(json!(true)));
        assert_eq!(field("0=id").label, Some(Label::Text("id".into())));
    }
}
