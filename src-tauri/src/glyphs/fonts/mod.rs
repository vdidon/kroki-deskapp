//! Font faces as the webview's own text engine picks them.
//!
//! Each platform module reproduces the engine of its webview, from its
//! source code — not a generic CSS matcher:
//! - `windows`: Blink (WebView2) over Skia's DirectWrite font manager;
//! - `linux`: WebKitGTK over Skia's fontconfig font manager.
//!
//! Both expose the same `Resolver`: `family` resolves one family of the CSS
//! list (`None` = not installed, the engine moves to the next one), and
//! `fallback` the face for a character none of the list covers. A choice
//! carries the synthesis the engine applies (Skia fake bold / skew).
//!
//! Getting this wrong never shows a wrong label: `glyphs::vectorize` compares
//! what it builds with the webview's own `measureText` and drops mismatches.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use rustybuzz::ttf_parser;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(not(any(windows, target_os = "linux")))]
mod none;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::Resolver;
#[cfg(not(any(windows, target_os = "linux")))]
pub use none::Resolver;
#[cfg(windows)]
pub use windows::Resolver;

/// One variation axis value of a font instance.
#[derive(Debug, Clone, Copy)]
pub struct Axis {
    pub tag: [u8; 4],
    pub value: f32,
}

impl PartialEq for Axis {
    fn eq(&self, other: &Self) -> bool {
        self.tag == other.tag && self.value.to_bits() == other.value.to_bits()
    }
}
impl Eq for Axis {}
impl std::hash::Hash for Axis {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.tag.hash(state);
        self.value.to_bits().hash(state);
    }
}

/// One face of a font file, at one variation instance.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FaceId {
    pub path: PathBuf,
    pub index: u32,
    pub axes: Vec<Axis>,
}

/// A face chosen for some text, with the synthesis the engine applies to it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Choice {
    pub face: FaceId,
    /// Skia fake bold (`SkFont::setEmbolden`, or fontconfig's `embolden`).
    pub bold: bool,
    /// Synthetic slant, in thousandths: x' = x − skew·y (y down) — 250 for
    /// `setSkewX(-1/4)` (Blink, WebKit), 200 for fontconfig's oblique matrix.
    pub skew: u16,
}

/// The engines' synthetic italic (`setSkewX(-1/4)`).
pub const SKIA_SKEW: u16 = 250;

/// Bytes of a font file, read once and kept for the process lifetime: the
/// faces rustybuzz parses borrow them, and labels reuse a handful of fonts.
pub fn file_data(path: &Path) -> Option<&'static [u8]> {
    type Files = Mutex<HashMap<PathBuf, Option<&'static [u8]>>>;
    static FILES: OnceLock<Files> = OnceLock::new();
    let mut files = FILES.get_or_init(Default::default).lock().ok()?;
    *files.entry(path.to_path_buf()).or_insert_with(|| {
        std::fs::read(path)
            .ok()
            .map(|bytes| &*Box::leak(bytes.into_boxed_slice()))
    })
}

/// A shaping-ready face (variations applied), `None` if the file is unreadable.
pub fn load(face: &FaceId) -> Option<rustybuzz::Face<'static>> {
    let mut parsed = rustybuzz::Face::from_slice(file_data(&face.path)?, face.index)?;
    if !face.axes.is_empty() {
        let variations: Vec<rustybuzz::Variation> = face
            .axes
            .iter()
            .map(|a| rustybuzz::Variation {
                tag: ttf_parser::Tag::from_bytes(&a.tag),
                value: a.value,
            })
            .collect();
        parsed.set_variations(&variations);
    }
    Some(parsed)
}

/// Does the face map this character? (`cmap` only, like the engines'
/// `FontContainsCharacter`.)
pub fn covers(face: &ttf_parser::Face, ch: char) -> bool {
    face.glyph_index(ch).is_some_and(|g| g.0 != 0)
}

/// Emoji test used to leave color glyphs to Plotly.
pub mod blocks {
    /// Emoji presented in color by default: a color font, whose glyphs
    /// `vectorize-text` turns into the contour of their red channel — not
    /// reproducible from outlines. The supplementary planes' pictographs and
    /// the BMP characters with `Emoji_Presentation=Yes` (emoji-data.txt).
    pub fn color_emoji(ch: char) -> bool {
        let c = ch as u32;
        matches!(c,
            0x1F000..=0x1FAFF | 0xFE0F | 0x200D | 0x20E3
            | 0x231A | 0x231B | 0x23E9..=0x23EC | 0x23F0 | 0x23F3 | 0x25FD | 0x25FE
            | 0x2614 | 0x2615 | 0x2648..=0x2653 | 0x267F | 0x2693 | 0x26A1 | 0x26AA
            | 0x26AB | 0x26BD | 0x26BE | 0x26C4 | 0x26C5 | 0x26CE | 0x26D4 | 0x26EA
            | 0x26F2 | 0x26F3 | 0x26F5 | 0x26FA | 0x26FD | 0x2705 | 0x270A | 0x270B
            | 0x2728 | 0x274C | 0x274E | 0x2753..=0x2755 | 0x2757 | 0x2795..=0x2797
            | 0x27B0 | 0x27BF | 0x2B1B | 0x2B1C | 0x2B50 | 0x2B55)
    }
}

/// BCP 47 locale of the interface (the webview's default content locale).
pub fn ui_locale() -> String {
    sys_locale::get_locale().unwrap_or_else(|| "en-US".to_string())
}
