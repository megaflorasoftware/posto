//! `encodeURIComponent` and `decodeURIComponent`.

/// Escapes everything but ASCII letters, digits and `-_.!~*'()`, byte by
/// byte in UTF-8 with uppercase hex. JavaScript throws on lone surrogates,
/// which a Rust string can't hold, so this never fails.
pub fn encode_component(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Undoes every `%XX` escape. Returns `None` wherever JavaScript throws a
/// `URIError`: a `%` without two hex digits after it, a lead byte that
/// can't start UTF-8, a missing continuation byte, or a sequence that
/// isn't valid UTF-8 (overlong forms, surrogates, past U+10FFFF).
pub fn decode_component(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut literal_start = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            i += 1;
            continue;
        }
        out.push_str(&text[literal_start..i]);
        let lead = hex_byte(bytes, i)?;
        i += 3;
        let len = match lead {
            0x00..=0x7F => 1,
            0xC0..=0xDF => 2,
            0xE0..=0xEF => 3,
            0xF0..=0xF7 => 4,
            // A continuation byte or 0xF8 and up can't start a sequence.
            _ => return None,
        };
        let mut sequence = vec![lead];
        for _ in 1..len {
            // Each continuation byte has to be escaped too; a literal
            // character in the middle of a sequence is an error.
            if bytes.get(i) != Some(&b'%') {
                return None;
            }
            let byte = hex_byte(bytes, i)?;
            if byte & 0xC0 != 0x80 {
                return None;
            }
            sequence.push(byte);
            i += 3;
        }
        out.push_str(std::str::from_utf8(&sequence).ok()?);
        literal_start = i;
    }
    out.push_str(&text[literal_start..]);
    Some(out)
}

/// The byte a `%XX` escape starting at `at` stands for.
fn hex_byte(bytes: &[u8], at: usize) -> Option<u8> {
    let high = hex_digit(*bytes.get(at + 1)?)?;
    let low = hex_digit(*bytes.get(at + 2)?)?;
    Some(high << 4 | low)
}

fn hex_digit(byte: u8) -> Option<u8> {
    (byte as char).to_digit(16).map(|digit| digit as u8)
}
