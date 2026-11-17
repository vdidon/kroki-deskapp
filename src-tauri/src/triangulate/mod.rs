//! Triangulation of Plotly `mesh3d` traces given without `i`/`j`/`k`:
//! `alphahull > 0` (alpha shape) and `alphahull < 0` (2D Delaunay on the plane
//! orthogonal to `delaunayaxis`). Port of the JS modules Plotly bundles
//! (`stackgl_modules` of plotly.js 3.6.0): `delaunay-triangulate` 1.1.6,
//! `incremental-convex-hull` (plotly fork v1.1.0), `alpha-shape` 1.0.0,
//! `alpha-complex` 1.0.0, `circumradius` 1.0.0, `circumcenter` 1.0.0,
//! `robust-linear-solve` (plotly fork v1.1.2), `simplicial-complex-boundary`
//! 1.0.1 (`boundary-cells` 2.0.2, `reduce-simplicial-complex` 1.0.0).
//!
//! The arithmetic stays exact where upstream is exact (orientations, the
//! linear solve of the circumcenter), and every floating-point operation is
//! done in the JS order: the cells — and their order, which Plotly draws in
//! — are identical to Plotly's own. `alphahull = 0` (convex hull) is not
//! ported: Plotly's is already fast.
//!
//! Plotly runs these on the main thread: an alpha shape of 4 000 points took
//! ~10 s (exact circumradius of every Delaunay tetrahedron), a Delaunay of
//! 50 000 points ~0.6 s (measured 2026-11-17).

mod expansion;
mod hull;

use expansion::{cramer, Matrix};
use hull::{convex_hull, Points};

/// `compareLifted` of `delaunay-triangulate`: descending lexicographic order,
/// by the first non-zero coordinate difference (a JS number used as the sort
/// comparator's result).
fn compare_lifted(a: &[f64], b: &[f64]) -> std::cmp::Ordering {
    for (x, y) in a.iter().zip(b) {
        let s = y - x;
        if s != 0.0 && !s.is_nan() {
            return if s > 0.0 {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Less
            };
        }
    }
    std::cmp::Ordering::Equal
}

/// `delaunay-triangulate(points)` for `dim` = 2 or 3 (flattened points):
/// cells of `dim + 1` point indices.
fn triangulate(dim: usize, points: &[f64]) -> Vec<Vec<usize>> {
    let n = points.len() / dim;
    if n == 0 {
        return Vec::new();
    }
    let lifted_dim = dim + 1;
    // Lift points, sort.
    let mut lifted: Vec<(Vec<f64>, usize)> = Vec::with_capacity(n);
    let mut upper = 1.0f64;
    for i in 0..n {
        let p = &points[i * dim..(i + 1) * dim];
        let mut x = Vec::with_capacity(lifted_dim);
        let mut l = 0.0;
        for &v in p {
            x.push(v);
            l += v * v;
        }
        x.push(l);
        lifted.push((x, i));
        upper = l.max(upper);
    }
    // `uniq(lifted, compareLifted)`: stable sort (V8's TimSort is stable too,
    // and the comparator is a consistent total order on finite points), then
    // consecutive duplicates removed, first kept.
    lifted.sort_by(|a, b| compare_lifted(&a.0, &b.0));
    lifted.dedup_by(|a, b| compare_lifted(&a.0, &b.0) == std::cmp::Ordering::Equal);

    // Steiner points at the top, then the lifted points. Upstream writes d + 2
    // Steiner points into `dpoints[0..=d+1]`, then the first lifted point
    // overwrites `dpoints[d+1]`: only d + 1 of them survive (`x[d] = 1` never
    // does). Reproduced, it changes the cells' vertex order.
    let n = lifted.len();
    let u = ((dim + 1) * (dim + 1)) as f64 * upper;
    let mut coords = Vec::with_capacity((n + dim + 1) * lifted_dim);
    let mut index: Vec<i64> = Vec::with_capacity(n + dim + 1);
    let mut y = vec![0.0; lifted_dim];
    y[dim] = u;
    coords.extend_from_slice(&y);
    index.push(-1);
    for i in 0..dim {
        let mut x = y.clone();
        x[i] = 1.0;
        coords.extend_from_slice(&x);
        index.push(-1);
    }
    for (p, i) in &lifted {
        coords.extend_from_slice(p);
        index.push(*i as i64);
    }

    let Some(hull) = convex_hull(&Points {
        dim: lifted_dim,
        coords: &coords,
    }) else {
        return Vec::new();
    };
    let mut cells: Vec<Vec<usize>> = hull
        .into_iter()
        .filter_map(|cell| {
            cell.iter()
                .map(|&v| usize::try_from(index[v]).ok())
                .collect::<Option<Vec<usize>>>()
        })
        .collect();
    if dim & 1 == 1 {
        for c in &mut cells {
            c.swap(0, 1);
        }
    }
    cells
}

/// `circumradius` of a tetrahedron: `circumcenter` solves its barycentric
/// system exactly (`robust-linear-solve`, Cramer with exact determinants),
/// then sums each solution's components in floating point.
fn circumradius(p: [[f64; 3]; 4]) -> f64 {
    let dot = |a: &[f64; 3], b: &[f64; 3]| {
        let mut s = 0.0;
        for k in 0..3 {
            s += a[k] * b[k];
        }
        s
    };
    const N: usize = 4;
    let mut a: Matrix = [[1.0; 5]; 5];
    let mut b = [1.0f64; 5];
    a[N][N] = 0.0;
    for i in 0..N {
        for j in 0..=i {
            let v = 2.0 * dot(&p[i], &p[j]);
            a[i][j] = v;
            a[j][i] = v;
        }
        b[i] = dot(&p[i], &p[i]);
    }
    let comp_sum = |e: &[f64]| {
        let mut s = 0.0;
        for &c in e {
            s += c;
        }
        s
    };
    // Upstream solves for all N + 1 unknowns; the last numerator is unused,
    // and each numerator is computed on its own: skipping it changes nothing.
    let (numerators, det) = cramer(&a, &b, N + 1, N);
    let denom = comp_sum(&det);
    let mut weights = [0.0f64; N];
    for (w, x) in weights.iter_mut().zip(&numerators) {
        *w = comp_sum(x) / denom;
    }
    let mut center = [0.0f64; 3];
    for i in 0..N {
        for j in 0..3 {
            center[j] += p[i][j] * weights[i];
        }
    }
    let mut avg = 0.0;
    for pi in &p {
        for j in 0..3 {
            let t = pi[j] - center[j];
            avg += t * t; // `Math.pow(t, 2)`: identical in V8 (checked on 10^7 draws)
        }
    }
    (avg / N as f64).sqrt()
}

/// `cell-orientation` of a triangle.
fn cell_orientation(s: &[usize; 3]) -> i32 {
    let mut p = 1;
    for i in 1..3 {
        for j in 0..i {
            if s[i] < s[j] {
                p = -p;
            } else if s[j] == s[i] {
                return 0;
            }
        }
    }
    p
}

/// `compare-cell` on triangles (same formula as `simplicial-complex`'s).
fn compare_triangles(a: &[usize; 3], b: &[usize; 3]) -> i64 {
    let (a, b) = (a.map(|v| v as i64), b.map(|v| v as i64));
    let l1 = a[0] + a[1];
    let m1 = b[0] + b[1];
    let t = l1 + a[2] - (m1 + b[2]);
    if t != 0 {
        return t;
    }
    let l0 = a[0].min(a[1]);
    let m0 = b[0].min(b[1]);
    let d = l0.min(a[2]) - m0.min(b[2]);
    if d != 0 {
        return d;
    }
    (l0 + a[2]).min(l1) - (m0 + b[2]).min(m1)
}

/// `alpha-shape(alpha, points)` = boundary of the alpha complex.
fn alpha_shape(alpha: f64, points: &[f64]) -> Vec<[usize; 3]> {
    let cells = triangulate(3, points);
    let p = |i: usize| [points[3 * i], points[3 * i + 1], points[3 * i + 2]];

    // `alpha-complex`: the cells with `circumradius * alpha < 1`. Each test is
    // independent: spread over the cores, order kept.
    let keep: Vec<bool> = {
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(16);
        let chunk = cells.len().div_ceil(threads).max(1);
        std::thread::scope(|scope| {
            let handles: Vec<_> = cells
                .chunks(chunk)
                .map(|part| {
                    scope.spawn(move || {
                        part.iter()
                            .map(|c| {
                                circumradius([p(c[0]), p(c[1]), p(c[2]), p(c[3])]) * alpha < 1.0
                            })
                            .collect::<Vec<bool>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().expect("circumradius thread"))
                .collect()
        })
    };

    // `boundary-cells`: every face of every kept cell, odd faces flipped.
    let mut faces: Vec<[usize; 3]> = Vec::new();
    for (c, _) in cells.iter().zip(&keep).filter(|(_, &k)| k) {
        for j in 0..4 {
            let mut b = [0usize; 3];
            let mut q = 0;
            for (k, &v) in c.iter().enumerate() {
                if k != j {
                    b[q] = v;
                    q += 1;
                }
            }
            if j & 1 == 1 {
                b.swap(0, 1);
            }
            faces.push(b);
        }
    }

    // `reduce-simplicial-complex`: sort by (cell, orientation), drop each
    // face seen twice with opposite orientations (interior faces).
    faces.sort_by(|a, b| {
        let t = compare_triangles(a, b);
        let t = if t != 0 {
            t
        } else {
            (cell_orientation(a) - cell_orientation(b)) as i64
        };
        t.cmp(&0)
    });
    let mut out: Vec<[usize; 3]> = Vec::with_capacity(faces.len());
    for c in faces {
        let o = cell_orientation(&c);
        if o == 0 {
            continue;
        }
        if let Some(f) = out.last() {
            if compare_triangles(&c, f) == 0 && cell_orientation(f) != o {
                out.pop();
                continue;
            }
        }
        out.push(c);
    }
    out
}

/// Magnitudes for which the exact arithmetic neither overflows nor
/// underflows, on either side (upstream and here). Plotly's mesh3d positions
/// are scaled to the scene (`dataScale`, ~unit range): far inside.
fn in_safe_range(v: f64) -> bool {
    v == 0.0 || (1e-50..=1e50).contains(&v.abs())
}

/// Cells of a `mesh3d` trace without `i`/`j`/`k` and with `alphahull ≠ 0`,
/// from the positions Plotly computed (`[x, y, z]` per vertex, scaled):
/// `None` when the JS chain must decide (convex hull, non-finite or extreme
/// coordinates — there, upstream's rounding could differ from ours).
pub fn mesh3d_cells(
    alphahull: f64,
    delaunay_axis: usize,
    positions: &[f64],
) -> Option<Vec<[u32; 3]>> {
    if alphahull == 0.0
        || alphahull.is_nan()
        || !positions.len().is_multiple_of(3)
        || delaunay_axis > 2
    {
        return None;
    }
    if !positions.iter().all(|&v| v.is_finite() && in_safe_range(v)) {
        return None;
    }
    let to_u32 = |c: &[usize]| -> Option<[u32; 3]> {
        Some([
            u32::try_from(c[0]).ok()?,
            u32::try_from(c[1]).ok()?,
            u32::try_from(c[2]).ok()?,
        ])
    };
    if alphahull > 0.0 {
        return alpha_shape(alphahull, positions)
            .iter()
            .map(|c| to_u32(c))
            .collect();
    }
    // `delaunayCells`: the two coordinates after the axis, in cyclic order.
    let n = positions.len() / 3;
    let (u, v) = ((delaunay_axis + 1) % 3, (delaunay_axis + 2) % 3);
    let mut plane = Vec::with_capacity(2 * n);
    for i in 0..n {
        plane.push(positions[3 * i + u]);
        plane.push(positions[3 * i + v]);
    }
    triangulate(2, &plane).iter().map(|c| to_u32(c)).collect()
}

#[cfg(test)]
mod tests;
