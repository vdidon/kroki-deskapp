//! Blink (WebView2) font selection over Skia's DirectWrite font manager.
//!
//! Sources reproduced (Chromium / Skia `main`, read 2026-11-16):
//! - family: `FontCache::CreateFontPlatformData` (`font_cache_skia_win.cc`) →
//!   `SkFontMgr_DirectWrite::onMatchFamilyStyle` → `FindFamilyName` then
//!   `FirstMatchingFontWithoutSimulations` (Chromium defines
//!   `SK_WIN_FONTMGR_NO_SIMULATIONS`: DirectWrite simulations are stripped,
//!   Blink synthesizes with Skia instead); a family not found is retried
//!   without a weight or stretch suffix (`Segoe UI Semibold` → `Segoe UI` 600);
//! - synthesis: bold when the CSS weight is ≥ 600 and the face is not
//!   (`isBold`: weight ≥ 600), italic when `font-style: italic` and the face is
//!   upright (`oblique` is not synthesized on Windows);
//! - generic families: Chrome's Windows defaults (`locale_settings_win.grd`);
//! - fallback (`PlatformFallbackFontForCharacter`): the first family at normal
//!   style, then the hardcoded per-block / per-script list
//!   (`font_fallback_win.cc`, with its pan-Unicode lists), then DirectWrite's
//!   `IDWriteFontFallback::MapCharacters`.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use unicode_script::{Script, UnicodeScript};
use windows::core::{implement, Interface, OutRef, BOOL, PCWSTR};
use windows::Win32::Graphics::DirectWrite::*;

use super::{Axis, Choice, FaceId, SKIA_SKEW};
use crate::glyphs::css::{CssFont, Family, Generic, Slant};

/// Style part of a request (Blink `FontDescription` → `SkFontStyle`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Query {
    weight: u16,
    slant: Slant,
    stretch: u16,
}

impl Query {
    fn of(font: &CssFont) -> Self {
        Query {
            weight: font.weight,
            slant: font.slant,
            stretch: font.stretch,
        }
    }
}

pub struct Resolver {
    factory: IDWriteFactory2,
    collection: IDWriteFontCollection,
    fallback: IDWriteFontFallback,
    locale: String,
    families: HashMap<(String, Query), Option<Choice>>,
    present: HashMap<String, bool>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn dw_style(slant: Slant) -> DWRITE_FONT_STYLE {
    match slant {
        Slant::Normal => DWRITE_FONT_STYLE_NORMAL,
        Slant::Italic => DWRITE_FONT_STYLE_ITALIC,
        Slant::Oblique => DWRITE_FONT_STYLE_OBLIQUE,
    }
}

/// CSS stretch percentage → `SkFontStyle::Width` (1..9) = DirectWrite stretch.
fn dw_stretch(percent: u16) -> DWRITE_FONT_STRETCH {
    let w = match percent {
        0..=56 => 1,
        57..=68 => 2,
        69..=81 => 3,
        82..=93 => 4,
        94..=106 => 5,
        107..=118 => 6,
        119..=137 => 7,
        138..=175 => 8,
        _ => 9,
    };
    DWRITE_FONT_STRETCH(w)
}

/// Chrome's default generic families on Windows (Latin script). Monospace is
/// the `IDS_FIXED_FONT_FAMILY_ALT_WIN` value, Consolas: the one WebView2
/// measures (0.55 em advances), not `IDS_FIXED_FONT_FAMILY` (Courier New).
fn generic_family(g: Generic) -> &'static str {
    match g {
        Generic::Serif => "Times New Roman",
        Generic::SansSerif => "Arial",
        Generic::Monospace => "Consolas",
        Generic::Cursive => "Comic Sans MS",
        Generic::Fantasy => "Impact",
        Generic::Math => "Cambria Math",
        Generic::SystemUi => "Segoe UI",
        Generic::Emoji => "Segoe UI Emoji",
    }
}

/// `TypefacesHasWeightSuffix` / `TypefacesHasStretchSuffix`.
fn strip_suffix(name: &str) -> Option<(&str, Option<u16>, Option<u16>)> {
    const WEIGHTS: &[(&str, u16)] = &[
        (" thin", 100),
        (" extralight", 200),
        (" ultralight", 200),
        (" light", 300),
        (" regular", 400),
        (" medium", 500),
        (" demibold", 600),
        (" semibold", 600),
        (" extrabold", 800),
        (" ultrabold", 800),
        (" black", 900),
        (" heavy", 900),
    ];
    const STRETCHES: &[(&str, u16)] = &[
        (" ultracondensed", 50),
        (" extracondensed", 62),
        (" condensed", 75),
        (" narrow", 75),
        (" semicondensed", 87),
        (" semiexpanded", 112),
        (" expanded", 125),
        (" extraexpanded", 150),
        (" ultraexpanded", 200),
    ];
    let lower = name.to_ascii_lowercase();
    for (suffix, w) in WEIGHTS {
        if lower.ends_with(suffix) {
            return Some((&name[..name.len() - suffix.len()], Some(*w), None));
        }
    }
    for (suffix, s) in STRETCHES {
        if lower.ends_with(suffix) {
            return Some((&name[..name.len() - suffix.len()], None, Some(*s)));
        }
    }
    None
}

/// Unicode blocks with a dedicated fallback font in Blink
/// (`GetFontBasedOnUnicodeBlock`, `font_fallback_win.cc`).
mod blocks {
    /// Blocks Blink sends to its symbol font (`Segoe UI Symbol`).
    pub fn symbol_block(ch: char) -> bool {
        matches!(ch as u32,
            0x1F0A0..=0x1F0FF // Playing Cards
            | 0x2600..=0x26FF // Miscellaneous Symbols
            | 0x2B00..=0x2BFF // Miscellaneous Symbols and Arrows
            | 0x1F300..=0x1F5FF // Miscellaneous Symbols and Pictographs
            | 0x1F680..=0x1F6FF // Transport and Map Symbols
            | 0x1F700..=0x1F77F // Alchemical Symbols
            | 0x2700..=0x27BF // Dingbats
            | 0x10330..=0x1034F) // Gothic
    }

    /// Blocks Blink sends to its text-presentation emoji font.
    pub fn mono_emoji_block(ch: char) -> bool {
        matches!(ch as u32, 0x1F600..=0x1F64F | 0x1F100..=0x1F1FF)
    }

    /// Blocks Blink sends to its math font (`Cambria Math`).
    pub fn math_block(ch: char) -> bool {
        matches!(ch as u32,
            0x2190..=0x21FF // Arrows
            | 0x2200..=0x22FF // Mathematical Operators
            | 0x2300..=0x23FF // Miscellaneous Technical
            | 0x25A0..=0x25FF // Geometric Shapes
            | 0x27C0..=0x27EF // Miscellaneous Mathematical Symbols-A
            | 0x27F0..=0x27FF // Supplemental Arrows-A
            | 0x2900..=0x297F // Supplemental Arrows-B
            | 0x2980..=0x29FF // Miscellaneous Mathematical Symbols-B
            | 0x2A00..=0x2AFF // Supplemental Mathematical Operators
            | 0x1D400..=0x1D7FF // Mathematical Alphanumeric Symbols
            | 0x1EE00..=0x1EEFF // Arabic Mathematical Alphabetic Symbols
            | 0x1F780..=0x1F7FF) // Geometric Shapes Extended
    }
}

/// Per-script fallback families (`InitializeScriptFontMap`).
fn script_fonts(script: Script) -> &'static [&'static str] {
    use Script::*;
    match script {
        Arabic => &["Tahoma", "Segoe UI"],
        Armenian => &["Segoe UI", "Sylfaen"],
        Bengali => &["Nirmala UI", "Vrinda"],
        Brahmi
        | Carian
        | Cuneiform
        | Cypriot
        | Egyptian_Hieroglyphs
        | Imperial_Aramaic
        | Inscriptional_Pahlavi
        | Inscriptional_Parthian
        | Kharoshthi
        | Lycian
        | Lydian
        | Old_Persian
        | Old_South_Arabian
        | Shavian => &["Segoe UI Historic"],
        Braille | Coptic | Deseret => &["Segoe UI Symbol"],
        Buginese => &["Leelawadee UI"],
        Canadian_Aboriginal => &["Gadugi", "Euphemia"],
        Cherokee => &["Gadugi", "Plantagenet"],
        Cyrillic | Greek | Latin => &["Times New Roman"],
        Devanagari => &["Nirmala UI", "Mangal"],
        Ethiopic => &[
            "Nyala",
            "Abyssinica SIL",
            "Ethiopia Jiret",
            "Visual Geez Unicode",
            "GF Zemen Unicode",
            "Ebrima",
        ],
        Georgian => &["Sylfaen", "Segoe UI"],
        Glagolitic | Gothic | Meroitic_Cursive | Ogham | Old_Italic | Old_Turkic | Runic => {
            &["Segoe UI Historic", "Segoe UI Symbol"]
        }
        Gujarati => &["Nirmala UI", "Shruti"],
        Gurmukhi => &["Nirmala UI", "Raavi"],
        Hangul => &["Noto Sans KR", "Noto Sans CJK KR", "Malgun Gothic", "Gulim"],
        Hebrew => &["David", "Segoe UI"],
        Hiragana | Katakana => &[
            "Noto Sans JP",
            "Noto Sans CJK JP",
            "Meiryo",
            "Yu Gothic",
            "MS PGothic",
            "Microsoft YaHei",
        ],
        Javanese => &["Javanese Text"],
        Kannada => &["Tunga", "Nirmala UI"],
        Khmer => &[
            "Leelawadee UI",
            "Khmer UI",
            "Khmer OS",
            "MoolBoran",
            "DaunPenh",
        ],
        Lao => &[
            "Leelawadee UI",
            "Lao UI",
            "DokChampa",
            "Saysettha OT",
            "Phetsarath OT",
            "Code2000",
        ],
        Lisu => &["Segoe UI"],
        Malayalam => &["Nirmala UI", "Kartika"],
        Meetei_Mayek | Sora_Sompeng | Ol_Chiki => &["Nirmala UI"],
        Mongolian => &["Mongolian Baiti"],
        Myanmar => &["Myanmar Text", "Padauk", "Parabaik", "Myanmar3", "Code2000"],
        New_Tai_Lue => &["Microsoft New Tai Lue"],
        Nko | Osmanya | Tifinagh | Vai => &["Ebrima"],
        Oriya => &["Kalinga", "ori1Uni", "Lohit Oriya", "Nirmala UI"],
        Phags_Pa => &["Microsoft PhagsPa"],
        Sinhala => &["Iskoola Pota", "AksharUnicode", "Nirmala UI"],
        Syriac => &["Estrangelo Edessa", "Estrangelo Nisibin", "Code2000"],
        Tai_Le => &["Microsoft Tai Le"],
        Tamil => &["Nirmala UI", "Latha"],
        Telugu => &["Nirmala UI", "Gautami"],
        Thaana => &["MV Boli"],
        Thai => &["Tahoma", "Leelawadee UI", "Leelawadee"],
        Tibetan => &["Microsoft Himalaya", "Jomolhari", "Tibetan Machine Uni"],
        Bopomofo => TRADITIONAL_HAN,
        Yi => &["Microsoft Yi Baiti", "Nuosu SIL", "Code2000"],
        _ => &[],
    }
}

const SIMPLIFIED_HAN: &[&str] = &[
    "Noto Sans SC",
    "Noto Sans CJK SC",
    "Microsoft YaHei",
    "simsun",
];
const TRADITIONAL_HAN: &[&str] = &[
    "Noto Sans TC",
    "Noto Sans CJK TC",
    "Microsoft JhengHei",
    "pmingli",
];
const JAPANESE: &[&str] = &[
    "Noto Sans JP",
    "Noto Sans CJK JP",
    "Meiryo",
    "Yu Gothic",
    "MS PGothic",
    "Microsoft YaHei",
];
const KOREAN: &[&str] = &["Noto Sans KR", "Noto Sans CJK KR", "Malgun Gothic", "Gulim"];

/// Han fonts for a locale (`LayoutLocale::GetScriptForHan`; other locales:
/// simplified Chinese, Blink's default).
fn han_fonts(locale: &str) -> &'static [&'static str] {
    let l = locale.to_ascii_lowercase();
    if l.starts_with("ja") {
        JAPANESE
    } else if l.starts_with("ko") {
        KOREAN
    } else if l.starts_with("zh")
        && (l.contains("hant") || l.contains("-tw") || l.contains("-hk") || l.contains("-mo"))
    {
        TRADITIONAL_HAN
    } else {
        SIMPLIFIED_HAN
    }
}

fn is_cjk_locale(locale: &str) -> bool {
    let l = locale.to_ascii_lowercase();
    l.starts_with("ja") || l.starts_with("ko") || l.starts_with("zh")
}

const CJK_PAN_UNICODE: &[&str] = &[
    "arial unicode ms",
    "ms pgothic",
    "simsun",
    "gulim",
    "pmingliu",
    "wenquanyi zen hei",
    "ar pl shanheisun uni",
    "ar pl zenkai uni",
    "han nom a",
    "code2000",
];
const COMMON_PAN_UNICODE: &[&str] = &[
    "tahoma",
    "arial unicode ms",
    "lucida sans unicode",
    "microsoft sans serif",
    "palatino linotype",
    "dejavu serif",
    "dejavu sasns",
    "freeserif",
    "freesans",
    "gentium",
    "gentiumalt",
    "ms pgothic",
    "simsun",
    "gulim",
    "pmingliu",
    "code2000",
];

/// Text handed to `IDWriteFontFallback::MapCharacters` (Skia's
/// `FontFallbackSource`).
#[implement(IDWriteTextAnalysisSource)]
struct FallbackSource {
    text: Vec<u16>,
    locale: Vec<u16>,
    numbers: IDWriteNumberSubstitution,
}

impl IDWriteTextAnalysisSource_Impl for FallbackSource_Impl {
    fn GetTextAtPosition(
        &self,
        position: u32,
        text: *mut *mut u16,
        length: *mut u32,
    ) -> windows::core::Result<()> {
        let p = position as usize;
        unsafe {
            if p >= self.text.len() {
                *text = std::ptr::null_mut();
                *length = 0;
            } else {
                *text = self.text.as_ptr().add(p) as *mut u16;
                *length = (self.text.len() - p) as u32;
            }
        }
        Ok(())
    }

    fn GetTextBeforePosition(
        &self,
        position: u32,
        text: *mut *mut u16,
        length: *mut u32,
    ) -> windows::core::Result<()> {
        let p = position as usize;
        unsafe {
            if p == 0 || p > self.text.len() {
                *text = std::ptr::null_mut();
                *length = 0;
            } else {
                *text = self.text.as_ptr() as *mut u16;
                *length = p as u32;
            }
        }
        Ok(())
    }

    fn GetParagraphReadingDirection(&self) -> DWRITE_READING_DIRECTION {
        DWRITE_READING_DIRECTION_LEFT_TO_RIGHT
    }

    fn GetLocaleName(
        &self,
        position: u32,
        length: *mut u32,
        name: *mut *mut u16,
    ) -> windows::core::Result<()> {
        unsafe {
            *length = (self.text.len() as u32).saturating_sub(position);
            *name = self.locale.as_ptr() as *mut u16;
        }
        Ok(())
    }

    fn GetNumberSubstitution(
        &self,
        position: u32,
        length: *mut u32,
        numbers: OutRef<IDWriteNumberSubstitution>,
    ) -> windows::core::Result<()> {
        unsafe {
            *length = (self.text.len() as u32).saturating_sub(position);
        }
        numbers.write(Some(self.numbers.clone()))
    }
}

/// Skia's `DWriteFontTypeface::GetStyle`: the face's own weight and slant,
/// overridden by its axis values for a variable instance.
struct FaceStyle {
    weight: u16,
    slant: Slant,
    stretch: u16,
}

unsafe fn face_style(font: &IDWriteFont, face: &IDWriteFontFace) -> FaceStyle {
    let (mut weight, style, stretch) = match face.cast::<IDWriteFontFace3>() {
        Ok(f3) => (f3.GetWeight().0, f3.GetStyle(), f3.GetStretch().0),
        Err(_) => (font.GetWeight().0, font.GetStyle(), font.GetStretch().0),
    };
    let mut slant = match style {
        DWRITE_FONT_STYLE_ITALIC => Slant::Italic,
        DWRITE_FONT_STYLE_OBLIQUE => Slant::Oblique,
        _ => Slant::Normal,
    };
    for axis in axes_of(face) {
        match &axis.tag {
            b"wght" => weight = axis.value.round() as i32,
            b"ital" if axis.value >= 0.5 => slant = Slant::Italic,
            b"slnt" if axis.value != 0.0 => slant = Slant::Oblique,
            _ => {}
        }
    }
    const PERCENT: [u16; 10] = [100, 50, 62, 75, 87, 100, 112, 125, 150, 200];
    FaceStyle {
        weight: weight.clamp(1, 1000) as u16,
        slant,
        stretch: PERCENT[stretch.clamp(0, 9) as usize],
    }
}

/// Axis values of a variable instance (empty for a static face).
unsafe fn axes_of(face: &IDWriteFontFace) -> Vec<Axis> {
    let Ok(f5) = face.cast::<IDWriteFontFace5>() else {
        return Vec::new();
    };
    if !f5.HasVariations().as_bool() {
        return Vec::new();
    }
    let mut values = vec![DWRITE_FONT_AXIS_VALUE::default(); f5.GetFontAxisValueCount() as usize];
    if f5.GetFontAxisValues(&mut values).is_err() {
        return Vec::new();
    }
    values
        .iter()
        .map(|v| Axis {
            tag: v.axisTag.0.to_le_bytes(),
            value: v.value,
        })
        .collect()
}

/// File, index and instance of a face; `None` for a font that is not a
/// local file (nothing to read the outlines from).
unsafe fn face_id(face: &IDWriteFontFace) -> Option<FaceId> {
    let mut count = 0u32;
    face.GetFiles(&mut count, None).ok()?;
    if count == 0 {
        return None;
    }
    let mut files: Vec<Option<IDWriteFontFile>> = vec![None; count as usize];
    face.GetFiles(&mut count, Some(files.as_mut_ptr())).ok()?;
    let file = files.first()?.as_ref()?;
    let mut key = std::ptr::null_mut();
    let mut key_size = 0u32;
    file.GetReferenceKey(&mut key, &mut key_size).ok()?;
    let loader: IDWriteLocalFontFileLoader = file.GetLoader().ok()?.cast().ok()?;
    let len = loader.GetFilePathLengthFromKey(key, key_size).ok()? as usize;
    let mut buf = vec![0u16; len + 1];
    loader.GetFilePathFromKey(key, key_size, &mut buf).ok()?;
    Some(FaceId {
        path: OsString::from_wide(&buf[..len]).into(),
        index: face.GetIndex(),
        axes: axes_of(face),
    })
}

/// Korean bitmap fonts keep DirectWrite's simulations (Skia's exception).
unsafe fn has_bitmap_strikes(font: &IDWriteFont) -> bool {
    let Ok(face) = font.CreateFontFace() else {
        return false;
    };
    let mut data = std::ptr::null_mut();
    let mut size = 0u32;
    let mut context = std::ptr::null_mut();
    let mut exists = BOOL(0);
    let tag = u32::from_le_bytes(*b"EBDT");
    if face
        .TryGetFontTable(tag, &mut data, &mut size, &mut context, &mut exists)
        .is_err()
    {
        return false;
    }
    if exists.as_bool() {
        face.ReleaseFontTable(context);
    }
    exists.as_bool()
}

/// `FirstMatchingFontWithoutSimulations` with `SK_WIN_FONTMGR_NO_SIMULATIONS`.
unsafe fn first_matching(family: &IDWriteFontFamily, q: Query) -> Option<IDWriteFont> {
    let mut weight = DWRITE_FONT_WEIGHT(q.weight as i32);
    let mut style = dw_style(q.slant);
    let stretch = dw_stretch(q.stretch);
    loop {
        let font = family.GetFirstMatchingFont(weight, stretch, style).ok()?;
        let sims = font.GetSimulations();
        if sims == DWRITE_FONT_SIMULATIONS_NONE
            || (weight == DWRITE_FONT_WEIGHT_REGULAR && style == DWRITE_FONT_STYLE_NORMAL)
            || has_bitmap_strikes(&font)
        {
            return Some(font);
        }
        if sims.0 & DWRITE_FONT_SIMULATIONS_BOLD.0 != 0 && weight != DWRITE_FONT_WEIGHT_REGULAR {
            weight = DWRITE_FONT_WEIGHT_REGULAR;
        } else if sims.0 & DWRITE_FONT_SIMULATIONS_OBLIQUE.0 != 0
            && style != DWRITE_FONT_STYLE_NORMAL
        {
            style = DWRITE_FONT_STYLE_NORMAL;
        } else {
            return Some(font);
        }
    }
}

/// Family name of a font in the interface locale, else English, else the
/// first one (Skia's `sk_get_locale_string`).
unsafe fn family_name(font: &IDWriteFont, locale: &str) -> Option<String> {
    let names = font.GetFontFamily().ok()?.GetFamilyNames().ok()?;
    let mut index = 0u32;
    let mut exists = BOOL(0);
    let mut found = false;
    for loc in [locale, "en-us"] {
        let w = wide(loc);
        if names
            .FindLocaleName(PCWSTR(w.as_ptr()), &mut index, &mut exists)
            .is_ok()
            && exists.as_bool()
        {
            found = true;
            break;
        }
    }
    if !found {
        index = 0;
    }
    let len = names.GetStringLength(index).ok()? as usize;
    let mut buf = vec![0u16; len + 1];
    names.GetString(index, &mut buf).ok()?;
    Some(String::from_utf16_lossy(&buf[..len]))
}

impl Resolver {
    pub fn new(locale: &str) -> Option<Self> {
        unsafe {
            let factory: IDWriteFactory2 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).ok()?;
            let mut collection = None;
            factory
                .GetSystemFontCollection(&mut collection, false)
                .ok()?;
            let fallback = factory.GetSystemFontFallback().ok()?;
            Some(Resolver {
                factory,
                collection: collection?,
                fallback,
                locale: locale.to_string(),
                families: HashMap::new(),
                present: HashMap::new(),
            })
        }
    }

    /// `FontCache::CreateFontPlatformData` for one family name.
    fn named(&mut self, name: &str, q: Query) -> Option<Choice> {
        let key = (name.to_lowercase(), q);
        if let Some(hit) = self.families.get(&key) {
            return hit.clone();
        }
        let choice = unsafe {
            self.lookup(name, q).or_else(|| {
                let (base, weight, stretch) = strip_suffix(name)?;
                let adjusted = Query {
                    weight: weight.unwrap_or(q.weight),
                    stretch: stretch.unwrap_or(q.stretch),
                    ..q
                };
                // The synthesis is decided on the adjusted description.
                self.lookup(base, adjusted)
            })
        };
        self.families.insert(key, choice.clone());
        choice
    }

    unsafe fn lookup(&self, name: &str, q: Query) -> Option<Choice> {
        let w = wide(name);
        let mut index = 0u32;
        let mut exists = BOOL(0);
        self.collection
            .FindFamilyName(PCWSTR(w.as_ptr()), &mut index, &mut exists)
            .ok()?;
        if !exists.as_bool() {
            return None;
        }
        let family = self.collection.GetFontFamily(index).ok()?;
        let font = first_matching(&family, q)?;
        let face = font.CreateFontFace().ok()?;
        let style = face_style(&font, &face);
        Some(Choice {
            face: face_id(&face)?,
            bold: q.weight >= 600 && style.weight < 600,
            skew: if q.slant == Slant::Italic && style.slant == Slant::Normal {
                SKIA_SKEW
            } else {
                0
            },
        })
    }

    fn is_present(&mut self, name: &str) -> bool {
        if let Some(&p) = self.present.get(name) {
            return p;
        }
        let p = self
            .named(
                name,
                Query {
                    weight: 400,
                    slant: Slant::Normal,
                    stretch: 100,
                },
            )
            .is_some();
        self.present.insert(name.to_string(), p);
        p
    }

    /// One family of the CSS list; `None` if it is not installed.
    pub fn family(&mut self, family: &Family, font: &CssFont) -> Option<Choice> {
        let name = match family {
            Family::Named(n) => n.as_str(),
            Family::Generic(g) => generic_family(*g),
        };
        self.named(name, Query::of(font))
    }

    /// Blink tries nothing between the CSS list and the system fallback.
    pub fn standard(&mut self, _font: &CssFont) -> Option<Choice> {
        None
    }

    /// Primary font when no family of the list is installed
    /// (`GetLastResortFallbackFont`: the standard font).
    pub fn last_resort(&mut self, font: &CssFont) -> Option<Choice> {
        self.named("Times New Roman", Query::of(font))
    }

    fn covering(&mut self, name: &str, q: Query, ch: char) -> Option<Choice> {
        let choice = self.named(name, q)?;
        let face = super::load(&choice.face)?;
        super::covers(&face, ch).then_some(choice)
    }

    /// Face for a character that no family of the list covers
    /// (`FontCache::PlatformFallbackFontForCharacter`).
    pub fn fallback(&mut self, ch: char, font: &CssFont) -> Option<Choice> {
        let q = Query::of(font);
        let first = match font.families.first() {
            Some(Family::Named(n)) => n.clone(),
            Some(Family::Generic(g)) => generic_family(*g).to_string(),
            None => String::new(),
        };
        // 1. The first family at normal style, synthesized back.
        if font.slant == Slant::Italic || font.weight >= 700 {
            let normal = Query {
                weight: 400,
                slant: Slant::Normal,
                ..q
            };
            if let Some(mut c) = self.covering(&first, normal, ch) {
                c.bold = font.weight >= 600;
                c.skew = if font.slant == Slant::Italic {
                    SKIA_SKEW
                } else {
                    0
                };
                return Some(c);
            }
        }
        // 2. Hardcoded choices.
        let (family, han) = self.hardcoded(ch, font);
        if let Some(name) = family {
            if let Some(c) = self.covering(name, q, ch) {
                return Some(c);
            }
        }
        let pan = if han {
            CJK_PAN_UNICODE
        } else {
            COMMON_PAN_UNICODE
        };
        for name in pan {
            if let Some(c) = self.covering(name, q, ch) {
                return Some(c);
            }
        }
        // 3. DirectWrite's own fallback.
        unsafe { self.dwrite_fallback(ch, &first, q) }
    }

    /// `GetFallbackFamily`: family for the character's block or script, and
    /// whether the character is Han (pan-Unicode list to use next).
    fn hardcoded(&mut self, ch: char, font: &CssFont) -> (Option<&'static str>, bool) {
        if blocks::mono_emoji_block(ch) {
            let f = ["Segoe UI Symbol", "Segoe UI Emoji"]
                .into_iter()
                .find(|f| self.is_present(f));
            return (f, false);
        }
        if blocks::symbol_block(ch) {
            return (Some("Segoe UI Symbol"), false);
        }
        if blocks::math_block(ch) {
            let f = ["Cambria Math", "Segoe UI Symbol", "Code2000"]
                .into_iter()
                .find(|f| self.is_present(f));
            return (f, false);
        }
        let c = ch as u32;
        let mut script = ch.script();
        if (0xFF01..=0xFF5E).contains(&c) || (0x3000..=0x303F).contains(&c) {
            script = Script::Han;
        }
        let han = script == Script::Han;
        let monospace = font.families.contains(&Family::Generic(Generic::Monospace));
        if monospace && matches!(script, Script::Arabic | Script::Hebrew) {
            return (Some("courier new"), han);
        }
        let candidates: &[&str] = if han {
            han_fonts(&self.locale)
        } else {
            script_fonts(script)
        };
        if c <= 0xFFFF {
            if let Some(f) = candidates.iter().copied().find(|f| self.is_present(f)) {
                return (Some(f), han);
            }
        }
        let last = match c >> 16 {
            1 => "code2001",
            2 if (0x2EBF0..=0x2EE5F).contains(&c) => "simsun-extg",
            2 if han_fonts(&self.locale) == TRADITIONAL_HAN => "pmingliu-extb",
            2 => "simsun-extb",
            3 => "simsun-extg",
            _ => "lucida sans unicode",
        };
        (Some(last), han)
    }

    /// `GetDWriteFallbackFamily` → `SkFontMgr_DirectWrite::fallback`.
    unsafe fn dwrite_fallback(&mut self, ch: char, first: &str, q: Query) -> Option<Choice> {
        // `FallbackLocaleForCharacter`: Han takes a CJK content locale, else
        // Blink's `kChineseSimplified` constant — whose value is "zh-Hant".
        let locale = if ch.script() == Script::Han && !is_cjk_locale(&self.locale) {
            "zh-Hant".to_string()
        } else {
            self.locale.clone()
        };
        let locale_w = wide(&locale);
        let numbers = self
            .factory
            .CreateNumberSubstitution(
                DWRITE_NUMBER_SUBSTITUTION_METHOD_NONE,
                PCWSTR(locale_w.as_ptr()),
                true,
            )
            .ok()?;
        let mut buf = [0u16; 2];
        let text = ch.encode_utf16(&mut buf).to_vec();
        let len = text.len() as u32;
        let source: IDWriteTextAnalysisSource = FallbackSource {
            text,
            locale: locale_w,
            numbers,
        }
        .into();
        let family_w = wide(first);
        let mut mapped = 0u32;
        let mut font: Option<IDWriteFont> = None;
        let mut scale = 0f32;
        self.fallback
            .MapCharacters(
                &source,
                0,
                len,
                &self.collection,
                PCWSTR(family_w.as_ptr()),
                DWRITE_FONT_WEIGHT(q.weight as i32),
                dw_style(q.slant),
                dw_stretch(q.stretch),
                &mut mapped,
                &mut font,
                &mut scale,
            )
            .ok()?;
        let font = font?;
        // Blink re-resolves the family name with the fallback face's own style
        // (`UpdateFromSkiaFontStyle`).
        let face = font.CreateFontFace().ok()?;
        let style = face_style(&font, &face);
        let name = family_name(&font, &self.locale)?;
        let updated = Query {
            weight: style.weight,
            slant: style.slant,
            stretch: style.stretch,
        };
        self.covering(&name, updated, ch)
    }
}
