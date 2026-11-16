// @ts-check
// Plotly 3D text labels built in Rust (`src-tauri/src/glyphs/`).
//
// Plotly gl3d turns each label of a `scatter3d` with `mode: "…text"` into a
// triangle mesh, on the main thread, at ~10 ms per distinct label (canvas
// raster → contours → triangulation), and keeps it in a per-(font, text)
// cache for the page's lifetime. `scripts/patch_plotly.py` adds a hook to that
// cache (`window.__kdVectorizeText`). Nothing is predicted here:
//
// 1. `newPlotWithText` runs `Plotly.newPlot` with the hook in collect mode:
//    each label Plotly asks for is answered empty (`false`, not cached by
//    Plotly) and laid out by Plotly's own `vectorize-text` on a context that
//    records its `fillText` calls instead of painting — tags, sub/superscripts
//    and line breaks exactly as Plotly lays them out — each run measured by
//    the webview (`measureText`: advance, ink box);
// 2. one `vectorize_text` call builds the meshes from the font outlines and
//    checks every run against that measurement;
// 3. `Plotly.redraw`: the hook now hands out the meshes. A label the backend
//    left unresolved, or measured differently, gets `null` — Plotly's own
//    chain builds it, as before. A wrong guess costs time, never a label.
// The figure stays hidden between 1 and 3 (labels missing, ~100 ms).
// Outside a collection (axis ticks after a zoom, a label first seen during a
// later interaction), the hook answers `null`: Plotly's chain, synchronous.
//
// Experimental, only with the Rust Plotly engine (`plotlyengine.js`, "js" by
// default): with "js", `newPlotWithText` is a plain `Plotly.newPlot` — no
// collection, no redraw, every label by Plotly's own (patched, byte-identical)
// chain. Labels Plotly already cached keep their mesh when the setting changes.

import { invoke } from "./app.js";
import { getPlotlyEngine } from "./plotlyengine.js";

/** @typedef {import("../../types/vendor").Plotly} Plotly */
/** @typedef {import("../../types/vendor").PlotlyGlyphFont} PlotlyGlyphFont */
/** @typedef {import("../../types/vendor").PlotlyGlyphMeshes} PlotlyGlyphMeshes */
/** @typedef {import("../../types/vendor").VectorizeText} VectorizeText */
/** @typedef {import("../../types/ipc").LabelRequest} LabelRequest */
/** @typedef {import("../../types/ipc").RunRequest} RunRequest */

/** Cache key of module 9366 of the bundle, extended with the text. */
/** @param {string} text @param {PlotlyGlyphFont} font */
const keyOf = (text, font) =>
  [font.style, font.weight, font.variant, font.family, String(text)].join("\u0000");

/** Meshes built by the backend, not yet taken by Plotly. */
/** @type {Map<string, PlotlyGlyphMeshes>} */
const ready = new Map();
/** Labels left to Plotly's chain (unresolved, mismatched, failed call). */
const settled = new Set();
/** Labels requested and not answered yet, shared by concurrent figures. */
/** @type {Map<string, Promise<void>>} */
const inflight = new Map();
/**
 * Divisor Plotly applied when it first asked for a label. The cache divides
 * fresh meshes by the trace's pixel ratio, which is still 1 during the first
 * `newPlot` and 2 by the redraw: a mesh handed over at the redraw is scaled
 * back so that it ends up as Plotly's own would have.
 * @type {Map<string, number>}
 */
const firstDivisor = new Map();
/** @param {number | undefined} ratio */
const divisor = (ratio) => (ratio && ratio !== 1 ? ratio : 1);

/** Labels collected during the current `newPlot` (one figure at a time). */
/** @type {{ labels: Map<string, LabelRequest>, waits: Set<Promise<void>> } | null} */
let collecting = null;
/** Serializes the collect windows of concurrent figures. */
let gate = Promise.resolve();

// Recording context: Plotly's layout of a label, without the raster. Font,
// alignment and measurements go through a real 2D context, so `font` reads
// back serialized by the webview exactly as `vectorize-text` expects it.
const measure = /** @type {CanvasRenderingContext2D} */ (
  document.createElement("canvas").getContext("2d")
);
/** @type {RunRequest[]} */
let runs = [];
const recorder = {
  __kdRecord: true,
  fillStyle: "",
  get font() {
    return measure.font;
  },
  set font(v) {
    measure.font = v;
  },
  get textAlign() {
    return measure.textAlign;
  },
  set textAlign(v) {
    measure.textAlign = v;
  },
  get textBaseline() {
    return measure.textBaseline;
  },
  set textBaseline(v) {
    measure.textBaseline = v;
  },
  get direction() {
    return measure.direction;
  },
  set direction(v) {
    measure.direction = v;
  },
  fillRect() {},
  /** @param {string} text */
  measureText(text) {
    return measure.measureText(text);
  },
  /** @param {string} text @param {number} x @param {number} y */
  fillText(text, x, y) {
    const m = measure.measureText(text);
    runs.push({
      text,
      font: measure.font,
      x,
      y,
      width: m.width,
      ink: [
        m.actualBoundingBoxLeft,
        m.actualBoundingBoxRight,
        m.actualBoundingBoxAscent,
        m.actualBoundingBoxDescent,
      ],
    });
  },
  getImageData() {
    return { data: new Uint8ClampedArray(0) };
  },
};
/** Stand-in for vectorize-text's 8192×1024 canvas (only its size is read). */
const canvas = { width: 8192, height: 1024 };

/**
 * Plotly's layout of a label, as the runs it would paint.
 * @param {string} text
 * @param {Record<string, unknown>} options vectorize-text options of the call
 * @param {VectorizeText} vectorize
 * @returns {LabelRequest}
 */
function layoutOf(text, options, vectorize) {
  runs = [];
  vectorize(text, { ...options, canvas, context: recorder });
  const label = { runs };
  runs = [];
  return label;
}

window.__kdVectorizeText = (text, font, options, vectorize, ratio) => {
  const key = keyOf(text, font);
  const mesh = ready.get(key);
  if (mesh) {
    ready.delete(key); // Plotly caches it from now on
    const f = divisor(ratio) / (firstDivisor.get(key) ?? 1);
    if (f !== 1) for (const part of mesh) for (const p of part.positions) (p[0] *= f), (p[1] *= f);
    return mesh;
  }
  if (!collecting || settled.has(key)) {
    // Plotly's own chain, scaled like its first answer would have been.
    const f = divisor(ratio) / (firstDivisor.get(key) ?? divisor(ratio));
    if (f === 1) return null;
    const own = /** @type {PlotlyGlyphMeshes} */ ([
      vectorize(text, { ...options, triangles: true }),
      vectorize(text, { ...options, triangles: false }),
    ]);
    for (const part of own) for (const p of part.positions) (p[0] *= f), (p[1] *= f);
    return own;
  }
  if (!firstDivisor.has(key)) firstDivisor.set(key, divisor(ratio));
  const pending = inflight.get(key);
  if (pending) collecting.waits.add(pending);
  else if (!collecting.labels.has(key)) collecting.labels.set(key, layoutOf(text, options, vectorize));
  return false;
};

/**
 * Decodes the `vectorize_text` answer (format: `glyphs::encode`). Over the
 * custom-protocol IPC a raw response arrives as an `ArrayBuffer`; over the
 * `postMessage` fallback, as a plain array of bytes — `new Uint32Array(array)`
 * would then read each byte as a 32-bit word.
 * @param {ArrayBuffer | number[]} raw
 * @param {number} count
 * @returns {(PlotlyGlyphMeshes | null)[]}
 */
function decode(raw, count) {
  const buf = raw instanceof ArrayBuffer ? raw : Uint8Array.from(raw).buffer;
  const u32 = new Uint32Array(buf);
  const f32 = new Float32Array(buf);
  let o = 0;
  /** @param {number} n */
  const points = (n) => {
    const a = new Array(n);
    for (let i = 0; i < n; i++, o += 2) a[i] = [f32[o], f32[o + 1]];
    return a;
  };
  /** @param {number} n @param {number} k */
  const tuples = (n, k) => {
    const a = new Array(n);
    for (let i = 0; i < n; i++, o += k) a[i] = Array.from(u32.subarray(o, o + k));
    return a;
  };
  /** @type {(PlotlyGlyphMeshes | null)[]} */
  const out = [];
  for (let i = 0; i < count; i++) {
    if (u32[o++] === 0) {
      out.push(null);
      continue;
    }
    const [nTri, nCells, nEdgePos, nEdges] = [u32[o], u32[o + 1], u32[o + 2], u32[o + 3]];
    o += 4;
    const triPositions = points(nTri);
    const cells = tuples(nCells, 3);
    const edgePositions = points(nEdgePos);
    const edges = tuples(nEdges, 2);
    out.push([
      { cells, positions: triPositions },
      { edges, positions: edgePositions },
    ]);
  }
  return out;
}

/**
 * Asks the backend for collected labels; settles each one (mesh or Plotly).
 * @param {Map<string, LabelRequest>} labels
 * @returns {Promise<void>}
 */
function request(labels) {
  const keys = [...labels.keys()];
  const job = invoke("vectorize_text", { labels: [...labels.values()] })
    .then((raw) => {
      decode(raw, keys.length).forEach((m, i) => {
        if (m) ready.set(keys[i], m);
        else settled.add(keys[i]);
      });
    })
    .catch((e) => {
      console.warn("vectorize_text:", e);
      for (const key of keys) settled.add(key);
    })
    .finally(() => {
      for (const key of keys) inflight.delete(key);
    });
  for (const key of keys) inflight.set(key, job);
  return job;
}

/**
 * `Plotly.newPlot` with the 3D text labels built by the backend (see the
 * header comment).
 * @param {Plotly} Plotly
 * @param {HTMLElement} el
 * @param {unknown[]} data
 * @param {Record<string, unknown>} layout
 * @param {Record<string, unknown>} config
 */
export async function newPlotWithText(Plotly, el, data, layout, config) {
  if ((await getPlotlyEngine()) !== "rust") {
    await Plotly.newPlot(el, data, layout, config);
    return;
  }
  const previous = gate;
  /** @type {() => void} */
  let open = () => {};
  gate = new Promise((resolve) => (open = resolve));
  await previous;
  const visibility = el.style.visibility;
  el.style.visibility = "hidden";
  try {
    const mine = (collecting = { labels: new Map(), waits: new Set() });
    try {
      await Plotly.newPlot(el, data, layout, config);
    } finally {
      collecting = null;
      open();
    }
    if (mine.labels.size) mine.waits.add(request(mine.labels));
    if (!mine.waits.size) return; // no label (or all already in Plotly's cache)
    await Promise.all(mine.waits);
    await Plotly.redraw(el);
  } finally {
    el.style.visibility = visibility;
  }
}
