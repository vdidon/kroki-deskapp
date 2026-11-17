// @ts-check
// `Plotly.newPlot` with the parts of Plotly the application builds in Rust,
// under the Rust Plotly engine (`plotlyengine.js`, experimental, "js" by
// default — then a plain `Plotly.newPlot`).
//
// Plotly is synchronous, the backend is not: each part hooks into the bundle
// (`scripts/patch_plotly.py`) and, during the collect window opened here,
// records what Plotly asks for and answers "nothing for now". Once `newPlot`
// returns, the backend is asked for all of it at once, then a single
// `Plotly.redraw` hands the results to Plotly. The figure stays hidden in
// between. Parts:
// - 3D text labels (plotlytext.js, `src-tauri/src/glyphs/`);
// - mesh3d triangulation (plotlymesh.js, `src-tauri/src/triangulate/`).

import { getPlotlyEngine } from "./plotlyengine.js";
import { collectMeshes } from "./plotlymesh.js";
import { collectText } from "./plotlytext.js";

/** @typedef {import("../../types/vendor").Plotly} Plotly */

/** Serializes the collect windows of concurrent figures. */
let gate = Promise.resolve();

/**
 * @param {Plotly} Plotly
 * @param {HTMLElement} el
 * @param {unknown[]} data
 * @param {Record<string, unknown>} layout
 * @param {Record<string, unknown>} config
 */
export async function newPlotRust(Plotly, el, data, layout, config) {
  if ((await getPlotlyEngine()) !== "rust") {
    await Plotly.newPlot(el, data, layout, config);
    return;
  }
  const previous = gate;
  /** @type {() => void} */
  let open = () => {};
  gate = new Promise((resolve) => (open = () => resolve(undefined)));
  await previous;
  const visibility = el.style.visibility;
  el.style.visibility = "hidden";
  try {
    const parts = [collectText(), collectMeshes()];
    try {
      await Plotly.newPlot(el, data, layout, config);
    } finally {
      for (const part of parts) part.stop();
      open();
    }
    const waits = parts.flatMap((part) => part.waits());
    if (!waits.length) return; // nothing asked (or all already cached)
    await Promise.all(waits);
    await Plotly.redraw(el);
  } finally {
    el.style.visibility = visibility;
  }
}
