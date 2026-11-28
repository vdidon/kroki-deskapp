// Latency benchmark of SMALL Plotly figures: Plotly engine "js" vs "rust".
// Usage: node tests/bench_plotly_small.mjs [port] [--pairs N] [--only REGEX] [--json out.json]
// Prerequisite: app launched with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>
//
// What is measured: the call the app makes for a ```plotly fence,
// newPlotRust (plotlyrust.js), from its start to the first paint after it
// resolves (double requestAnimationFrame) — the figure is hidden until then
// under "rust" (collect window + Plotly.redraw), so that is the latency the
// reader sees. Under "rust" the phases are also reported: newPlot (collect),
// wait (IPC vectorize_text / mesh3d_cells), redraw.
//
// Fairness:
// - the engine is switched in the page (setPlotlyEngine, the same module
//   instance as the app's) — never set_settings: settings.json is shared with
//   the installed app;
// - every run uses label texts and mesh points never seen before (Plotly's
//   page-lifetime glyph cache and plotlymesh.js's cache would otherwise make
//   every run after the first a warm one, in either mode);
// - runs alternate js/rust in ABBA order; a first untimed run per mode and
//   scenario (shader compilation, Rust font loading) is reported apart.
// The figure is drawn in a fixed 640x440 box over the window, then purged.

const args = process.argv.slice(2);
const opt = (name, def) => {
  const i = args.indexOf(name);
  if (i < 0) return def;
  const v = args[i + 1];
  args.splice(i, 2);
  return v;
};
const pairs = Number(opt("--pairs", "12"));
const only = opt("--only", null);
const jsonOut = opt("--json", null);
const port = args[0] ?? "9222";

const targets = await (await fetch(`http://127.0.0.1:${port}/json`)).json();
const page = targets.find((t) => t.type === "page" && !t.url.includes("renderer"));
if (!page) {
  console.error("main page not found:", targets.map((t) => t.title).join(" | "));
  process.exit(1);
}
const ws = new WebSocket(page.webSocketDebuggerUrl);
await new Promise((res, rej) => {
  ws.onopen = res;
  ws.onerror = rej;
});
let nextId = 1;
const pending = new Map();
ws.onmessage = (ev) => {
  const msg = JSON.parse(ev.data);
  if (msg.id && pending.has(msg.id)) {
    pending.get(msg.id)(msg);
    pending.delete(msg.id);
  }
};
function send(method, params = {}) {
  const id = nextId++;
  return new Promise((res) => {
    pending.set(id, res);
    ws.send(JSON.stringify({ id, method, params }));
  });
}
async function evaluate(expr) {
  const r = await send("Runtime.evaluate", { expression: expr, awaitPromise: true, returnByValue: true });
  if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails, null, 1));
  return r.result?.result?.value;
}

// --- In-page harness ------------------------------------------------------ //
const SETUP = String.raw`(async () => {
  if (!window.Plotly) {
    await new Promise((resolve, reject) => {
      const s = document.createElement("script");
      s.src = "vendor/plotly.min.js";
      s.onload = resolve;
      s.onerror = () => reject(new Error("plotly.min.js not loaded"));
      document.head.appendChild(s);
    });
  }
  const engine = await import("./js/plotlyengine.js");
  const { newPlotRust } = await import("./js/plotlyrust.js");
  const original = await engine.getPlotlyEngine();
  const P = window.Plotly;
  const hooks = typeof window.__kdVectorizeText === "function" && typeof window.__kdMeshCells === "function";

  // Seeded PRNG (mulberry32): same data in both modes for a given seq.
  const rng = (seed) => () => {
    seed |= 0; seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
  const range = (n) => Array.from({ length: n }, (_, i) => i);
  // Same length whatever seq: labels cost the same in both modes.
  const tag = (seq, k) => "p" + String(seq).padStart(5, "0") + "-" + String(k).padStart(2, "0");

  const text3d = (n) => (seq) => {
    const r = rng(seq);
    return [{ type: "scatter3d", mode: "markers+text", x: range(n).map(r), y: range(n).map(r), z: range(n).map(r),
      text: range(n).map((k) => tag(seq, k)), marker: { size: 3 } }];
  };
  const SCENARIOS = {
    "2d-scatter-200": (seq) => { const r = rng(seq);
      return [{ type: "scatter", mode: "lines+markers", x: range(200), y: range(200).map(r) }]; },
    "2d-bar-text-12": (seq) => { const r = rng(seq);
      return [{ type: "bar", x: range(12).map((k) => tag(seq, k)), y: range(12).map(r), text: range(12).map((k) => tag(seq, k)), textposition: "auto" }]; },
    "2d-x4-concurrent": null, // special: 4 x 2d-scatter-200 at once (gate of newPlotRust)
    "3d-markers-100": (seq) => { const r = rng(seq);
      return [{ type: "scatter3d", mode: "markers", x: range(100).map(r), y: range(100).map(r), z: range(100).map(r), marker: { size: 3 } }]; },
    "3d-text-1": text3d(1),
    "3d-text-5": text3d(5),
    "3d-text-20": text3d(20),
    "3d-text-60": text3d(60),
    "surface-20x20": (seq) => { const r = rng(seq);
      return [{ type: "surface", z: range(20).map(() => range(20).map(r)) }]; },
    "mesh3d-ijk-cube": (seq) => { const r = rng(seq), e = 1 + r() * 1e-3;
      return [{ type: "mesh3d", x: [0, e, e, 0, 0, e, e, 0], y: [0, 0, e, e, 0, 0, e, e], z: [0, 0, 0, 0, e, e, e, e],
        i: [7, 0, 0, 0, 4, 4, 6, 6, 4, 0, 3, 2], j: [3, 4, 1, 2, 5, 6, 5, 2, 0, 1, 6, 3], k: [0, 7, 2, 3, 6, 7, 1, 1, 5, 5, 7, 6] }]; },
    "mesh3d-delaunay-200": (seq) => { const r = rng(seq);
      return [{ type: "mesh3d", alphahull: -1, x: range(200).map(r), y: range(200).map(r), z: range(200).map(r) }]; },
    "mesh3d-alpha-60": (seq) => { const r = rng(seq);
      return [{ type: "mesh3d", alphahull: 5, x: range(60).map(r), y: range(60).map(r), z: range(60).map(r) }]; },
  };

  const box = () => {
    const el = document.createElement("div");
    el.style.cssText = "position:fixed;left:0;top:0;width:640px;height:440px;z-index:2147483647;background:#fff";
    document.body.appendChild(el);
    return el;
  };
  const paint = () => new Promise((r) => requestAnimationFrame(() => requestAnimationFrame(r)));
  const dispose = (el) => {
    for (const c of el.querySelectorAll("canvas")) {
      for (const kind of ["webgl2", "webgl", "experimental-webgl"]) {
        try { c.getContext(kind)?.getExtension("WEBGL_lose_context")?.loseContext(); } catch {}
      }
    }
    try { P.purge(el); } catch {}
    el.remove();
  };
  const layout = () => ({ width: 640, height: 420, autosize: false, margin: { l: 40, r: 10, t: 10, b: 40 },
    paper_bgcolor: "rgba(0,0,0,0)", plot_bgcolor: "rgba(0,0,0,0)" });
  const config = { displaylogo: false, responsive: true };

  /** One figure through newPlotRust, Plotly wrapped to time the phases. */
  async function one(el, data, ph) {
    const W = Object.create(P);
    W.newPlot = async (...a) => {
      const t = performance.now();
      try { return await P.newPlot(...a); } finally { ph.newPlotEnd = performance.now(); ph.newPlot = (ph.newPlot || 0) + ph.newPlotEnd - t; }
    };
    W.redraw = async (e) => {
      const t = performance.now();
      ph.wait = (ph.wait || 0) + t - ph.newPlotEnd;
      try { return await P.redraw(e); } finally { ph.redraw = (ph.redraw || 0) + performance.now() - t; }
    };
    await newPlotRust(W, el, data, layout(), config);
  }

  let seq = 0;
  window.__kdBench = {
    original, hooks, scenarios: Object.keys(SCENARIOS),
    restore: () => engine.setPlotlyEngine(original),
    async run(name, mode) {
      engine.setPlotlyEngine(mode);
      const s = ++seq;
      const ph = {};
      await paint();
      if (name === "2d-x4-concurrent") {
        const els = range(4).map(box);
        const t0 = performance.now();
        await Promise.all(els.map((el, k) => one(el, SCENARIOS["2d-scatter-200"](s * 10 + k), {})));
        await paint();
        const total = performance.now() - t0;
        els.forEach(dispose);
        return { total };
      }
      const el = box();
      const data = SCENARIOS[name](s);
      const t0 = performance.now();
      await one(el, data, ph);
      await paint();
      const total = performance.now() - t0;
      dispose(el);
      delete ph.newPlotEnd;
      return { total, ...ph };
    },
  };
  return { original, hooks, scenarios: Object.keys(SCENARIOS), ua: navigator.userAgent };
})()`;

const info = await evaluate(SETUP);
console.log(`engine in settings: ${info.original} · patched hooks: ${info.hooks}`);
if (!info.hooks) {
  console.error("Plotly hooks missing (__kdVectorizeText / __kdMeshCells): rust mode would measure nothing.");
  process.exit(1);
}

const q = (a, p) => {
  const s = [...a].sort((x, y) => x - y);
  const i = (s.length - 1) * p, lo = Math.floor(i), hi = Math.ceil(i);
  return s[lo] + (s[hi] - s[lo]) * (i - lo);
};
const f = (x) => (x == null || Number.isNaN(x) ? "—" : x.toFixed(1));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const results = [];
try {
  for (const name of info.scenarios) {
    if (only && !new RegExp(only).test(name)) continue;
    const runs = { js: [], rust: [] };
    const warm = {};
    for (const mode of ["js", "rust"]) warm[mode] = (await evaluate(`window.__kdBench.run(${JSON.stringify(name)}, ${JSON.stringify(mode)})`)).total;
    for (let i = 0; i < pairs; i++) {
      const order = i % 2 ? ["rust", "js"] : ["js", "rust"];
      for (const mode of order) {
        runs[mode].push(await evaluate(`window.__kdBench.run(${JSON.stringify(name)}, ${JSON.stringify(mode)})`));
        await sleep(30);
      }
    }
    const tot = (m) => runs[m].map((r) => r.total);
    const diffs = runs.js.map((r, i) => runs.rust[i].total - r.total);
    const phase = (k) => {
      const v = runs.rust.map((r) => r[k]).filter((x) => x != null);
      return v.length ? q(v, 0.5) : null;
    };
    const redrawn = runs.rust.filter((r) => r.redraw != null).length;
    const row = {
      scenario: name,
      js_med: q(tot("js"), 0.5), js_iqr: [q(tot("js"), 0.25), q(tot("js"), 0.75)],
      rust_med: q(tot("rust"), 0.5), rust_iqr: [q(tot("rust"), 0.25), q(tot("rust"), 0.75)],
      delta_med: q(diffs, 0.5), delta_iqr: [q(diffs, 0.25), q(diffs, 0.75)],
      rust_newPlot: phase("newPlot"), rust_wait: phase("wait"), rust_redraw: phase("redraw"),
      redrawn: `${redrawn}/${runs.rust.length}`,
      first_js: warm.js, first_rust: warm.rust,
      runs,
    };
    results.push(row);
    console.log(
      `${name.padEnd(20)} js ${f(row.js_med).padStart(7)} [${f(row.js_iqr[0])}–${f(row.js_iqr[1])}]  ` +
        `rust ${f(row.rust_med).padStart(7)} [${f(row.rust_iqr[0])}–${f(row.rust_iqr[1])}]  ` +
        `Δ ${(row.delta_med >= 0 ? "+" : "") + f(row.delta_med)} [${f(row.delta_iqr[0])}–${f(row.delta_iqr[1])}] ms  ` +
        `| rust: newPlot ${f(row.rust_newPlot)} wait ${f(row.rust_wait)} redraw ${f(row.rust_redraw)} (redraw ${row.redrawn})  ` +
        `| 1st js ${f(warm.js)} rust ${f(warm.rust)}`,
    );
  }
} finally {
  await evaluate("window.__kdBench.restore(), 'ok'");
}
console.log(`\n${pairs} pairs per scenario, ABBA order; times in ms, median [p25–p75]; Δ = paired rust − js.`);
if (jsonOut) {
  const { writeFileSync } = await import("node:fs");
  writeFileSync(jsonOut, JSON.stringify({ ua: info.ua, pairs, results }, null, 1), "utf8");
  console.log(`raw runs → ${jsonOut}`);
}
ws.close();
