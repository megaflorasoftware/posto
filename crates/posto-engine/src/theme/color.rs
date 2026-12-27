use std::fmt;

/// An sRGB color. Written as CSS writes it in hex: `#1c7ed6` or `#1c7ed624`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
    pub alpha: u8,
}

impl Color {
    pub const BLACK: Self = Self::rgba(0x000000ff);
    pub const WHITE: Self = Self::rgba(0xffffffff);

    /// From `0xRRGGBBAA`.
    pub const fn rgba(hex: u32) -> Self {
        let [red, green, blue, alpha] = hex.to_be_bytes();
        Self {
            red,
            green,
            blue,
            alpha,
        }
    }

    /// Reads `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
    pub fn parse(text: &str) -> Option<Self> {
        let hex = text.trim().strip_prefix('#')?;
        if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        let long = match hex.len() {
            3 | 4 => hex.chars().flat_map(|digit| [digit, digit]).collect(),
            6 | 8 => hex.to_string(),
            _ => return None,
        };
        let value = u32::from_str_radix(&long, 16).ok()?;
        Some(Self::rgba(match long.len() {
            6 => value << 8 | 0xff,
            _ => value,
        }))
    }

    pub fn is_solid(self) -> bool {
        self.alpha == 0xff
    }

    /// The same color with `strength`, from 0 to 1, of the opacity it has.
    pub fn faded(self, strength: f32) -> Self {
        let alpha = f32::from(self.alpha) * strength.clamp(0., 1.);
        Self {
            alpha: alpha.round() as u8,
            ..self
        }
    }

    /// What it looks like on a solid color.
    pub fn over(self, below: Self) -> Self {
        let strength = f32::from(self.alpha) / 255.;
        let mix = |above: u8, below: u8| {
            let mixed = f32::from(above) * strength + f32::from(below) * (1. - strength);
            mixed.round() as u8
        };
        Self {
            red: mix(self.red, below.red),
            green: mix(self.green, below.green),
            blue: mix(self.blue, below.blue),
            alpha: 0xff,
        }
    }

    /// WCAG's contrast ratio between two solid colors, from 1 to 21.
    pub fn contrast(self, other: Self) -> f32 {
        let (one, two) = (self.luminance(), other.luminance());
        (one.max(two) + 0.05) / (one.min(two) + 0.05)
    }

    fn luminance(self) -> f32 {
        let linear = |channel: u8| {
            let value = f32::from(channel) / 255.;
            if value <= 0.04045 {
                value / 12.92
            } else {
                ((value + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(self.red) + 0.7152 * linear(self.green) + 0.0722 * linear(self.blue)
    }
}

impl fmt::Display for Color {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let Self {
            red, green, blue, ..
        } = self;
        write!(formatter, "#{red:02x}{green:02x}{blue:02x}")?;
        match self.is_solid() {
            true => Ok(()),
            false => write!(formatter, "{:02x}", self.alpha),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_hex() {
        for (text, written) in [
            ("#1c7ed6", Some("#1c7ed6")),
            ("#1C7ED624", Some("#1c7ed624")),
            ("#fff", Some("#ffffff")),
            ("#0008", Some("#00000088")),
            ("#12345", None),
            ("#ggg", None),
            ("#ééé", None),
            ("red", None),
        ] {
            let color = Color::parse(text).map(|color| color.to_string());
            assert_eq!(color.as_deref(), written, "{text}");
        }
    }

    #[test]
    fn mixes_and_compares() {
        let half = Color::BLACK.faded(0.5);
        assert_eq!(half.to_string(), "#00000080");
        assert_eq!(half.over(Color::WHITE).to_string(), "#7f7f7f");
        assert!((Color::BLACK.contrast(Color::WHITE) - 21.).abs() < 0.01);
        assert_eq!(Color::WHITE.contrast(Color::WHITE), 1.);
    }
}
