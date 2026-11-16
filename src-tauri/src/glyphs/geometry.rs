//! Glyph outlines → polygons → the two meshes of `vectorize-text`.

use i_overlay::core::fill_rule::FillRule;
use i_overlay::float::simplify::SimplifyShape;
use i_overlay::mesh::float::outline::offset::OutlineOffset;
use i_overlay::mesh::float::style::{LineJoin, OutlineStyle};
use lyon_tessellation::math::{point, Point};
use lyon_tessellation::path::iterator::PathIterator;
use lyon_tessellation::path::{Path, PathEvent};
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule as LyonFillRule, FillTessellator, FillVertex,
    VertexBuffers,
};
use rustybuzz::ttf_parser;

use super::TextMesh;

/// Size `vectorize-text` rasterizes at; its output unit (Plotly passes no size).
pub const FONT_PX: f32 = 64.0;
/// Flattening tolerance in pixels: `simplify-planar-graph`'s 0.25 in
/// `vectorize-text`.
const TOLERANCE: f32 = 0.25;

pub type Polygon = Vec<[f32; 2]>;

/// Collects a glyph outline as a lyon path in pixels, y down, glyph origin at 0.
struct Outline {
    builder: lyon_tessellation::path::path::Builder,
    open: bool,
    scale: f32,
}

impl Outline {
    fn p(&self, x: f32, y: f32) -> Point {
        point(x * self.scale, -y * self.scale)
    }
}

impl ttf_parser::OutlineBuilder for Outline {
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

fn flatten(path: &Path) -> Vec<Polygon> {
    let mut out: Vec<Polygon> = Vec::new();
    for event in path.iter().flattened(TOLERANCE) {
        match event {
            PathEvent::Begin { at } => out.push(vec![[at.x, at.y]]),
            PathEvent::Line { to, .. } => {
                if let Some(c) = out.last_mut() {
                    c.push([to.x, to.y]);
                }
            }
            PathEvent::End { .. } | PathEvent::Quadratic { .. } | PathEvent::Cubic { .. } => {}
        }
    }
    out.retain(|c| c.len() >= 3);
    out
}

/// Skia's fake bold stroke width (`kStdFakeBoldInterpKeys/Values`):
/// size/24 up to 9 px, size/32 from 36 px, interpolated in between.
fn fake_bold_width(size: f32) -> f32 {
    let ratio = if size <= 9.0 {
        1.0 / 24.0
    } else if size >= 36.0 {
        1.0 / 32.0
    } else {
        let t = (size - 9.0) / 27.0;
        1.0 / 24.0 + t * (1.0 / 32.0 - 1.0 / 24.0)
    };
    size * ratio
}

/// Stroke-and-fill of the outline: the filled glyph grown by half the stroke
/// width, mitered with Skia's default limit 4 (`SkPaint`): a miter is kept
/// while 1/sin(θ/2) ≤ 4, i.e. for interior angles θ ≥ 2·asin(1/4).
fn embolden(contours: Vec<Polygon>, width: f32) -> Vec<Polygon> {
    let united = contours.simplify_shape(FillRule::NonZero);
    let style = OutlineStyle::new(width / 2.0).line_join(LineJoin::Miter(2.0 * (0.25f32).asin()));
    united
        .outline(&style)
        .into_iter()
        .flatten()
        .filter(|c| c.len() >= 3)
        .collect()
}

/// Polygons of a glyph at `size` px, positioned at `(x, y)` (y down), with
/// the engine's synthesis: Skia emboldens the outline in glyph space, then
/// applies the skew (`skew` thousandths: x' = x − skew·y with y down).
///
/// Returns the glyph's exact ink box (`[min_x, min_y, max_x, max_y]`).
#[allow(clippy::too_many_arguments)]
pub fn glyph_polygons(
    face: &ttf_parser::Face,
    glyph: u16,
    size: f32,
    x: f32,
    y: f32,
    bold: bool,
    skew: u16,
    out: &mut Vec<Polygon>,
) -> Option<[f32; 4]> {
    let mut outline = Outline {
        builder: Path::builder(),
        open: false,
        scale: size / face.units_per_em() as f32,
    };
    // A glyph without an outline (space) is legitimate: nothing to draw.
    let _ = face.outline_glyph(ttf_parser::GlyphId(glyph), &mut outline);
    if outline.open {
        outline.builder.end(true);
    }
    let mut contours = flatten(&outline.builder.build());
    if contours.is_empty() {
        return None;
    }
    if bold {
        contours = embolden(contours, fake_bold_width(size));
    }
    let k = skew as f32 / 1000.0;
    for c in &mut contours {
        for p in c.iter_mut() {
            p[0] += x - p[1] * k;
            p[1] += y;
        }
    }
    let b = bounds(&contours);
    out.extend(contours);
    b
}

/// Ink box of polygons: `[min_x, min_y, max_x, max_y]`, `None` if empty.
pub fn bounds(polygons: &[Polygon]) -> Option<[f32; 4]> {
    let mut b = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
    let mut any = false;
    for p in polygons.iter().flatten() {
        any = true;
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    any.then_some(b)
}

/// The two meshes of a label from its polygons in canvas pixels, normalized
/// like `vectorize-text` with Plotly's options (`textAlign: center`,
/// `textBaseline: middle`, `lineHeight: 1`): centred on the ink box, unit =
/// the 64 px font size.
pub fn mesh(polygons: &[Polygon]) -> Option<TextMesh> {
    let Some(b) = bounds(polygons) else {
        return Some(TextMesh::default()); // blank label: empty meshes, like the original
    };
    let center = [0.5 * (b[0] + b[2]), 0.5 * (b[1] + b[3])];
    let norm = |p: [f32; 2]| [(p[0] - center[0]) / FONT_PX, (p[1] - center[1]) / FONT_PX];

    let mut edge_positions: Vec<[f32; 2]> = Vec::new();
    let mut edges: Vec<[u32; 2]> = Vec::new();
    let mut builder = Path::builder();
    for c in polygons {
        let start = edge_positions.len() as u32;
        for (i, p) in c.iter().enumerate() {
            edge_positions.push(norm(*p));
            if i == 0 {
                builder.begin(point(p[0], p[1]));
            } else {
                builder.line_to(point(p[0], p[1]));
                edges.push([start + i as u32 - 1, start + i as u32]);
            }
        }
        builder.end(true);
        edges.push([start + c.len() as u32 - 1, start]);
    }
    // Non-zero: TrueType/CFF contours and overlapping glyphs are unioned.
    let mut buffers: VertexBuffers<Point, u32> = VertexBuffers::new();
    FillTessellator::new()
        .tessellate_path(
            &builder.build(),
            &FillOptions::tolerance(TOLERANCE).with_fill_rule(LyonFillRule::NonZero),
            &mut BuffersBuilder::new(&mut buffers, |v: FillVertex| v.position()),
        )
        .ok()?;
    Some(TextMesh {
        tri_positions: buffers.vertices.iter().map(|p| norm([p.x, p.y])).collect(),
        cells: buffers.indices.as_chunks::<3>().0.to_vec(),
        edge_positions,
        edges,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faux_gras_de_skia() {
        assert_eq!(fake_bold_width(64.0), 2.0);
        assert!((fake_bold_width(9.0) - 9.0 / 24.0).abs() < 1e-6);
    }

    #[test]
    fn faux_gras_elargit_le_contour() {
        let square = vec![vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]]];
        let grown = embolden(square, 2.0);
        let b = bounds(&grown).unwrap();
        assert!(
            (b[0] + 1.0).abs() < 1e-3 && (b[2] - 11.0).abs() < 1e-3,
            "{b:?}"
        );
    }

    #[test]
    fn maillage_centre_en_unites_de_64px() {
        let square = vec![vec![[0.0, 0.0], [64.0, 0.0], [64.0, 32.0], [0.0, 32.0]]];
        let m = mesh(&square).unwrap();
        let b = bounds(&[m.edge_positions.clone()]).unwrap();
        assert_eq!(b, [-0.5, -0.25, 0.5, 0.25]);
        assert_eq!(m.cells.len(), 2);
    }
}
