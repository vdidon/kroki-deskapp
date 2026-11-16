//! Shaping of one canvas `fillText` run, as the webview's engine does it:
//! a face per character (the CSS list in order, then the platform fallback),
//! the bidi algorithm with a left-to-right base (`direction = "ltr"`),
//! one HarfBuzz run per (bidi level, face, script) — rustybuzz here.

use std::collections::HashMap;

use rustybuzz::ttf_parser;
use unicode_bidi::{BidiInfo, Level};
use unicode_script::{Script, UnicodeScript};

use super::css::CssFont;
use super::fonts::{self, Choice, Resolver};

/// Why a run cannot be reproduced: the label goes to Plotly's own chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Bail {
    /// Color emoji: contour of a colored raster, not of an outline.
    Emoji,
    /// No installed face maps a character (the engine draws a .notdef box).
    MissingGlyph,
    /// `small-caps`: each engine decides between the font's `smcp` and its
    /// own synthesis (WebKitGTK synthesizes even with `smcp`: measured).
    SmallCaps,
    /// Font file unreadable, platform without resolver, unparsable font.
    Unresolved,
}

/// A glyph of a run, in canvas pixels relative to the run origin (y down).
#[derive(Debug, Clone, Copy)]
pub struct Placed {
    pub face: usize,
    pub glyph: u16,
    pub x: f32,
    pub y: f32,
    /// `x` when each glyph advance is rounded to whole pixels (see `Shaped`).
    pub x_rounded: f32,
}

/// A shaped run: its glyphs, the faces they use, and its advance width —
/// laid out two ways. Blink positions glyphs exactly; WebKitGTK without
/// subpixel positioning (a fontconfig/GTK rendering setting) rounds each
/// glyph's own advance to whole pixels, then adds the kerning unrounded
/// (measured: "Ve" in Noto Serif = 43 + 34 − 3.84). The caller keeps the
/// layout the webview's measurement agrees with.
#[derive(Debug, Default)]
pub struct Shaped {
    pub glyphs: Vec<Placed>,
    pub faces: Vec<Choice>,
    pub advance: f32,
    pub advance_rounded: f32,
}

/// Per-call state: the resolver and what it already answered.
pub struct Context {
    pub resolver: Resolver,
    locale: String,
    loaded: HashMap<fonts::FaceId, Option<rustybuzz::Face<'static>>>,
    fallbacks: HashMap<(char, String), Option<Choice>>,
    /// Compiled shaping plans (lookups per feature): the costly part of a
    /// `rustybuzz::shape` call, the same for every label of a figure.
    plans: HashMap<(fonts::FaceId, bool, Option<rustybuzz::Script>), rustybuzz::ShapePlan>,
}

impl Context {
    pub fn new() -> Option<Self> {
        let locale = fonts::ui_locale();
        Some(Context {
            resolver: Resolver::new(&locale)?,
            locale,
            loaded: HashMap::new(),
            fallbacks: HashMap::new(),
            plans: HashMap::new(),
        })
    }

    pub fn face(&mut self, id: &fonts::FaceId) -> Option<&rustybuzz::Face<'static>> {
        if !self.loaded.contains_key(id) {
            self.loaded.insert(id.clone(), fonts::load(id));
        }
        self.loaded.get(id)?.as_ref()
    }

    fn covers(&mut self, choice: &Choice, ch: char) -> bool {
        self.face(&choice.face)
            .is_some_and(|f| fonts::covers(f, ch))
    }

    fn fallback(&mut self, ch: char, font: &CssFont, font_key: &str) -> Option<Choice> {
        let key = (ch, font_key.to_string());
        if let Some(hit) = self.fallbacks.get(&key) {
            return hit.clone();
        }
        let choice = self.resolver.fallback(ch, font);
        self.fallbacks.insert(key, choice.clone());
        choice
    }
}

/// Characters shaped with the face of the preceding one (marks, joiners,
/// variation selectors): HarfBuzz clusters, not fallback units.
fn joins_previous(ch: char) -> bool {
    use unicode_script::Script as S;
    matches!(ch as u32, 0x200C | 0x200D | 0xFE00..=0xFE0F | 0xE0100..=0xE01EF)
        || (ch.script() == S::Inherited && !ch.is_whitespace())
}

/// Canvas text preparation: ASCII whitespace becomes a space.
fn prepare(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\t' | '\n' | '\x0C' | '\r' => ' ',
            c => c,
        })
        .collect()
}

fn rb_script(script: Script) -> Option<rustybuzz::Script> {
    let name = script.short_name().as_bytes();
    let tag: [u8; 4] = name.try_into().ok()?;
    rustybuzz::Script::from_iso15924_tag(ttf_parser::Tag::from_bytes(&tag))
}

/// Shapes one run; `font_key` identifies `font` (the serialized canvas font).
pub fn shape(text: &str, font: &CssFont, font_key: &str, cx: &mut Context) -> Result<Shaped, Bail> {
    let text = prepare(text);
    if text.chars().any(fonts::blocks::color_emoji) {
        return Err(Bail::Emoji);
    }
    if font.small_caps {
        return Err(Bail::SmallCaps);
    }
    // The installed families of the list, in order; the standard font when
    // none is (`GetLastResortFallbackFont`).
    let mut chain: Vec<Choice> = font
        .families
        .iter()
        .filter_map(|f| cx.resolver.family(f, font))
        .collect();
    if chain.is_empty() {
        chain.extend(cx.resolver.last_resort(font));
    }
    if chain.is_empty() {
        return Err(Bail::Unresolved);
    }
    if let Some(standard) = cx.resolver.standard(font) {
        if !chain.contains(&standard) {
            chain.push(standard);
        }
    }

    // A face per character (byte offset → index into `faces`).
    let mut faces: Vec<Choice> = Vec::new();
    let mut face_of: Vec<(usize, usize)> = Vec::new(); // (byte offset, face)
    let mut previous: Option<usize> = None;
    for (at, ch) in text.char_indices() {
        let chosen = match previous {
            Some(p) if joins_previous(ch) => p,
            _ => {
                let mut found = None;
                for c in &chain {
                    if cx.covers(c, ch) {
                        found = Some(c.clone());
                        break;
                    }
                }
                let choice = match found {
                    Some(c) => c,
                    None => cx.fallback(ch, font, font_key).ok_or(Bail::MissingGlyph)?,
                };
                match faces.iter().position(|f| *f == choice) {
                    Some(i) => i,
                    None => {
                        faces.push(choice);
                        faces.len() - 1
                    }
                }
            }
        };
        face_of.push((at, chosen));
        previous = Some(chosen);
    }

    let language = cx.locale.parse::<rustybuzz::Language>().ok();
    let size = font.size;
    let mut out = Shaped {
        faces,
        ..Default::default()
    };
    if text.is_empty() {
        return Ok(out);
    }

    let bidi = BidiInfo::new(&text, Some(Level::ltr()));
    let para = &bidi.paragraphs[0];
    let (levels, runs) = bidi.visual_runs(para, para.range.clone());
    let face_at = |byte: usize| -> usize {
        match face_of.binary_search_by_key(&byte, |&(at, _)| at) {
            Ok(i) => face_of[i].1,
            Err(i) => face_of[i.saturating_sub(1)].1,
        }
    };

    let mut pen = 0f32;
    let mut pen_rounded = 0f32;
    for run in runs {
        let rtl = levels[run.start].is_rtl();
        // Segments of constant face and script, in logical order. Both
        // engines shape word by word (Blink's `CachingWordShaper`, canvas
        // `fontKerning: auto`; WebKit likewise): each space is a segment of its
        // own, so nothing kerns or ligates across a space — measured on WebView2
        // ("e A" 96.06 px unkerned, 92.53 px with `fontKerning: normal`) and on
        // WebKitGTK ("AVAV To Wa" in Liberation Sans).
        let mut segments: Vec<(std::ops::Range<usize>, usize, Script)> = Vec::new();
        let mut script = Script::Common;
        let mut after_space = false;
        for (off, ch) in text[run.clone()].char_indices() {
            let at = run.start + off;
            let face = face_at(at);
            let s = ch.script();
            let real = !matches!(s, Script::Common | Script::Inherited | Script::Unknown);
            let space = matches!(ch, ' ' | '\u{A0}');
            let word_break = space || after_space;
            after_space = space;
            match segments.last_mut() {
                Some((range, f, sc))
                    if !word_break
                        && *f == face
                        && (!real || *sc == s || matches!(*sc, Script::Common)) =>
                {
                    range.end = at + ch.len_utf8();
                    if real {
                        *sc = s;
                    }
                }
                _ => {
                    segments.push((at..at + ch.len_utf8(), face, if real { s } else { script }));
                }
            }
            if real {
                script = s;
            }
        }
        if rtl {
            segments.reverse();
        }
        for (range, face_index, script) in segments {
            let choice = out.faces[face_index].clone();
            if cx.face(&choice.face).is_none() {
                return Err(Bail::Unresolved);
            }
            let Some(Some(face)) = cx.loaded.get(&choice.face) else {
                return Err(Bail::Unresolved);
            };
            let mut buffer = rustybuzz::UnicodeBuffer::new();
            buffer.push_str(&text[range]);
            buffer.set_direction(if rtl {
                rustybuzz::Direction::RightToLeft
            } else {
                rustybuzz::Direction::LeftToRight
            });
            if let Some(s) = rb_script(script) {
                buffer.set_script(s);
            }
            if let Some(l) = language.clone() {
                buffer.set_language(l);
            }
            buffer.guess_segment_properties();
            let plan = cx
                .plans
                .entry((choice.face.clone(), rtl, Some(buffer.script())))
                .or_insert_with(|| {
                    rustybuzz::ShapePlan::new(
                        face,
                        buffer.direction(),
                        Some(buffer.script()),
                        language.as_ref(),
                        &[],
                    )
                });
            let shaped = rustybuzz::shape_with_plan(face, plan, buffer);
            let scale = size / face.units_per_em() as f32;
            for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
                if info.glyph_id == 0 {
                    return Err(Bail::MissingGlyph);
                }
                let x_offset = pos.x_offset as f32 * scale;
                out.glyphs.push(Placed {
                    face: face_index,
                    glyph: info.glyph_id as u16,
                    x: pen + x_offset,
                    y: -(pos.y_offset as f32) * scale,
                    x_rounded: pen_rounded + x_offset,
                });
                let advance = pos.x_advance as f32 * scale;
                // The glyph's own advance, rounded; what shaping added to it
                // (kerning) stays fractional. Zeroed advances (marks) stay 0.
                let own = face
                    .glyph_hor_advance(ttf_parser::GlyphId(info.glyph_id as u16))
                    .map_or(advance, |a| a as f32 * scale);
                pen += advance;
                pen_rounded += if pos.x_advance == 0 {
                    0.0
                } else {
                    own.round() + (advance - own)
                };
            }
        }
    }
    out.advance = pen;
    out.advance_rounded = pen_rounded;
    Ok(out)
}
