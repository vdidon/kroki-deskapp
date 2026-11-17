// Test of the reading of official Plotly HTML exports (ui/js/plotlyhtml.js) —
// standalone, no npm dependency and no running application.
//
//   node tests/test_plotly_html.mjs              # regression suite
//   node tests/test_plotly_html.mjs page.html …  # + real exports (must hold ≥ 1 figure)
//
// The fixtures reproduce plotly.py's template (plotly/io/_html.py, 6.x)
// byte for byte where it matters: the div, the `Plotly.newPlot` call and its
// `.then(…)` chain (addFrames, animate, post_script).

import { fileURLToPath } from "node:url";
import fs from "node:fs";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const { extractPlotlyFigures } = await import(
  "file:///" + path.join(repo, "ui/js/plotlyhtml.js").replace(/\\/g, "/")
);

let failures = 0;
let checks = 0;

function check(name, cond, detail) {
  checks++;
  if (cond) return;
  failures++;
  console.log(`  ✗ ${name}`);
  if (detail) console.log(`      ${String(detail).replace(/\n/g, "\n      ").slice(0, 600)}`);
}

function group(title, fn) {
  console.log(`\n${title}`);
  fn();
}

const ID = "7927cb85-e2aa-41a1-ab2e-3a0ef8416495";

/** One figure as plotly.py writes it (`to_html`, full_html=False). */
function figureDiv({
  id = ID,
  data = '[{"x":[1,2],"y":[3,4],"type":"scatter","name":"a \\"b\\" ]}) c"}]',
  layout = '{"title":{"text":"T \\u002f U"}}',
  config = '{"responsive": true}',
  height = "100%",
  load = '<script charset="utf-8" src="https://cdn.plot.ly/plotly-3.4.0.min.js"></script>',
  thens = "",
} = {}) {
  return (
    `<div>                        <script>window.PlotlyConfig = {MathJaxConfig: 'local'};</script>\n` +
    `        ${load}                <div id="${id}" class="plotly-graph-div" style="height:${height}; width:100%;"></div>` +
    `            <script>                window.PLOTLYENV=window.PLOTLYENV || {};` +
    `                                if (document.getElementById("${id}")) {` +
    `                    Plotly.newPlot(                        "${id}",                        ${data},` +
    `                        ${layout},                        ${config}                    )${thens}` +
    `                };            </script>        </div>`
  );
}

const page = (body) => `<html>\n<head><meta charset="utf-8" /></head>\n<body>\n    ${body}\n</body>\n</html>`;

group("detection", () => {
  check("plain page → none", extractPlotlyFigures(page("<p>hello</p>")).length === 0);
  check(
    "div without call → none",
    extractPlotlyFigures(page(`<div id="${ID}" class="plotly-graph-div"></div>`)).length === 0,
  );
  check(
    "call without div → none",
    extractPlotlyFigures(page(`<script>Plotly.newPlot("x", [], {})</script>`)).length === 0,
  );
});

group("CDN export (default)", () => {
  const figs = extractPlotlyFigures(page(figureDiv()));
  check("one figure", figs.length === 1, JSON.stringify(figs));
  const f = figs[0];
  check("no error", f && !("error" in f), f && f.error);
  check("id", f.id === ID);
  check("data: brackets and quotes inside strings", f.data?.[0]?.name === 'a "b" ]}) c');
  check("layout: JSON escapes decoded", f.layout?.title?.text === "T / U");
  check("config", f.config?.responsive === true);
  check("relative height → none", f.height === undefined);
  check("no frames, no animation", !f.frames && !f.animate);
});

group("fixed height, inline bundle placed before", () => {
  // include_plotlyjs=True: the bundle precedes the div and mentions Plotly.newPlot
  // and the class name itself — the call must be looked for after the div.
  const load = `<script>/* bundle */ function x(){ Plotly.newPlot("${ID}", "nope"); return '<div class="plotly-graph-div">'; }</script>`;
  const figs = extractPlotlyFigures(page(figureDiv({ load, height: "525px" })));
  check("one figure", figs.length === 1, JSON.stringify(figs));
  check("read after the div", figs[0] && !("error" in figs[0]), figs[0]?.error);
  check("height in px", figs[0]?.height === 525);
});

group("frames, auto_play, post_script (ignored)", () => {
  const frames = '[{"name":"f0","data":[{"y":[1,2]}]},{"name":"f1","data":[{"y":[2,1]}]}]';
  const thens =
    `.then(function(){\n                            Plotly.addFrames('${ID}', ${frames});\n                        })` +
    `.then(function(){\n                            Plotly.animate('${ID}', null, {"frame": {"duration": 500}});\n                        })` +
    `.then(function(){\n                            alert(1)\n                        })`;
  const [f] = extractPlotlyFigures(page(figureDiv({ thens })));
  check("no error", f && !("error" in f), f?.error);
  check("frames", f?.frames?.length === 2 && f.frames[1].name === "f1");
  check("animation options", f?.animate?.frame?.duration === 500);

  const [g] = extractPlotlyFigures(
    page(
      figureDiv({
        thens:
          `.then(function(){\n Plotly.addFrames('${ID}', ${frames});\n })` +
          `.then(function(){\n Plotly.animate('${ID}', null);\n })`,
      }),
    ),
  );
  check("animate without options → {}", g && g.animate && Object.keys(g.animate).length === 0);

  const [h] = extractPlotlyFigures(
    page(figureDiv({ thens: `.then(function(){\n Plotly.addFrames('${ID}', ${frames});\n })` })),
  );
  check("frames without auto_play → no animation", h && h.frames?.length === 2 && !h.animate);
});

group("several figures (full_html=False, concatenated)", () => {
  const ids = ["a1", "b2", "c3"];
  const figs = extractPlotlyFigures(
    page(ids.map((id, i) => figureDiv({ id, layout: `{"title":{"text":"${i}"}}` })).join("\n")),
  );
  check("three figures", figs.length === 3, JSON.stringify(figs.map((f) => f.id)));
  check("page order", figs.map((f) => f.id).join() === ids.join());
  check("each its own layout", figs.every((f, i) => f.layout?.title?.text === String(i)));
});

group("unreadable figure → reported, the others kept", () => {
  const bad = figureDiv({ id: "bad", data: "[{,}]" });
  const figs = extractPlotlyFigures(page(bad + figureDiv({ id: "ok" })));
  check("two entries", figs.length === 2, JSON.stringify(figs));
  check("first is an error", figs[0] && "error" in figs[0] && figs[0].id === "bad");
  check("second is fine", figs[1] && !("error" in figs[1]) && figs[1].id === "ok");
  const [t] = extractPlotlyFigures(page(figureDiv({ data: '[{"x":[1,2' })));
  check("truncated JSON → error", t && "error" in t);
});

const files = process.argv.slice(2);
if (files.length) {
  group("real exports", () => {
    for (const file of files) {
      if (!fs.existsSync(file)) {
        check(`${file}: readable`, false, "file not found");
        continue;
      }
      const t0 = Date.now();
      const figs = extractPlotlyFigures(fs.readFileSync(file, "utf8"));
      const errors = figs.filter((f) => "error" in f);
      check(`${path.basename(file)}: figures found`, figs.length > 0);
      check(`${path.basename(file)}: all readable`, errors.length === 0, errors.map((e) => e.error).join("\n"));
      console.log(
        `  · ${path.basename(file)} — ${Date.now() - t0} ms, ${figs.length} figure(s), ` +
          figs.map((f) => ("error" in f ? "error" : `${f.data.length} trace(s)${f.frames ? `, ${f.frames.length} frames` : ""}`)).join(" / "),
      );
    }
  });
}

console.log(`\n${failures ? "FAILED" : "OK"} — ${checks - failures}/${checks} checks passed`);
process.exit(failures ? 1 : 0);
