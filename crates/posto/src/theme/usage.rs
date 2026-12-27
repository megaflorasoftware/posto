//! Keeps the app's code to the design system: no colors but its tokens, and no
//! sizes of text and corners but the named ones.

use std::path::Path;

/// Shows what a site looks like on Google, X and Facebook, in their colors.
const IMITATIONS: &str = "seo/mod.rs";

/// What not to write, and what to instead.
const FORBIDDEN: &[(&str, &str)] = &[
    ("rgb(0x", "a Token"),
    ("rgba(0x", "a Token"),
    ("hsla(0", "a Token"),
    ("black()", "a Token"),
    ("white()", "a Token"),
    ("ColorName::", "a Token"),
    (".is_dark()", "a Token, which already is for light or dark"),
    (
        "text_size(px(",
        "text_xs, text_sm, text_base, text_lg or text_2xl",
    ),
    (
        "text_size(rems(",
        "text_xs, text_sm, text_base, text_lg or text_2xl",
    ),
    (
        ".rounded(px(",
        "cx.radius_small(), cx.radius(), cx.radius_row() or cx.radius_large()",
    ),
    (
        ".rounded_sm(",
        "cx.radius_small(), cx.radius(), cx.radius_row() or cx.radius_large()",
    ),
    (
        ".rounded_md(",
        "cx.radius_small(), cx.radius(), cx.radius_row() or cx.radius_large()",
    ),
    (
        ".rounded_lg(",
        "cx.radius_small(), cx.radius(), cx.radius_row() or cx.radius_large()",
    ),
];

/// All that's for the app to take from gpui-kit's theme. The rest are colors
/// and sizes that have a name here. `accent` is behind the row of a menu that one is
/// at, which `kit::hover` makes sure is seen.
const FROM_THE_KIT: &[&str] = &["font_family", "mono_font_family", "input", "accent"];

fn check(path: &Path, name: &str, problems: &mut Vec<String>) {
    let text = std::fs::read_to_string(path).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        let mut found = |what: &str, instead: &str| {
            problems.push(format!("{name}:{}: {what} instead of {instead}", index + 1));
        };
        // A call may go on in the next line.
        let next = lines.get(index + 1).map_or("", |next| next.trim());
        let line = match next.starts_with('.') && line.ends_with(".theme()") {
            true => format!("{line}{next}"),
            false => line.replace("transparent_black()", ""),
        };
        for (what, instead) in FORBIDDEN {
            if line.contains(what) && name != IMITATIONS {
                found(what, instead);
            }
        }
        for after in line.split("cx.theme().").skip(1) {
            if !FROM_THE_KIT.iter().any(|field| after.starts_with(field)) {
                found("cx.theme()", "cx.color(Token::…)");
            }
        }
    }
}

#[test]
fn the_app_keeps_to_the_design_system() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut folders = vec![source.clone()];
    let mut problems = Vec::new();
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(&source).unwrap();
            let name = name.to_string_lossy().replace('\\', "/");
            if path.is_dir() && name != "theme" {
                folders.push(path);
            } else if name.ends_with(".rs") {
                check(&path, &name, &mut problems);
            }
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}
