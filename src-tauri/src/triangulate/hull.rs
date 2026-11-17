//! `incremental-convex-hull` (plotly fork v1.1.0) and the orientation
//! predicate it uses (`robust-orientation` 1.2.1), ported line for line:
//! Clarkson's incremental construction, point location by walking from the
//! last interior cell (`randomSearch` is false in `delaunay-triangulate`, the
//! only caller), same cell creation order, same stable sort of the glue
//! facets. The output — cells, their vertex order and their order — is the
//! JS one: Plotly draws the triangles in that order.

use super::expansion::{determinant, sign, Matrix};

/// Index of the point being inserted, in a cell's vertex list: `-1` upstream.
const PEAK: i64 = -1;

#[derive(Clone)]
struct Simplex {
    vertices: [i64; 5],
    adjacent: [usize; 5],
    boundary: bool,
    last_visited: i64,
}

impl Simplex {
    fn new(vertices: [i64; 5], adjacent: [usize; 5], boundary: bool) -> Self {
        Simplex {
            vertices,
            adjacent,
            boundary,
            last_visited: -1,
        }
    }

    fn flip(&mut self) {
        self.vertices.swap(0, 1);
        self.adjacent.swap(0, 1);
    }
}

struct GlueFacet {
    vertices: [i64; 4],
    len: usize,
    cell: usize,
    index: usize,
}

/// `compareCells` of `simplicial-complex` (topology.js), cells of 2 or 3
/// vertices (glue facets in dimension 3 and 4). Returns the JS number.
fn compare_cells(a: &[i64], b: &[i64]) -> i64 {
    let t = a.len() as i64 - b.len() as i64;
    if t != 0 {
        return t;
    }
    match a.len() {
        0 => 0,
        1 => a[0] - b[0],
        2 => {
            let d = a[0] + a[1] - b[0] - b[1];
            if d != 0 {
                return d;
            }
            a[0].min(a[1]) - b[0].min(b[1])
        }
        3 => {
            let l1 = a[0] + a[1];
            let m1 = b[0] + b[1];
            let d = l1 + a[2] - (m1 + b[2]);
            if d != 0 {
                return d;
            }
            let l0 = a[0].min(a[1]);
            let m0 = b[0].min(b[1]);
            let d = l0.min(a[2]) - m0.min(b[2]);
            if d != 0 {
                return d;
            }
            (l0 + a[2]).min(l1) - (m0 + b[2]).min(m1)
        }
        _ => {
            // Upstream sorts copies as *strings* here (`Array.prototype.sort`
            // without comparator); never reached: facets have at most 3 vertices.
            unreachable!("glue facets have at most 3 vertices")
        }
    }
}

/// Machine epsilon of `robust-orientation` (2^-53).
const EPSILON: f64 = 1.110_223_024_625_156_5e-16;
const ERRBOUND4: f64 = (7.0 + 56.0 * EPSILON) * EPSILON;

/// Orientation of `d + 1` points in dimension `d` (3 or 4): only the sign is
/// used upstream (`< 0`, `> 0`, `=== 0`), and the sign is exact both there
/// and here, so any exact method gives the same answer. `robust-orientation`'s
/// sign convention is that of `det[p_i | 1]` (checked on 2 × 2000 random
/// cases against the npm module).
fn orient(pts: &[&[f64]]) -> f64 {
    match pts.len() {
        4 => orient4(pts[0], pts[1], pts[2], pts[3]),
        5 => orient5(pts),
        n => unreachable!("orientation of {n} points"),
    }
}

/// `orientation4` of `robust-orientation`, filter included (its float
/// determinant is returned as is when the filter accepts it).
fn orient4(a: &[f64], b: &[f64], c: &[f64], d: &[f64]) -> f64 {
    let adx = a[0] - d[0];
    let bdx = b[0] - d[0];
    let cdx = c[0] - d[0];
    let ady = a[1] - d[1];
    let bdy = b[1] - d[1];
    let cdy = c[1] - d[1];
    let adz = a[2] - d[2];
    let bdz = b[2] - d[2];
    let cdz = c[2] - d[2];
    let bdxcdy = bdx * cdy;
    let cdxbdy = cdx * bdy;
    let cdxady = cdx * ady;
    let adxcdy = adx * cdy;
    let adxbdy = adx * bdy;
    let bdxady = bdx * ady;
    let det = adz * (bdxcdy - cdxbdy) + bdz * (cdxady - adxcdy) + cdz * (adxbdy - bdxady);
    let permanent = (bdxcdy.abs() + cdxbdy.abs()) * adz.abs()
        + (cdxady.abs() + adxcdy.abs()) * bdz.abs()
        + (adxbdy.abs() + bdxady.abs()) * cdz.abs();
    let tol = ERRBOUND4 * permanent;
    if det > tol || -det > tol {
        return det;
    }
    exact_orient(&[a, b, c, d])
}

/// Orientation of 5 points in 4D. Upstream evaluates it exactly every time
/// (no filter); a float filter decides first here when it can prove the sign:
/// `det[p_i | 1] = det(p_i − p_4)` (i < 4), expanded by complementary 2×2
/// minors. At most 9 roundings on any path (difference, product, minor,
/// product, 5 sums): error ≤ γ₉·permanent ≈ 1.0e-15·permanent; the 1e-14
/// bound leaves a ×10 margin. Outside normal magnitudes (underflow of the
/// products, overflow) the exact path decides.
fn orient5(pts: &[&[f64]]) -> f64 {
    let p4 = pts[4];
    let mut m = [[0.0f64; 4]; 4];
    for i in 0..4 {
        for j in 0..4 {
            m[i][j] = pts[i][j] - p4[j];
        }
    }
    let minor = |r0: usize, r1: usize, a: usize, b: usize| {
        (
            m[r0][a] * m[r1][b] - m[r0][b] * m[r1][a],
            (m[r0][a] * m[r1][b]).abs() + (m[r0][b] * m[r1][a]).abs(),
        )
    };
    let pairs = [
        (0, 1, 2, 3, 1.0),
        (0, 2, 1, 3, -1.0),
        (0, 3, 1, 2, 1.0),
        (1, 2, 0, 3, 1.0),
        (1, 3, 0, 2, -1.0),
        (2, 3, 0, 1, 1.0),
    ];
    let mut det = 0.0;
    let mut permanent = 0.0;
    for (a, b, c, d, s) in pairs {
        let (top, top_abs) = minor(0, 1, a, b);
        let (bottom, bottom_abs) = minor(2, 3, c, d);
        det += s * top * bottom;
        permanent += top_abs * bottom_abs;
    }
    let tol = 1e-14 * permanent;
    if permanent.is_finite() && permanent > 1e-200 && (det > tol || -det > tol) {
        return det;
    }
    exact_orient(pts)
}

/// Exact `det[p_i | 1]`, sign only (largest component of the expansion).
fn exact_orient(pts: &[&[f64]]) -> f64 {
    let n = pts.len();
    let mut m: Matrix = [[0.0; 5]; 5];
    for (i, p) in pts.iter().enumerate() {
        m[i][..n - 1].copy_from_slice(&p[..n - 1]);
        m[i][n - 1] = 1.0;
    }
    sign(&determinant(&m, n))
}

/// Points of dimension `dim` (3 or 4), flattened.
pub struct Points<'a> {
    pub dim: usize,
    pub coords: &'a [f64],
}

impl Points<'_> {
    fn get(&self, i: usize) -> &[f64] {
        &self.coords[i * self.dim..(i + 1) * self.dim]
    }

    fn len(&self) -> usize {
        self.coords.len() / self.dim
    }
}

struct Triangulation<'a> {
    d: usize,
    points: &'a Points<'a>,
    simplices: Vec<Simplex>,
    interior: Vec<usize>,
}

impl<'a> Triangulation<'a> {
    /// Point of a cell vertex, `point` for the peak (`-1`).
    fn vertex(&self, v: i64, point: usize) -> &'a [f64] {
        self.points.get(if v < 0 { point } else { v as usize })
    }

    fn orient_cell(&self, cell: usize, point: usize) -> f64 {
        let mut tuple: [&[f64]; 5] = [&[]; 5];
        for (j, t) in tuple.iter_mut().enumerate().take(self.d + 1) {
            *t = self.vertex(self.simplices[cell].vertices[j], point);
        }
        orient(&tuple[..=self.d])
    }

    fn handle_boundary_degeneracy(&mut self, cell: usize, point: usize) -> Option<usize> {
        let d = self.d;
        let n = point as i64;
        let mut to_visit = vec![cell];
        self.simplices[cell].last_visited = -n;
        while let Some(cell) = to_visit.pop() {
            for i in 0..=d {
                let neighbor = self.simplices[cell].adjacent[i];
                if !self.simplices[neighbor].boundary || self.simplices[neighbor].last_visited <= -n
                {
                    continue;
                }
                let o = self.orient_cell(neighbor, point);
                if o > 0.0 {
                    return Some(neighbor);
                }
                self.simplices[neighbor].last_visited = -n;
                if o == 0.0 {
                    to_visit.push(neighbor);
                }
            }
        }
        None
    }

    fn walk(&mut self, point: usize) -> Option<usize> {
        let n = point as i64;
        let d = self.d;
        let mut cell = self.interior[self.interior.len() - 1];
        'outer: while !self.simplices[cell].boundary {
            let cell_verts = self.simplices[cell].vertices;
            let cell_adj = self.simplices[cell].adjacent;
            let mut tuple: [&[f64]; 5] = [&[]; 5];
            for i in 0..=d {
                tuple[i] = self.points.get(cell_verts[i] as usize);
            }
            self.simplices[cell].last_visited = n;
            for i in 0..=d {
                let neighbor = cell_adj[i];
                if self.simplices[neighbor].last_visited >= n {
                    continue;
                }
                let prev = tuple[i];
                tuple[i] = self.points.get(point);
                let o = orient(&tuple[..=d]);
                tuple[i] = prev;
                if o < 0.0 {
                    cell = neighbor;
                    continue 'outer;
                } else if !self.simplices[neighbor].boundary {
                    self.simplices[neighbor].last_visited = n;
                } else {
                    self.simplices[neighbor].last_visited = -n;
                }
            }
            return None;
        }
        Some(cell)
    }

    fn add_peaks(&mut self, point: usize, cell: usize) {
        let n = point as i64;
        let d = self.d;
        let mut to_visit = vec![cell];

        self.simplices[cell].last_visited = n;
        let i_peak = self.simplices[cell].vertices[..=d]
            .iter()
            .position(|&v| v == PEAK);
        if let Some(i) = i_peak {
            self.simplices[cell].vertices[i] = n;
        }
        self.simplices[cell].boundary = false;
        self.interior.push(cell);

        let mut glue: Vec<GlueFacet> = Vec::new();

        while let Some(cell) = to_visit.pop() {
            let Some(index_of_n) = self.simplices[cell].vertices[..=d]
                .iter()
                .position(|&v| v == n)
            else {
                continue;
            };
            for i in 0..=d {
                if i == index_of_n {
                    continue;
                }
                let neighbor = self.simplices[cell].adjacent[i];
                if !self.simplices[neighbor].boundary || self.simplices[neighbor].last_visited >= n
                {
                    continue;
                }
                if self.simplices[neighbor].last_visited != -n {
                    let nv = self.simplices[neighbor].vertices;
                    let index_of_neg1 = nv[..=d].iter().rposition(|&v| v < 0).unwrap_or(0);
                    let o = self.orient_cell(neighbor, point);
                    if o > 0.0 {
                        let nb = &mut self.simplices[neighbor];
                        nb.vertices[index_of_neg1] = n;
                        nb.boundary = false;
                        nb.last_visited = n;
                        self.interior.push(neighbor);
                        to_visit.push(neighbor);
                        continue;
                    }
                    self.simplices[neighbor].last_visited = -n;
                }

                // Otherwise, replace the neighbor with a new face.
                let c = &self.simplices[cell];
                let ncell = self.simplices.len();
                self.simplices
                    .push(Simplex::new(c.vertices, c.adjacent, true));

                let Some(opposite) = self.simplices[neighbor].adjacent[..=d]
                    .iter()
                    .position(|&a| a == cell)
                else {
                    continue;
                };
                self.simplices[neighbor].adjacent[opposite] = ncell;
                self.simplices[ncell].adjacent[index_of_n] = neighbor;

                self.simplices[ncell].vertices[i] = PEAK;
                self.simplices[ncell].adjacent[i] = cell;
                self.simplices[cell].adjacent[i] = ncell;

                self.simplices[ncell].flip();

                let vverts = self.simplices[ncell].vertices;
                for j in 0..=d {
                    let uu = vverts[j];
                    if uu < 0 || uu == n {
                        continue;
                    }
                    let mut nface = [0i64; 4];
                    let mut nptr = 0;
                    for (k, &vv) in vverts[..=d].iter().enumerate() {
                        if vv < 0 || k == j {
                            continue;
                        }
                        nface[nptr] = vv;
                        nptr += 1;
                    }
                    glue.push(GlueFacet {
                        vertices: nface,
                        len: nptr,
                        cell: ncell,
                        index: j,
                    });
                }
            }
        }

        // Stable, like V8's TimSort: equal facets keep their creation order.
        glue.sort_by(|a, b| compare_cells(&a.vertices[..a.len], &b.vertices[..b.len]).cmp(&0));

        let mut i = 0;
        while i + 1 < glue.len() {
            let (a, b) = (&glue[i], &glue[i + 1]);
            self.simplices[a.cell].adjacent[a.index] = b.cell;
            self.simplices[b.cell].adjacent[b.index] = a.cell;
            i += 2;
        }
    }

    fn insert(&mut self, point: usize) {
        let Some(mut cell) = self.walk(point) else {
            return;
        };
        let o = self.orient_cell(cell, point);
        if o < 0.0 {
            return;
        } else if o == 0.0 {
            match self.handle_boundary_degeneracy(cell, point) {
                Some(c) => cell = c,
                None => return,
            }
        }
        self.add_peaks(point, cell);
    }

    fn boundary(&self) -> Vec<Vec<usize>> {
        let d = self.d;
        let mut out = Vec::new();
        for c in &self.simplices {
            if !c.boundary {
                continue;
            }
            let mut bcell = Vec::with_capacity(d);
            let mut parity = 0;
            for (j, &v) in c.vertices[..=d].iter().enumerate() {
                if v >= 0 {
                    bcell.push(v as usize);
                } else {
                    parity = j & 1;
                }
            }
            if parity == (d & 1) {
                bcell.swap(0, 1);
            }
            out.push(bcell);
        }
        out
    }
}

/// `incrementalConvexHull(points, false)`: boundary cells of the hull, `None`
/// where upstream throws (fewer than `d + 1` points, degenerate first simplex).
pub fn convex_hull(points: &Points) -> Option<Vec<Vec<usize>>> {
    let d = points.dim;
    let n = points.len();
    if n <= d {
        return None;
    }
    let initial: Vec<&[f64]> = (0..=d).map(|i| points.get(i)).collect();
    let o = orient(&initial);
    if o == 0.0 {
        return None;
    }
    let mut initial_coords = [0i64; 5];
    for (i, c) in initial_coords.iter_mut().enumerate().take(d + 1) {
        *c = i as i64;
    }
    if o < 0.0 {
        initial_coords[0] = 1;
        initial_coords[1] = 0;
    }

    // Cells 0..=d: boundary faces; d + 1: the initial cell (upstream `list`).
    let initial_cell = d + 1;
    let mut simplices: Vec<Simplex> = Vec::with_capacity(8 * n);
    for i in 0..=d {
        let mut verts = initial_coords;
        verts[i] = PEAK;
        verts.swap(0, 1);
        simplices.push(Simplex::new(verts, [0; 5], true));
    }
    let mut adjacent = [0usize; 5];
    for (i, a) in adjacent.iter_mut().enumerate().take(d + 1) {
        *a = i;
    }
    simplices.push(Simplex::new(initial_coords, adjacent, false));
    for i in 0..=d {
        for j in 0..=d {
            let v = simplices[i].vertices[j];
            if v < 0 {
                simplices[i].adjacent[j] = initial_cell;
                continue;
            }
            for k in 0..=d {
                if !simplices[k].vertices[..=d].contains(&v) {
                    simplices[i].adjacent[j] = k;
                }
            }
        }
    }

    let mut t = Triangulation {
        d,
        points,
        simplices,
        interior: vec![initial_cell],
    };
    for i in d + 1..n {
        t.insert(i);
    }
    Some(t.boundary())
}
