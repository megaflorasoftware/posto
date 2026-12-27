//! Reads the colors of an Obsidian theme. A theme is a stylesheet, and what its
//! variables come down to takes a browser to say: they refer to each other, and
//! are computed. So a page that has nothing else in it gets the stylesheet and
//! is asked. The page belongs to the app; this has what goes in and comes out.

use super::{ColorSet, ThemeFile, Token};
use serde::Deserialize;

/// The page to ask in. A stylesheet can't make it load or run anything.
pub const PAGE: &str = concat!(
    "<!doctype html><meta charset=\"utf-8\">",
    "<meta http-equiv=\"Content-Security-Policy\" ",
    "content=\"default-src 'none'; style-src 'unsafe-inline'\">",
    "<title>Theme</title><body></body>"
);

/// What to run in the page once it's there. It posts one message, which is for
/// [`read_answer`].
pub fn question(css: &str) -> String {
    let keys: Vec<_> = Token::ALL.iter().map(|token| token.key()).collect();
    let text = |value: &str| serde_json::Value::from(value).to_string();
    format!(
        "{}readTheme({}, {}, {});",
        include_str!("reader.js"),
        text(include_str!("reader.css")),
        text(css),
        serde_json::json!(keys),
    )
}

/// Which of light and dark a stylesheet is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sides {
    pub light: bool,
    pub dark: bool,
}

/// Finds out from the stylesheet itself, for a theme that isn't in Obsidian's
/// list. `None` if it's no Obsidian theme at all.
pub fn sides(css: &str) -> Option<Sides> {
    let (light, dark) = (css.contains(".theme-light"), css.contains(".theme-dark"));
    if light || dark {
        return Some(Sides { light, dark });
    }
    let sets = |name: &str| css.contains(name);
    let both = sets("--background-primary:") || sets("--color-base-00:") || sets("--accent-h:");
    both.then_some(Sides {
        light: true,
        dark: true,
    })
}

#[derive(Deserialize)]
struct Answer {
    light: ColorSet,
    dark: ColorSet,
}

/// Makes a theme of the page's answer, without the side it isn't made for.
pub fn read_answer(
    answer: &str,
    sides: Sides,
    id: &str,
    name: &str,
    author: &str,
) -> Result<ThemeFile, String> {
    let answer: Answer = serde_json::from_str(answer).map_err(|error| error.to_string())?;
    let solid = |set: ColorSet| -> ColorSet {
        let short = |value: String| {
            value
                .strip_suffix("ff")
                .map(str::to_string)
                .unwrap_or(value)
        };
        set.into_iter()
            .map(|(key, value)| (key, short(value)))
            .collect()
    };
    Ok(ThemeFile {
        id: id.to_string(),
        name: name.to_string(),
        author: author.to_string(),
        source: None,
        light: sides.light.then(|| solid(answer.light)),
        dark: sides.dark.then(|| solid(answer.dark)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stylesheet_cannot_break_out_of_the_question() {
        let question = question("a{content:\"\\\"); alert(1); (\\\"\"}\n</style>\u{2028}");
        assert!(question.contains(r#"\"\\\"); alert(1); (\\\"\"}\n</style>"#));
        assert!(question.contains("\"background-primary\""));
    }

    #[test]
    fn tells_what_a_stylesheet_is_for() {
        let sides_of = |css| sides(css).map(|sides| (sides.light, sides.dark));
        assert_eq!(sides_of(".theme-dark { --a: b }"), Some((false, true)));
        assert_eq!(
            sides_of(".theme-dark {} .theme-light {}"),
            Some((true, true))
        );
        assert_eq!(sides_of("body { --accent-h: 3 }"), Some((true, true)));
        assert_eq!(sides_of("body { color: red }"), None);
    }

    #[test]
    fn makes_a_theme_of_the_answer() {
        let answer =
            r##"{"light": {"text-normal": "#112233ff"}, "dark": {"text-normal": "#11223380"}}"##;
        let both = Sides {
            light: true,
            dark: true,
        };
        let theme = read_answer(answer, both, "a/b", "B", "A").unwrap();
        assert_eq!(theme.light.unwrap()["text-normal"], "#112233");
        assert_eq!(theme.dark.unwrap()["text-normal"], "#11223380");
        let dark = Sides {
            light: false,
            dark: true,
        };
        let theme = read_answer(answer, dark, "a/b", "B", "A").unwrap();
        assert!(!theme.has(false) && theme.has(true));
        assert!(read_answer("nonsense", dark, "a/b", "B", "A").is_err());
    }
}
