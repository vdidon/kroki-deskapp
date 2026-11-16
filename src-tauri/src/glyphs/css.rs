//! The canvas `font` value, as the webview serializes it after
//! `vectorize-text` set it (`[style] [variant] [weight] <size>px <families>`).

/// Slant requested by `font-style`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slant {
    Normal,
    Italic,
    Oblique,
}

/// One family of the CSS list: a name, or a generic keyword.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Family {
    Named(String),
    Generic(Generic),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Generic {
    Serif,
    SansSerif,
    Monospace,
    Cursive,
    Fantasy,
    SystemUi,
    Math,
    Emoji,
}

/// A parsed canvas font.
#[derive(Debug, Clone, PartialEq)]
pub struct CssFont {
    pub slant: Slant,
    pub small_caps: bool,
    /// CSS weight, 1..=1000.
    pub weight: u16,
    /// CSS `font-stretch` in percent (100 = normal).
    pub stretch: u16,
    /// Pixels.
    pub size: f32,
    pub families: Vec<Family>,
}

fn stretch_keyword(t: &str) -> Option<u16> {
    Some(match t {
        "ultra-condensed" => 50,
        "extra-condensed" => 62,
        "condensed" => 75,
        "semi-condensed" => 87,
        "semi-expanded" => 112,
        "expanded" => 125,
        "extra-expanded" => 150,
        "ultra-expanded" => 200,
        _ => return None,
    })
}

/// Splits the family list on commas outside quotes, unquotes, and recognizes
/// generic keywords (unquoted only, case-insensitive — CSS rules).
pub fn parse_families(list: &str) -> Vec<Family> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut quoted = false;
    let push = |cur: &mut String, quoted: &mut bool, out: &mut Vec<Family>| {
        let name = if *quoted {
            cur.clone()
        } else {
            cur.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        if !name.is_empty() {
            let generic = if *quoted {
                None
            } else {
                match name.to_ascii_lowercase().as_str() {
                    "serif" => Some(Generic::Serif),
                    "sans-serif" => Some(Generic::SansSerif),
                    "monospace" => Some(Generic::Monospace),
                    "cursive" => Some(Generic::Cursive),
                    "fantasy" => Some(Generic::Fantasy),
                    "system-ui" => Some(Generic::SystemUi),
                    "math" => Some(Generic::Math),
                    "emoji" => Some(Generic::Emoji),
                    _ => None,
                }
            };
            out.push(match generic {
                Some(g) => Family::Generic(g),
                None => Family::Named(name),
            });
        }
        cur.clear();
        *quoted = false;
    };
    for c in list.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => cur.push(c),
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                quoted = true;
            }
            None if c == ',' => push(&mut cur, &mut quoted, &mut out),
            None => cur.push(c),
        }
    }
    push(&mut cur, &mut quoted, &mut out);
    out
}

/// Parses `[style] [variant] [weight] [stretch] <size>px[/lh] <families>`.
pub fn parse_font(s: &str) -> Option<CssFont> {
    let mut font = CssFont {
        slant: Slant::Normal,
        small_caps: false,
        weight: 400,
        stretch: 100,
        size: 0.0,
        families: Vec::new(),
    };
    let mut rest = s.trim_start();
    loop {
        let end = rest.find(char::is_whitespace)?;
        let tok = &rest[..end];
        let lower = tok.to_ascii_lowercase();
        if let Some(px) = lower.strip_suffix("px").or_else(|| {
            lower
                .split_once('/')
                .and_then(|(a, _)| a.strip_suffix("px"))
        }) {
            if let Ok(v) = px.parse::<f32>() {
                font.size = v;
                rest = rest[end..].trim_start();
                break;
            }
        }
        match lower.as_str() {
            "normal" => {}
            "italic" => font.slant = Slant::Italic,
            "oblique" => font.slant = Slant::Oblique,
            "small-caps" => font.small_caps = true,
            "bold" => font.weight = 700,
            // Relative to the inherited 400 of the canvas.
            "bolder" => font.weight = 700,
            "lighter" => font.weight = 100,
            t => {
                if let Some(st) = stretch_keyword(t) {
                    font.stretch = st;
                } else if let Ok(w) = t.parse::<f32>() {
                    if !(1.0..=1000.0).contains(&w) {
                        return None;
                    }
                    font.weight = w.round() as u16;
                } else {
                    return None; // unknown token: not a font we understand
                }
            }
        }
        rest = rest[end..].trim_start();
    }
    font.families = parse_families(rest);
    (font.size > 0.0 && !font.families.is_empty()).then_some(font)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn police_du_canvas() {
        let f = parse_font(r#"italic bold 48px "Open Sans", verdana, arial, sans-serif"#).unwrap();
        assert_eq!(f.slant, Slant::Italic);
        assert_eq!(f.weight, 700);
        assert_eq!(f.size, 48.0);
        assert_eq!(
            f.families,
            vec![
                Family::Named("Open Sans".into()),
                Family::Named("verdana".into()),
                Family::Named("arial".into()),
                Family::Generic(Generic::SansSerif),
            ]
        );
        let f = parse_font("small-caps 600 64px Bahnschrift").unwrap();
        assert!(f.small_caps);
        assert_eq!(f.weight, 600);
        // A quoted generic keyword is a family name.
        assert_eq!(
            parse_families(r#""serif", Times  New Roman"#),
            vec![
                Family::Named("serif".into()),
                Family::Named("Times New Roman".into())
            ]
        );
        assert!(parse_font("64px").is_none());
    }
}
