/* kroki-desk: 3D text labels composed from per-glyph meshes (scripts/plotly_glyph_labels.js,
   inserted by scripts/patch_plotly.py into vectorize-text, module 7718 — g, P, c, f, S are that
   module's own functions: layout + raster, contours, clean-pslg, cdt2d, normalization).

   Plotly traces every distinct label from a raster: fillText, getImageData, surface-nets,
   simplification, clean-pslg, cdt2d — ~4 ms per label, on the main thread. Here each character
   is traced once per page and font through that very chain, and a label is assembled from its
   characters' meshes, placed where the canvas puts them (measureText of pairs: kerning
   included). Visually identical, not byte-identical: a character traced alone differs from the
   same character traced inside its word by antialiasing at the outline.

   Anything outside the safe case goes back to Plotly's chain (kdCompose returns null):
   - characters outside kdLatin (right-to-left, CJK, Indic, emoji, combining marks);
   - a pair whose canvas rendering is not the sum of its two characters (ligature, contextual
     alternate, overlapping glyphs) — checked once per (font, pair) on a small canvas;
   - advances that do not add up to the run's measured width; a label wider than the canvas;
   - single characters, and the polygon/polyline outputs Plotly does not use. */
var kdLatin = /^[\n -~\u00a0-\u024f\u0370-\u03ff\u0400-\u045f\u1e00-\u1eff\u2010-\u2027\u2030-\u205e\u20a0-\u20bf\u2100-\u214f\u2190-\u22ff]*$/,
  kdGlyphs = {},
  kdPairs = {},
  kdPairCtx = null,
  kdNoPixels = new Uint8Array(0);

/** Mesh of one character in the context's current font, raw pixel coordinates (origin of g). */
function kdGlyph(canvas, ctx, ch, size, spacing, tags) {
  var key = ctx.font + "\0" + ch;
  if (key in kdGlyphs) return kdGlyphs[key];
  var img = g(canvas, ctx, ch, size, spacing, tags), mesh = null;
  // Same fallback as the original (z): simplified contours first, raw ones if that throws.
  for (var t = 0; t < 2 && !mesh; ++t) {
    try {
      var p = P(img, !t);
      c(p.positions, p.edges);
      mesh = {
        positions: p.positions,
        edges: p.edges,
        cells: f(p.positions, p.edges, { delaunay: false, exterior: false, interior: true }),
      };
    } catch (e) {
      mesh = null;
    }
  }
  return (kdGlyphs[key] = mesh || { positions: [], edges: [], cells: [] });
}

/** Advance of a before b (kerning included) and whether the pair renders as a + b. */
function kdPair(ctx, a, b) {
  var key = ctx.font + "\0" + a + b, pair = kdPairs[key];
  if (pair) return pair;
  var m = ctx.measureText(a + b), w = m.width, k = w - ctx.measureText(b).width, ok = true;
  if (a !== " " && b !== " ") {
    if (!kdPairCtx) {
      var cv = document.createElement("canvas");
      cv.width = 512;
      cv.height = 768;
      kdPairCtx = cv.getContext("2d", { willReadFrequently: true });
    }
    // Three bands: "ab", then "a" and "b" drawn apart at the same advances. Error = pixels
    // where ab differs from a + b, plus the coverage a and b share (overlap).
    var X = kdPairCtx,
      bw = Math.min(512, Math.ceil(Math.max(w, m.actualBoundingBoxRight)) + 130),
      y0 = Math.max(0, 158 - Math.ceil(m.actualBoundingBoxAscent)),
      bh = Math.min(256, 162 + Math.ceil(m.actualBoundingBoxDescent)) - y0,
      err = 0;
    X.fillStyle = "#000";
    X.fillRect(0, 0, 512, 768);
    X.font = ctx.font;
    X.textAlign = "start";
    X.textBaseline = "alphabetic";
    X.direction = "ltr";
    X.fillStyle = "#fff";
    X.fillText(a + b, 64, 160);
    X.fillText(a, 64, 416);
    X.fillText(b, 64 + k, 672);
    var d0 = X.getImageData(0, y0, bw, bh).data,
      d1 = X.getImageData(0, y0 + 256, bw, bh).data,
      d2 = X.getImageData(0, y0 + 512, bw, bh).data;
    for (var i = 0; i < d0.length; i += 4) {
      var v = d1[i] + d2[i];
      err += v > 255 ? v - 255 + Math.abs(d0[i] - 255) : Math.abs(d0[i] - v);
    }
    ok = err <= 1024; // ≈ 4 px² at 64 px
  }
  return (kdPairs[key] = { k: k, ok: ok });
}

/**
 * The output of vectorize-text for label V (triangles or edges), or null to let Plotly's chain
 * trace it. Arguments are q's: canvas, context, options, size, line spacing, style tags.
 * With options.__kdEdges (asked by the glyph cache, module 9366), the edges of the same label
 * are returned there too, so its second call costs nothing.
 */
function kdCompose(V, canvas, ctx, opts, size, spacing, tags) {
  var tri = opts.triangles || opts.triangulate || opts.triangle;
  if (V.length < 2 || !kdLatin.test(V) || (!tri && (opts.polygons || opts.polygon || opts.polyline))) return null;
  // Plotly's own layout (tags, sub/superscripts, line breaks) on a context that records
  // the fillText runs instead of painting.
  var font = ctx.font, runs = [];
  var recorder = {
    get font() { return ctx.font; },
    set font(v) { ctx.font = v; },
    fillStyle: "",
    measureText: function (s) { return ctx.measureText(s); },
    fillText: function (s, x, y) { runs.push([s, x, y, ctx.font]); },
    fillRect: function () {},
    getImageData: function () { return { data: kdNoPixels }; },
  };
  g({ width: canvas.width, height: canvas.height }, recorder, V, size, spacing, tags);
  ctx.font = font;
  var pos = [], cells = [], edges = [];
  for (var r = 0; r < runs.length; ++r) {
    var s = runs[r][0], n = s.length, pen = [0], i, m;
    ctx.font = runs[r][3];
    for (i = 1; i < n; ++i) {
      var pair = kdPair(ctx, s[i - 1], s[i]);
      if (!pair.ok) return (ctx.font = font), null;
      pen[i] = pen[i - 1] + pair.k;
    }
    var w = ctx.measureText(s).width;
    if (Math.abs(pen[n - 1] + ctx.measureText(s[n - 1]).width - w) > 0.01 || runs[r][1] + w + size > canvas.width)
      return (ctx.font = font), null;
    for (i = 0; i < n; ++i) {
      if (s[i] === " ") continue;
      var gl = kdGlyph(canvas, ctx, s[i], size, spacing, tags), gp = gl.positions, o = pos.length,
        dx = runs[r][1] - size + pen[i], dy = runs[r][2] - 2 * size;
      for (m = 0; m < gp.length; ++m) pos.push([gp[m][0] + dx, gp[m][1] + dy]);
      for (m = 0; m < gl.cells.length; ++m) cells.push([gl.cells[m][0] + o, gl.cells[m][1] + o, gl.cells[m][2] + o]);
      for (m = 0; m < gl.edges.length; ++m) edges.push([gl.edges[m][0] + o, gl.edges[m][1] + o]);
    }
  }
  ctx.font = font;
  pos = S(pos, opts, size);
  if (!tri) return { edges: edges, positions: pos };
  if (opts.__kdEdges) {
    opts.__kdEdges.e = edges;
    opts.__kdEdges.p = pos.map(function (e) { return e.slice(); });
  }
  return { cells: cells, positions: pos };
}
/* end of kroki-desk glyph labels */
