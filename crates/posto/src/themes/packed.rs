//! Turns the fonts packed in a stylesheet into ones that GPUI can load: not
//! compressed, and with names of their own, so none is mistaken for an installed
//! font or for that of another theme.

use base64::engine::general_purpose::STANDARD_NO_PAD;
use base64::Engine as _;
use posto_engine::theme::faces::{faces, Face};
use posto_engine::theme::{PackedFont, ThemeFile};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::collections::BTreeSet;
use ttf_parser::{name_id, PlatformId, Tag};

/// The most of a theme's fonts to keep, unpacked. Those of Chinese can be this
/// large.
const LARGEST: usize = 64 * 1024 * 1024;
/// How many of a family: a few weights, and slanted ones.
const MOST_OF_FAMILY: usize = 8;

/// Finds the fonts a theme uses that come with it. Says so in the theme, and
/// returns the fonts themselves.
pub fn unpack(css: &str, theme: &mut ThemeFile) -> Vec<Vec<u8>> {
    let looks = [&theme.light_look, &theme.dark_look].into_iter();
    let used: BTreeSet<String> = looks
        .flat_map(|look| look.parts())
        .flat_map(|(_, style)| style.font.iter().map(|name| name.to_lowercase()))
        .collect();
    if used.is_empty() {
        return Vec::new();
    }
    let all = faces(css);
    let mut room = LARGEST;
    let mut fonts = Vec::new();
    for name in used {
        let of_family = all
            .iter()
            .filter(|face| face.family.to_lowercase() == name)
            .collect();
        let mut unpacked = Vec::new();
        for face in most_useful(of_family) {
            // A decoder that gives up on a broken font shouldn't take the app along.
            let font = std::panic::catch_unwind(|| decode(face.data))
                .ok()
                .flatten();
            if let Some(font) = font.filter(|font| font.len() <= room) {
                room -= font.len();
                unpacked.push((face, font));
            }
        }
        let mut hash = Sha256::new();
        for (_, font) in &unpacked {
            hash.update(font);
        }
        let hash = format!("{:x}", hash.finalize());
        let family = format!("Posto {} {}", plain(&name), &hash[..12]);
        let named = unpacked
            .iter()
            .enumerate()
            .filter_map(|(index, (face, font))| {
                let weight = usable_weight(font, face)?;
                rename(font, &family, index, weight, face.italic)
            });
        let before = fonts.len();
        fonts.extend(named);
        if fonts.len() > before {
            theme.fonts.push(PackedFont { name, family });
        }
    }
    fonts
}

/// Of each weight and slant the last one counts. Normal and bold text matter
/// most.
fn most_useful<'a, 'b>(all: Vec<&'a Face<'b>>) -> Vec<&'a Face<'b>> {
    let mut faces: Vec<&Face> = Vec::new();
    for face in all.into_iter().rev() {
        let same = |other: &&Face| (other.weight, other.italic) == (face.weight, face.italic);
        if !faces.iter().any(same) {
            faces.push(face);
        }
    }
    let far = |face: &Face, weight: f32| {
        let (from, to) = face.weight;
        (from - weight).max(weight - to).max(0.) as u32
    };
    let mut useful: Vec<&Face> = Vec::new();
    for (weight, italic) in [(400., false), (700., false), (400., true), (700., true)] {
        let slanted = faces.iter().filter(|face| face.italic == italic);
        let nearest = slanted.min_by_key(|face| far(face, weight));
        useful.extend(nearest.filter(|face| !useful.contains(face)));
    }
    let rest: Vec<_> = faces.iter().filter(|face| !useful.contains(face)).collect();
    useful.extend(rest);
    useful.truncate(MOST_OF_FAMILY);
    useful
}

fn decode(data: &str) -> Option<Vec<u8>> {
    let clean: String = data
        .chars()
        .filter(|letter| !letter.is_ascii_whitespace() && *letter != '=')
        .collect();
    let bytes = STANDARD_NO_PAD.decode(clean).ok()?;
    match bytes.get(..4)? {
        b"wOF2" => wuff::decompress_woff2(&bytes).ok(),
        b"wOFF" if unpacked_size(&bytes)? <= LARGEST => wuff::decompress_woff1(&bytes).ok(),
        b"wOFF" => None,
        _ => Some(bytes),
    }
}

/// What the tables of a WOFF come to. The decoder makes room for whatever they say.
fn unpacked_size(font: &[u8]) -> Option<usize> {
    let count = u16::from_be_bytes(font.get(12..14)?.try_into().ok()?);
    (0..usize::from(count)).try_fold(0_usize, |sum, index| {
        let size = font.get(44 + index * 20 + 12..)?.get(..4)?;
        sum.checked_add(u32::from_be_bytes(size.try_into().ok()?) as usize)
    })
}

/// The weight a font has, or nothing if text can't be written in it: GPUI wants
/// it to have an m.
fn usable_weight(font: &[u8], face: &Face) -> Option<u16> {
    let parsed = ttf_parser::Face::parse(font, 0).ok()?;
    parsed.glyph_index('m')?;
    // One that can have any weight is left with that it has by itself.
    let mut axes = parsed.variation_axes().into_iter();
    let axis = axes.find(|axis| axis.tag == Tag::from_bytes(b"wght"));
    let weight = axis.map_or(face.weight.0, |axis| axis.def_value);
    Some(weight.clamp(1., 1000.) as u16)
}

/// Letters, digits and spaces, which any system takes in a font's name.
fn plain(name: &str) -> String {
    let known = |letter: &char| letter.is_ascii_alphanumeric() || *letter == ' ';
    name.chars().filter(known).take(24).collect()
}

/// What makes a font able to change its shape. Without them it's as it is by
/// itself, which is all that GPUI can show.
const VARIATIONS: [&[u8; 4]; 8] = [
    b"fvar", b"gvar", b"avar", b"cvar", b"HVAR", b"VVAR", b"MVAR", b"STAT",
];

/// The same font by another name, and with the weight and slant a stylesheet
/// says it has.
fn rename(font: &[u8], family: &str, index: usize, weight: u16, italic: bool) -> Option<Vec<u8>> {
    let kind = font.get(..4)?;
    if ![b"\0\x01\0\0", b"true", b"OTTO"].contains(&kind.try_into().ok()?) {
        return None;
    }
    let read = |at: usize| Some(u32::from_be_bytes(font.get(at..at + 4)?.try_into().ok()?));
    let count = u16::from_be_bytes(font.get(4..6)?.try_into().ok()?);
    let mut tables: Vec<([u8; 4], Cow<[u8]>)> = Vec::new();
    // They're to lie beside each other. A font could name the same place many times
    // over, and come to far more than it is.
    let mut room = font.len();
    for entry in (0..usize::from(count)).map(|index| 12 + index * 16) {
        let tag: [u8; 4] = font.get(entry..entry + 4)?.try_into().ok()?;
        let start = read(entry + 8)? as usize;
        let data = font.get(start..start.checked_add(read(entry + 12)? as usize)?)?;
        room = room.checked_sub(data.len())?;
        if !VARIATIONS.contains(&&tag) && &tag != b"name" {
            tables.push((tag, data.into()));
        }
    }
    let bold = weight >= 600;
    for (tag, table) in &mut tables {
        match &*tag {
            b"OS/2" if table.len() >= 64 => {
                let table = table.to_mut();
                table[4..6].copy_from_slice(&weight.to_be_bytes());
                // An older way to say the same, which macOS may prefer.
                table[32..42].fill(0);
                // Slanted, bold and regular, and nothing of what else it says.
                let style = match (bold, italic) {
                    (false, false) => 1 << 6,
                    _ => u16::from(italic) | u16::from(bold) << 5,
                };
                let was = u16::from_be_bytes([table[62], table[63]]);
                let style = was & !(1 | 1 << 5 | 1 << 6 | 1 << 8 | 1 << 9) | style;
                table[62..64].copy_from_slice(&style.to_be_bytes());
            }
            b"head" if table.len() >= 54 => {
                let table = table.to_mut();
                // Worked out below.
                table[8..12].fill(0);
                table[45] = table[45] & !3 | u8::from(bold) | u8::from(italic) << 1;
            }
            _ => {}
        }
    }
    let names = names(font, family, index, weight, italic);
    tables.push((*b"name", names.into()));
    tables.sort_by_key(|(tag, _)| *tag);
    Some(assemble(kind, &tables))
}

fn names(font: &[u8], family: &str, index: usize, weight: u16, italic: bool) -> Vec<u8> {
    let style = format!("W{weight}{}", if italic { " Italic" } else { "" });
    let post_script = format!("{family}-{index}-{style}").replace(' ', "");
    let mut names = vec![
        (name_id::FAMILY, utf16(family)),
        (name_id::SUBFAMILY, utf16(&style)),
        (name_id::FULL_NAME, utf16(&format!("{family} {style}"))),
        (name_id::POST_SCRIPT_NAME, utf16(&post_script)),
    ];
    // Whose it is stays with it.
    let kept = [
        name_id::COPYRIGHT_NOTICE,
        name_id::TRADEMARK,
        name_id::LICENSE,
        name_id::LICENSE_URL,
    ];
    if let Ok(parsed) = ttf_parser::Face::parse(font, 0) {
        for name in parsed.names() {
            let is_kept = kept.contains(&name.name_id)
                && (name.platform_id, name.encoding_id) == (PlatformId::Windows, 1);
            if is_kept && !names.iter().any(|(id, _)| *id == name.name_id) {
                names.push((name.name_id, name.name.to_vec()));
            }
        }
    }
    names.retain(|(_, text)| text.len() < 0x4000);
    names.sort_by_key(|(id, _)| *id);
    let start = 6 + names.len() * 12;
    let mut table = Vec::new();
    for number in [0, names.len(), start] {
        table.extend((number as u16).to_be_bytes());
    }
    let mut place = 0;
    for (id, text) in &names {
        // For Windows, in Unicode and English.
        for number in [3, 1, 0x409, *id, text.len() as u16, place] {
            table.extend(number.to_be_bytes());
        }
        place += text.len() as u16;
    }
    table.extend(names.into_iter().flat_map(|(_, text)| text));
    table
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_be_bytes).collect()
}

fn assemble(kind: &[u8], tables: &[([u8; 4], Cow<[u8]>)]) -> Vec<u8> {
    let count = tables.len() as u16;
    let power = count.max(1).ilog2() as u16;
    let range = 16 << power;
    let mut font = kind.to_vec();
    for number in [count, range, power, count * 16 - range] {
        font.extend(number.to_be_bytes());
    }
    let mut place = 12 + tables.len() * 16;
    for (tag, table) in tables {
        font.extend(tag);
        font.extend(checksum(table).to_be_bytes());
        font.extend((place as u32).to_be_bytes());
        font.extend((table.len() as u32).to_be_bytes());
        place += table.len().next_multiple_of(4);
    }
    let mut head = None;
    for (tag, table) in tables {
        if tag == b"head" && table.len() >= 12 {
            head = Some(font.len());
        }
        font.extend(&**table);
        font.resize(font.len().next_multiple_of(4), 0);
    }
    if let Some(head) = head {
        let adjustment = 0xb1b0_afba_u32.wrapping_sub(checksum(&font));
        font[head + 8..head + 12].copy_from_slice(&adjustment.to_be_bytes());
    }
    font
}

fn checksum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0, |sum: u32, chunk| {
        let mut bytes = [0; 4];
        bytes[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(bytes))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use posto_engine::theme::reader::{read_theme, sides};

    /// Fonts made for this, with an a and an m that are boxes.
    const WOFF: &[u8] = include_bytes!("fixtures/boxes.woff");
    const WOFF2: &[u8] = include_bytes!("fixtures/boxes.woff2");

    fn rule(family: &str, about: &str, font: &[u8]) -> String {
        let data = base64::engine::general_purpose::STANDARD.encode(font);
        format!("@font-face {{ font-family: '{family}'; {about}; src: url(data:;base64,{data}) }}")
    }

    fn unpacked(css: &str) -> (ThemeFile, Vec<Vec<u8>>) {
        let css = format!("{css} body {{ --accent-h: 1; --font-text-theme: 'Böxes' }}");
        let mut theme = read_theme(&css, sides(&css).unwrap(), "a/b", "B", "A");
        let fonts = unpack(&css, &mut theme);
        (theme, fonts)
    }

    #[test]
    fn unpacks_the_fonts_a_theme_uses() {
        let css = [
            rule("Böxes", "font-weight: 400", WOFF2),
            rule("böxes", "font-weight: 700; font-style: italic", WOFF),
            rule("Unused", "font-weight: 400", WOFF),
        ];
        let (theme, fonts) = unpacked(&css.concat());
        let [packed] = &theme.fonts[..] else {
            panic!("{:?}", theme.fonts);
        };
        assert_eq!(packed.name, "böxes");
        assert!(
            packed.family.starts_with("Posto bxes "),
            "{}",
            packed.family
        );
        let faces: Vec<_> = fonts
            .iter()
            .map(|font| {
                assert_eq!(checksum(font), 0xb1b0_afba);
                let face = ttf_parser::Face::parse(font, 0).unwrap();
                let name = |id| {
                    let mut names = face.names().into_iter();
                    names.find(|name| name.name_id == id)?.to_string()
                };
                assert_eq!(name(name_id::FAMILY).unwrap(), packed.family);
                let copyright = name(name_id::COPYRIGHT_NOTICE).unwrap();
                assert_eq!(copyright, "Made for Posto's tests");
                assert!(face.glyph_index('m').is_some());
                (face.weight().to_number(), face.is_italic(), face.is_bold())
            })
            .collect();
        assert_eq!(faces, [(400, false, false), (700, true, true)]);
    }

    #[test]
    fn leaves_out_broken_fonts() {
        let mut cut = WOFF2.to_vec();
        cut.truncate(WOFF2.len() / 2);
        for font in [
            &cut[..],
            b"wOF2",
            b"",
            b"\0\x01\0\0\xff\xff",
            b"OTTOxxxxxxxxxxxx",
        ] {
            let (theme, fonts) = unpacked(&rule("Böxes", "a: b", font));
            assert!(theme.fonts.is_empty() && fonts.is_empty());
        }
        // One table that's named many times over.
        let font = decode(&STANDARD_NO_PAD.encode(WOFF)).unwrap();
        let mut many = font[..4].to_vec();
        many.extend(2000_u16.to_be_bytes());
        many.extend([0; 6]);
        for _ in 0..2000 {
            many.extend(&font[12..28]);
        }
        many.resize(many.len() + font.len(), 0);
        assert_eq!(rename(&many, "New", 0, 400, false), None);
        // One that says it's huge.
        let mut huge = WOFF.to_vec();
        huge[56..60].fill(0xff);
        assert_eq!(decode(&STANDARD_NO_PAD.encode(huge)), None);
        // Whatever is wrong with it, nothing else is.
        let face = Face {
            family: String::new(),
            weight: (400., 400.),
            italic: false,
            data: "",
        };
        for at in 0..WOFF2.len() {
            let mut font = WOFF2.to_vec();
            font[at] ^= 0x55;
            let font = decode(&STANDARD_NO_PAD.encode(font));
            if let Some(font) = font.filter(|font| usable_weight(font, &face).is_some()) {
                let renamed = rename(&font, "New", 0, 400, false);
                assert!(renamed.is_none_or(|font| ttf_parser::Face::parse(&font, 0).is_ok()));
            }
        }
    }

    #[test]
    fn keeps_the_most_useful_weights() {
        let face = |weight: f32, italic| Face {
            family: String::new(),
            weight: (weight, weight),
            italic,
            data: "",
        };
        let all: Vec<Face> = (1..=9)
            .flat_map(|weight| [false, true].map(|italic| face(weight as f32 * 100., italic)))
            .collect();
        let useful = most_useful(all.iter().collect());
        assert_eq!(useful.len(), MOST_OF_FAMILY);
        let first: Vec<_> = useful[..4]
            .iter()
            .map(|face| (face.weight.0, face.italic))
            .collect();
        let expected = [(400., false), (700., false), (400., true), (700., true)];
        assert_eq!(first, expected);
    }
}
