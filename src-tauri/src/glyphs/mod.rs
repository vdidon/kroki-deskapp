//! Vector meshes of the Plotly 3D text labels (`scatter3d` with `mode: "…text"`).
//!
//! Plotly gl3d draws no text: every label becomes a triangle mesh, produced in
//! the webview by `vectorize-text` — `fillText` at 64 px on a canvas, pixels
//! read back, contour extraction, simplification, triangulation — about 10 ms
//! per distinct label, all on the main thread. The result is cached per
//! (font, text) for the lifetime of the page (module `9366` of the bundle).
//!
//! Here the same meshes are built from the font's **vector outlines**.
//! `ui/js/plotlytext.js` does not guess anything: while `Plotly.newPlot`
//! runs, it collects the labels Plotly asks for (answering empty, uncached)
//! and runs Plotly's **own layout** of each one on a canvas context that
//! records the `fillText` calls instead of painting — tags (`<br>`, `<b>`,
//! `<i>`, `<sup>`, `<sub>`), sub/superscript sizes and line spacing come out
//! exactly as `vectorize-text` lays them out. Each run arrives here with the
//! canvas font as the webview serialized it, its position, and the webview's
//! own `measureText` of it (advance width and ink box).
//!
//! For each run: the faces the webview's engine would use (`fonts`, a
//! reproduction of Blink on Windows and WebKitGTK on Linux: family matching,
//! per-character fallback, synthetic bold and italic, variable instances),
//! shaping (`layout`: bidi, scripts, rustybuzz), outlines and synthesis
//! (`geometry`). Then the **check**: a run whose advance or ink box differs
//! from the webview's own measurement is not the text the webview would draw
//! — the whole label goes back to Plotly's own chain. A wrong guess costs
//! time, never a wrong label.
//!
//! Output coordinates: those of `vectorize-text` with Plotly's options — y
//! down, origin at the centre of the ink box, unit = the 64 px font size. Not
//! bit-identical (exact outline vs. contour of a 1 px raster), same text in
//! the same face.

mod css;
mod fonts;
mod geometry;
mod layout;

use std::collections::HashMap;

use css::CssFont;
use layout::Bail;

/// Accepted difference with the webview's `measureText`, in pixels. The
/// advance is exact on both sides (same font tables, same shaper family:
/// 0.000 px measured on WebView2). Ink boxes are not: Skia's glyph bounds are
/// whole pixels rounded outwards, then offset by the fractional pen position —
/// per side, the webview's box exceeds the exact outline by 0 to ~1.6 px
/// (WebView2, 5 787 runs, synthetic bold and italic included), up to 2.4 px
/// for Arabic. The ink box only has to catch gross errors (a missing
/// synthetic slant moves a side by ~10 px); the advance is the strict check.
const ADVANCE_TOLERANCE: f32 = 0.1;
/// Per side: measured − ours ∈ [`INK_BELOW`, `INK_ABOVE`].
const INK_BELOW: f32 = -1.0;
const INK_ABOVE: f32 = 3.0;
/// Extra room above for a synthetic slant, × slant × font size: Skia reports
/// slanted glyphs wider than their ink (synthetic italic Ink Free at 64 px:
/// up to 4.4 px over, while Plotly's own raster matches the outline here to
/// 0.6 px). A forgotten slant still moves a side by ~0.2 em.
const INK_SLANT_ROOM: f32 = 0.4;

/// One `fillText` of Plotly's layout of a label, with the webview's
/// measurement of it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RunRequest {
    pub text: String,
    /// Canvas `font`, as serialized by the webview.
    pub font: String,
    /// Run origin on the canvas (alphabetic baseline, y down).
    pub x: f32,
    pub y: f32,
    /// `measureText(text).width`.
    pub width: f32,
    /// `actualBoundingBoxLeft`, `…Right`, `…Ascent`, `…Descent`.
    pub ink: [f32; 4],
}

/// A label: the runs of Plotly's layout of it.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct LabelRequest {
    pub runs: Vec<RunRequest>,
}

/// Meshes of one label, in `vectorize-text` units (see the module doc).
#[derive(Debug, Default, PartialEq)]
pub struct TextMesh {
    /// `{cells, positions}` of the `triangles: true` call.
    pub tri_positions: Vec<[f32; 2]>,
    pub cells: Vec<[u32; 3]>,
    /// `{edges, positions}` of the `triangles: false` call (outlines).
    pub edge_positions: Vec<[f32; 2]>,
    pub edges: Vec<[u32; 2]>,
}

/// What happened to the labels of one call, for the log.
#[derive(Debug, Default)]
pub struct Report {
    pub built: usize,
    /// Built, but measured differently by the webview.
    pub mismatched: usize,
    pub bails: HashMap<&'static str, usize>,
    /// Largest deviations among the accepted runs (tolerance tuning).
    pub worst_advance: f32,
    pub worst_ink: f32,
    /// First mismatches, for diagnosis.
    pub examples: Vec<String>,
}

impl Report {
    fn bail(&mut self, why: &'static str) {
        *self.bails.entry(why).or_default() += 1;
    }

    /// One line for the application log.
    pub fn summary(&self, total: usize, ms: u128) -> String {
        let mut s = format!(
            "3D text labels: {}/{total} built in {ms} ms (max deviation advance {:.3} px, ink {:.2} px)",
            self.built, self.worst_advance, self.worst_ink
        );
        if self.mismatched > 0 {
            s += &format!(", {} measured differently by the webview", self.mismatched);
            if !self.examples.is_empty() {
                s += &format!(" (e.g. {})", self.examples.join("; "));
            }
        }
        let mut bails: Vec<_> = self.bails.iter().collect();
        bails.sort();
        for (why, n) in bails {
            s += &format!(", {n} {why}");
        }
        if self.built < total {
            s += " — left to Plotly";
        }
        s
    }
}

fn bail_name(b: Bail) -> &'static str {
    match b {
        Bail::Emoji => "color emoji",
        Bail::MissingGlyph => "missing glyph",
        Bail::SmallCaps => "small caps",
        Bail::Unresolved => "unresolved font",
    }
}

enum Failure {
    Bail(Bail),
    Font,
    Mismatch(String),
}

/// Polygons of one label in canvas pixels, checked run by run.
fn label_polygons(
    label: &LabelRequest,
    cx: &mut layout::Context,
    fonts: &mut HashMap<String, Option<CssFont>>,
    report: &mut Report,
) -> Result<Vec<geometry::Polygon>, Failure> {
    let mut polygons = Vec::new();
    let (mut worst_advance, mut worst_ink) = (0f32, 0f32);
    for run in &label.runs {
        let font = fonts
            .entry(run.font.clone())
            .or_insert_with(|| css::parse_font(&run.font))
            .clone()
            .ok_or(Failure::Font)?;
        let shaped = layout::shape(&run.text, &font, &run.font, cx).map_err(Failure::Bail)?;
        // The engine's layout: exact advances (Blink) or whole-pixel ones
        // (WebKitGTK without subpixel positioning) — whichever it measured.
        let d_exact = (shaped.advance - run.width).abs();
        let d_rounded = (shaped.advance_rounded - run.width).abs();
        let rounded = d_rounded < d_exact;
        let (advance, d_advance) = if rounded {
            (shaped.advance_rounded, d_rounded)
        } else {
            (shaped.advance, d_exact)
        };
        let mut run_polygons = Vec::new();
        let mut reported: Option<[f32; 4]> = None;
        for g in &shaped.glyphs {
            let choice = &shaped.faces[g.face];
            let face = cx
                .face(&choice.face)
                .ok_or(Failure::Bail(Bail::Unresolved))?;
            let b = geometry::glyph_polygons(
                face,
                g.glyph,
                font.size,
                if rounded { g.x_rounded } else { g.x },
                g.y,
                choice.bold,
                choice.skew,
                &mut run_polygons,
            );
            if let Some(b) = b {
                reported = Some(match reported {
                    None => b,
                    Some(r) => [
                        r[0].min(b[0]),
                        r[1].min(b[1]),
                        r[2].max(b[2]),
                        r[3].max(b[3]),
                    ],
                });
            }
        }
        // The webview's measurement: same advance, same ink box. WebKit
        // reports overflow, not ink, horizontally: the left side only where
        // ink goes left of the origin (else 0), the advance on the right
        // unless ink goes past it. Recognized by a right side equal to the
        // advance with a left side not negative (Blink's whole-pixel ink box
        // can end exactly on the advance, but then extends left of the
        // origin); the right is then not compared, the left floored at 0.
        let ink = reported
            .map(|b| [-b[0], b[2], -b[1], b[3]])
            .unwrap_or([0.0; 4]);
        let right_measured = run.ink[0] < 0.0 || (run.ink[1] - run.width).abs() >= 1e-3;
        let mut ink = ink;
        if !right_measured {
            ink[0] = ink[0].max(0.0);
        }
        let slant = shaped.faces.iter().map(|c| c.skew).max().unwrap_or(0) as f32 / 1000.0;
        let above = INK_ABOVE + INK_SLANT_ROOM * slant * font.size;
        let sides: Vec<f32> = ink
            .iter()
            .zip(run.ink)
            .enumerate()
            .filter(|(i, _)| right_measured || *i != 1)
            .map(|(_, (ours, m))| m - ours)
            .collect();
        let ink_ok = sides.iter().all(|d| (INK_BELOW..=above).contains(d));
        let d_ink = sides.iter().fold(0f32, |a, d| a.max(d.abs()));
        if d_advance > ADVANCE_TOLERANCE || !ink_ok {
            return Err(Failure::Mismatch(format!(
                "{:?} in {:?}: advance {:.2} vs {:.2}, ink {:?} vs {:?}",
                run.text, run.font, advance, run.width, ink, run.ink
            )));
        }
        worst_advance = worst_advance.max(d_advance);
        worst_ink = worst_ink.max(d_ink);
        for p in run_polygons.iter_mut().flatten() {
            p[0] += run.x;
            p[1] += run.y;
        }
        polygons.extend(run_polygons);
    }
    report.worst_advance = report.worst_advance.max(worst_advance);
    report.worst_ink = report.worst_ink.max(worst_ink);
    Ok(polygons)
}

/// Meshes of every label, `None` for those left to Plotly's own chain.
pub fn vectorize(labels: &[LabelRequest]) -> (Vec<Option<TextMesh>>, Report) {
    let mut report = Report::default();
    let mut out: Vec<Option<TextMesh>> = (0..labels.len()).map(|_| None).collect();
    let Some(mut cx) = layout::Context::new() else {
        report.bails.insert(
            "labels (no font engine reproduced on this platform)",
            labels.len(),
        );
        return (out, report);
    };
    let mut fonts: HashMap<String, Option<CssFont>> = HashMap::new();
    for (i, label) in labels.iter().enumerate() {
        match label_polygons(label, &mut cx, &mut fonts, &mut report) {
            Ok(polygons) => match geometry::mesh(&polygons) {
                Some(m) => {
                    out[i] = Some(m);
                    report.built += 1;
                }
                None => report.bail("tessellation failure"),
            },
            Err(Failure::Bail(b)) => report.bail(bail_name(b)),
            Err(Failure::Font) => report.bail("unparsed canvas font"),
            Err(Failure::Mismatch(e)) => {
                report.mismatched += 1;
                if report.examples.len() < 3 {
                    report.examples.push(e);
                }
            }
        }
    }
    (out, report)
}

/// Binary answer read by `ui/js/plotlytext.js`, little-endian, 4-byte
/// aligned throughout (typed-array views without copies):
/// per label, `u32` status (0 = left to Plotly); if 1, the counts
/// `u32 nTriPos, nCells, nEdgePos, nEdges` then `f32[2·nTriPos]`,
/// `u32[3·nCells]`, `f32[2·nEdgePos]`, `u32[2·nEdges]`.
pub fn encode(meshes: &[Option<TextMesh>]) -> Vec<u8> {
    let mut out = Vec::new();
    let u = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());
    for m in meshes {
        let Some(m) = m else {
            u(&mut out, 0);
            continue;
        };
        u(&mut out, 1);
        for n in [
            m.tri_positions.len(),
            m.cells.len(),
            m.edge_positions.len(),
            m.edges.len(),
        ] {
            u(&mut out, n as u32);
        }
        for p in &m.tri_positions {
            p.iter()
                .for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
        }
        m.cells.iter().flatten().for_each(|&v| u(&mut out, v));
        for p in &m.edge_positions {
            p.iter()
                .for_each(|v| out.extend_from_slice(&v.to_le_bytes()));
        }
        m.edges.iter().flatten().for_each(|&v| u(&mut out, v));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodage_aligne() {
        let m = TextMesh {
            tri_positions: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            cells: vec![[0, 1, 2]],
            edge_positions: vec![[0.0, 0.0], [1.0, 0.0]],
            edges: vec![[0, 1]],
        };
        let bytes = encode(&[None, Some(m)]);
        assert_eq!(bytes.len(), 4 * (1 + 1 + 4 + 6 + 3 + 4 + 2));
    }

    /// A run as the webview would measure it — here from our own result, so
    /// only the pipeline is tested; the real check runs against the webview.
    #[cfg(any(windows, target_os = "linux"))]
    fn run(text: &str, font: &str) -> RunRequest {
        let mut cx = layout::Context::new().unwrap();
        let f = css::parse_font(font).unwrap();
        let shaped = layout::shape(text, &f, font, &mut cx).unwrap();
        let mut polys = Vec::new();
        let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for g in &shaped.glyphs {
            let c = shaped.faces[g.face].clone();
            let face = cx.face(&c.face).unwrap();
            if let Some(r) = geometry::glyph_polygons(
                face, g.glyph, f.size, g.x, g.y, c.bold, c.skew, &mut polys,
            ) {
                b = [
                    b[0].min(r[0]),
                    b[1].min(r[1]),
                    b[2].max(r[2]),
                    b[3].max(r[3]),
                ];
            }
        }
        if polys.is_empty() {
            b = [0.0; 4];
        }
        RunRequest {
            text: text.into(),
            font: font.into(),
            x: 128.0,
            y: 128.0,
            width: shaped.advance,
            ink: [-b[0], b[2], -b[1], b[3]],
        }
    }

    #[cfg(windows)]
    #[test]
    fn libelle_centre_en_unites_de_64px() {
        let font = r#"64px "Open Sans", verdana, arial, sans-serif"#;
        let (m, report) = vectorize(&[LabelRequest {
            runs: vec![run("opus55_max", font)],
        }]);
        assert_eq!(report.built, 1, "{}", report.summary(1, 0));
        let m = m[0].as_ref().unwrap();
        let b = geometry::bounds(&[m.edge_positions.clone()]).unwrap();
        assert!((b[0] + b[2]).abs() < 1e-4 && (b[1] + b[3]).abs() < 1e-4);
        assert!((4.0..8.0).contains(&(b[2] - b[0])), "{b:?}");
        for c in &m.cells {
            assert!(c.iter().all(|&i| (i as usize) < m.tri_positions.len()));
        }
    }

    #[cfg(windows)]
    #[test]
    fn mesure_differente_rendue_a_plotly() {
        let mut r = run("abc", "64px arial");
        r.width += 3.0;
        let (m, report) = vectorize(&[LabelRequest { runs: vec![r] }]);
        assert!(m[0].is_none());
        assert_eq!(report.mismatched, 1);
    }

    #[cfg(windows)]
    #[test]
    fn repli_rtl_et_synthese() {
        // Hebrew (bidi + fallback), Han (fallback), bold of a single-weight family.
        for (text, font) in [
            ("abc שלום 12", "64px arial"),
            ("価格 abc", "64px verdana"),
            ("Ink", "bold 64px \"Ink Free\""),
            ("x²", "italic 48px Georgia"),
        ] {
            let r = run(text, font);
            let (m, report) = vectorize(&[LabelRequest { runs: vec![r] }]);
            assert!(m[0].is_some(), "{text}: {}", report.summary(1, 0));
        }
        let (_, report) = vectorize(&[LabelRequest {
            runs: vec![RunRequest {
                text: "🙂".into(),
                font: "64px arial".into(),
                x: 0.0,
                y: 0.0,
                width: 0.0,
                ink: [0.0; 4],
            }],
        }]);
        assert_eq!(report.bails.get("color emoji"), Some(&1));
    }

    /// Needs the usual desktop fonts (Liberation, DejaVu or Noto, a CJK font).
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_alias_repli_et_synthese() {
        for (text, font) in [
            ("abc", "64px Arial"),
            ("abc שלום 12", "64px sans-serif"),
            ("価格 abc", "64px sans-serif"),
            ("gras", "bold 64px sans-serif"),
            ("x²", "italic 48px serif"),
        ] {
            let r = run(text, font);
            let (m, report) = vectorize(&[LabelRequest { runs: vec![r] }]);
            assert!(m[0].is_some(), "{text}: {}", report.summary(1, 0));
        }
    }
}
