// @ts-check
// Plotly 3D text labels built in Rust (`src-tauri/src/glyphs.rs`).
//
// Plotly gl3d turns each label of a `scatter3d` with `mode: "…text"` into a
// triangle mesh, on the main thread, at ~10 ms per distinct label (canvas
// raster → contours → triangulation). It keeps the result in a per-(font,
// text) cache for the page's lifetime. Before `Plotly.newPlot`, this module
// predicts the labels of the figure, has them all built from the font
// outlines in one `vectorize_text` call, and holds the meshes until Plotly
// asks for them through the hook that `scripts/patch_plotly.py` adds to that
// cache (`window.__kdVectorizeText`). A label it did not predict, or that the
// backend left unresolved, is answered `null`: Plotly's own chain builds it,
// as before — a wrong prediction only costs time, never a wrong label.

import { invoke } from "./app.js";

/** @typedef {import("../../types/vendor").PlotlyGlyphFont} PlotlyGlyphFont */
/** @typedef {import("../../types/vendor").PlotlyGlyphMeshes} PlotlyGlyphMeshes */
/** @typedef {import("../../types/ipc").TextRequest} TextRequest */

/** Plotly's default `layout.font.family`, inherited by `textfont`. */
const DEFAULT_FAMILY = '"Open Sans", verdana, arial, sans-serif';

/** Cache key of module 9366 of the bundle, extended with the text. */
/** @param {string} text @param {PlotlyGlyphFont} font */
const keyOf = (text, font) =>
  [font.style, font.weight, font.variant, font.family, text].join("\u0000");

/** Meshes delivered by the backend, not yet taken by Plotly. */
/** @type {Map<string, PlotlyGlyphMeshes>} */
const ready = new Map();
/** Keys already asked for (in flight or ready), shared by concurrent figures. */
/** @type {Map<string, Promise<void>>} */
const asked = new Map();

window.__kdVectorizeText = (text, font) => {
  const key = keyOf(text, font);
  const meshes = ready.get(key);
  if (!meshes) return null;
  ready.delete(key); // Plotly caches it from now on
  return meshes;
};

/**
 * @param {unknown} v
 * @returns {v is ArrayLike<unknown>}
 */
const isList = (v) => Array.isArray(v) || (ArrayBuffer.isView(v) && !(v instanceof DataView));

/**
 * Labels Plotly will vectorize for this figure, with their font — as
 * `convert.js` of scatter3d computes them: `text` as is (a scalar repeated),
 * `textfont` falling back on `layout.font` then on Plotly's default.
 * Not predicted (left to Plotly): `texttemplate`, per-point fonts.
 * @param {unknown[]} data
 * @param {Record<string, any>} layout
 * @returns {TextRequest[]}
 */
function predictLabels(data, layout) {
  const lf = layout.font || {};
  const tf0 = layout.template?.layout?.font || {};
  /** @type {TextRequest[]} */
  const out = [];
  for (const raw of data) {
    const trace = /** @type {Record<string, any>} */ (raw);
    if (!trace || trace.type !== "scatter3d") continue;
    if (typeof trace.mode !== "string" || !trace.mode.includes("text")) continue;
    if (trace.texttemplate != null) continue;
    const tf = trace.textfont || {};
    if (["family", "weight", "style", "variant"].some((k) => isList(tf[k]))) continue;
    const font = {
      family: String(tf.family ?? lf.family ?? tf0.family ?? DEFAULT_FAMILY),
      weight: String(tf.weight ?? lf.weight ?? tf0.weight ?? "normal"),
      style: String(tf.style ?? lf.style ?? tf0.style ?? "normal"),
      variant: String(tf.variant ?? lf.variant ?? tf0.variant ?? "normal"),
    };
    const texts = isList(trace.text) ? Array.from(trace.text) : [trace.text];
    for (const x of texts) {
      // Same conversion as the bundle (module 5964); "" becomes "▼", left to Plotly.
      const text = !x && x !== 0 ? "" : String(x);
      if (text) out.push({ text, ...font });
    }
  }
  return out;
}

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
 * Has the labels of a figure built by the backend; resolves once they are
 * ready (or have failed — Plotly then builds them itself). Returns the keys
 * this call asked for, to hand to `releasePlotlyText` after `newPlot`.
 * @param {unknown[]} data
 * @param {Record<string, any>} layout
 * @returns {Promise<string[]>}
 */
export async function prefillPlotlyText(data, layout) {
  /** @type {TextRequest[]} */
  const requests = [];
  /** @type {string[]} */
  const mine = [];
  /** @type {Promise<void>[]} */
  const waits = [];
  for (const r of predictLabels(data, layout)) {
    const key = keyOf(r.text, r);
    const inflight = asked.get(key);
    if (inflight) {
      waits.push(inflight); // asked by another figure, or by this one (duplicate)
      continue;
    }
    requests.push(r);
    mine.push(key);
  }
  if (requests.length) {
    const job = invoke("vectorize_text", { requests })
      .then((buf) => {
        decode(buf, requests.length).forEach((m, i) => {
          if (m) ready.set(mine[i], m);
        });
      })
      .catch((e) => {
        console.warn("vectorize_text:", e);
        for (const key of mine) asked.delete(key);
      });
    for (const key of mine) asked.set(key, job);
    waits.push(job);
  }
  await Promise.all(waits);
  return mine;
}

/**
 * After `newPlot`: drops the meshes of this figure that Plotly did not take
 * (wrong prediction) and lets those labels be asked for again.
 * @param {string[]} keys
 */
export function releasePlotlyText(keys) {
  for (const key of keys) {
    if (ready.delete(key)) asked.delete(key);
  }
}
