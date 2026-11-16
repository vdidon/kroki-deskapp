//! WebKitGTK font selection over Skia's fontconfig font manager.
//!
//! Sources reproduced (WebKit / Skia `main`, read 2026-11-16; WebKitGTK paints
//! with Skia since 2.46):
//! - family: `FontCache::createFontPlatformData` (`FontCacheSkia.cpp`) →
//!   `SkFontMgr_fontconfig::onMatchFamilyStyle`: pattern (family + style),
//!   `FcConfigSubstitute`, `FcDefaultSubstitute`, `FcFontMatch`, accepted only
//!   if the font's family is one of the pattern's *strong* families (weak
//!   values after the last strong one removed): `Arial` → Liberation Sans
//!   (metric alias, binding `same`), an absent `Verdana` → rejected, the next
//!   family is tried;
//! - synthesis: fontconfig's own (`embolden`, `matrix` from
//!   `90-synthetic.conf`, applied by Skia), plus WebKit's
//!   `computeSynthesisProperties` (bold from weight 600 on a face that is not,
//!   `setSkewX(-1/4)` for `italic` on an upright face);
//! - generic families: passed to fontconfig as is (`sans-serif`…);
//! - fallback: `SkiaSystemFallbackFontCache` — `FcFontSort` of a pattern
//!   with only `scalable`, the first font covering the character wins.
//!
//! Fontconfig is declared here rather than through a binding crate: the
//! strong/weak test needs `FcPatternGetWithBinding`, which they omit. The
//! library is already loaded by WebKitGTK.

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::PathBuf;
use std::sync::Mutex;

use rustybuzz::ttf_parser;

use super::{Axis, Choice, FaceId, SKIA_SKEW};
use crate::glyphs::css::{CssFont, Family, Generic, Slant};

type FcPattern = c_void;
type FcCharSet = c_void;
type FcConfig = c_void;
type FcBool = c_int;
type FcResult = c_int;

const FC_RESULT_MATCH: FcResult = 0;
const FC_RESULT_NO_ID: FcResult = 3;
const FC_MATCH_PATTERN: c_int = 0;
const FC_VALUE_BINDING_WEAK: c_int = 0;

#[repr(C)]
struct FcMatrix {
    xx: f64,
    xy: f64,
    yx: f64,
    yy: f64,
}

#[repr(C)]
struct FcFontSet {
    nfont: c_int,
    sfont: c_int,
    fonts: *mut *mut FcPattern,
}

/// `FcValue`: a type tag and an 8-byte union (only the binding is read).
#[repr(C)]
struct FcValue {
    kind: c_int,
    u: u64,
}

#[link(name = "fontconfig")]
extern "C" {
    fn FcInit() -> FcBool;
    fn FcPatternCreate() -> *mut FcPattern;
    fn FcPatternDestroy(p: *mut FcPattern);
    fn FcPatternDuplicate(p: *const FcPattern) -> *mut FcPattern;
    fn FcPatternAddString(p: *mut FcPattern, object: *const c_char, s: *const u8) -> FcBool;
    fn FcPatternAddInteger(p: *mut FcPattern, object: *const c_char, i: c_int) -> FcBool;
    fn FcPatternAddBool(p: *mut FcPattern, object: *const c_char, b: FcBool) -> FcBool;
    fn FcPatternGetString(
        p: *const FcPattern,
        object: *const c_char,
        id: c_int,
        s: *mut *mut u8,
    ) -> FcResult;
    fn FcPatternGetInteger(
        p: *const FcPattern,
        object: *const c_char,
        id: c_int,
        i: *mut c_int,
    ) -> FcResult;
    fn FcPatternGetBool(
        p: *const FcPattern,
        object: *const c_char,
        id: c_int,
        b: *mut FcBool,
    ) -> FcResult;
    fn FcPatternGetMatrix(
        p: *const FcPattern,
        object: *const c_char,
        id: c_int,
        m: *mut *mut FcMatrix,
    ) -> FcResult;
    fn FcPatternGetCharSet(
        p: *const FcPattern,
        object: *const c_char,
        id: c_int,
        c: *mut *mut FcCharSet,
    ) -> FcResult;
    fn FcPatternGetWithBinding(
        p: *const FcPattern,
        object: *const c_char,
        id: c_int,
        v: *mut FcValue,
        b: *mut c_int,
    ) -> FcResult;
    fn FcPatternRemove(p: *mut FcPattern, object: *const c_char, id: c_int) -> FcBool;
    fn FcConfigSubstitute(config: *mut FcConfig, p: *mut FcPattern, kind: c_int) -> FcBool;
    fn FcDefaultSubstitute(p: *mut FcPattern);
    fn FcFontMatch(
        config: *mut FcConfig,
        p: *mut FcPattern,
        result: *mut FcResult,
    ) -> *mut FcPattern;
    fn FcFontSort(
        config: *mut FcConfig,
        p: *mut FcPattern,
        trim: FcBool,
        csp: *mut *mut FcCharSet,
        result: *mut FcResult,
    ) -> *mut FcFontSet;
    fn FcFontSetDestroy(s: *mut FcFontSet);
    fn FcCharSetCreate() -> *mut FcCharSet;
    fn FcCharSetAddChar(c: *mut FcCharSet, ucs4: u32) -> FcBool;
    fn FcCharSetDestroy(c: *mut FcCharSet);
    fn FcCharSetSubtractCount(a: *const FcCharSet, b: *const FcCharSet) -> u32;
    fn FcStrCmpIgnoreCase(a: *const u8, b: *const u8) -> c_int;
}

/// Skia serializes fontconfig calls (`FCLocker`); so do we.
static LOCK: Mutex<()> = Mutex::new(());

const FAMILY: &CStr = c"family";
const WEIGHT: &CStr = c"weight";
const WIDTH: &CStr = c"width";
const SLANT: &CStr = c"slant";
const FILE: &CStr = c"file";
const INDEX: &CStr = c"index";
const EMBOLDEN: &CStr = c"embolden";
const MATRIX: &CStr = c"matrix";
const SCALABLE: &CStr = c"scalable";
const CHARSET: &CStr = c"charset";

/// Owned pattern, destroyed on drop.
struct Pattern(*mut FcPattern);

impl Drop for Pattern {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { FcPatternDestroy(self.0) }
        }
    }
}

/// Linear interpolation through `(from, to)` points, flat outside
/// (Skia's `map_ranges`).
fn map_ranges(v: f32, ranges: &[(f32, f32)]) -> f32 {
    if v < ranges[0].0 {
        return ranges[0].1;
    }
    for w in ranges.windows(2) {
        let ((a, fa), (b, fb)) = (w[0], w[1]);
        if v < b {
            return fa + (v - a) * (fb - fa) / (b - a);
        }
    }
    ranges[ranges.len() - 1].1
}

/// (CSS/Skia weight, fontconfig weight), `fcpattern_from_skfontstyle`.
const WEIGHTS: &[(f32, f32)] = &[
    (100.0, 0.0),
    (200.0, 40.0),
    (300.0, 50.0),
    (350.0, 55.0),
    (380.0, 75.0),
    (400.0, 80.0),
    (500.0, 100.0),
    (600.0, 180.0),
    (700.0, 200.0),
    (800.0, 205.0),
    (900.0, 210.0),
    (1000.0, 215.0),
];

/// (Skia width 1..9, fontconfig width).
const WIDTHS: &[(f32, f32)] = &[
    (1.0, 50.0),
    (2.0, 63.0),
    (3.0, 75.0),
    (4.0, 87.0),
    (5.0, 100.0),
    (6.0, 113.0),
    (7.0, 125.0),
    (8.0, 150.0),
    (9.0, 200.0),
];

fn sk_width(percent: u16) -> f32 {
    match percent {
        0..=56 => 1.0,
        57..=68 => 2.0,
        69..=81 => 3.0,
        82..=93 => 4.0,
        94..=106 => 5.0,
        107..=118 => 6.0,
        119..=137 => 7.0,
        138..=175 => 8.0,
        _ => 9.0,
    }
}

unsafe fn get_string(p: *const FcPattern, object: &CStr, id: c_int) -> Option<String> {
    let mut s: *mut u8 = std::ptr::null_mut();
    (FcPatternGetString(p, object.as_ptr(), id, &mut s) == FC_RESULT_MATCH && !s.is_null()).then(
        || {
            CStr::from_ptr(s as *const c_char)
                .to_string_lossy()
                .into_owned()
        },
    )
}

unsafe fn get_int(p: *const FcPattern, object: &CStr) -> Option<c_int> {
    let mut i = 0;
    (FcPatternGetInteger(p, object.as_ptr(), 0, &mut i) == FC_RESULT_MATCH).then_some(i)
}

unsafe fn get_bool(p: *const FcPattern, object: &CStr) -> bool {
    let mut b = 0;
    FcPatternGetBool(p, object.as_ptr(), 0, &mut b) == FC_RESULT_MATCH && b != 0
}

/// `remove_weak`: drops the weak values after the last strong one.
unsafe fn remove_weak(p: *mut FcPattern, object: &CStr) {
    let mut last_strong: c_int = -1;
    let mut count: c_int = 0;
    loop {
        let mut value = FcValue { kind: 0, u: 0 };
        let mut binding = 0;
        if FcPatternGetWithBinding(p, object.as_ptr(), count, &mut value, &mut binding)
            != FC_RESULT_MATCH
        {
            break;
        }
        if binding != FC_VALUE_BINDING_WEAK {
            last_strong = count;
        }
        count += 1;
    }
    if last_strong < 0 {
        return;
    }
    for _ in last_strong + 1..count {
        FcPatternRemove(p, object.as_ptr(), last_strong + 1);
    }
}

/// `AnyStringMatching(font, pattern, FC_FAMILY)`.
unsafe fn any_family_matching(font: *const FcPattern, pattern: *const FcPattern) -> bool {
    let strings = |p: *const FcPattern| {
        let mut out: Vec<*mut u8> = Vec::new();
        for id in 0..65536 {
            let mut s: *mut u8 = std::ptr::null_mut();
            match FcPatternGetString(p, FAMILY.as_ptr(), id, &mut s) {
                FC_RESULT_NO_ID => break,
                FC_RESULT_MATCH if !s.is_null() => out.push(s),
                _ => {}
            }
        }
        out
    };
    let ours = strings(pattern);
    strings(font)
        .iter()
        .any(|f| ours.iter().any(|p| FcStrCmpIgnoreCase(*f, *p) == 0))
}

/// Coordinates of a named instance (`fvar`), `FC_INDEX >> 16` = instance + 1.
fn named_instance(data: &[u8], index: u32, instance: u16) -> Vec<Axis> {
    let read = || -> Option<Vec<Axis>> {
        let face = ttf_parser::Face::parse(data, index).ok()?;
        let fvar = face
            .raw_face()
            .table(ttf_parser::Tag::from_bytes(b"fvar"))?;
        let u16_at = |o: usize| -> Option<u16> {
            Some(u16::from_be_bytes(fvar.get(o..o + 2)?.try_into().ok()?))
        };
        let i32_at = |o: usize| -> Option<i32> {
            Some(i32::from_be_bytes(fvar.get(o..o + 4)?.try_into().ok()?))
        };
        let axes_offset = u16_at(4)? as usize;
        let axis_count = u16_at(8)? as usize;
        let axis_size = u16_at(10)? as usize;
        let instance_count = u16_at(12)?;
        let instance_size = u16_at(14)? as usize;
        if instance == 0 || instance > instance_count {
            return None;
        }
        let record = axes_offset + axis_count * axis_size + (instance as usize - 1) * instance_size;
        (0..axis_count)
            .map(|a| {
                let tag: [u8; 4] = fvar
                    .get(axes_offset + a * axis_size..axes_offset + a * axis_size + 4)?
                    .try_into()
                    .ok()?;
                let value = i32_at(record + 4 + 4 * a)? as f32 / 65536.0;
                Some(Axis { tag, value })
            })
            .collect()
    };
    read().unwrap_or_default()
}

/// File, collection index and named instance of a matched pattern.
fn face_id(file: String, fc_index: c_int) -> Option<(FaceId, &'static [u8])> {
    let path = PathBuf::from(file);
    let data = super::file_data(&path)?;
    let index = (fc_index as u32) & 0xFFFF;
    let instance = ((fc_index as u32) >> 16) as u16;
    ttf_parser::Face::parse(data, index).ok()?; // `FontAccessible`
    Some((
        FaceId {
            axes: named_instance(data, index, instance),
            path,
            index,
        },
        data,
    ))
}

/// Style part of a request.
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

/// WebKit's `computeSynthesisProperties`, given the typeface's own style.
fn synthesis(q: Query, face_weight: f32, face_italic: bool) -> (bool, u16) {
    let bold = q.weight >= 600 && face_weight < 600.0;
    let skew = if q.slant == Slant::Italic && !face_italic {
        SKIA_SKEW
    } else {
        0
    };
    (bold, skew)
}

/// Color fonts get no synthesis in WebKit.
fn is_color(data: &[u8], index: u32) -> bool {
    ttf_parser::Face::parse(data, index).is_ok_and(|f| {
        let t = f.tables();
        t.colr.is_some() || t.sbix.is_some() || t.cbdt.is_some()
    })
}

pub struct Resolver {
    families: HashMap<(String, Query), Option<Choice>>,
}

impl Resolver {
    pub fn new(_locale: &str) -> Option<Self> {
        let _guard = LOCK.lock().ok()?;
        (unsafe { FcInit() } != 0).then(|| Resolver {
            families: HashMap::new(),
        })
    }

    /// `SkFontMgr_fontconfig::onMatchFamilyStyle` + WebKit's synthesis.
    fn named(&mut self, name: &str, q: Query) -> Option<Choice> {
        let key = (name.to_lowercase(), q);
        if let Some(hit) = self.families.get(&key) {
            return hit.clone();
        }
        let choice = unsafe { self.lookup(name, q) };
        self.families.insert(key, choice.clone());
        choice
    }

    unsafe fn lookup(&self, name: &str, q: Query) -> Option<Choice> {
        let _guard = LOCK.lock().ok()?;
        let family = CString::new(name).ok()?;
        let pattern = Pattern(FcPatternCreate());
        FcPatternAddString(pattern.0, FAMILY.as_ptr(), family.as_ptr() as *const u8);
        FcPatternAddInteger(
            pattern.0,
            WEIGHT.as_ptr(),
            map_ranges(q.weight as f32, WEIGHTS) as c_int,
        );
        FcPatternAddInteger(
            pattern.0,
            WIDTH.as_ptr(),
            map_ranges(sk_width(q.stretch), WIDTHS) as c_int,
        );
        let slant = match q.slant {
            Slant::Normal => 0,
            Slant::Italic => 100,
            Slant::Oblique => 110,
        };
        FcPatternAddInteger(pattern.0, SLANT.as_ptr(), slant);
        FcConfigSubstitute(std::ptr::null_mut(), pattern.0, FC_MATCH_PATTERN);
        FcDefaultSubstitute(pattern.0);
        let strong = Pattern(FcPatternDuplicate(pattern.0));
        remove_weak(strong.0, FAMILY);
        let mut result = 0;
        let font = Pattern(FcFontMatch(std::ptr::null_mut(), pattern.0, &mut result));
        if font.0.is_null() || !any_family_matching(font.0, strong.0) {
            return None;
        }
        let (face, data) = face_id(
            get_string(font.0, FILE, 0)?,
            get_int(font.0, INDEX).unwrap_or(0),
        )?;
        // The proxy typeface's style is the matched pattern's.
        let inverse: Vec<(f32, f32)> = WEIGHTS.iter().map(|&(a, b)| (b, a)).collect();
        let face_weight = map_ranges(get_int(font.0, WEIGHT).unwrap_or(80) as f32, &inverse);
        let face_italic = get_int(font.0, SLANT).unwrap_or(0) != 0;
        let (mut bold, mut skew) = synthesis(q, face_weight, face_italic);
        if is_color(data, face.index) {
            (bold, skew) = (false, 0);
        }
        bold |= get_bool(font.0, EMBOLDEN);
        let mut m: *mut FcMatrix = std::ptr::null_mut();
        if FcPatternGetMatrix(font.0, MATRIX.as_ptr(), 0, &mut m) == FC_RESULT_MATCH && !m.is_null()
        {
            let m = &*m;
            // Only fontconfig's synthetic oblique (a pure shear) is reproduced.
            if (m.xx - 1.0).abs() > 1e-6 || m.yx.abs() > 1e-6 || (m.yy - 1.0).abs() > 1e-6 {
                return None;
            }
            skew += (m.xy * 1000.0).round() as u16;
        }
        Some(Choice { face, bold, skew })
    }

    /// One family of the CSS list; `None` if fontconfig would not accept it.
    pub fn family(&mut self, family: &Family, font: &CssFont) -> Option<Choice> {
        let name = match family {
            Family::Named(n) => n.as_str(),
            Family::Generic(g) => match g {
                Generic::Serif => "serif",
                Generic::SansSerif => "sans-serif",
                Generic::Monospace => "monospace",
                Generic::Cursive => "cursive",
                Generic::Fantasy => "fantasy",
                Generic::Math => "math",
                Generic::Emoji => "emoji",
                // GNOME's interface font, read by WebKit from GSettings.
                Generic::SystemUi => return None,
            },
        };
        self.named(name, Query::of(font))
    }

    /// Tried after the CSS list, before the system fallback: the standard
    /// font in the requested style (measured: Latin letters missing from a
    /// bold `Noto Sans Symbols2` draw in Noto Sans Bold, not in a synthesized
    /// Noto Sans Regular as `FcFontSort` alone would give).
    pub fn standard(&mut self, font: &CssFont) -> Option<Choice> {
        self.named("sans-serif", Query::of(font))
    }

    /// Primary font when no family of the list is accepted: the standard
    /// font, WebKitGTK's `default-font-family` setting, `sans-serif`
    /// (measured: a lone `Verdana`, absent, draws in Noto Sans, not Noto Serif).
    pub fn last_resort(&mut self, font: &CssFont) -> Option<Choice> {
        self.named("sans-serif", Query::of(font))
    }

    /// `SkiaSystemFallbackFontCache::fontForCharacterCluster` for one
    /// character, then WebKit's synthesis on the typeface's own style.
    pub fn fallback(&mut self, ch: char, font: &CssFont) -> Option<Choice> {
        let q = Query::of(font);
        let _guard = LOCK.lock().ok()?;
        unsafe {
            let pattern = Pattern(FcPatternCreate());
            FcPatternAddBool(pattern.0, SCALABLE.as_ptr(), 1);
            FcConfigSubstitute(std::ptr::null_mut(), pattern.0, FC_MATCH_PATTERN);
            FcDefaultSubstitute(pattern.0);
            let mut result = 0;
            let set = FcFontSort(
                std::ptr::null_mut(),
                pattern.0,
                0,
                std::ptr::null_mut(),
                &mut result,
            );
            if set.is_null() {
                return None;
            }
            let wanted = FcCharSetCreate();
            FcCharSetAddChar(wanted, ch as u32);
            let mut best: Option<(u32, String, c_int)> = None;
            let fonts = std::slice::from_raw_parts((*set).fonts, (*set).nfont.max(0) as usize);
            for &f in fonts {
                let mut cs: *mut FcCharSet = std::ptr::null_mut();
                if FcPatternGetCharSet(f, CHARSET.as_ptr(), 0, &mut cs) != FC_RESULT_MATCH {
                    continue;
                }
                let Some(file) = get_string(f, FILE, 0) else {
                    continue;
                };
                if !std::path::Path::new(&file).exists() {
                    continue;
                }
                let missing = FcCharSetSubtractCount(wanted, cs);
                if best.as_ref().is_none_or(|b| missing < b.0) {
                    best = Some((missing, file, get_int(f, INDEX).unwrap_or(0)));
                    if missing == 0 {
                        break;
                    }
                }
            }
            FcCharSetDestroy(wanted);
            FcFontSetDestroy(set);
            let (missing, file, index) = best?;
            if missing != 0 {
                return None;
            }
            let (face, data) = face_id(file, index)?;
            let parsed = ttf_parser::Face::parse(data, face.index).ok()?;
            let (bold, skew) = if is_color(data, face.index) {
                (false, 0)
            } else {
                synthesis(
                    q,
                    parsed.weight().to_number() as f32,
                    parsed.is_italic() || parsed.is_oblique(),
                )
            };
            Some(Choice { face, bold, skew })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graisses_css_vers_fontconfig() {
        assert_eq!(map_ranges(400.0, WEIGHTS), 80.0);
        assert_eq!(map_ranges(700.0, WEIGHTS), 200.0);
        assert_eq!(map_ranges(450.0, WEIGHTS), 90.0);
        assert_eq!(map_ranges(5.0, WIDTHS), 100.0);
    }
}
