//! How a piece is redrawn: the looks and settings of the art library's own site.

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Look {
    /// As the artist made it: characters for text art, halftone dots for pictures.
    #[default]
    Original,
    Dots,
    Ascii,
    Dense,
    Numbers,
    Binary,
    Letters,
    Blocks,
    Squares,
    Lines,
    Dither,
}

impl Look {
    pub const ALL: [Look; 11] = [
        Look::Original,
        Look::Dots,
        Look::Ascii,
        Look::Dense,
        Look::Numbers,
        Look::Binary,
        Look::Letters,
        Look::Blocks,
        Look::Squares,
        Look::Lines,
        Look::Dither,
    ];

    /// Name for the user, a sample of it, and the name in files.
    pub fn names(self) -> (&'static str, &'static str, &'static str) {
        match self {
            Look::Original => ("Original", "", "original"),
            Look::Dots => ("Halftone dots", "\u{b7}\u{2022}\u{25cf}", "dots"),
            Look::Ascii => ("ASCII", "*#$@", "ascii"),
            Look::Dense => ("Dense ASCII", "%B@$", "dense"),
            Look::Numbers => ("Numbers", "6980", "numbers"),
            Look::Binary => ("Binary", "01", "binary"),
            Look::Letters => ("Letters", "AHMW", "letters"),
            Look::Blocks => ("Blocks", "\u{2591}\u{2592}\u{2593}", "blocks"),
            Look::Squares => ("Squares", "\u{b7}\u{25aa}\u{25a0}", "squares"),
            Look::Lines => ("Lines", "\u{2500}\u{2501}\u{2550}", "lines"),
            Look::Dither => ("Dither", "\u{259a}\u{259e}", "dither"),
        }
    }

    pub fn parse(s: &str) -> Option<Look> {
        Look::ALL.into_iter().find(|l| l.names().2 == s)
    }

    /// The characters it draws with, if it draws with characters.
    pub fn chars(self) -> Option<&'static str> {
        Some(match self {
            Look::Ascii => ".,-~:;=!*#$@",
            Look::Dense => ".'`^\",:;Il!i><~+_-?][}{1)(|/tfjrxnuvczXYUJCLQ0OZmwqpdbkhao*#MW&8%B@$",
            Look::Numbers => "1723456980",
            Look::Binary => "01",
            Look::Letters => "ilcoeaxkdbAHMW",
            Look::Blocks => "\u{2591}\u{2592}\u{2593}\u{2588}",
            Look::Lines => "\u{254c}\u{2500}\u{2501}\u{2550}",
            Look::Original | Look::Dots | Look::Squares | Look::Dither => return None,
        })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Style {
    pub look: Look,
    /// The user's own characters. They replace the look.
    pub chars: String,
    /// 0 to 100.
    pub contrast: u32,
    /// Largest dot and dots per cell, in the percentages of the original site. That site draws
    /// 131% by default, which is coarse on a whole monitor.
    pub dot_size: u32,
    pub density: u32,
    pub one_color: bool,
    /// Redraw text and line art too, not only shading.
    pub restyle_text: bool,
    /// Percent of the original speed.
    pub speed: u32,
}

impl Default for Style {
    fn default() -> Self {
        Style {
            look: Look::Original,
            chars: String::new(),
            contrast: 0,
            dot_size: 51,
            density: 200,
            one_color: false,
            restyle_text: false,
            speed: 100,
        }
    }
}

impl Style {
    /// Everything on one line: for the command line, the config file and names in the cache.
    /// The characters are in hex, so any of them can be part of a file name.
    pub fn key(&self) -> String {
        let chars: String = self.chars.bytes().map(|b| format!("{b:02x}")).collect();
        let flags = [self.one_color, self.restyle_text].map(u32::from);
        let numbers = [self.contrast, self.dot_size, self.density, flags[0], flags[1], self.speed];
        let numbers = numbers.map(|n| n.to_string()).join(".");
        format!("{}.{numbers}.{chars}", self.look.names().2)
    }

    pub fn parse(key: &str) -> Option<Style> {
        let f: Vec<&str> = key.split('.').collect();
        let [look, contrast, dot_size, density, one_color, restyle_text, speed, chars] = f[..] else { return None };
        let number = |s: &str, low: u32, high: u32| Some(s.parse::<u32>().ok()?.clamp(low, high));
        let bytes = (0..chars.len() / 2).map(|i| u8::from_str_radix(chars.get(i * 2..i * 2 + 2)?, 16).ok());
        Some(Style {
            look: Look::parse(look)?,
            chars: clean_chars(&String::from_utf8(bytes.collect::<Option<_>>()?).ok()?),
            contrast: number(contrast, 0, 100)?,
            dot_size: number(dot_size, 15, 140)?,
            density: number(density, 50, 300)?,
            one_color: one_color == "1",
            restyle_text: restyle_text == "1",
            speed: number(speed, 25, 400)?,
        })
    }
}

/// Up to 16 different characters that show something.
pub fn clean_chars(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().filter(|c| !c.is_whitespace() && !c.is_control()) {
        if !out.contains(c) && out.chars().count() < 16 {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_style_survives_a_round_trip() {
        for look in Look::ALL {
            let s = Style { look, chars: clean_chars(" .oO\u{2588}.o/"), contrast: 40, speed: 50, ..Style::default() };
            assert_eq!(s.chars, ".oO\u{2588}/");
            assert_eq!(Style::parse(&s.key()), Some(s.clone()));
            assert!(s.key().bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.'), "safe in a file name");
        }
    }

    #[test]
    fn damaged_styles_are_rejected_or_clamped() {
        for bad in ["", "dots", "nope.0.51.131.0.0.100.", "dots.x.51.131.0.0.100.", "dots.0.51.131.0.0.100.zz"] {
            assert_eq!(Style::parse(bad), None, "{bad}");
        }
        assert_eq!(Style::parse("dots.900.51.131.0.0.100.").unwrap().contrast, 100);
    }
}
