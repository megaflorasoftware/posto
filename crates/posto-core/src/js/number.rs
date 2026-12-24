//! `Number.prototype.toString()` with no radix.

/// Formats `value` the way JavaScript's `String(value)` does: the shortest
/// digits that round-trip, in fixed notation for magnitudes from 1e-7 up to
/// 1e21 and in exponent notation outside that.
pub fn to_js_string(value: f64) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_owned();
    }
    // Both zeros print as "0".
    if value == 0.0 {
        return "0".to_owned();
    }

    // Rust's `{:e}` already picks the shortest round-trip digits; only the
    // layout differs from JavaScript's, so take the digits and exponent
    // apart and lay them out again following ECMA-262 Number::toString.
    let formatted = format!("{:e}", value.abs());
    let Some((mantissa, exponent)) = formatted.split_once('e') else {
        return formatted;
    };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let Ok(exponent) = exponent.parse::<i32>() else {
        return formatted;
    };
    let digits = prefer_even_on_tie(value.abs(), digits, exponent);

    let sign = if value < 0.0 { "-" } else { "" };
    let k = digits.len() as i32;
    // `n` is where the decimal point goes, counted from the first digit.
    let n = exponent + 1;

    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        let (int, frac) = digits.split_at(n as usize);
        format!("{int}.{frac}")
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let e_sign = if e < 0 { '-' } else { '+' };
        let (first, rest) = digits.split_at(1);
        if rest.is_empty() {
            format!("{first}e{e_sign}{}", e.abs())
        } else {
            format!("{first}.{rest}e{e_sign}{}", e.abs())
        }
    };
    format!("{sign}{body}")
}

/// When the value lies exactly halfway between two shortest candidates,
/// ECMA-262 picks the even one; Rust's formatter picks the upper one. The
/// check only matters when the last digit is odd.
fn prefer_even_on_tie(value: f64, digits: String, exponent: i32) -> String {
    if digits
        .bytes()
        .last()
        .is_none_or(|last| (last - b'0').is_multiple_of(2))
    {
        return digits;
    }
    // Every double's exact decimal expansion fits in 800 digits.
    let exact = format!("{value:.800e}");
    let Some((mantissa, exact_exponent)) = exact.split_once('e') else {
        return digits;
    };
    if exact_exponent.parse::<i32>().ok() != Some(exponent) {
        return digits;
    }
    let exact_digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let Some((head, tail)) = exact_digits.split_at_checked(digits.len()) else {
        return digits;
    };
    let is_tie = tail.starts_with('5') && tail[1..].bytes().all(|b| b == b'0');
    if !is_tie || digits != increment(head) {
        return digits;
    }
    // `head` is the even neighbor below; keep it only if it still reads
    // back as the same double.
    let candidate = if head.len() == 1 {
        format!("{head}e{exponent}")
    } else {
        format!("{}.{}e{exponent}", &head[..1], &head[1..])
    };
    if candidate.parse::<f64>() == Ok(value) {
        head.to_owned()
    } else {
        digits
    }
}

/// Adds one to a string of decimal digits.
fn increment(digits: &str) -> String {
    let mut bytes = digits.as_bytes().to_vec();
    for byte in bytes.iter_mut().rev() {
        if *byte == b'9' {
            *byte = b'0';
        } else {
            *byte += 1;
            return String::from_utf8(bytes).unwrap_or_default();
        }
    }
    format!("1{}", String::from_utf8(bytes).unwrap_or_default())
}
