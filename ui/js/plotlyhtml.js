// @ts-check
// Official Plotly HTML exports (`fig.write_html` / `plotly.io.to_html` of
// plotly.py): the page holds a `<div class="plotly-graph-div">` per figure and
// an inline script calling
//
//   Plotly.newPlot("<id>", <data>, <layout>, <config>)
//     .then(function(){ Plotly.addFrames('<id>', <frames>); })      // frames
//     .then(function(){ Plotly.animate('<id>', null, <opts>); })    // auto_play
//     .then(function(){ <post_script> })                            // free JS
//
// with every argument a JSON literal. The page itself cannot run in the app
// (sandboxed iframe, no network for the CDN bundle), but the figure is all
// data: this module reads those literals — with `JSON.parse`, never `eval` —
// so that render.js draws them with the vendored Plotly. No script of the
// document is executed: a `post_script` is ignored, and so is any other code.
//
// Pure module (no DOM): tested outside the app by tests/test_plotly_html.mjs.

/**
 * @typedef {object} PlotlyHtmlFigure
 * @property {string} id `id` of the figure's div in the page
 * @property {unknown[]} data
 * @property {Record<string, unknown>} layout
 * @property {Record<string, unknown>} config
 * @property {unknown[]} [frames] `Plotly.addFrames` argument
 * @property {Record<string, unknown>} [animate] `Plotly.animate` options
 *   (`{}` when called without) — present only for an auto-playing figure
 * @property {number} [height] height in px of the div (`style="height:525px"`);
 *   absent for a relative height (`100%`, plotly.py's default for a full page)
 */

/**
 * @typedef {object} PlotlyHtmlError
 * @property {string} id
 * @property {Error} error the figure is there but its call could not be read
 */

/**
 * Figures of an official Plotly HTML export, in page order. Empty array = not
 * such an export (the caller keeps its usual rendering). A figure whose call
 * is found but unreadable comes back as an error, so that it is reported
 * rather than silently dropped.
 * @param {string} html
 * @returns {(PlotlyHtmlFigure | PlotlyHtmlError)[]}
 */
export function extractPlotlyFigures(html) {
  /** @type {(PlotlyHtmlFigure | PlotlyHtmlError)[]} */
  const out = [];
  // Cheap gate: a 5 MB page with an inline bundle but no figure costs nothing more.
  if (!html.includes("plotly-graph-div") || !html.includes("Plotly.newPlot")) return out;
  const divRe = /<div\b([^>]*)>/gi;
  /** @type {RegExpExecArray | null} */
  let m;
  while ((m = divRe.exec(html))) {
    const attrs = m[1];
    if (!/\bclass\s*=\s*["'][^"']*\bplotly-graph-div\b/i.test(attrs)) continue;
    const id = attr(attrs, "id");
    if (!id) continue;
    // The call follows the div (plotly.py writes the script right after it):
    // searching from there skips an inline Plotly bundle placed before.
    const call = new RegExp(`Plotly\\.newPlot\\(\\s*(["'])${escapeRe(id)}\\1\\s*,`, "g");
    call.lastIndex = m.index + m[0].length;
    const c = call.exec(html);
    if (!c) continue;
    try {
      out.push(readCall(html, call.lastIndex, id, attr(attrs, "style")));
    } catch (err) {
      out.push({ id, error: err instanceof Error ? err : new Error(String(err)) });
    }
  }
  return out;
}

/**
 * @param {string} s
 * @param {number} pos just after `Plotly.newPlot("<id>",`
 * @param {string} id
 * @param {string | null} style
 * @returns {PlotlyHtmlFigure}
 */
function readCall(s, pos, id, style) {
  const data = readJson(s, pos);
  pos = expect(s, data.end, ",");
  const layout = readJson(s, pos);
  pos = skipWs(s, layout.end);
  /** @type {unknown} */
  let config = {};
  if (s[pos] === ",") {
    const c = readJson(s, pos + 1);
    config = c.value;
    pos = c.end;
  }
  pos = expect(s, pos, ")");
  if (!Array.isArray(data.value)) throw new Error("Plotly.newPlot: data is not an array");
  /** @type {PlotlyHtmlFigure} */
  const fig = {
    id,
    data: data.value,
    layout: isObject(layout.value) ? layout.value : {},
    config: isObject(config) ? config : {},
  };
  const h = style && /(?:^|;)\s*height\s*:\s*([\d.]+)px/i.exec(style);
  if (h) fig.height = Number(h[1]);
  // The `.then(…)` chain, in plotly.py's order. What follows (post_script)
  // is free JS: never read.
  const idRe = `(["'])${escapeRe(id)}\\1`;
  const thenHead = String.raw`\s*\.then\(\s*function\s*\(\s*\)\s*\{\s*`;
  const frames = new RegExp(`${thenHead}Plotly\\.addFrames\\(\\s*${idRe}\\s*,`, "y");
  frames.lastIndex = pos;
  if (frames.exec(s)) {
    const f = readJson(s, frames.lastIndex);
    if (Array.isArray(f.value)) fig.frames = f.value;
    pos = closeThen(s, f.end);
  }
  const animate = new RegExp(`${thenHead}Plotly\\.animate\\(\\s*${idRe}\\s*,\\s*null\\s*`, "y");
  animate.lastIndex = pos;
  if (animate.exec(s)) {
    pos = animate.lastIndex;
    /** @type {unknown} */
    let opts = {};
    if (s[pos] === ",") {
      const o = readJson(s, pos + 1);
      opts = o.value;
      pos = o.end;
    }
    fig.animate = isObject(opts) ? opts : {};
    closeThen(s, pos);
  }
  return fig;
}

/**
 * End of a `.then(function(){ Plotly.xxx(…` block, from just before the call's `)`.
 * @param {string} s
 * @param {number} pos
 */
function closeThen(s, pos) {
  const re = /\s*\)\s*;?\s*\}\s*\)/y;
  re.lastIndex = pos;
  if (!re.exec(s)) throw new Error("Plotly export: unexpected script after a call");
  return re.lastIndex;
}

/**
 * Parses the JSON value starting at `pos` (leading whitespace allowed). Its
 * end is found by a bracket/string scan, then the slice goes to `JSON.parse`,
 * which is the only judge of validity.
 * @param {string} s
 * @param {number} pos
 * @returns {{ value: unknown, end: number }}
 */
export function readJson(s, pos) {
  const start = skipWs(s, pos);
  const end = scanValue(s, start);
  return { value: JSON.parse(s.slice(start, end)), end };
}

/**
 * @param {string} s
 * @param {number} i first character of the value
 * @returns {number} index just after the value
 */
function scanValue(s, i) {
  const ch = s[i];
  if (ch === '"') return scanString(s, i);
  if (ch === "{" || ch === "[") {
    let depth = 0;
    for (let j = i; j < s.length; j++) {
      const c = s[j];
      if (c === '"') {
        j = scanString(s, j) - 1;
      } else if (c === "{" || c === "[") {
        depth++;
      } else if (c === "}" || c === "]") {
        if (--depth === 0) return j + 1;
      }
    }
    throw new Error("Plotly export: unterminated JSON value");
  }
  // Scalar (number, true/false/null): up to the next delimiter.
  const re = /[^\s,)\]}]*/y;
  re.lastIndex = i;
  re.exec(s);
  if (re.lastIndex === i) throw new Error("Plotly export: JSON value expected");
  return re.lastIndex;
}

/**
 * @param {string} s
 * @param {number} i index of the opening quote
 * @returns {number} index just after the closing quote
 */
function scanString(s, i) {
  for (let j = i + 1; j < s.length; j++) {
    const c = s[j];
    if (c === "\\") j++;
    else if (c === '"') return j + 1;
  }
  throw new Error("Plotly export: unterminated JSON string");
}

/**
 * @param {string} s
 * @param {number} i
 */
function skipWs(s, i) {
  while (i < s.length && /\s/.test(s[i])) i++;
  return i;
}

/**
 * @param {string} s
 * @param {number} i
 * @param {string} ch
 * @returns {number} index just after `ch`
 */
function expect(s, i, ch) {
  i = skipWs(s, i);
  if (s[i] !== ch) throw new Error(`Plotly export: "${ch}" expected`);
  return i + 1;
}

/**
 * @param {string} attrs
 * @param {string} name
 * @returns {string | null}
 */
function attr(attrs, name) {
  const m = new RegExp(`\\b${name}\\s*=\\s*(?:"([^"]*)"|'([^']*)')`, "i").exec(attrs);
  return m ? (m[1] ?? m[2]) : null;
}

/** @param {string} s */
function escapeRe(s) {
  return s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/**
 * @param {unknown} v
 * @returns {v is Record<string, unknown>}
 */
function isObject(v) {
  return !!v && typeof v === "object" && !Array.isArray(v);
}
