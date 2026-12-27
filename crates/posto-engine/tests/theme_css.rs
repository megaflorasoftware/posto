//! Holds `theme::css` to what Chromium says, as `scripts/golden/theme-css.mjs`
//! recorded it.

use posto_engine::theme::css::{dom::Dom, Sheets};
use serde::Deserialize;

#[derive(Deserialize)]
struct Case {
    css: String,
    /// Red, green, blue and opacity, up to 255.
    color: Option<[u8; 4]>,
}

/// A browser's canvas rounds colors that are see-through once more, the more so
/// the less there is of them.
fn alike(one: [u8; 4], other: [u8; 4]) -> bool {
    let [one, other] = [one, other].map(|color| color.map(i32::from));
    let rounding = 1 + 255 / one[3].max(1);
    let near = |part: usize| (one[part] - other[part]).abs() <= rounding;
    let invisible = one[3] == 0 && other[3] == 0;
    invisible || (one[3] - other[3]).abs() <= 1 && (0..3).all(near)
}

#[test]
fn reads_what_chromium_reads() {
    let cases: Vec<Case> = serde_json::from_str(include_str!("golden/theme_css.json")).unwrap();
    assert!(cases.len() > 100);
    let dom = Dom::read("html\n  head\n  body.theme-dark");
    let mut wrong = Vec::new();
    for Case { css, color } in cases {
        let mut styles = Sheets::new(&[&css]).on(&dom, true);
        let read = styles.color(2, "x");
        let read = read.map(|color| [color.red, color.green, color.blue, color.alpha]);
        let same = match (read, color) {
            (Some(read), Some(color)) => alike(read, color),
            (read, color) => read == color,
        };
        if !same {
            wrong.push(format!("{css}\n  Chromium {color:?}, Posto {read:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
