// @ts-check
// Plotly engine setting (`SettingsData::plotly_engine`). "js": Plotly does
// everything in the window, as in Plotly (default). "rust": what the
// application has taken over from Plotly runs in Rust — experimental, today
// the 3D text labels (plotlytext.js) and the mesh3d triangulation
// (plotlymesh.js), both through `newPlotRust` (plotlyrust.js). Each feature
// moved to Rust asks `getPlotlyEngine()` rather than holding a setting of its own.

import { invoke } from "./app.js";

/** @typedef {import("../../types/ipc").PlotlyEngine} PlotlyEngine */

/** Read at the first figure (`null` = not read yet). */
/** @type {PlotlyEngine | null} */
let engine = null;

/** @returns {Promise<PlotlyEngine>} */
export async function getPlotlyEngine() {
  if (engine === null) {
    try {
      engine = await invoke("get_plotly_engine");
    } catch {
      engine = "js";
    }
  }
  return engine;
}

/**
 * Setting changed (this window's dialog, or another window's event). Applies
 * to what Plotly has not drawn yet.
 * @param {PlotlyEngine} value
 */
export function setPlotlyEngine(value) {
  engine = value;
}
