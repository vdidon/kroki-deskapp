// Reference cells for `src-tauri/src/triangulate/tests.rs`: runs the npm
// modules Plotly bundles on the point sets the Rust tests generate (same
// integer generator, same float operations, no transcendental function — the
// math libraries of V8 and Rust may differ by an ulp) and prints, per case,
// the cell count and an FNV-1a hash of the cells in order.
//
// Needs the original modules (plotly.js bundles them prebuilt):
//   npm pack plotly.js@3.6.0 && tar -xzf plotly.js-3.6.0.tgz package/stackgl_modules
//   cd package/stackgl_modules && npm ci --ignore-scripts --omit=dev
//   node scripts/triangulate_reference.cjs <…>/package/stackgl_modules/node_modules
// `--dump <case>` writes that case's cells, one triangle per line.
"use strict";

const modules = process.argv[2];
if (!modules) {
  console.error("usage: node triangulate_reference.cjs <stackgl_modules/node_modules> [--dump <case>]");
  process.exit(2);
}
const triangulate = require(`${modules}/delaunay-triangulate`);
const alphaShape = require(`${modules}/alpha-shape`);
const dumpCase = process.argv[3] === "--dump" ? process.argv[4] : null;

// mulberry32, as the Rust tests.
function rng(seed) {
  let s = seed >>> 0;
  return () => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = s;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const GEN = {
  ball(n, seed) {
    const r = rng(seed), out = [];
    while (out.length < n) {
      const a = r() * 2 - 1, b = r() * 2 - 1, c = r() * 2 - 1;
      if (a * a + b * b + c * c <= 1) out.push([a, b, c]);
    }
    return out;
  },
  sphere(n, seed) {
    const r = rng(seed), out = [];
    while (out.length < n) {
      const a = r() * 2 - 1, b = r() * 2 - 1, c = r() * 2 - 1;
      const l = Math.sqrt(a * a + b * b + c * c);
      if (l > 0.1 && l <= 1) out.push([a / l, b / l, c / l]);
    }
    return out;
  },
  terrain(n, seed) {
    const r = rng(seed), out = [];
    for (let i = 0; i < n; i++) {
      const x = r() * 6, y = r() * 6;
      out.push([x, y, x * y * 0.1 - x * x * 0.05]);
    }
    return out;
  },
  // Lattice (co-circular / co-spherical everywhere) with duplicated points.
  grid(n, seed) {
    const r = rng(seed), out = [];
    for (let i = 0; i < n; i++) {
      out.push([Math.floor(r() * 9) / 4, Math.floor(r() * 9) / 4, Math.floor(r() * 9) / 4]);
    }
    return out;
  },
};

const CASES = require("./triangulate_cases.json");

function fnv(cells) {
  let h = 0x811c9dc5;
  for (const c of cells) {
    for (const v of c) {
      for (let k = 0; k < 4; k++) {
        h ^= (v >>> (8 * k)) & 0xff;
        h = Math.imul(h, 0x01000193) >>> 0;
      }
    }
  }
  return h >>> 0;
}

for (const c of CASES) {
  const pts = GEN[c.gen](c.n, c.seed);
  let cells;
  if (c.alpha > 0) {
    cells = alphaShape(c.alpha, pts);
  } else {
    const d = c.axis;
    cells = triangulate(pts.map((p) => [p[(d + 1) % 3], p[(d + 2) % 3]]));
  }
  if (dumpCase === c.name) {
    console.log(cells.map((t) => t.join(" ")).join("\n"));
    continue;
  }
  if (!dumpCase) console.log(`${c.name}: ${cells.length} cells, hash 0x${fnv(cells).toString(16).padStart(8, "0")}`);
}
