"""Performance patches for `ui/vendor/plotly.min.js`, with identical output.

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

4. **isosurface / volume mesh generation** (`generateIsoMeshes`, isosurface `convert`):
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
5. **Shader compilation of gl3d figures** (gl-shader, modules 5091 and 9405): every 3D
   figure has its own WebGL context, hence compiles its ~15 shaders and links its ~14
   programs again. Two waits on the GPU process are removed, the programs are the same:
   - each `compileShader` was followed by a synchronous `getShaderParameter(COMPILE_STATUS)`,
     so the shaders were translated one after the other. The status is now read only when a
     link fails (`kdc`, exported as `kdCheck`), which throws the very error the compile used
     to throw (source and type read back from the shader) — before the link error, vertex
     shader first. A broken shader is thus reported when its program is linked, not when it
     is compiled; same message.
   - `update` linked a throwaway program only to list the active uniforms and attributes,
     then deleted it: 28 links for 14 programs. The list depends only on the two sources (and
     the GPU, the same for the whole page): it is kept per (vertex, fragment) pair and copied
     out on every use.
   Validated on 2026-12-02: `toImage` of a scatter3d + surface figure byte-identical to the
   original bundle; scatter3d 100 points, surface 30², mesh3d cube: −17 to −24 ms per figure
   (about 30 %).

6. **One trace per label** (glyph cache, module 9366, and vectorize-text `E`, module 7718): the
   cache called vectorize-text twice per label, once for the triangles and once for the
   outline edges — two rasters, two contour traces, two simplifications, two clean-pslg runs.
   The edges are the triangulation's input: the first call now hands them over
   (`options.__kdEdges`, copied before cdt2d) and the second call is skipped. When the
   simplified path threw and Plotly fell back to raw contours, nothing is handed over and the
   second call runs as before. Output byte-identical; report figures 15.6 → 9.7 s (Edge,
   6 figures, ~1 100 labels).
7. **Labels composed from per-glyph meshes** (`scripts/plotly_glyph_labels.js`, inserted
   verbatim before vectorize-text's entry `q`, module 7718): each character is traced once
   per page and font through Plotly's own chain, and a label is assembled from its
   characters, placed by `measureText` (pairs, kerning included) after Plotly's own layout
   of the label (tags, sub/superscripts, line breaks), recorded on a fake context. Everything
   outside the safe case falls back to Plotly's chain — see the file's header. **Visually
   identical, not byte-identical** (antialiasing at the glyph outlines: ~0.4 % of the pixels
   of a capture differ, at the edges of the letters). Validated on 2026-12-02 on the report
   figures and a stress figure (tags, accents, Greek, Georgia, kerning pairs), default and
   close-up cameras: 9.7 → 1.1 s with patch 6 (about ×14 against the unpatched chain).

8. **Semi-transparent 3D text and the back walls** (Plotly scatter3d, gl-scatter3d module 8418,
   gl-plot3d's render loop). Two upstream rendering defects, most visible on underscores:
   - gl-plot3d draws every object with alpha into an accumulation framebuffer that has no
     antialiasing (WebGL1, no multisampling), composited over the scene afterwards. A "_" at
     9 px is ~0.5 px thick: depending on the label's sub-pixel position it covers a row of
     pixel centres or none, and vanishes. Plotly's text object is now tagged (`kdText`) and,
     when its colour has alpha, drawn last in the main (antialiased) framebuffer instead,
     with the same blending (`ONE, ONE_MINUS_SRC_ALPHA` per object = the accumulation and
     its composite), depth-tested against the opaque objects, writing no depth. Markers and
     other transparent objects keep the accumulation pass (moving them washed out markers in
     front of a translucent surface). Side effect: semi-transparent text behind a translucent
     surface is no longer attenuated by it.
   - the axes (back walls, grids) wrote depth, so a label near a wall lost the part of its
     screen-space billboard where the wall plane was closer — partly or wholly hidden, opaque
     labels included. Every object lies in front of the back walls: the axes now write no
     depth.
   Validated on 2026-12-02 (Edge headless): underscores back on the report figures; surface,
   translucent surface, mesh3d, isosurface, markers ≤ 60 px of antialiasing noise; time
   unchanged.

Re-run after every update of `plotly.min.js`:
    uv run scripts/patch_plotly.py
Idempotent, replacement by replacement (a bundle patched by an older version of this
script gets the new ones). Fails if a pattern is found neither exactly once nor already
replaced: the upstream code has changed, the patch must be re-examined (and may have
become unnecessary).
"""

import re
from pathlib import Path

TARGET = Path(__file__).resolve().parent.parent / "ui" / "vendor" / "plotly.min.js"
# Patch 7: readable source inserted as is; the block between its first line and its end marker
# is removed before patching, so that an edited file replaces the previous insertion.
GLYPH_LABELS = (Path(__file__).resolve().parent / "plotly_glyph_labels.js").read_text(encoding="utf-8")
GLYPH_BLOCK = re.compile(
    re.escape(GLYPH_LABELS.split("\n", 1)[0]) + r".*?/\* end of kroki-desk glyph labels \*/\n", re.S
)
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
    # 4. isosurface/volume: reject the tetrahedra (`Le` = tryCreateTetra) and cells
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
    # 5. gl-shader: no synchronous wait per compiled shader (checked on a failed link
    #    only), and the throwaway link that listed uniforms/attributes made once per
    #    (vertex, fragment) pair. Module 5091 (shader cache) then 9405 (update).
    (
        "a.shader=k,a.program=M;var s=o(8866),l=o(2992)",
        "a.shader=k,a.program=M,a.kdCheck=kdc;var s=o(8866),l=o(2992)",
    ),
    (
        "function m(T,L,x){var C=T.createShader(L);if(T.shaderSource(C,x),T.compileShader(C),"
        "!T.getShaderParameter(C,T.COMPILE_STATUS)){var S=T.getShaderInfoLog(C);",
        "function m(T,L,x){var C=T.createShader(L);return T.shaderSource(C,x),T.compileShader(C),C}"
        "function kdc(T,C){var x,L;if(!T.getShaderParameter(C,T.COMPILE_STATUS)){"
        "x=T.getShaderSource(C),L=T.getShaderParameter(C,T.SHADER_TYPE);var S=T.getShaderInfoLog(C);",
    ),
    (
        "throw new s(S,g.short,g.long)}return C}v.getShaderReference",
        "throw new s(S,g.short,g.long)}}v.getShaderReference",
    ),
    (
        '!T.getProgramParameter(g,T.LINK_STATUS)){var E=T.getProgramInfoLog(g);'
        'throw new s(E,"Error linking program: "+E)}return g}',
        '!T.getProgramParameter(g,T.LINK_STATUS)){kdc(T,L),kdc(T,x);var E=T.getProgramInfoLog(g);'
        'throw new s(E,"Error linking program: "+E)}return g}',
    ),
    (
        "c=o(5091),f=o(2145),h=o(8866);function d(p){",
        "c=o(5091),f=o(2145),h=o(8866),kdI=new Map;function d(p){",
    ),
    (
        "!M||!T){var P=C.createProgram();if(C.attachShader(P,x.fragShader),C.attachShader(P,x.vertShader),"
        "C.linkProgram(P),!C.getProgramParameter(P,C.LINK_STATUS)){var E=C.getProgramInfoLog(P);"
        'throw new h(E,"Error linking program:"+E)}M=M||f.uniforms(C,P),T=T||f.attributes(C,P),C.deleteProgram(P)}',
        "!M||!T){var kv=kdI.get(p),kw=kv&&kv.get(k);if(!kw){var P=C.createProgram();"
        "if(C.attachShader(P,x.fragShader),C.attachShader(P,x.vertShader),"
        "C.linkProgram(P),!C.getProgramParameter(P,C.LINK_STATUS)){c.kdCheck(C,x.vertShader),"
        "c.kdCheck(C,x.fragShader);var E=C.getProgramInfoLog(P);"
        'throw new h(E,"Error linking program:"+E)}kw=[f.uniforms(C,P),f.attributes(C,P)],'
        "C.deleteProgram(P),kv||kdI.set(p,kv=new Map),kv.set(k,kw)}"
        "var kc=function(e){return e.map(function(t){return{name:t.name,type:t.type}})};"
        "M=M||kc(kw[0]),T=T||kc(kw[1])}",
    ),
    # 6. one trace per label: the triangles call hands its edges over to the edges call
    (
        "m.triangles=!0;var b=s(c,m);m.triangles=!1;var p=s(c,m),k,M;",
        "var kdE=m.__kdEdges={};m.triangles=!0;var b=s(c,m);m.triangles=!1;delete m.__kdEdges;"
        "var p=kdE.e?{edges:kdE.e,positions:kdE.p}:s(c,m),k,M;",
    ),
    (
        "if(c(H,ie),G.polygons||G.polygon||G.polyline)",
        "if(c(H,ie),j&&G.__kdEdges&&(G.__kdEdges.e=ie.map(function(e){return e.slice()}),"
        "G.__kdEdges.p=H.map(function(e){return e.slice()})),G.polygons||G.polygon||G.polyline)",
    ),
    # 8. scatter3d: tag the text object
    (
        "this.textMarkers=YPe(a),this.textMarkers._trace=this,this.textMarkers.highlightScale=1,",
        "this.textMarkers=YPe(a),this.textMarkers._trace=this,this.textMarkers.highlightScale=1,this.textMarkers.kdText=!0,",
    ),
    # 8. gl-scatter3d: alpha text stays out of the (non-antialiased) accumulation pass
    (
        "g.isTransparent=function(){if(this.hasAlpha)return!0;",
        "g.isTransparent=function(){if(this.hasAlpha&&!this.kdText)return!0;",
    ),
    # 8. its main geometry is drawn by kdDrawText only, projections not there
    (
        "function re(be,Be,Le,me,Pe,ce,He){var lt=Le.gl;if((ce===Le.projectHasAlpha||He)&&_e(Be,Le,me,Pe),ce===Le.hasAlpha||He){",
        "function re(be,Be,Le,me,Pe,ce,He){var lt=Le.gl;if((ce===Le.projectHasAlpha||He)&&!Le.kdMainOnly&&_e(Be,Le,me,Pe),ce===Le.hasAlpha&&(!ce||!Le.kdText||Le.kdMainOnly)||He){",
    ),
    # 8. kdDrawText: same blending as accumulation + composite, no depth write
    (
        "g.drawTransparent=function(be){var Be=this.useOrtho?this.orthoShader:this.shader;re(Be,this.projectShader,this,be,this.pixelRatio,!0,!1)},",
        "g.drawTransparent=function(be){var Be=this.useOrtho?this.orthoShader:this.shader;re(Be,this.projectShader,this,be,this.pixelRatio,!0,!1)},g.kdDrawText=function(be){if(!this.kdText||!this.hasAlpha)return;var gl=this.gl;gl.enable(gl.BLEND),gl.blendFunc(gl.ONE,gl.ONE_MINUS_SRC_ALPHA),gl.depthMask(!1),this.kdMainOnly=!0;try{re(this.useOrtho?this.orthoShader:this.shader,this.projectShader,this,be,this.pixelRatio,!0,!1)}finally{this.kdMainOnly=!1,gl.depthMask(!0),gl.disable(gl.BLEND)}},",
    ),
    # 8. gl-plot3d: axes write no depth
    (
        "var jr=!1;ie.enable&&(jr=jr||ie.isTransparent(),ie.draw(Be))",
        "var jr=!1;ie.enable&&(jr=jr||ie.isTransparent(),z.depthMask(!1),ie.draw(Be),z.depthMask(!0))",
    ),
    # 8. gl-plot3d: semi-transparent text last, in the main framebuffer
    (
        "Se=!1;for(var rt=0;rt<je;++rt)Ee[rt].dirty=!1",
        "z.enable(z.DEPTH_TEST),z.depthFunc(z.LEQUAL);for(var rt=0;rt<je;++rt)Ee[rt].kdDrawText&&Ee[rt].kdDrawText(Be);Se=!1;for(var rt=0;rt<je;++rt)Ee[rt].dirty=!1",
    ),
    # 7. labels composed from per-glyph meshes (scripts/plotly_glyph_labels.js)
    ("function q(V,G,Z,j){var N=64,", GLYPH_LABELS + "function q(V,G,Z,j){var N=64,"),
    (
        'Z.direction="ltr";var ae=g(G,Z,V,N,H,ie);return z(ae,j,N)}',
        'Z.direction="ltr";var kd=kdCompose(V,G,Z,j,N,H,ie);if(kd)return kd;'
        "var ae=g(G,Z,V,N,H,ie);return z(ae,j,N)}",
    ),
]


def main() -> None:
    # Raw bytes: do not let Python rewrite the vendor's line endings.
    text = TARGET.read_bytes().decode("utf-8")
    original = text
    text = GLYPH_BLOCK.sub("", text)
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
    if text == original:
        print(f"already patched: {TARGET}")
        return
    if not text.startswith(MARKER):
        text = MARKER + text
    TARGET.write_bytes(text.encode("utf-8"))
    print(f"patched ({applied} replacements): {TARGET}")


if __name__ == "__main__":
    main()
