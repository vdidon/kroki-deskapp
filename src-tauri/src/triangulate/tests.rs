//! Identity with Plotly's JS chain. Expected values: `node
//! scripts/triangulate_reference.cjs <stackgl node_modules>` (see its header),
//! which runs the original npm modules on the same point sets.

use super::{alpha_shape, mesh3d_cells, triangulate};

/// mulberry32, as `triangulate_reference.cjs` (JS int32 semantics).
fn rng(seed: u32) -> impl FnMut() -> f64 {
    let mut s = seed;
    move || {
        s = s.wrapping_add(0x6d2b_79f5);
        let mut t = s;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        f64::from(t ^ (t >> 14)) / 4_294_967_296.0
    }
}

fn generate(kind: &str, n: usize, seed: u32) -> Vec<f64> {
    let mut r = rng(seed);
    let mut out = Vec::with_capacity(3 * n);
    while out.len() < 3 * n {
        match kind {
            "ball" => {
                let (a, b, c) = (r() * 2.0 - 1.0, r() * 2.0 - 1.0, r() * 2.0 - 1.0);
                if a * a + b * b + c * c <= 1.0 {
                    out.extend([a, b, c]);
                }
            }
            "sphere" => {
                let (a, b, c) = (r() * 2.0 - 1.0, r() * 2.0 - 1.0, r() * 2.0 - 1.0);
                let l = (a * a + b * b + c * c).sqrt();
                if l > 0.1 && l <= 1.0 {
                    out.extend([a / l, b / l, c / l]);
                }
            }
            "terrain" => {
                let (x, y) = (r() * 6.0, r() * 6.0);
                out.extend([x, y, x * y * 0.1 - x * x * 0.05]);
            }
            "grid" => {
                let (x, y, z) = (r(), r(), r());
                out.extend([
                    (x * 9.0).floor() / 4.0,
                    (y * 9.0).floor() / 4.0,
                    (z * 9.0).floor() / 4.0,
                ]);
            }
            other => panic!("unknown generator {other}"),
        }
    }
    out
}

fn fnv(cells: &[Vec<usize>]) -> u32 {
    let mut h: u32 = 0x811c_9dc5;
    for c in cells {
        for &v in c {
            for byte in (v as u32).to_le_bytes() {
                h ^= u32::from(byte);
                h = h.wrapping_mul(0x0100_0193);
            }
        }
    }
    h
}

/// (case, cell count, hash) printed by `triangulate_reference.cjs`.
const EXPECTED: &[(&str, usize, u32)] = &[
    ("delaunay_terrain", 5980, 0xc563_da73),
    ("delaunay_axis_x", 2974, 0xb9ff_5e38),
    ("delaunay_grid", 142, 0x0b4b_13c7),
    ("delaunay_tiny", 1, 0xc972_b0c6),
    ("alpha_ball", 230, 0x4f72_e266),
    ("alpha_ball_tight", 480, 0xc013_48c0),
    ("alpha_sphere", 996, 0x3763_e23c),
    ("alpha_grid", 328, 0xbaa9_43c8),
    ("alpha_tiny", 6, 0x5673_eb26),
];

#[derive(serde::Deserialize)]
struct Case {
    name: String,
    gen: String,
    n: usize,
    seed: u32,
    alpha: f64,
    axis: usize,
}

fn cells_of(c: &Case) -> Vec<Vec<usize>> {
    let pts = generate(&c.gen, c.n, c.seed);
    if c.alpha > 0.0 {
        return alpha_shape(c.alpha, &pts)
            .iter()
            .map(|t| t.to_vec())
            .collect();
    }
    let (u, v) = ((c.axis + 1) % 3, (c.axis + 2) % 3);
    let plane: Vec<f64> = pts.chunks(3).flat_map(|p| [p[u], p[v]]).collect();
    triangulate(2, &plane)
}

#[test]
fn identical_to_plotly_js() {
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../../../scripts/triangulate_cases.json")).unwrap();
    assert_eq!(cases.len(), EXPECTED.len());
    let mut failures = Vec::new();
    for (c, &(name, count, hash)) in cases.iter().zip(EXPECTED) {
        assert_eq!(c.name, name);
        let cells = cells_of(c);
        let got = (cells.len(), fnv(&cells));
        if got != (count, hash) {
            failures.push(format!(
                "{name}: {} cells, hash 0x{:08x} (JS: {count}, 0x{hash:08x})",
                got.0, got.1
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// `KD_TRI_DUMP=<case> cargo test … triangulate::tests::dump -- --ignored
/// --nocapture`: the cells, one per line, as `triangulate_reference.cjs
/// --dump <case>` prints them — diff the two to locate a divergence.
#[test]
#[ignore]
fn dump() {
    let name = std::env::var("KD_TRI_DUMP").expect("KD_TRI_DUMP=<case>");
    let cases: Vec<Case> =
        serde_json::from_str(include_str!("../../../scripts/triangulate_cases.json")).unwrap();
    let c = cases.iter().find(|c| c.name == name).expect("unknown case");
    for cell in cells_of(c) {
        println!(
            "{}",
            cell.iter()
                .map(|v| v.to_string())
                .collect::<Vec<_>>()
                .join(" ")
        );
    }
}

#[test]
fn hull_small() {
    let pts = [
        0., 0., 9., 1., 0., 0., 0., 1., 0., 0., 0., 1., 0.5, 0.25, 0.3125, 2., 1., 5., 1., 3., 10.,
    ];
    let h = super::hull::convex_hull(&super::hull::Points {
        dim: 3,
        coords: &pts,
    })
    .unwrap();
    // incremental-convex-hull on the same points
    let js: Vec<Vec<usize>> = vec![
        vec![2, 1, 3],
        vec![0, 2, 3],
        vec![1, 0, 3],
        vec![1, 2, 5],
        vec![0, 1, 5],
        vec![2, 6, 5],
        vec![6, 0, 5],
        vec![0, 6, 2],
    ];
    assert_eq!(h, js);
    // delaunay-triangulate on three points
    assert_eq!(
        triangulate(2, &[0.5, 1.25, 3.5, 0.75, 2.0, 4.0]),
        vec![vec![0, 2, 1]]
    );
}

#[test]
fn mesh3d_entry_point() {
    let pts = generate("ball", 200, 11);
    assert!(
        mesh3d_cells(0.0, 2, &pts).is_none(),
        "convex hull is left to Plotly"
    );
    assert!(mesh3d_cells(0.5, 2, &[0.0, f64::NAN, 1.0]).is_none());
    assert!(mesh3d_cells(0.5, 2, &[0.0, 1e60, 1.0]).is_none());
    let alpha = mesh3d_cells(0.5, 2, &pts).unwrap();
    let direct = alpha_shape(0.5, &pts);
    assert_eq!(alpha.len(), direct.len());
    assert!(alpha
        .iter()
        .zip(&direct)
        .all(|(a, b)| a.iter().zip(b).all(|(&x, &y)| x as usize == y)));
}
