//! Date fields: converting between the spellings frontmatter uses and the
//! ISO values a date picker works with, so an edit keeps the document's own
//! style (`Jul 08 2022` stays in that shape).

use regex::Regex;
use std::sync::LazyLock;

const SHORT_MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

const LONG_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DateParts {
    year: u32,
    month: u32,
    day: u32,
}

fn leap(year: u32) -> bool {
    (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
}

/// The TypeScript checks a date by round-tripping it through `Date.UTC`,
/// which reads years below 100 as 19xx, so those never round-trip either.
fn valid_date(parts: DateParts) -> bool {
    let days = match parts.month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap(parts.year) => 29,
        2 => 28,
        _ => return false,
    };
    parts.year >= 100 && (1..=days).contains(&parts.day)
}

fn parts(year: &str, month: &str, day: &str) -> Option<DateParts> {
    let parsed = DateParts {
        year: year.parse().ok()?,
        month: month.parse().ok()?,
        day: day.parse().ok()?,
    };
    valid_date(parsed).then_some(parsed)
}

fn named_month(value: &str) -> Option<u32> {
    let normalized = value.to_lowercase();
    LONG_MONTHS
        .iter()
        .position(|month| {
            month.to_lowercase() == normalized || month[..3].to_lowercase() == normalized
        })
        .map(|index| index as u32 + 1)
}

fn regex(source: &str) -> Regex {
    Regex::new(source).expect("date pattern")
}

static ISO: LazyLock<Regex> = LazyLock::new(|| regex(r"^(\d{4})-(\d{2})-(\d{2})(?:[Tt ].*)?$"));
static MONTH_FIRST: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^([A-Za-z]+)\s+(\d{1,2}),?\s+(\d{4})$"));
static DAY_FIRST: LazyLock<Regex> = LazyLock::new(|| regex(r"^(\d{1,2})\s+([A-Za-z]+)\s+(\d{4})$"));
static NUMERIC: LazyLock<Regex> = LazyLock::new(|| regex(r"^(\d{1,2})/(\d{1,2})/(\d{4})$"));
static YEAR_FIRST: LazyLock<Regex> = LazyLock::new(|| regex(r"^(\d{4})/(\d{1,2})/(\d{1,2})$"));
static MONTH_FIRST_TEMPLATE: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^([A-Za-z]+)\s+(\d{1,2})(,?)\s+(\d{4})$"));
static ISO_TEMPLATE: LazyLock<Regex> = LazyLock::new(|| regex(r"^\d{4}-\d{2}-\d{2}([Tt ].*)$"));
/// An ISO date with a time of day, then any fraction or time zone.
static DATE_TIME: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(\d{4}-\d{2}-\d{2})([Tt ])(\d{2}:\d{2}(?::\d{2})?)(.*)$"));
static DATE_TIME_CONTROL: LazyLock<Regex> =
    LazyLock::new(|| regex(r"^(\d{4}-\d{2}-\d{2})T(\d{2}:\d{2})(:\d{2})?"));
static FRACTION: LazyLock<Regex> = LazyLock::new(|| regex(r"^\.\d+"));

/// JavaScript's `trim`, which also drops the byte order mark.
pub(crate) fn js_trim(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

fn parse_date(value: &str) -> Option<DateParts> {
    let source = js_trim(value);
    if let Some(iso) = ISO.captures(source) {
        return parts(&iso[1], &iso[2], &iso[3]);
    }
    if let Some(found) = MONTH_FIRST.captures(source) {
        let month = named_month(&found[1])?;
        return parts(&found[3], &month.to_string(), &found[2]);
    }
    if let Some(found) = DAY_FIRST.captures(source) {
        let month = named_month(&found[2])?;
        return parts(&found[3], &month.to_string(), &found[1]);
    }
    if let Some(found) = NUMERIC.captures(source) {
        return parts(&found[3], &found[1], &found[2]);
    }
    let found = YEAR_FIRST.captures(source)?;
    parts(&found[1], &found[2], &found[3])
}

fn iso_date(value: DateParts) -> String {
    format!("{:04}-{:02}-{:02}", value.year, value.month, value.day)
}

fn matching_case(value: &str, template: &str) -> String {
    if template == template.to_uppercase() {
        value.to_uppercase()
    } else if template == template.to_lowercase() {
        value.to_lowercase()
    } else {
        value.to_string()
    }
}

/// Pads `value` to two digits when the document's own number had two.
fn like(value: u32, template: &str) -> String {
    if template.len() == 2 {
        format!("{value:02}")
    } else {
        value.to_string()
    }
}

fn month_name(month: u32, template: &str) -> &'static str {
    let index = month as usize - 1;
    if template.len() <= 3 {
        SHORT_MONTHS[index]
    } else {
        LONG_MONTHS[index]
    }
}

/// Value a date picker accepts for common frontmatter spellings; empty when
/// the value isn't a date.
pub fn date_control_value(value: &str) -> String {
    parse_date(value).map(iso_date).unwrap_or_default()
}

/// Converts a picker value back to the spelling the document already uses.
/// Astro's blog template uses `Jul 08 2022`.
pub fn date_value_from_control(value: &str, template: &str) -> String {
    let Some(parsed) = parse_date(value).filter(|_| !value.is_empty()) else {
        return value.to_string();
    };
    let source = js_trim(template);

    if let Some(found) = MONTH_FIRST_TEMPLATE.captures(source) {
        let month = matching_case(month_name(parsed.month, &found[1]), &found[1]);
        let day = like(parsed.day, &found[2]);
        return format!("{month} {day}{} {}", &found[3], parsed.year);
    }
    if let Some(found) = DAY_FIRST.captures(source) {
        let day = like(parsed.day, &found[1]);
        let month = matching_case(month_name(parsed.month, &found[2]), &found[2]);
        return format!("{day} {month} {}", parsed.year);
    }
    if let Some(found) = NUMERIC.captures(source) {
        let month = like(parsed.month, &found[1]);
        let day = like(parsed.day, &found[2]);
        return format!("{month}/{day}/{}", parsed.year);
    }
    if let Some(found) = YEAR_FIRST.captures(source) {
        let month = like(parsed.month, &found[2]);
        let day = like(parsed.day, &found[3]);
        return format!("{}/{month}/{day}", parsed.year);
    }
    match ISO_TEMPLATE.captures(source) {
        Some(found) => format!("{}{}", iso_date(parsed), &found[1]),
        None => iso_date(parsed),
    }
}

/// Whether a value records a time of day, such as a photo's capture time,
/// so editing it needs a date-and-time picker.
pub fn has_time_of_day(value: &str) -> bool {
    DATE_TIME
        .captures(js_trim(value))
        .is_some_and(|found| parse_date(&found[1]).is_some())
}

/// Value a date-and-time picker accepts (`YYYY-MM-DDTHH:MM[:SS]`).
pub fn date_time_control_value(value: &str) -> String {
    match DATE_TIME.captures(js_trim(value)) {
        Some(found) if parse_date(&found[1]).is_some() => format!("{}T{}", &found[1], &found[3]),
        _ => String::new(),
    }
}

/// Converts a date-and-time picker value back, keeping the document's
/// separator and time zone. Pickers drop zero seconds, but YAML only reads a
/// timestamp with them, so they're restored.
pub fn date_time_value_from_control(value: &str, template: &str) -> String {
    let Some(control) = DATE_TIME_CONTROL.captures(value) else {
        return value.to_string();
    };
    let existing = DATE_TIME.captures(js_trim(template));
    let separator = existing.as_ref().map_or("T", |found| {
        found.get(2).map_or("T", |separator| separator.as_str())
    });
    // An edited time no longer matches the old fraction of a second.
    let zone = existing
        .as_ref()
        .and_then(|found| found.get(4))
        .map(|zone| FRACTION.replace(zone.as_str(), "").into_owned())
        .unwrap_or_default();
    let seconds = control.get(3).map_or(":00", |seconds| seconds.as_str());
    format!("{}{separator}{}{seconds}{zone}", &control[1], &control[2])
}

/// A typed date and time: the date, then a space, a comma or `T`, then the
/// time in 24 hours or with AM/PM.
static TYPED_DATE_TIME: LazyLock<Regex> = LazyLock::new(|| {
    regex(r"^(.+?)(?:,?\s+|[Tt])(\d{1,2}):(\d{2})(?::(\d{2}))?(?:\s*([AaPp])\.?[Mm]\.?)?$")
});

/// What a date field shows, to read and to type over: `Jul 8, 2022`, then
/// `, 14:27:43` when it has a time, as the picker spelled it. Empty when
/// `control` (a picker value) is.
pub fn date_field_text(control: &str, time: bool) -> String {
    if time {
        let Some(found) = DATE_TIME_CONTROL.captures(control) else {
            return String::new();
        };
        let Some(date) = parse_date(&found[1]) else {
            return String::new();
        };
        let seconds = found.get(3).map_or(":00", |seconds| seconds.as_str());
        return format!("{}, {}{seconds}", field_date(date), &found[2]);
    }
    parse_date(control).map(field_date).unwrap_or_default()
}

fn field_date(date: DateParts) -> String {
    let month = SHORT_MONTHS[date.month as usize - 1];
    format!("{month} {}, {}", date.day, date.year)
}

/// A date typed into a date field, as the picker would give it:
/// `YYYY-MM-DD`, or `YYYY-MM-DDTHH:MM:SS` with a time. `None` while the text
/// isn't one, including a date without the time a time field needs. Any
/// spelling [`date_control_value`] reads is taken.
pub fn typed_date_control(text: &str, time: bool) -> Option<String> {
    let text = js_trim(text);
    if !time {
        return parse_date(text).map(iso_date);
    }
    let found = TYPED_DATE_TIME.captures(text)?;
    let date = parse_date(&found[1])?;
    let mut hour: u32 = found[2].parse().ok()?;
    let minute: u32 = found[3].parse().ok()?;
    let second: u32 = found
        .get(4)
        .map_or(Some(0), |second| second.as_str().parse().ok())?;
    if let Some(period) = found.get(5) {
        if !(1..=12).contains(&hour) {
            return None;
        }
        let pm = period.as_str().eq_ignore_ascii_case("p");
        hour = hour % 12 + if pm { 12 } else { 0 };
    }
    (hour < 24 && minute < 60 && second < 60)
        .then(|| format!("{}T{hour:02}:{minute:02}:{second:02}", iso_date(date)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_the_astro_blog_template_format() {
        assert_eq!(date_control_value("Jul 08 2022"), "2022-07-08");
        assert_eq!(
            date_value_from_control("2022-07-09", "Jul 08 2022"),
            "Jul 09 2022"
        );
    }

    #[test]
    fn preserves_other_recognized_frontmatter_date_styles() {
        assert_eq!(date_control_value("July 8, 2022"), "2022-07-08");
        assert_eq!(
            date_value_from_control("2023-11-03", "July 8, 2022"),
            "November 3, 2023"
        );
        assert_eq!(
            date_value_from_control("2023-11-03", "07/08/2022"),
            "11/03/2023"
        );
        assert_eq!(
            date_value_from_control("2023-11-03", "2022-07-08T10:30:00Z"),
            "2023-11-03T10:30:00Z"
        );
        assert_eq!(
            date_value_from_control("2023-11-03", "8 JUL 2022"),
            "3 NOV 2023"
        );
        assert_eq!(
            date_value_from_control("2023-01-05", "2022/7/8"),
            "2023/1/5"
        );
        assert_eq!(date_value_from_control("2023-01-05", ""), "2023-01-05");
        assert_eq!(date_value_from_control("", "Jul 08 2022"), "");
    }

    #[test]
    fn rejects_invalid_calendar_dates_instead_of_normalizing_them() {
        assert_eq!(date_control_value("Feb 30 2022"), "");
        assert_eq!(date_control_value("not a date"), "");
        assert_eq!(date_control_value("0022-01-01"), "");
        assert_eq!(date_control_value("2024-02-29"), "2024-02-29");
        assert_eq!(date_control_value("2100-02-29"), "");
    }

    #[test]
    fn a_value_with_a_time_of_day_needs_a_date_and_time_picker() {
        assert!(has_time_of_day("2026-10-06T14:27:43"));
        assert!(has_time_of_day("2026-10-06 14:27"));
        assert!(has_time_of_day("2022-07-08T10:30:00.000Z"));
        assert!(!has_time_of_day("2026-10-06"));
        assert!(!has_time_of_day("Jul 08 2022"));
        assert!(!has_time_of_day("2026-02-30T10:00:00"));
    }

    #[test]
    fn converts_to_and_from_the_native_input() {
        assert_eq!(
            date_time_control_value("2026-10-06 14:27:43"),
            "2026-10-06T14:27:43"
        );
        assert_eq!(
            date_time_control_value("2022-07-08T10:30:00Z"),
            "2022-07-08T10:30:00"
        );
        assert_eq!(date_time_control_value(""), "");
        assert_eq!(
            date_time_value_from_control("2026-10-07T09:05:12", "2026-10-06T14:27:43"),
            "2026-10-07T09:05:12"
        );
    }

    #[test]
    fn keeps_the_documents_separator_and_time_zone() {
        assert_eq!(
            date_time_value_from_control("2026-10-07T09:05", "2026-10-06 14:27:43"),
            "2026-10-07 09:05:00"
        );
        assert_eq!(
            date_time_value_from_control("2026-10-07T09:05:12", "2022-07-08T10:30:00.123+02:00"),
            "2026-10-07T09:05:12+02:00"
        );
        assert_eq!(
            date_time_value_from_control("2026-10-07T09:05", ""),
            "2026-10-07T09:05:00"
        );
        assert_eq!(date_time_value_from_control("", "2026-10-06T14:27:43"), "");
    }

    #[test]
    fn a_field_shows_its_date_as_the_picker_did() {
        assert_eq!(date_field_text("2022-07-08", false), "Jul 8, 2022");
        assert_eq!(date_field_text("", false), "");
        assert_eq!(
            date_field_text("2026-10-06T14:27:43", true),
            "Oct 6, 2026, 14:27:43"
        );
        assert_eq!(
            date_field_text("2026-10-06T14:27", true),
            "Oct 6, 2026, 14:27:00"
        );
        assert_eq!(date_field_text("", true), "");
    }

    #[test]
    fn reads_typed_dates_in_the_spellings_frontmatter_uses() {
        for typed in [
            "Jul 8, 2022",
            "July 8 2022",
            "8 Jul 2022",
            "7/8/2022",
            "2022/7/8",
            " 2022-07-08 ",
        ] {
            assert_eq!(
                typed_date_control(typed, false).as_deref(),
                Some("2022-07-08")
            );
        }
        // On the way to a date, or not one at all.
        for typed in ["Jul 8, 202", "2022-07-0", "2022-02-30", "someday", ""] {
            assert_eq!(typed_date_control(typed, false), None, "{typed}");
        }
        // What the field shows reads back as the same date.
        let shown = date_field_text("2023-11-03", false);
        assert_eq!(
            typed_date_control(&shown, false).as_deref(),
            Some("2023-11-03")
        );
    }

    #[test]
    fn reads_typed_dates_with_times() {
        let typed = |text| typed_date_control(text, true);
        assert_eq!(
            typed("Oct 6, 2026, 14:27:43").as_deref(),
            Some("2026-10-06T14:27:43")
        );
        assert_eq!(
            typed("2026-10-06T14:27").as_deref(),
            Some("2026-10-06T14:27:00")
        );
        assert_eq!(
            typed("2026-10-06 9:05").as_deref(),
            Some("2026-10-06T09:05:00")
        );
        assert_eq!(
            typed("10/6/2026 2:27 PM").as_deref(),
            Some("2026-10-06T14:27:00")
        );
        assert_eq!(
            typed("10/6/2026 12:05 am").as_deref(),
            Some("2026-10-06T00:05:00")
        );
        for text in [
            "Oct 6, 2026",
            "Oct 6, 2026, 14:2",
            "Oct 6, 2026, 24:00",
            "2026-10-06T13:00 PM",
        ] {
            assert_eq!(typed(text), None, "{text}");
        }
        let shown = date_field_text("2026-10-06T14:27:43", true);
        assert_eq!(typed(&shown).as_deref(), Some("2026-10-06T14:27:43"));
    }

    #[test]
    fn typed_dates_keep_the_documents_spelling() {
        // The same path as a picked date: the field's value, then the
        // document's own style.
        let control = typed_date_control("8/9/2022", false).unwrap_or_default();
        assert_eq!(
            date_value_from_control(&control, "Jul 08 2022"),
            "Aug 09 2022"
        );
        let control = typed_date_control("Aug 9, 2022, 7:05 PM", true).unwrap_or_default();
        assert_eq!(
            date_time_value_from_control(&control, "2022-07-08 10:30:00.5Z"),
            "2022-08-09 19:05:00Z"
        );
    }
}
