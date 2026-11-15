//! Vector meshes of the Plotly 3D text labels (`scatter3d` with `mode: "…text"`).
//!
//! Plotly gl3d draws no text: every label becomes a triangle mesh, produced in
//! the webview by `vectorize-text` — `fillText` at 64 px on a canvas, pixels
//! read back, contour extraction, simplification, triangulation — about 10 ms
//! per distinct label, all on the main thread (681 labels = 6.6 s on the
//! report that motivated this module). The result is cached per (font, text)
//! for the lifetime of the page (module `9366` of the bundle).
//!
//! Here the same meshes are built from the font's **vector outlines**: the
//! face the webview would pick for the CSS family list, shaped like the canvas
//! does (rustybuzz: kerning, ligatures), flattened and tessellated by lyon.
//! `ui/js/render.js` asks for every label of a figure in one call before
//! `Plotly.newPlot` and seeds Plotly's cache with the answer (hook added by
//! `scripts/patch_plotly.py`).
//!
//! Same coordinate system as `vectorize-text` with the options Plotly passes
//! (`textAlign: center`, `textBaseline: middle`, `lineHeight: 1`): y pointing
//! down, origin at the centre of the ink bounding box, unit = the 64 px font
//! size. The shape is not bit-identical — an exact outline instead of the
//! contour of a 1 px raster — but the label is the same text in the same face.
//!
//! Anything this module cannot guarantee is answered **unresolved**, and that
//! label goes through the original JavaScript chain: a face the webview could
//! resolve differently (generic family other than `sans-serif`/`serif`, a
//! weight or style it would synthesize, a variable font, small caps), a
//! missing glyph (the webview would fall back per character), markup Plotly
//! interprets (`<br>`, `<b>`, `<sup>`…), right-to-left text. Outside Windows
//! everything is unresolved: Chromium resolves families through fontconfig
//! there (aliases such as `arial` → Liberation Sans), which fontdb does not
//! reproduce.

use std::sync::OnceLock;

use lyon_tessellation::math::{point, Point};
use lyon_tessellation::path::iterator::PathIterator;
use lyon_tessellation::path::{Path, PathEvent};
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};
use rustybuzz::ttf_parser;

/// Size at which `vectorize-text` rasterizes (its default, Plotly passes none).
const FONT_PX: f32 = 64.0;
/// Flattening tolerance, in pixels at 64 px: the simplification tolerance of
/// `vectorize-text` (`simplify-planar-graph`, 0.25).
const TOLERANCE: f32 = 0.25;

/// One label, with the font fields Plotly puts in its cache key.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct TextRequest {
    pub text: String,
    pub family: String,
    pub weight: String,
    pub style: String,
    pub variant: String,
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

fn database() -> &'static fontdb::Database {
    static DB: OnceLock<fontdb::Database> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = fontdb::Database::new();
        db.load_system_fonts();
        db
    })
}

/// CSS `font-family` list → names, quotes removed (`"Open Sans", verdana`).
fn split_families(list: &str) -> Vec<String> {
    list.split(',')
        .map(|f| {
            f.trim()
                .trim_matches(|c| c == '"' || c == '\'')
                .trim()
                .to_string()
        })
        .filter(|f| !f.is_empty())
        .collect()
}

fn parse_weight(w: &str) -> Option<u16> {
    match w.trim() {
        "" | "normal" => Some(400),
        "bold" => Some(700),
        n => n.parse::<u16>().ok().filter(|v| (1..=1000).contains(v)),
    }
}

fn parse_style(s: &str) -> Option<fontdb::Style> {
    match s.trim() {
        "" | "normal" => Some(fontdb::Style::Normal),
        "italic" => Some(fontdb::Style::Italic),
        "oblique" => Some(fontdb::Style::Oblique),
        _ => None,
    }
}

/// The face the webview would use for this family list, or `None` when that
/// cannot be guaranteed (see the module doc). Windows Chromium takes the first
/// installed family of the list, names compared case-insensitively; the
/// generic `sans-serif` and `serif` are its defaults, Arial and Times New Roman.
fn resolve_face(
    db: &fontdb::Database,
    family: &str,
    weight: &str,
    style: &str,
    variant: &str,
) -> Option<fontdb::ID> {
    if !cfg!(windows) {
        return None;
    }
    if !matches!(variant.trim(), "" | "normal") {
        return None;
    }
    let weight = parse_weight(weight)?;
    let style = parse_style(style)?;
    for name in split_families(family) {
        let name = match name.to_ascii_lowercase().as_str() {
            "sans-serif" => "Arial".to_string(),
            "serif" => "Times New Roman".to_string(),
            // Other generics depend on webview preferences: not guaranteed.
            "monospace" | "cursive" | "fantasy" | "system-ui" | "ui-sans-serif" | "ui-serif"
            | "ui-monospace" | "ui-rounded" | "math" | "emoji" | "fangsong" | "-apple-system" => {
                return None
            }
            _ => name,
        };
        let mut found_family = false;
        for face in db.faces() {
            if !face
                .families
                .iter()
                .any(|(f, _)| f.eq_ignore_ascii_case(&name))
            {
                continue;
            }
            found_family = true;
            if face.weight.0 == weight
                && face.style == style
                && face.stretch == fontdb::Stretch::Normal
            {
                return Some(face.id);
            }
        }
        // Installed family without that exact face: the webview would
        // synthesize or pick a neighbour — not reproducible here.
        if found_family {
            return None;
        }
    }
    None
}

/// Text that `vectorize-text` interprets or lays out differently: Plotly
/// enables its tags (`<br>`, `<b>`, `<i>`, `<sub>`, `<sup>`), it strips line
/// feeds, and the canvas applies the bidi algorithm to right-to-left text.
fn needs_original_chain(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c, '<' | '\n' | '\r')
            || matches!(c as u32,
                0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
                | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069)
    })
}

/// Collects a glyph outline into a lyon path, already positioned in canvas
/// pixels (y down).
struct Outline<'a> {
    builder: &'a mut lyon_tessellation::path::path::Builder,
    open: bool,
    scale: f32,
    dx: f32,
    dy: f32,
}

impl Outline<'_> {
    fn p(&self, x: f32, y: f32) -> Point {
        point(self.dx + x * self.scale, self.dy - y * self.scale)
    }
}

impl ttf_parser::OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        if self.open {
            self.builder.end(true);
        }
        let p = self.p(x, y);
        self.builder.begin(p);
        self.open = true;
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.p(x, y);
        self.builder.line_to(p);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (c, p) = (self.p(x1, y1), self.p(x, y));
        self.builder.quadratic_bezier_to(c, p);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (c1, c2, p) = (self.p(x1, y1), self.p(x2, y2), self.p(x, y));
        self.builder.cubic_bezier_to(c1, c2, p);
    }
    fn close(&mut self) {
        if self.open {
            self.builder.end(true);
            self.open = false;
        }
    }
}

/// Shapes and outlines `text` in `face`; `None` if a glyph is missing.
fn text_path(face: &rustybuzz::Face, text: &str) -> Option<Path> {
    let mut buffer = rustybuzz::UnicodeBuffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    buffer.set_direction(rustybuzz::Direction::LeftToRight);
    let shaped = rustybuzz::shape(face, &[], buffer);
    let scale = FONT_PX / face.units_per_em() as f32;
    let mut builder = Path::builder();
    let mut pen = 0.0f32;
    for (info, pos) in shaped.glyph_infos().iter().zip(shaped.glyph_positions()) {
        if info.glyph_id == 0 {
            return None; // .notdef: the webview would fall back to another face
        }
        let mut outline = Outline {
            builder: &mut builder,
            open: false,
            scale,
            dx: pen + pos.x_offset as f32 * scale,
            dy: -(pos.y_offset as f32) * scale,
        };
        // A glyph without an outline (space) is legitimate: nothing to draw.
        let _ = face.outline_glyph(ttf_parser::GlyphId(info.glyph_id as u16), &mut outline);
        if outline.open {
            builder.end(true);
        }
        pen += pos.x_advance as f32 * scale;
    }
    Some(builder.build())
}

/// Meshes of a positioned path, normalized like `vectorize-text`.
fn mesh_of(path: &Path) -> Option<TextMesh> {
    // Outlines (the `triangles: false` call), and the ink box from them.
    let mut edge_positions: Vec<[f32; 2]> = Vec::new();
    let mut edges: Vec<[u32; 2]> = Vec::new();
    let mut start = 0u32;
    for event in path.iter().flattened(TOLERANCE) {
        match event {
            PathEvent::Begin { at } => {
                start = edge_positions.len() as u32;
                edge_positions.push([at.x, at.y]);
            }
            PathEvent::Line { to, .. } => {
                let i = edge_positions.len() as u32;
                edge_positions.push([to.x, to.y]);
                edges.push([i - 1, i]);
            }
            PathEvent::End { .. } => {
                let last = edge_positions.len() as u32 - 1;
                if last > start {
                    edges.push([last, start]);
                }
            }
            PathEvent::Quadratic { .. } | PathEvent::Cubic { .. } => unreachable!("flattened"),
        }
    }
    if edge_positions.is_empty() {
        return Some(TextMesh::default()); // blank label: empty meshes, like the original
    }
    let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
    for p in &edge_positions {
        for k in 0..2 {
            min[k] = min[k].min(p[k]);
            max[k] = max[k].max(p[k]);
        }
    }
    let center = [0.5 * (min[0] + max[0]), 0.5 * (min[1] + max[1])];
    let norm = |p: [f32; 2]| [(p[0] - center[0]) / FONT_PX, (p[1] - center[1]) / FONT_PX];

    // Filled triangles (the `triangles: true` call). Non-zero: TrueType and
    // CFF outlines, and overlapping glyphs, are meant to be unioned.
    let mut buffers: VertexBuffers<Point, u32> = VertexBuffers::new();
    FillTessellator::new()
        .tessellate_path(
            path,
            &FillOptions::tolerance(TOLERANCE).with_fill_rule(FillRule::NonZero),
            &mut BuffersBuilder::new(&mut buffers, |v: FillVertex| v.position()),
        )
        .ok()?;
    Some(TextMesh {
        tri_positions: buffers.vertices.iter().map(|p| norm([p.x, p.y])).collect(),
        cells: buffers
            .indices
            .chunks_exact(3)
            .map(|c| [c[0], c[1], c[2]])
            .collect(),
        edge_positions: edge_positions.into_iter().map(norm).collect(),
        edges,
    })
}

/// Meshes of every label, `None` for those left to the original chain.
pub fn vectorize(requests: &[TextRequest]) -> Vec<Option<TextMesh>> {
    let mut out: Vec<Option<TextMesh>> = (0..requests.len()).map(|_| None).collect();
    if !cfg!(windows) || requests.is_empty() {
        return out;
    }
    let db = database();
    // Group by face: the font file is parsed once per face, not per label.
    let mut by_face: std::collections::HashMap<fontdb::ID, Vec<usize>> = Default::default();
    let mut resolved: std::collections::HashMap<(&str, &str, &str, &str), Option<fontdb::ID>> =
        Default::default();
    for (i, r) in requests.iter().enumerate() {
        if needs_original_chain(&r.text) {
            continue;
        }
        let key = (
            r.family.as_str(),
            r.weight.as_str(),
            r.style.as_str(),
            r.variant.as_str(),
        );
        let face = *resolved
            .entry(key)
            .or_insert_with(|| resolve_face(db, &r.family, &r.weight, &r.style, &r.variant));
        if let Some(id) = face {
            by_face.entry(id).or_default().push(i);
        }
    }
    for (id, indices) in by_face {
        db.with_face_data(id, |data, index| {
            let Some(face) = rustybuzz::Face::from_slice(data, index) else {
                return;
            };
            if face.is_variable() {
                return; // instance chosen by the webview: not reproducible here
            }
            for i in indices {
                out[i] = text_path(&face, &requests[i].text).and_then(|p| mesh_of(&p));
            }
        });
    }
    out
}

/// Binary answer read by `ui/js/plotlytext.js`, little-endian, 4-byte
/// aligned throughout (typed-array views without copies):
/// per label, `u32` status (0 = unresolved); if 1, the counts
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

    fn req(text: &str, family: &str) -> TextRequest {
        TextRequest {
            text: text.into(),
            family: family.into(),
            weight: "normal".into(),
            style: "normal".into(),
            variant: "normal".into(),
        }
    }

    #[test]
    fn familles_css_decoupees() {
        assert_eq!(
            split_families(r#""Open Sans", verdana, 'arial',sans-serif"#),
            ["Open Sans", "verdana", "arial", "sans-serif"]
        );
    }

    #[test]
    fn balises_et_rtl_laissees_a_plotly() {
        assert!(needs_original_chain("a<br>b"));
        assert!(needs_original_chain("שלום"));
        assert!(!needs_original_chain("opus55_max é ü"));
    }

    #[cfg(windows)]
    #[test]
    fn libelle_centre_en_unites_de_64px() {
        let m = vectorize(&[req(
            "opus55_max",
            r#""Open Sans", verdana, arial, sans-serif"#,
        )]);
        let m = m[0]
            .as_ref()
            .expect("Verdana or Arial is installed on Windows");
        assert!(!m.cells.is_empty() && !m.edges.is_empty());
        let (mut min, mut max) = ([f32::MAX; 2], [f32::MIN; 2]);
        for p in &m.edge_positions {
            for k in 0..2 {
                min[k] = min[k].min(p[k]);
                max[k] = max[k].max(p[k]);
            }
        }
        // Centred on the ink box; ~10 characters ≈ 5-7 em wide, ~1 em tall.
        assert!((min[0] + max[0]).abs() < 1e-4 && (min[1] + max[1]).abs() < 1e-4);
        assert!((4.0..8.0).contains(&(max[0] - min[0])), "{min:?} {max:?}");
        assert!((0.6..1.3).contains(&(max[1] - min[1])), "{min:?} {max:?}");
        for c in &m.cells {
            assert!(c.iter().all(|&i| (i as usize) < m.tri_positions.len()));
        }
    }

    #[cfg(windows)]
    #[test]
    fn cas_non_garantis_non_resolus() {
        let m = vectorize(&[
            req("a<b>b</b>", "arial"),
            req("x", "monospace"),
            req("x", "Police Inexistante"),
            req(" ", "arial"),
        ]);
        assert!(m[0].is_none() && m[1].is_none() && m[2].is_none());
        assert_eq!(m[3], Some(TextMesh::default()));
    }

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
}
