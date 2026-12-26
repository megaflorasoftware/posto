//! The formats of text that zod knows by name, with the patterns that its
//! generated schemas have for them. They're those of zod 3.25 and 4.6.

use super::Version;

/// A format's name in JSON Schema, and its pattern.
pub(super) type Format = (Option<&'static str>, Option<&'static str>);

/// What the check or function `name` says about text, such as `email`. `None`
/// when it isn't a format.
pub(super) fn format(version: Version, name: &str) -> Option<Format> {
    Some(match version {
        Version::V3 => v3(name)?,
        Version::V4 => v4(name)?,
    })
}

fn v3(name: &str) -> Option<Format> {
    Some(match name {
        "email" => (Some("email"), None),
        "url" => (Some("uri"), None),
        "uuid" => (Some("uuid"), None),
        "date" => (Some("date"), None),
        "time" => (Some("time"), None),
        "duration" => (Some("duration"), None),
        "datetime" => (Some("date-time"), None),
        "emoji" => (
            None,
            Some(r"^(\p{Extended_Pictographic}|\p{Emoji_Component})+$"),
        ),
        "nanoid" => (None, Some(r"^[a-zA-Z0-9_-]{21}$")),
        "cuid" => (None, Some(r"^[cC][^\s-]{8,}$")),
        "cuid2" => (None, Some(r"^[0-9a-z]+$")),
        "ulid" => (None, Some(r"^[0-9A-HJKMNP-TV-Z]{26}$")),
        "base64url" => (
            None,
            Some(r"^([0-9a-zA-Z-_]{4})*(([0-9a-zA-Z-_]{2}(==)?)|([0-9a-zA-Z-_]{3}(=)?))?$"),
        ),
        "jwt" => (
            None,
            Some(r"^[A-Za-z0-9-_]+\.[A-Za-z0-9-_]+\.[A-Za-z0-9-_]*$"),
        ),
        // Which version of an address it is depends on an option.
        "ip" | "cidr" | "base64" => (None, None),
        _ => return None,
    })
}

fn v4(name: &str) -> Option<Format> {
    Some(match name {
        "url" | "httpUrl" => (Some("uri"), None),
        "jwt" => (Some("jwt"), None),
        "email" => (
            Some("email"),
            Some(
                r"^(?:[A-Za-z0-9_'+\-]+\.)*[A-Za-z0-9_'+\-]*[A-Za-z0-9_+-]@(?:[A-Za-z0-9][A-Za-z0-9\-]*\.)+[A-Za-z]{2,}$",
            ),
        ),
        "guid" => (
            Some("uuid"),
            Some(
                r"^([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12})$",
            ),
        ),
        "uuid" => (
            Some("uuid"),
            Some(
                r"^([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[1-8][0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}|00000000-0000-0000-0000-000000000000|ffffffff-ffff-ffff-ffff-ffffffffffff)$",
            ),
        ),
        "uuidv4" => (
            Some("uuid"),
            Some(
                r"^([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-4[0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12})$",
            ),
        ),
        "uuidv6" => (
            Some("uuid"),
            Some(
                r"^([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-6[0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12})$",
            ),
        ),
        "uuidv7" => (
            Some("uuid"),
            Some(
                r"^([0-9a-fA-F]{8}-[0-9a-fA-F]{4}-7[0-9a-fA-F]{3}-[89abAB][0-9a-fA-F]{3}-[0-9a-fA-F]{12})$",
            ),
        ),
        "emoji" => (
            Some("emoji"),
            Some(
                r"^(?=[\s\S]*[\p{Extended_Pictographic}\p{Regional_Indicator}\u20E3])[\p{Extended_Pictographic}\p{Emoji_Component}]+$",
            ),
        ),
        "nanoid" => (Some("nanoid"), Some(r"^[a-zA-Z0-9_-]{21}$")),
        "cuid" => (Some("cuid"), Some(r"^[cC][0-9a-z]{6,}$")),
        "cuid2" => (Some("cuid2"), Some(r"^[0-9a-z]+$")),
        "ulid" => (
            Some("ulid"),
            Some(r"^[0-7][0-9A-HJKMNP-TV-Za-hjkmnp-tv-z]{25}$"),
        ),
        "xid" => (Some("xid"), Some(r"^[0-9a-vA-V]{20}$")),
        "ksuid" => (Some("ksuid"), Some(r"^[A-Za-z0-9]{27}$")),
        "ipv4" => (
            Some("ipv4"),
            Some(
                r"^(?:(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9][0-9]|[0-9])\.){3}(?:25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9][0-9]|[0-9])$",
            ),
        ),
        "ipv6" => (
            Some("ipv6"),
            Some(
                r"^(([0-9a-fA-F]{1,4}:){7}[0-9a-fA-F]{1,4}|([0-9a-fA-F]{1,4}:){1,7}:|([0-9a-fA-F]{1,4}:){1,6}:[0-9a-fA-F]{1,4}|([0-9a-fA-F]{1,4}:){1,5}(:[0-9a-fA-F]{1,4}){1,2}|([0-9a-fA-F]{1,4}:){1,4}(:[0-9a-fA-F]{1,4}){1,3}|([0-9a-fA-F]{1,4}:){1,3}(:[0-9a-fA-F]{1,4}){1,4}|([0-9a-fA-F]{1,4}:){1,2}(:[0-9a-fA-F]{1,4}){1,5}|[0-9a-fA-F]{1,4}:((:[0-9a-fA-F]{1,4}){1,6})|:((:[0-9a-fA-F]{1,4}){1,7}|:))$",
            ),
        ),
        "mac" => (
            Some("mac"),
            Some(r"^(?:[0-9A-F]{2}:){5}[0-9A-F]{2}$|^(?:[0-9a-f]{2}:){5}[0-9a-f]{2}$"),
        ),
        "cidrv4" => (
            Some("cidrv4"),
            Some(
                r"^((25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9][0-9]|[0-9])\.){3}(25[0-5]|2[0-4][0-9]|1[0-9][0-9]|[1-9][0-9]|[0-9])\/([0-9]|[1-2][0-9]|3[0-2])$",
            ),
        ),
        "cidrv6" => (
            Some("cidrv6"),
            Some(
                r"^(([0-9a-fA-F]{1,4}:){7}[0-9a-fA-F]{1,4}|([0-9a-fA-F]{1,4}:){1,7}:|([0-9a-fA-F]{1,4}:){1,6}:[0-9a-fA-F]{1,4}|([0-9a-fA-F]{1,4}:){1,5}(:[0-9a-fA-F]{1,4}){1,2}|([0-9a-fA-F]{1,4}:){1,4}(:[0-9a-fA-F]{1,4}){1,3}|([0-9a-fA-F]{1,4}:){1,3}(:[0-9a-fA-F]{1,4}){1,4}|([0-9a-fA-F]{1,4}:){1,2}(:[0-9a-fA-F]{1,4}){1,5}|[0-9a-fA-F]{1,4}:((:[0-9a-fA-F]{1,4}){1,6})|:((:[0-9a-fA-F]{1,4}){1,7}|:))\/(12[0-8]|1[01][0-9]|[1-9]?[0-9])$",
            ),
        ),
        "base64" => (
            Some("base64"),
            Some(r"^$|^(?:[0-9a-zA-Z+/]{4})*(?:(?:[0-9a-zA-Z+/]{2}==)|(?:[0-9a-zA-Z+/]{3}=))?$"),
        ),
        "base64url" => (
            Some("base64url"),
            Some(r"^(?:[A-Za-z0-9_-]{4})*(?:[A-Za-z0-9_-]{2,3})?$"),
        ),
        "e164" => (Some("e164"), Some(r"^\+[1-9]\d{6,14}$")),
        "hostname" => (
            Some("hostname"),
            Some(
                r"^(?=.{1,253}\.?$)[a-zA-Z0-9](?:[a-zA-Z0-9-]{0,61}[a-zA-Z0-9])?(?:\.[a-zA-Z0-9](?:[-0-9a-zA-Z]{0,61}[0-9a-zA-Z])?)*\.?$",
            ),
        ),
        "hex" => (Some("hex"), Some(r"^[0-9a-fA-F]*$")),
        "lowercase" => (Some("lowercase"), Some(r"^[^A-Z]*$")),
        "uppercase" => (Some("uppercase"), Some(r"^[^a-z]*$")),
        "date" => (
            Some("date"),
            Some(
                r"^(?:(?:\d\d[2468][048]|\d\d[13579][26]|\d\d0[48]|[02468][048]00|[13579][26]00)-02-29|\d{4}-(?:(?:0[13578]|1[02])-(?:0[1-9]|[12]\d|3[01])|(?:0[469]|11)-(?:0[1-9]|[12]\d|30)|(?:02)-(?:0[1-9]|1\d|2[0-8])))$",
            ),
        ),
        "duration" => (
            Some("duration"),
            Some(
                r"^P(?:(\d+W)|(?!.*W)(?=\d|T\d)(\d+Y)?(\d+M)?(\d+D)?(T(?=\d)(\d+H)?(\d+M)?(\d+([.,]\d+)?S)?)?)$",
            ),
        ),
        _ => return None,
    })
}

/// How exact a time has to be, and which zones it may have.
#[derive(Default)]
pub(super) struct TimeOptions {
    pub precision: Option<i64>,
    pub offset: bool,
    pub local: bool,
}

const DATE: &str = r"(?:(?:\d\d[2468][048]|\d\d[13579][26]|\d\d0[48]|[02468][048]00|[13579][26]00)-02-29|\d{4}-(?:(?:0[13578]|1[02])-(?:0[1-9]|[12]\d|3[01])|(?:0[469]|11)-(?:0[1-9]|[12]\d|30)|(?:02)-(?:0[1-9]|1\d|2[0-8])))";
const HOUR: &str = r"(?:[01]\d|2[0-3]):[0-5]\d";

fn clock(precision: Option<i64>, seconds: bool) -> String {
    match precision {
        Some(-1) => HOUR.to_string(),
        Some(0) => format!(r"{HOUR}:[0-5]\d"),
        Some(digits) => format!(r"{HOUR}:[0-5]\d\.\d{{{digits}}}"),
        None if seconds => format!(r"{HOUR}:[0-5]\d(?:\.\d+)?"),
        None => format!(r"{HOUR}(?::[0-5]\d(?:\.\d+)?)?"),
    }
}

/// Zod 4's pattern for `z.iso.time()`.
pub(super) fn time(precision: Option<i64>) -> String {
    format!("^{}$", clock(precision, false))
}

/// Zod 4's pattern for `z.iso.datetime()`.
pub(super) fn datetime(options: &TimeOptions) -> String {
    let offset = if options.offset {
        r"|([+-](?:[01]\d|2[0-3]):[0-5]\d)"
    } else {
        ""
    };
    let zoned = format!("{}(?:Z{offset})", clock(options.precision, true));
    let times = match options.local {
        true => format!("{zoned}|{}", clock(options.precision, false)),
        false => zoned,
    };
    format!("^{DATE}T(?:{times})$")
}
