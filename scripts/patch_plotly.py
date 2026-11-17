"""Performance patch for `ui/vendor/plotly.min.js` (vectorize-text), with identical output.

Plotly gl3d turns every 3D text label (`scatter3d` with `mode: "...text"`, axis titles and
ticks) into triangles: fillText on a shared canvas, `getImageData`, contours
(surface-nets), simplification, graph cleanup (clean-pslg), triangulation (cdt2d). On a
report with 4 figures and 298 distinct labels, this chain took ~9 s, 6.6 s of it in
clean-pslg — for nothing:

1. **clean-pslg** (module 332, function `L`) converts *all* points to exact rationals
   (`big-rat`/`bn.js`, hence the `gcd`s) then converts them back to floats, even when
   there is no edge crossing to compute (0 out of 588 measured calls). A rational built
   from a float gives that float back: with no crossing, we keep the floats (sorted by
   numeric comparison, `b()` accepts a number). With a crossing, the exact path is
   unchanged.
2. **Canvas fill** (module 7718): before every label, the 8192×1024 canvas was fully
   repainted black. Outside the area dirtied by the previous label it is already opaque
   black (invariant set by the first full fill): only that area is repainted. Full fill
   on the first call and after any resize (which resets the canvas to zero).
3. **`willReadFrequently`** on that canvas (module 4359): it is read back for every label.

Validated on 2026-10-19: 588 meshes byte-for-byte identical to the original chain
(full sequence, same font options as Plotly); 4 figures 9.3 → 3.6 s.

4. **Hook for meshes built elsewhere** (module 9366, the per-(font, text) glyph cache of
   gl-scatter3d): on a cache miss, `window.__kdVectorizeText(text, font, options,
   vectorize, pixelRatio)` is asked first (the ratio the meshes are about to be divided
   by). `[triangles, outlines]` skips the two vectorize-text calls;
   `false` answers an empty label **without caching it** (the app collects the label and
   redraws the figure once it has the mesh); `null` keeps the chain above. The app builds
   the meshes from the font outlines in Rust (`src-tauri/src/glyphs/`,
   `ui/js/plotlytext.js`). Not identical output, by design.
5. **Layout without raster** (module 7718): a context carrying `__kdRecord` stops
   vectorize-text right after its layout — the app runs Plotly's own layout of a label
   (tags, sub/superscripts, line breaks) on a context that records the `fillText` calls.
6. **Hook for mesh3d cells built elsewhere** (mesh3d `convert`, trace without `i`/`j`/`k`
   and `alphahull ≠ 0`): `window.__kdMeshCells(alphahull, delaunayaxis, positions)` is
   asked first, with the positions Plotly computed (scaled to the scene). Cells are used
   as is; `false` = no cells for now (the app collects the request and redraws the figure
   once it has them); `null` keeps Plotly's triangulation. The app builds the cells in
   Rust (`src-tauri/src/triangulate/`, `ui/js/plotlymesh.js`) — identical to Plotly's,
   order included, checked by `cargo test triangulate`.
7. **isosurface / volume mesh generation** (`generateIsoMeshes`, isosurface `convert`):
   each surface level visits every grid cell, and for each of its 5 tetrahedra
   `tryCreateTetra` allocated the 4 vertices as `[x, y, z, value]` arrays *before* testing
   their values — ~58 million short-lived arrays for a 100³ volume of 12 levels. While
   drawing surfaces (not the spaceframe), a tetrahedron whose 4 values are all outside
   [min, max], or all inside, draws nothing and changes no state: it is now rejected from
   `data._value` first (`inRange` on the same values). Same one level up, in `addCube`:
   a cell whose 8 values are all outside, or all inside, has only such tetrahedra.
   Validated on 2026-11-17: 1 000 random traces (isosurface/volume, patterns, caps,
   slices, spaceframe, partial fills, reversed / non-uniform grids, Float32Array, NaN),
   every output array (`_meshX/Y/Z/Intensity/I/J/K`) hash-identical; `newPlot` of a 60³
   volume 1.85 → 0.84 s, 100³ 7.7 → 3.0 s (the rest is Plotly's generic gl3d path).

Re-run after every update of `plotly.min.js`:
    uv run scripts/patch_plotly.py
Idempotent, replacement by replacement (a bundle patched by an older version of this
script gets the new ones). Fails if a pattern is found neither exactly once nor already
replaced: the upstream code has changed, the patch must be re-examined (and may have
become unnecessary).
"""

from pathlib import Path

TARGET = Path(__file__).resolve().parent.parent / "ui" / "vendor" / "plotly.min.js"
MARKER = "/* kroki-desk: vectorize-text patch (scripts/patch_plotly.py) */\n"

REPLACEMENTS = [
    # 3. canvas read back for every label: CPU backing
    (
        'l=document.createElement("canvas"),l.width=8192,l.height=1024,u=l.getContext("2d"))',
        'l=document.createElement("canvas"),l.width=8192,l.height=1024,'
        'u=l.getContext("2d",{willReadFrequently:!0}))',
    ),
    # 1. clean-pslg: rationals only if there are crossings (G)
    (
        "N,H,ie=q.map(function(mt){return[c(mt[0]),c(mt[1])]});",
        "N,H,ie=G.length?q.map(function(mt){return[c(mt[0]),c(mt[1])]}):null;",
    ),
    (
        "var at=ie[mt[1]],ct=ie[Ht[1]];return f(at[0],ct[0])||f(at[1],ct[1])}",
        "if(!ie){var a1=q[mt[1]],c1=q[Ht[1]];return a1[0]-c1[0]||a1[1]-c1[1]}"
        "var at=ie[mt[1]],ct=ie[Ht[1]];return f(at[0],ct[0])||f(at[1],ct[1])}",
    ),
    (
        "j?V.push([ce,Be,He]):V.push([ce,Be])}return ie}",
        "j?V.push([ce,Be,He]):V.push([ce,Be])}return ie||q.map(function(mt){return[mt[0],mt[1]]})}",
    ),
    (
        "function b(q){var V=h(q);return",
        'function b(q){var V=typeof q=="number"?q:h(q);return',
    ),
    # 2. only repaint the area dirtied by the previous label
    (
        'V.height<Be&&(V.height=Be),G.fillStyle="#000",G.fillRect(0,0,V.width,V.height),G.fillStyle="#fff";',
        'V.height<Be&&(V.height=Be),G.fillStyle="#000",'
        "(!V.__kdDirty||V.__kdDirty[2]!==V.height||V.__kdDirty[3]!==V.width"
        '?G.fillRect(0,0,V.width,V.height):G.fillRect(0,0,V.__kdDirty[0],V.__kdDirty[1])),G.fillStyle="#fff";',
    ),
    (
        "var tt=be,je=ke+re*ge,Ue=l(G.getImageData(0,0,tt,je).data,[je,tt,4]);",
        "var tt=be,je=ke+re*ge;"
        "V.__kdDirty=[Math.min(V.width,tt+4*Se),Math.min(V.height,je+4*re),V.height,V.width];"
        "var Ue=l(G.getImageData(0,0,tt,je).data,[je,tt,4]);",
    ),
    # 4. glyph cache miss: meshes supplied by the app first, or an uncached empty label
    (
        (
            "m.triangles=!0;var b=s(c,m);m.triangles=!1;var p=s(c,m),k,M;",
            # previous versions of this replacement (3.31.0 development)
            'var kd=typeof __kdVectorizeText=="function"?__kdVectorizeText(c,f):null;'
            "m.triangles=!0;var b=kd?kd[0]:s(c,m);m.triangles=!1;var p=kd?kd[1]:s(c,m),k,M;",
            'var kd=typeof __kdVectorizeText=="function"?__kdVectorizeText(c,f,m,s):null;'
            "if(kd===!1)return[{cells:[],positions:[]},{edges:[],positions:[]},[[0,0],[0,0]]];"
            "m.triangles=!0;var b=kd?kd[0]:s(c,m);m.triangles=!1;var p=kd?kd[1]:s(c,m),k,M;",
        ),
        'var kd=typeof __kdVectorizeText=="function"?__kdVectorizeText(c,f,m,s,h):null;'
        "if(kd===!1)return[{cells:[],positions:[]},{edges:[],positions:[]},[[0,0],[0,0]]];"
        "m.triangles=!0;var b=kd?kd[0]:s(c,m);m.triangles=!1;var p=kd?kd[1]:s(c,m),k,M;",
    ),
    # 5. recording context: layout only
    (
        "var ae=g(G,Z,V,N,H,ie);return z(ae,j,N)",
        "var ae=g(G,Z,V,N,H,ie);return Z.__kdRecord?null:z(ae,j,N)",
    ),
    # 6. mesh3d triangulation: cells supplied by the app first, or none for now
    (
        "else e.alphahull===0?a=kDt(i):e.alphahull>0?a=EDt(e.alphahull,i):a=IDt(e.delaunayaxis,i);",
        'else{var kd=e.alphahull!==0&&typeof __kdMeshCells=="function"'
        "?__kdMeshCells(e.alphahull,e.delaunayaxis,i):null;"
        "kd===!1?a=[]:kd?a=kd:e.alphahull===0?a=kDt(i):e.alphahull>0?a=EDt(e.alphahull,i):a=IDt(e.delaunayaxis,i)}",
    ),
    # 7. isosurface/volume: reject the tetrahedra (`Le` = tryCreateTetra) and cells
    #    (`me` = addCube) that draw nothing before allocating their vertices.
    #    `e` = the trace, `re` = inRange, `a` / `o` = drawingSurface / drawingSpaceframe.
    (
        "function Le(St,Tt,dt,Et){var pt=!1,jt=ke(Tt),",
        "function Le(St,Tt,dt,Et){var kv=e._value,k0=re(kv[Tt[0]],dt,Et),k1=re(kv[Tt[1]],dt,Et),"
        "k2=re(kv[Tt[2]],dt,Et),k3=re(kv[Tt[3]],dt,Et);"
        "if(!k0&&!k1&&!k2&&!k3||k0&&k1&&k2&&k3&&!o)return!1;var pt=!1,jt=ke(Tt),",
    ),
    (
        "function me(St,Tt,dt,Et,pt,jt,or,mr,Ar,ei,qr){var jr=!1;",
        "function me(St,Tt,dt,Et,pt,jt,or,mr,Ar,ei,qr){if(a&&!o){var kv=e._value,"
        "kn=re(kv[Tt],ei,qr)+re(kv[dt],ei,qr)+re(kv[Et],ei,qr)+re(kv[pt],ei,qr)"
        "+re(kv[jt],ei,qr)+re(kv[or],ei,qr)+re(kv[mr],ei,qr)+re(kv[Ar],ei,qr);"
        "if(kn===0||kn===8)return!1}var jr=!1;",
    ),
]


def main() -> None:
    # Raw bytes: do not let Python rewrite the vendor's line endings.
    text = TARGET.read_bytes().decode("utf-8")
    applied = 0
    for olds, new in REPLACEMENTS:
        # Already applied. Not `old not in text`: some replacements keep
        # their pattern inside (prefix added in front of it).
        if text.count(new) == 1:
            continue
        # Upstream pattern, or the output of an older version of this script.
        olds = (olds,) if isinstance(olds, str) else olds
        found = [old for old in olds if text.count(old) == 1]
        if len(found) != 1:
            counts = ", ".join(str(text.count(old)) for old in olds)
            raise SystemExit(
                f"pattern found {counts} times (expected: 1) — plotly.min.js has changed, "
                f"patch to be re-examined:\n  {olds[0][:100]}"
            )
        text = text.replace(found[0], new)
        applied += 1
    if not applied:
        print(f"already patched: {TARGET}")
        return
    if not text.startswith(MARKER):
        text = MARKER + text
    TARGET.write_bytes(text.encode("utf-8"))
    print(f"patched ({applied} replacements): {TARGET}")


if __name__ == "__main__":
    main()
