//! Exact floating-point expansion arithmetic, ported operation for operation from
//! the npm modules Plotly bundles (`stackgl_modules` of plotly.js 3.6.0):
//! `two-product` 1.0.2, `two-sum` 1.0.0, `robust-sum` 1.0.0, `robust-scale`
//! 1.0.2, `robust-compress` 1.0.0, `robust-determinant` (plotly fork v1.2.2).
//!
//! Not merely "exact": the expansions produced — component values **and**
//! order — are the JS ones, because `circumcenter` sums the components of a
//! solution in floating point, so two exact representations of the same value
//! could round differently. Same operations, same order, no fused multiply-add
//! (Rust never contracts `a * b + c` on its own): bit-identical results.

/// JS truthiness of a number: non-zero and not NaN (`if (y)`).
#[inline]
fn truthy(x: f64) -> bool {
    x != 0.0 && !x.is_nan()
}

const SPLITTER: f64 = 134_217_729.0; // 2^27 + 1

/// `two-product`: `[low, high]` with `a * b = high + low` exactly.
#[inline]
pub fn two_product(a: f64, b: f64) -> [f64; 2] {
    let x = a * b;

    let c = SPLITTER * a;
    let abig = c - a;
    let ahi = c - abig;
    let alo = a - ahi;

    let d = SPLITTER * b;
    let bbig = d - b;
    let bhi = d - bbig;
    let blo = b - bhi;

    let err1 = x - (ahi * bhi);
    let err2 = err1 - (alo * bhi);
    let err3 = err2 - (ahi * blo);

    let y = alo * blo - err3;
    [y, x]
}

/// `two-sum` (named `fastTwoSum` upstream, but it is Knuth's two-sum).
#[inline]
fn two_sum(a: f64, b: f64) -> [f64; 2] {
    let x = a + b;
    let bv = x - a;
    let av = x - bv;
    let br = b - bv;
    let ar = a - av;
    [ar + br, x]
}

/// Expansion: components in increasing magnitude, as the JS arrays.
pub type Expansion = Vec<f64>;

/// `two-product` as `robust-determinant` uses it: always two components.
#[inline]
pub fn prod(a: f64, b: f64) -> Expansion {
    two_product(a, b).to_vec()
}

fn scalar_scalar(a: f64, b: f64) -> Expansion {
    let x = a + b;
    let bv = x - a;
    let av = x - bv;
    let br = b - bv;
    let ar = a - av;
    let y = ar + br;
    if truthy(y) {
        return vec![y, x];
    }
    vec![x]
}

/// `robust-sum` (`linearExpansionSum`).
pub fn sum(e: &[f64], f: &[f64]) -> Expansion {
    let ne = e.len();
    let nf = f.len();
    if ne == 1 && nf == 1 {
        return scalar_scalar(e[0], f[0]);
    }
    let mut g = Vec::with_capacity(ne + nf);
    let mut eptr = 0;
    let mut fptr = 0;
    let mut ei = e[eptr];
    let mut ea = ei.abs();
    let mut fi = f[fptr];
    let mut fa = fi.abs();
    let a;
    let b;
    if ea < fa {
        b = ei;
        eptr += 1;
        if eptr < ne {
            ei = e[eptr];
            ea = ei.abs();
        }
    } else {
        b = fi;
        fptr += 1;
        if fptr < nf {
            fi = f[fptr];
            fa = fi.abs();
        }
    }
    if (eptr < ne && ea < fa) || (fptr >= nf) {
        a = ei;
        eptr += 1;
        if eptr < ne {
            ei = e[eptr];
            ea = ei.abs();
        }
    } else {
        a = fi;
        fptr += 1;
        if fptr < nf {
            fi = f[fptr];
            fa = fi.abs();
        }
    }
    let mut x = a + b;
    let mut bv = x - a;
    let mut y = b - bv;
    let mut q0 = y;
    let mut q1 = x;
    // One step of the main loops: `a` absorbed into (q0, q1).
    macro_rules! step {
        ($a:expr) => {{
            let a = $a;
            let b = q0;
            x = a + b;
            bv = x - a;
            y = b - bv;
            if truthy(y) {
                g.push(y);
            }
            let _x = q1 + x;
            let _bv = _x - q1;
            let _av = _x - _bv;
            let _br = x - _bv;
            let _ar = q1 - _av;
            q0 = _ar + _br;
            q1 = _x;
        }};
    }
    while eptr < ne && fptr < nf {
        let a;
        if ea < fa {
            a = ei;
            eptr += 1;
            if eptr < ne {
                ei = e[eptr];
                ea = ei.abs();
            }
        } else {
            a = fi;
            fptr += 1;
            if fptr < nf {
                fi = f[fptr];
                fa = fi.abs();
            }
        }
        step!(a);
    }
    while eptr < ne {
        step!(ei);
        eptr += 1;
        if eptr < ne {
            ei = e[eptr];
        }
    }
    while fptr < nf {
        step!(fi);
        fptr += 1;
        if fptr < nf {
            fi = f[fptr];
        }
    }
    if truthy(q0) {
        g.push(q0);
    }
    if truthy(q1) {
        g.push(q1);
    }
    if g.is_empty() {
        g.push(0.0);
    }
    g
}

/// `robust-scale` (`scaleLinearExpansion`).
pub fn scale(e: &[f64], s: f64) -> Expansion {
    let n = e.len();
    if n == 1 {
        let ts = two_product(e[0], s);
        if truthy(ts[0]) {
            return ts.to_vec();
        }
        return vec![ts[1]];
    }
    let mut g = Vec::with_capacity(2 * n);
    let mut q = two_product(e[0], s);
    if truthy(q[0]) {
        g.push(q[0]);
    }
    for &ei in &e[1..] {
        let t = two_product(ei, s);
        let pq = q[1];
        q = two_sum(pq, t[0]);
        if truthy(q[0]) {
            g.push(q[0]);
        }
        let a = t[1];
        let b = q[1];
        let x = a + b;
        let bv = x - a;
        let y = b - bv;
        q[1] = x;
        if truthy(y) {
            g.push(y);
        }
    }
    if truthy(q[1]) {
        g.push(q[1]);
    }
    if g.is_empty() {
        g.push(0.0);
    }
    g
}

/// `robust-compress`, in place like the JS.
pub fn compress(e: &mut Expansion) {
    let m = e.len();
    let mut q_acc = e[m - 1];
    let mut bottom = m;
    for i in (0..m.saturating_sub(1)).rev() {
        let a = q_acc;
        let b = e[i];
        q_acc = a + b;
        let bv = q_acc - a;
        let q = b - bv;
        if truthy(q) {
            bottom -= 1;
            e[bottom] = q_acc;
            q_acc = q;
        }
    }
    let mut top = 0;
    for i in bottom..m {
        let a = e[i];
        let b = q_acc;
        q_acc = a + b;
        let bv = q_acc - a;
        let q = b - bv;
        if truthy(q) {
            e[top] = q;
            top += 1;
        }
    }
    e[top] = q_acc;
    top += 1;
    e.truncate(top);
}

/// Square matrix of at most 5×5, row-major.
pub type Matrix = [[f64; 5]; 5];

/// Laplace minors of a matrix: entry `r * 32 + mask` = minor on rows `r..n`
/// and the columns of `mask` (`n - r` of them), with the expression tree of
/// `robust-determinant` — first-row expansion, alternating signs folded into
/// the scale factor, terms combined by a balanced split (`floor(n/2)` first),
/// checked against the generated JS for n = 2..5.
///
/// Upstream recomputes each minor every time it appears (85 minors for a
/// 5×5); a minor is a pure function of its rows and columns, so computing
/// each once gives the very same expansions (26 for a 5×5).
type Minors = Vec<Option<Expansion>>;

/// Fills the minors bottom-up. With `base = (minors of A, k)`, `m` is A with
/// column `k` replaced: the minors without column `k` are A's, read from
/// `base` instead of being recomputed (Cramer's rule shares most of them).
fn minors(m: &Matrix, n: usize, base: Option<(&Minors, usize)>) -> Minors {
    fn get<'a>(
        own: &'a Minors,
        base: Option<(&'a Minors, usize)>,
        r: usize,
        mask: usize,
    ) -> &'a [f64] {
        let table = match base {
            Some((b, k)) if mask & (1 << k) == 0 => b,
            _ => own,
        };
        table[r * 32 + mask]
            .as_deref()
            .expect("minor computed at the level below")
    }
    let mut table: Minors = vec![None; n * 32];
    for r in (0..n - 1).rev() {
        let size = n - r;
        for mask in 0..(1usize << n) {
            if mask.count_ones() as usize != size {
                continue;
            }
            if let Some((_, k)) = base {
                if mask & (1 << k) == 0 {
                    continue;
                }
            }
            let mut cols = [0usize; 5];
            let mut len = 0;
            for c in 0..n {
                if mask & (1 << c) != 0 {
                    cols[len] = c;
                    len += 1;
                }
            }
            let e = if size == 2 {
                let (c0, c1) = (cols[0], cols[1]);
                sum(
                    &prod(m[r][c0], m[r + 1][c1]),
                    &prod(-m[r][c1], m[r + 1][c0]),
                )
            } else {
                let terms: Vec<Expansion> = cols[..len]
                    .iter()
                    .enumerate()
                    .map(|(i, &c)| {
                        let factor = if i % 2 == 1 { -m[r][c] } else { m[r][c] };
                        scale(get(&table, base, r + 1, mask & !(1 << c)), factor)
                    })
                    .collect();
                balanced(&terms)
            };
            table[r * 32 + mask] = Some(e);
        }
    }
    table
}

fn balanced(terms: &[Expansion]) -> Expansion {
    if terms.len() == 1 {
        return terms[0].clone();
    }
    let h = terms.len() / 2;
    sum(&balanced(&terms[..h]), &balanced(&terms[h..]))
}

/// The full determinant out of its minors, compressed.
fn top(table: &Minors, n: usize) -> Expansion {
    let mut e = table[(1 << n) - 1].clone().expect("full minor");
    compress(&mut e);
    e
}

/// `robust-determinant` of the leading `n`×`n` block (n ≤ 5), compressed.
pub fn determinant(m: &Matrix, n: usize) -> Expansion {
    match n {
        0 => vec![0.0],
        1 => vec![m[0][0]],
        _ => top(&minors(m, n, None), n),
    }
}

/// `robust-linear-solve` (Cramer, 2 ≤ n ≤ 5): the numerators of the first
/// `wanted` unknowns — `det(A)` with column `k` replaced by `b` — and `det(A)`.
pub fn cramer(a: &Matrix, b: &[f64; 5], n: usize, wanted: usize) -> (Vec<Expansion>, Expansion) {
    let base = minors(a, n, None);
    let numerators = (0..wanted)
        .map(|k| {
            let mut m = *a;
            for (row, &bk) in m.iter_mut().zip(b).take(n) {
                row[k] = bk;
            }
            top(&minors(&m, n, Some((&base, k))), n)
        })
        .collect();
    (numerators, top(&base, n))
}

/// Sign of an expansion: that of its largest component (non-overlapping,
/// zero components eliminated).
#[inline]
pub fn sign(e: &[f64]) -> f64 {
    e[e.len() - 1]
}
