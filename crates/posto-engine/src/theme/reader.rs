//! Reads an Obsidian theme. A theme is a stylesheet, and can change all of
//! Obsidian. Colors are what Obsidian's own phone apps take, whose interface isn't
//! a page either: what the variables come down to. The rest is what the theme
//! makes of a page that has the parts Posto has as well.
//!
//! <https://docs.obsidian.md/themes/native-interface>

use super::css::dom::Dom;
use super::css::Sheets;
use super::{look_reader, ColorSet, Look, ThemeFile, Token};

/// Which of light and dark a theme is made for.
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

/// Makes a theme of a stylesheet, for the sides it's made for.
pub fn read_theme(css: &str, sides: Sides, id: &str, name: &str, author: &str) -> ThemeFile {
    // Variables can be deep in others, and the threads of an app may have little
    // room for that.
    let [light, dark] = std::thread::scope(|scope| {
        let roomy = std::thread::Builder::new().stack_size(8 * 1024 * 1024);
        let read = roomy.spawn_scoped(scope, || read_sides(css, sides));
        // Without a thread to be had, this one will nearly always do.
        read.map_or_else(
            |_| read_sides(css, sides),
            |read| read.join().unwrap_or_default(),
        )
    });
    let (light, light_look) = light.unzip();
    let (dark, dark_look) = dark.unzip();
    ThemeFile {
        id: id.to_string(),
        name: name.to_string(),
        author: author.to_string(),
        light,
        dark,
        light_look: light_look.unwrap_or_default(),
        dark_look: dark_look.unwrap_or_default(),
        ..ThemeFile::default()
    }
}

/// What it comes down to in light and in dark, for the sides it's made for.
fn read_sides(css: &str, sides: Sides) -> [Option<(ColorSet, Look)>; 2] {
    let base = include_str!("reader.css");
    let (plain, themed) = (Sheets::new(&[base]), Sheets::new(&[base, css]));
    let side = |dark: bool| {
        let dom = page(dark);
        let (mut plain, mut themed) = (plain.on(&dom, dark), themed.on(&dom, dark));
        let body = dom.named("body").expect("the page has a body");
        let colors = Token::ALL.iter().filter_map(|token| {
            let color = themed.color(body, token.key())?;
            Some((token.key().to_string(), color.to_string()))
        });
        let mut colors = colors.collect();
        let look = look_reader::read(&dom, dark, &mut plain, &mut themed, &mut colors);
        (colors, look)
    };
    [
        sides.light.then(|| side(false)),
        sides.dark.then(|| side(true)),
    ]
}

/// Obsidian's window, as far as Posto has something like it.
pub fn page(dark: bool) -> Dom {
    let class = if dark { "theme-dark" } else { "theme-light" };
    Dom::read(&include_str!("reader.page").replace("CLASS", class))
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOTH: Sides = Sides {
        light: true,
        dark: true,
    };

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
    fn what_a_theme_sets_reaches_what_follows_from_it() {
        let css = "body { --accent-h: 0; --accent-s: 100%; --accent-l: 50% }
            .theme-dark { --color-base-00: #101010; --text-highlight-bg: #abcdef }";
        let theme = read_theme(css, BOTH, "a/b", "B", "A");
        let (light, dark) = (theme.light.unwrap(), theme.dark.unwrap());
        assert_eq!(dark["interactive-accent"], "#ff0000");
        assert_eq!(dark["background-primary"], "#101010");
        assert_eq!(dark["modal-background"], "#101010");
        assert_eq!(dark["highlight-background"], "#abcdef");
        assert_eq!(light["background-primary"], "#ffffff");
        // Obsidian has a lighter accent in light.
        assert_eq!(light["interactive-accent"], "#ff1317");
    }

    #[test]
    fn leaves_out_the_side_a_theme_is_not_for() {
        let dark = Sides {
            light: false,
            ..BOTH
        };
        let theme = read_theme("", dark, "a/b", "B", "A");
        assert!(!theme.has(false) && theme.has(true));
    }

    /// Whatever Obsidian has for a variable, Posto starts from as well.
    #[test]
    fn a_theme_that_sets_nothing_looks_like_obsidian() {
        let theme = read_theme("", BOTH, "a/b", "B", "A");
        for set in [theme.light.unwrap(), theme.dark.unwrap()] {
            for token in Token::ALL {
                let key = token.key();
                // These are as the text around them, or up to Posto.
                let open = key.starts_with("nav-item") || key.ends_with("1-color");
                let heading = key.starts_with('h') && key.ends_with("-color");
                assert!(open || heading || set.contains_key(key), "{key}");
            }
        }
    }
}
