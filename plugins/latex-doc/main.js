// @ts-check
// latex-doc plugin — worker entry (Kroki Desk protocol v1, see
// doc/plugin-protocol.md in the application repository).
//
// Capabilities:
// - `document:markdown`: a standalone .tex file becomes a derived markdown
//   document via texToMarkdown — formulas stay as `$…$` / `$$…$$` and are
//   rendered by the host's KaTeX;
// - `fence:markdown`   : a ```latex fence in a .md gets the same rendering,
//   without a heading title (the content is fed back into the host's full
//   pipeline, KaTeX included);
// - `highlight:code`   : highlighting of the **whole file**, requested by the
//   application's "source code" view. Two names for the same grammar,
//   `tex-source` and `latex-source`: the host looks for `<ext>-source`, and the
//   plugin serves both extensions `.tex` and `.latex`.
// - `read:siblings`    : the files of `\input` / `\include` (a shared preamble),
//   read through the host, which confines them to the document's folder and
//   to the `.tex` extension (`siblingExtensions`).
//
// The global `kd` is provided by the host runtime (kd_runtime.js), injected
// before this module in the sandboxed worker.

import { inputCandidates, inputsOf, texToMarkdown } from "./tex.js";
import { highlightLatex } from "./texhl.js";

kd.onRequest("initialize", () => ({ ok: true }));

// `locale` (interface language, protocol §6.1) only picks the language of the
// warnings and banners; the labels written into the rendering follow the
// document's own language (babel/polyglossia).
/**
 * Reads the files the source imports, then their own imports, by name as
 * written — TeX resolves every `\input` against the main document's folder,
 * nested ones included. Unreadable = `null`: texToMarkdown warns about it.
 * `read` = paths actually read, relative to `dir`: the document's
 * `dependencies`, which Kroki Desk (≥ 3.32.0) watches to re-render it.
 * @param {string} source
 * @param {unknown} dir folder of the document being processed
 * @returns {Promise<{ files: import("./tex.js").InputFiles | undefined, read: string[] }>}
 */
async function readInputs(source, dir) {
  /** @type {string[]} */
  const read = [];
  if (typeof dir !== "string" || !dir) return { files: undefined, read };
  /** @type {import("./tex.js").InputFiles} */
  const files = {};
  const queue = inputsOf(source);
  // Bound on the files followed: a document is not a file tree crawler.
  for (let tries = 0; queue.length && tries < 64; ) {
    const name = /** @type {string} */ (queue.shift());
    if (Object.hasOwn(files, name)) continue;
    files[name] = null;
    for (const rel of inputCandidates(name)) {
      tries++;
      try {
        const { text } = await kd.request("host/readFile", { rel, dir });
        files[name] = String(text ?? "");
        read.push(rel);
        queue.push(...inputsOf(files[name]));
        break;
      } catch {
        // not found, or outside the folder / the allowlist: next candidate
      }
    }
  }
  return { files, read };
}

kd.onRequest("document/transform", async ({ text, title, locale, dir }) => {
  const source = String(text ?? "");
  const { files, read } = await readInputs(source, dir);
  return {
    ...texToMarkdown(source, { title: title == null ? undefined : String(title), locale, files }),
    dependencies: read,
  };
});

// In a fence, the source is a fragment: neither preamble nor `\begin{document}`
// required, and no `#` title (it would split the host document in two).
kd.onRequest("fence/render", async ({ source, locale, dir }) => {
  const text = String(source ?? "");
  const { files } = await readInputs(text, dir);
  const { markdown } = texToMarkdown(text, { fragment: true, locale, files });
  return { format: "markdown", content: markdown };
});

kd.onRequest("highlight/render", ({ code }) => ({ html: highlightLatex(String(code ?? "")) }));
