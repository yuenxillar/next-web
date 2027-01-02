/// Straight sRGB color with 8-bit configurable alpha.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Default for Color {
    fn default() -> Self {
        Self::TRANSPARENT
    }
}

impl Color {
    pub const BLACK: Self = Self::rgb(0, 0, 0);
    pub const WHITE: Self = Self::rgb(255, 255, 255);
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    pub fn is_transparent(&self) -> bool {
        self.a == 0
    }

    /// Normalized RGB components in `[0.0, 1.0]`.
    pub fn to_f32(&self) -> (f32, f32, f32) {
        (
            f32::from(self.r) / 255.0,
            f32::from(self.g) / 255.0,
            f32::from(self.b) / 255.0,
        )
    }

    /// Blend this color over an opaque background, returning an opaque color.
    pub fn blend_over(&self, background: Color) -> Color {
        if self.a == 255 {
            return *self;
        }
        if self.a == 0 {
            return background;
        }
        let alpha = f32::from(self.a) / 255.0;
        let mix = |fg: u8, bg: u8| -> u8 {
            (f32::from(fg) * alpha + f32::from(bg) * (1.0 - alpha)).round() as u8
        };
        Color::rgb(
            mix(self.r, background.r),
            mix(self.g, background.g),
            mix(self.b, background.b),
        )
    }

    /// Parse a CSS color: hex (`#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`),
    /// `rgb()/rgba()`, and common named colors.
    pub fn parse(input: &str) -> Option<Color> {
        let value = input.trim();
        if value.is_empty() {
            return None;
        }
        let lower = value.to_ascii_lowercase();

        if let Some(hex) = lower.strip_prefix('#') {
            return Self::parse_hex(hex);
        }
        if lower.starts_with("rgb(") || lower.starts_with("rgba(") {
            let open = lower.find('(')?;
            let close = lower.rfind(')')?;
            let inner = &lower[open + 1..close];
            let parts: Vec<&str> = inner
                .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
                .filter(|part| !part.is_empty())
                .collect();
            if parts.len() < 3 {
                return None;
            }
            let channel = |part: &str| -> Option<u8> {
                if let Some(percent) = part.strip_suffix('%') {
                    let value: f32 = percent.trim().parse().ok()?;
                    Some((value.clamp(0.0, 100.0) * 2.55).round() as u8)
                } else {
                    let value: f32 = part.trim().parse().ok()?;
                    Some(value.clamp(0.0, 255.0).round() as u8)
                }
            };
            let r = channel(parts[0])?;
            let g = channel(parts[1])?;
            let b = channel(parts[2])?;
            let a = match parts.get(3) {
                Some(part) => {
                    let value: f32 = part.trim().parse().ok()?;
                    if part.trim().ends_with('%') {
                        (value.clamp(0.0, 100.0) * 2.55).round() as u8
                    } else {
                        (value.clamp(0.0, 1.0) * 255.0).round() as u8
                    }
                }
                None => 255,
            };
            return Some(Color::rgba(r, g, b, a));
        }

        match lower.as_str() {
            "transparent" => Some(Color::TRANSPARENT),
            "black" => Some(Color::rgb(0, 0, 0)),
            "white" => Some(Color::rgb(255, 255, 255)),
            "red" => Some(Color::rgb(255, 0, 0)),
            "green" => Some(Color::rgb(0, 128, 0)),
            "blue" => Some(Color::rgb(0, 0, 255)),
            "yellow" => Some(Color::rgb(255, 255, 0)),
            "cyan" | "aqua" => Some(Color::rgb(0, 255, 255)),
            "magenta" | "fuchsia" => Some(Color::rgb(255, 0, 255)),
            "gray" | "grey" => Some(Color::rgb(128, 128, 128)),
            "silver" => Some(Color::rgb(192, 192, 192)),
            "maroon" => Some(Color::rgb(128, 0, 0)),
            "olive" => Some(Color::rgb(128, 128, 0)),
            "lime" => Some(Color::rgb(0, 255, 0)),
            "teal" => Some(Color::rgb(0, 128, 128)),
            "navy" => Some(Color::rgb(0, 0, 128)),
            "purple" => Some(Color::rgb(128, 0, 128)),
            "orange" => Some(Color::rgb(255, 165, 0)),
            "pink" => Some(Color::rgb(255, 192, 203)),
            "brown" => Some(Color::rgb(165, 42, 42)),
            "gold" => Some(Color::rgb(255, 215, 0)),
            "beige" => Some(Color::rgb(245, 245, 220)),
            "ivory" => Some(Color::rgb(255, 255, 240)),
            "tomato" => Some(Color::rgb(255, 99, 71)),
            "crimson" => Some(Color::rgb(220, 20, 60)),
            "indigo" => Some(Color::rgb(75, 0, 130)),
            "violet" => Some(Color::rgb(238, 130, 238)),
            "coral" => Some(Color::rgb(255, 127, 80)),
            "salmon" => Some(Color::rgb(250, 128, 114)),
            "khaki" => Some(Color::rgb(240, 230, 140)),
            "lightgray" | "lightgrey" => Some(Color::rgb(211, 211, 211)),
            "darkgray" | "darkgrey" => Some(Color::rgb(169, 169, 169)),
            "dimgray" | "dimgrey" => Some(Color::rgb(105, 105, 105)),
            "lightblue" => Some(Color::rgb(173, 216, 230)),
            "skyblue" => Some(Color::rgb(135, 206, 235)),
            "steelblue" => Some(Color::rgb(70, 130, 180)),
            "darkblue" => Some(Color::rgb(0, 0, 139)),
            "lightgreen" => Some(Color::rgb(144, 238, 144)),
            "darkgreen" => Some(Color::rgb(0, 100, 0)),
            "lightyellow" => Some(Color::rgb(255, 255, 224)),
            "wheat" => Some(Color::rgb(245, 222, 179)),
            "lavender" => Some(Color::rgb(230, 230, 250)),
            "whitesmoke" => Some(Color::rgb(245, 245, 245)),
            "aliceblue" => Some(Color::rgb(240, 248, 255)),
            "mintcream" => Some(Color::rgb(245, 255, 250)),
            "seashell" => Some(Color::rgb(255, 245, 238)),
            _ => None,
        }
    }

    fn parse_hex(hex: &str) -> Option<Color> {
        let digits: Vec<u8> = hex
            .chars()
            .map(|c| c.to_digit(16).map(|d| d as u8))
            .collect::<Option<Vec<_>>>()?;
        match digits.len() {
            3 => Some(Color::rgb(digits[0] * 17, digits[1] * 17, digits[2] * 17)),
            4 => Some(Color::rgba(
                digits[0] * 17,
                digits[1] * 17,
                digits[2] * 17,
                digits[3] * 17,
            )),
            6 => Some(Color::rgb(
                digits[0] * 16 + digits[1],
                digits[2] * 16 + digits[3],
                digits[4] * 16 + digits[5],
            )),
            8 => Some(Color::rgba(
                digits[0] * 16 + digits[1],
                digits[2] * 16 + digits[3],
                digits[4] * 16 + digits[5],
                digits[6] * 16 + digits[7],
            )),
            _ => None,
        }
    }
}
