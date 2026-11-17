// @ts-check
// Triangulation of Plotly `mesh3d` traces built in Rust (`src-tauri/src/triangulate/`).
//
// A `mesh3d` given without `i`/`j`/`k` is triangulated by Plotly on the main
// thread: alpha shape (`alphahull > 0`; ~10 s for 4 000 points, exact
// circumradius of every tetrahedron) or 2D Delaunay (`alphahull < 0`; ~0.6 s
// for 50 000 points). The backend runs a line-for-line port of the same JS —
// same exact arithmetic, same cells in the same order — off the main thread.
// `scripts/patch_plotly.py` (patch 6) asks `window.__kdMeshCells` first, with
// the positions Plotly computed (data coordinates scaled to the scene):
//
// 1. during a collection (`newPlotRust`, plotlyrust.js) an unknown request is
//    recorded and answered `false`: no cells for now;
// 2. one `mesh3d_cells` call per request;
// 3. at the `Plotly.redraw`, the same positions find their cells here.
// The backend declines (convex hull, non-finite or extreme coordinates) →
// `null`: Plotly's own triangulation. Outside a collection (a later restyle
// changing the scene's scale), an unknown request is also left to Plotly.

import { invoke } from "./app.js";

/** @typedef {{ body: Float64Array, cells: Uint32Array | null }} Entry */

/** Answered requests, most recent last; key = `alphahull|axis|points`. */
/** @type {Map<string, Entry[]>} */
const cache = new Map();
/** Entries kept: a document's figures, a few times over. */
const CACHE_SIZE = 32;
let cached = 0;

/** Requests collected during the current `newPlot`. */
/** @type {Float64Array[] | null} */
let collecting = null;

/** @param {Float64Array} a @param {Float64Array} b */
function same(a, b) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i++) if (a[i] !== b[i] && !(a[i] !== a[i] && b[i] !== b[i])) return false;
  return true;
}

/** @param {Float64Array} body */
const keyOf = (body) => `${body[0]}|${body[1]}|${body.length}`;

/** @param {Float64Array} body */
function lookup(body) {
  return cache.get(keyOf(body))?.find((e) => same(e.body, body));
}

/** @param {Float64Array} body @param {Uint32Array | null} cells */
function store(body, cells) {
  const key = keyOf(body);
  const list = cache.get(key) ?? [];
  list.push({ body, cells });
  cache.set(key, list);
  if (++cached > CACHE_SIZE) {
    // Evict the oldest key's oldest entry (Map keeps insertion order).
    const [oldKey, oldList] = cache.entries().next().value ?? [];
    if (oldKey !== undefined && oldList) {
      oldList.shift();
      if (!oldList.length) cache.delete(oldKey);
      cached--;
    }
  }
}

/** Cells as Plotly expects them: one fresh `[i, j, k]` array per triangle. */
/** @param {Uint32Array} flat */
function toCells(flat) {
  const out = new Array(flat.length / 3);
  for (let t = 0, o = 0; t < out.length; t++, o += 3) out[t] = [flat[o], flat[o + 1], flat[o + 2]];
  return out;
}

window.__kdMeshCells = (alphahull, axis, positions) => {
  if (typeof alphahull !== "number" || alphahull === 0) return null;
  const n = positions.length;
  const body = new Float64Array(2 + 3 * n);
  body[0] = alphahull;
  body[1] = ["x", "y", "z"].indexOf(String(axis));
  for (let i = 0, o = 2; i < n; i++, o += 3) {
    const p = positions[i];
    body[o] = p[0];
    body[o + 1] = p[1];
    body[o + 2] = p[2];
  }
  const hit = lookup(body);
  if (hit) return hit.cells ? toCells(hit.cells) : null;
  if (!collecting) return null;
  if (!collecting.some((b) => same(b, body))) collecting.push(body);
  return false;
};

/**
 * Decodes the `mesh3d_cells` answer: `[1, i0, j0, k0, …]` or `[0]` (`u32`).
 * Over `postMessage` a raw response arrives as a plain byte array.
 * @param {ArrayBuffer | number[]} raw
 * @returns {Uint32Array | null}
 */
function decode(raw) {
  const buf = raw instanceof ArrayBuffer ? raw : Uint8Array.from(raw).buffer;
  const u32 = new Uint32Array(buf);
  return u32[0] === 1 ? u32.subarray(1) : null;
}

/** @param {Float64Array} body */
function request(body) {
  return invoke("mesh3d_cells", new Uint8Array(body.buffer))
    .then((raw) => store(body, decode(raw)))
    .catch((e) => {
      console.warn("mesh3d_cells:", e);
      store(body, null);
    });
}

/**
 * Starts collecting the triangulations Plotly asks for (one figure at a time:
 * `newPlotRust` serializes the collect windows).
 */
export function collectMeshes() {
  /** @type {Float64Array[]} */
  const mine = (collecting = []);
  return {
    stop() {
      if (collecting === mine) collecting = null;
    },
    /** One request per collected triangulation. */
    waits() {
      return mine.map(request);
    },
  };
}
