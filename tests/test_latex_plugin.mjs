// Test of the latex-doc plugin (.tex rendering) — standalone, no npm dependency
// and no running application: it directly imports `plugins/latex-doc/tex.js`
// and compiles the emitted formulas with the **repo's vendored KaTeX**, the one
// that will actually run in the webview.
//
//   node tests/test_latex_plugin.mjs                 # regression suite
//   node tests/test_latex_plugin.mjs file.tex …      # + real documents
//
// The two checks that matter:
//   1. the expected structure is present in the derived markdown;
//   2. **every** emitted formula compiles — a formula rejected by KaTeX
//      would show up in red in the application.

import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import fs from "node:fs";
import path from "node:path";

const MARKER = String.fromCharCode(1); // internal reference marker (tex.js)
const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, "..");
const require = createRequire(import.meta.url);
const katex = require(path.join(repo, "ui/vendor/katex/katex.min.js"));
const { texToMarkdown, docLanguage, inputsOf, inputCandidates } = await import(
  "file:///" + path.join(repo, "plugins/latex-doc/tex.js").replace(/\\/g, "/")
);
const { highlightLatex } = await import(
  "file:///" + path.join(repo, "plugins/latex-doc/texhl.js").replace(/\\/g, "/")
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

/**
 * Extracts the formulas of a markdown: standalone `$$` blocks then inline `$…$`.
 * Fenced code blocks are excluded — markdown-it does not look for formulas
 * in them (folded TikZ source, example JSON…).
 */
function formulasOf(md) {
  const lines = md.split("\n");
  const out = [];
  const inDisplay = new Set();
  let open = -1;
  let fence = null;
  lines.forEach((l, i) => {
    const f = /^\s*(`{3,})/.exec(l);
    if (fence ? f && f[1].length >= fence.length && !l.trim().slice(f[1].length) : f) {
      fence = fence ? null : f[1];
      inDisplay.add(i);
      return;
    }
    if (fence) {
      inDisplay.add(i);
      return;
    }
    if (l.trim() !== "$$") return;
    if (open < 0) {
      open = i;
    } else {
      out.push({ kind: "display", line: open + 1, tex: lines.slice(open + 1, i).join("\n") });
      for (let k = open; k <= i; k++) inDisplay.add(k);
      open = -1;
    }
  });
  const unclosed = open >= 0 ? open + 1 : 0;
  const split = [];
  lines.forEach((l, i) => {
    if (inDisplay.has(i)) return;
    // A literal `$` is emitted as an entity: an odd number of `$` on a
    // line is a formula cut by a line break, which texmath will not
    // recognize (and which the regex below would not see).
    if ((l.match(/(?<!\\)\$/g) ?? []).length % 2) split.push(i + 1);
    for (const m of l.matchAll(/(?<!\\)\$([^$\n]+?)(?<!\\)\$/g)) {
      out.push({ kind: "inline", line: i + 1, tex: m[1] });
    }
  });
  return { formulas: out, unclosed, split };
}

/**
 * Anchoring invariant: an anchor is always placed right before real
 * content. If it points at an empty line, a line was removed after the
 * fact without readjusting the anchors — the preview ↔ source sync would drift.
 */
function misalignedAnchors(md, anchors) {
  const lines = md.split("\n");
  return anchors.filter(([mdLine]) => mdLine >= lines.length || lines[mdLine].trim() === "");
}

/**
 * Drift invariant, stricter than `misalignedAnchors`: an anchor taken on a
 * `\section`-like source line must land on that heading's anchor or title.
 * A shifted anchor usually still points at content — just not the right one.
 */
function driftedHeadingAnchors(src, md, anchors) {
  const srcLines = src.split("\n");
  const lines = md.split("\n");
  return anchors.filter(
    ([mdLine, srcLine]) =>
      /^\s*\\(sub)*section\*?\s*[{[]/.test(srcLines[srcLine] ?? "") &&
      !/^(<div id="sec-|#{2,6} )/.test(lines[mdLine] ?? ""),
  );
}

/** Compiles all the formulas; returns the list of failures. */
function katexErrors(md) {
  const { formulas, unclosed, split } = formulasOf(md);
  const errors = [];
  if (unclosed) errors.push({ line: unclosed, tex: "(unclosed $$ block)", msg: "unclosed display delimiter" });
  for (const line of split) {
    errors.push({ line, tex: md.split("\n")[line - 1], msg: "inline formula split by a line break" });
  }
  for (const f of formulas) {
    try {
      katex.renderToString(f.tex, {
        displayMode: f.kind === "display",
        throwOnError: true,
        output: "htmlAndMathml",
      });
    } catch (e) {
      errors.push({ ...f, msg: String(e.message).replace(/\s+/g, " ").slice(0, 160) });
    }
  }
  return { errors, total: formulas.length };
}

const doc = (body, preamble = "") =>
  `\\documentclass{article}\n${preamble}\n\\begin{document}\n${body}\n\\end{document}\n`;

// --------------------------------------------------------------------------- //

group("Title, sections and table of contents", () => {
  const { markdown } = texToMarkdown(
    doc("\\section{Objet}\\label{s:o}\nTexte.\n\\subsection{Détail}\nSuite.\n\\section*{Annexe}\nFin."),
    { title: "fallback" },
  );
  check("fallback title used when \\title is absent", markdown.startsWith("# fallback"), markdown.slice(0, 60));
  check("numbered section as h2", /^## 1 Objet$/m.test(markdown), markdown);
  check("numbered subsection as h3", /^### 1\.1 Détail$/m.test(markdown), markdown);
  check("starred section not numbered", /^## Annexe$/m.test(markdown), markdown);
  check("anchor placed before the heading", markdown.includes('<div id="sec-1"></div>'), markdown);

  const t = texToMarkdown(doc("Corps."), { title: "x", }).markdown;
  check("document without \\title still gets a title", t.startsWith("# x"), t.slice(0, 40));

  const withTitle = texToMarkdown(
    doc("Corps.", "\\title{Vrai titre \\\\ sur deux lignes}\\author{A}"),
    { title: "ignoré" },
  ).markdown;
  check("\\title takes precedence over the file name", withTitle.startsWith("# Vrai titre sur deux lignes"), withTitle.slice(0, 80));
  check("\\\\ in the title folded onto one line", !/^# .*\n .*sur deux/.test(withTitle), withTitle.slice(0, 80));
  check("author rendered", withTitle.includes("*A*"), withTitle.slice(0, 120));
});

group("Cross-references", () => {
  const { markdown, warnings } = texToMarkdown(
    doc(
      "\\section{Un}\\label{s:un}\n" +
        "Voir section~\\ref{s:un} et l'équation~\\eqref{e:a}.\n" +
        "\\begin{equation}\\label{e:a} x = 1 \\end{equation}\n" +
        "Et \\ref{s:deux}.\n\\section{Deux}\\label{s:deux}\nFin.",
    ),
  );
  check("backward \\ref resolved to a link", markdown.includes("[1](#sec-1)"), markdown);
  check("forward \\eqref resolved with parentheses", markdown.includes("[(1)](#eq-1)"), markdown);
  check("forward \\ref resolved", markdown.includes("[2](#sec-2)"), markdown);
  check("numbered equation tagged", markdown.includes("\\tag{1}"), markdown);
  check("equation anchor placed", markdown.includes('<div id="eq-1"></div>'), markdown);
  check("no residual internal marker", !markdown.includes(MARKER), markdown);
  check("no warning", warnings.length === 0, warnings.join(" | "));

  const broken = texToMarkdown(doc("Voir \\ref{inconnu}."));
  check("unknown reference reported", broken.warnings.some((w) => w.includes("unresolved")), broken.warnings.join(" | "));
  check("unknown reference rendered visibly", broken.markdown.includes("**?**"), broken.markdown);
});

// A numbered anchor (`eq-3`) moves as soon as an equation is inserted upstream:
// only the LaTeX label is a stable target for a link coming from another document
// (`../doc/modele.tex#eq:sigmaU`).
group("Label anchors (stable cross-document targets)", () => {
  const { markdown, anchors } = texToMarkdown(
    doc(
      "\\section{Modèle}\\label{sec:modele}\n" +
        "\\begin{equation}\\label{eq:sigmaU} \\sigma = 1 \\end{equation}\n" +
        "\\subsection*{Annexe C}\\label{sec:annexeC}\n" +
        "Voir \\eqref{eq:sigmaU} et la section~\\ref{sec:modele}.\n",
    ),
  );
  const lines = markdown.split("\n");
  const lineOf = (id) => lines.findIndex((l) => l.includes(`<div id="${id}"></div>`));

  check("equation label placed as an anchor", lineOf("eq:sigmaU") >= 0, markdown);
  check("alias grafted onto the numbered anchor's line", lineOf("eq:sigmaU") === lineOf("eq-1"), markdown);
  check("label case preserved", !markdown.includes('id="eq:sigmau"'), markdown);
  check("numbered section label", lineOf("sec:modele") >= 0 && lineOf("sec:modele") === lineOf("sec-1"), markdown);
  check("starred subsection label", lineOf("sec:annexeC") >= 0, markdown);
  check("\\eqref still targets the numbered anchor", markdown.includes("[(1)](#eq-1)"), markdown);
  check("sync anchors still aligned", misalignedAnchors(markdown, anchors).length === 0, JSON.stringify(misalignedAnchors(markdown, anchors)));

  const multi = texToMarkdown(doc("\\begin{equation}\\label{eq:a}\\label{eq:b} x = 1 \\end{equation}")).markdown;
  check(
    "two labels on the same target → two anchors",
    multi.includes('<div id="eq:a"></div>') && multi.includes('<div id="eq:b"></div>'),
    multi,
  );

  // A label bearing the name of a numbered anchor must not duplicate it.
  const clash = texToMarkdown(
    doc("\\begin{equation} x = 1 \\end{equation}\n\\begin{equation}\\label{eq-1} y = 2 \\end{equation}"),
  ).markdown;
  check("no duplicate identifier", (clash.match(/id="eq-1"/g) || []).length === 1, clash);

  // Non-anchorable target (no numbered object open): no anchor invented.
  const orphan = texToMarkdown(doc("Texte nu.\\label{x:orphelin}")).markdown;
  check("orphan label ignored", !orphan.includes('id="x:orphelin"'), orphan);

  // Lists remove lines already emitted: the anchor index must follow.
  const inList = texToMarkdown(
    doc(
      "\\begin{itemize}\n\\item Un\n\\item Deux\n\\end{itemize}\n" +
        "\\section{Après}\\label{sec:apres}\n\\begin{equation}\\label{eq:apres} z = 0 \\end{equation}",
    ),
  ).markdown.split("\n");
  const at = (id) => inList.findIndex((l) => l.includes(`<div id="${id}"></div>`));
  check("correct alias after a list (section)", at("sec:apres") >= 0 && at("sec:apres") === at("sec-1"), inList.join("\n"));
  check("correct alias after a list (equation)", at("eq:apres") >= 0 && at("eq:apres") === at("eq-1"), inList.join("\n"));
});

group("Theorems (amsthm)", () => {
  const preamble =
    "\\newtheorem{theorem}{Théorème}\n" +
    "\\newtheorem{proposition}[theorem]{Proposition}\n" +
    "\\newtheorem{hypothese}{Hypothèse}\n" +
    "\\newtheorem*{rem}{Remarque}\n";
  const { markdown } = texToMarkdown(
    doc(
      "\\begin{theorem}[Nommé]\\label{t:1} Énoncé. \\end{theorem}\n" +
        "\\begin{proposition}\\label{p:1} Autre. \\end{proposition}\n" +
        "\\begin{hypothese}\\label{h:1} Une hypothèse. \\end{hypothese}\n" +
        "\\begin{rem} Sans numéro. \\end{rem}\n" +
        "\\begin{proof} La preuve. \\end{proof}\n" +
        "Voir \\ref{t:1}, \\ref{p:1} et \\ref{h:1}.",
      preamble,
    ),
  );
  check("numbered theorem with its title, merged into the body", markdown.includes("**Théorème 1** (Nommé). Énoncé."), markdown);
  check("shared [theorem] counter respected", markdown.includes("**Proposition 2.** Autre."), markdown);
  check("independent counter for hypothese", markdown.includes("**Hypothèse 1.**"), markdown);
  check("starred environment not numbered", /\*\*Remarque\.\*\*/.test(markdown), markdown);
  check("proof rendered (English label without babel)", markdown.includes("*Proof.* La preuve."), markdown);
  check("end of proof marked", markdown.includes("∎"), markdown);
  check("theorem references resolved", /\[1\]\(#theorem-1\)/.test(markdown), markdown);
  check("proposition reference resolved", /\[2\]\(#proposition-2\)/.test(markdown), markdown);
});

group("Redefined \\the<counter> (theorem numbers and their \\ref)", () => {
  const preamble =
    "\\newtheorem{hypothese}{Hypothèse}\n" +
    "\\renewcommand{\\thehypothese}{H\\arabic{hypothese}}\n" +
    "\\newtheorem{regle}{Règle}\n" +
    "\\renewcommand{\\theregle}{R\\Roman{regle}}\n";
  const { markdown } = texToMarkdown(
    doc(
      "\\begin{hypothese}[Spot]\\label{h:spot} A. \\end{hypothese}\n" +
        "\\begin{hypothese}\\label{h:b} B. \\end{hypothese}\n" +
        "\\begin{regle}\\label{r:a} C. \\end{regle}\n" +
        "\\begin{regle}\\label{r:b} D. \\end{regle}\n" +
        "Voir \\ref{h:b} et \\ref{r:b}, et $x=\\ref{h:spot}$.",
      preamble,
    ),
  );
  check("heading uses \\thehypothese", markdown.includes("**Hypothèse H1** (Spot). A."), markdown);
  check("second item numbered H2", markdown.includes("**Hypothèse H2.** B."), markdown);
  check("\\Roman honored", markdown.includes("**Règle RII.** D."), markdown);
  check("\\ref gives the redefined number", markdown.includes("[H2](#hypothese-h2)") && markdown.includes("[RII](#regle-rii)"), markdown);
  check("\\ref inside a formula gives it too", markdown.includes("\\text{H1}"), markdown);
});

group("Package constructs (enumitem, tcolorbox, tabularx, hyperref, textsuperscript)", () => {
  const preamble =
    "\\newtcolorbox{attention}[1][]{colback=red!4,title={Attention --- #1},breakable}\n" +
    "\\newcommand{\\op}[1]{\\hyperref[op:#1]{\\textsf{\\small OP#1}}}\n";
  const { markdown, warnings } = texToMarkdown(
    doc(
      "\\begin{attention}[à lire]\nLe 1\\textsuperscript{er} janvier.\n\\end{attention}\n\n" +
        "Choix : \\begin{enumerate*}[label=(\\alph*)]\\item un ;\\item deux.\\end{enumerate*} Fin.\n\n" +
        "\\begin{tabularx}{\\linewidth}{@{}>{\\bfseries}l X@{}}\n\\toprule\nEntrée & a \\\\\nSortie & b \\\\\n\\bottomrule\n\\end{tabularx}\n\n" +
        "\\begin{enumerate}[leftmargin=*,label=\\textbf{OP\\arabic*}]\n\\item\\label{op:1} Premier.\n\\item\\label{op:2} Second.\n\\end{enumerate}\n\n" +
        "Voir \\op{2} et \\ref{op:1}.",
      preamble,
    ),
  );
  check("no 'rendered without formatting' warning", warnings.length === 0, warnings.join(" | "));
  check("tcolorbox: quote headed by its substituted title", markdown.includes("> **Attention — à lire**"), markdown);
  check("textsuperscript → <sup>", markdown.includes("1<sup>er</sup> janvier"), markdown);
  check("inline list in the paragraph, enumitem labels", markdown.includes("Choix : (a) un ; (b) deux. Fin."), markdown);
  check("tabularx column spec not leaked", !/@|bfseries/.test(markdown.split("\n").filter((l) => l.startsWith("|")).join("\n")), markdown);
  check("tabularx >{\\bfseries} column bold", markdown.includes("| **Entrée** | a |") && markdown.includes("| **Sortie** | b |"), markdown);
  check("enumitem label as item marker", /- <span class="kd-label"><span id="item-\d+"><\/span><span id="op:1"><\/span>\*\*OP1\*\*<\/span> Premier\./.test(markdown), markdown);
  check("\\hyperref[label]{text}: link, label not displayed", /\[OP2\]\(#item-\d+\)/.test(markdown) && !markdown.includes("op:2 OP2"), markdown);
  check("\\ref to an item gives its label", /\[OP1\]\(#item-\d+\)/.test(markdown), markdown);
  check("booktabs table wrapped in kd-booktabs", /<div class="kd-booktabs">\n\n\| /.test(markdown) && /\|\n\n<\/div>/.test(markdown), markdown);
  check("booktabs without \\midrule: empty header, first row in the body", markdown.includes("|  |  |\n| --- | --- |\n| **Entrée** | a |"), markdown);
});

group("booktabs: header only above \\midrule; plain tabular unchanged", () => {
  const { markdown } = texToMarkdown(
    doc(
      "\\begin{tabular}{ll}\\toprule A & B\\\\\\midrule x & y\\\\\\bottomrule\\end{tabular}\n\n" +
        "\\begin{tabular}{|l|l|}\\hline C & D\\\\\\hline z & t\\\\\\hline\\end{tabular}",
    ),
  );
  check("header = row above \\midrule", markdown.includes('<div class="kd-booktabs">\n\n| A | B |\n| --- | --- |\n| x | y |'), markdown);
  check("\\hline table: no wrapper, first row as header", markdown.includes("\n| C | D |\n| --- | --- |\n| z | t |") && (markdown.match(/kd-booktabs/g) ?? []).length === 1, markdown);
});

group("Preamble macros", () => {
  const preamble =
    "\\newcommand{\\E}{\\mathbb{E}}\n" +
    "\\newcommand{\\hyp}[1]{H\\ref{#1}}\n" +
    "\\newcommand{\\pow}[2][2]{#2^{#1}}\n" +
    "\\DeclareMathOperator{\\tr}{tr}\n" +
    "\\newtheorem{hypothese}{Hypothèse}\n";
  const { markdown } = texToMarkdown(
    doc(
      "\\begin{hypothese}\\label{h:iid} Indépendance. \\end{hypothese}\n" +
        "Sous \\hyp{h:iid}, $\\E[X]$ et $\\tr(A)$ et $\\pow{y}$ et $\\pow[3]{z}$.\n" +
        "\\begin{equation} \\E[\\tr(A)] = 0 \\end{equation}",
      preamble,
    ),
  );
  check("argument-less macro expanded", markdown.includes("\\mathbb{E}[X]"), markdown);
  check("\\DeclareMathOperator expanded", markdown.includes("\\operatorname{tr}(A)"), markdown);
  check("macro with optional argument (default)", markdown.includes("y^{2}"), markdown);
  check("macro with optional argument (provided)", markdown.includes("z^{3}"), markdown);
  check("text macro containing \\ref expanded and resolved", /H\[1\]\(#hypothese-1\)/.test(markdown), markdown);
  check("expansion also applied in display math", markdown.includes("\\mathbb{E}[\\operatorname{tr}(A)]"), markdown);
});

group("Listes", () => {
  const { markdown } = texToMarkdown(
    doc(
      "\\begin{itemize}\n\\item Premier point.\n\\item Deuxième avec $x$.\n\\end{itemize}\n" +
        "\\begin{enumerate}\n\\item Un.\n\\item Deux.\n\\end{enumerate}\n" +
        "\\begin{description}\n\\item[Terme] Sa définition.\n\\end{description}",
    ),
  );
  check("bullets with their content", /^- Premier point\.$/m.test(markdown), markdown);
  check("bullet containing a formula", /^- Deuxième avec \$x\$\.$/m.test(markdown), markdown);
  check("numbered list", /^1\. Un\.$/m.test(markdown) && /^2\. Deux\.$/m.test(markdown), markdown);
  check("item with explicit marker", /^- <span class="kd-label">\*\*Terme\*\*<\/span> Sa définition\.$/m.test(markdown), markdown);
  check("no empty bullet", !/^\s*[-\d]+\.?\s*$/m.test(markdown.replace(/^---$/gm, "")), markdown);

  // Lists remove lines already emitted: the anchors must follow.
  const nested = texToMarkdown(
    doc(
      "\\section{A}\n\\begin{itemize}\n\\item Externe\n\\begin{itemize}\n\\item Interne\n\\end{itemize}\n" +
        "\\item Suivant\n\\end{itemize}\n\\section{B}\nAprès la liste.",
    ),
  );
  check("nested list indented", /^ {2}- Interne$/m.test(nested.markdown), nested.markdown);
  const bad = misalignedAnchors(nested.markdown, nested.anchors);
  check("anchors realigned after line removal", bad.length === 0, JSON.stringify(bad));
});

group("Line breaks", () => {
  const { markdown } = texToMarkdown(doc("Ligne un \\\\ ligne deux.\n\nAutre paragraphe."));
  check("\\\\ rendered as a markdown line break", /Ligne un {2}\nligne deux\./.test(markdown), JSON.stringify(markdown));
  check("paragraphs separated", /ligne deux\.\n\nAutre paragraphe\./.test(markdown), JSON.stringify(markdown));
});

group("Tables", () => {
  const { markdown } = texToMarkdown(
    doc(
      "\\begin{tabular}{lc}\n\\hline\nSymbole & Définition \\\\\n\\hline\n" +
        "$h$ & nombre d'heures \\\\\nP\\&L & résultat \\\\\n\\hline\n\\end{tabular}",
    ),
  );
  const rows = markdown.split("\n").filter((l) => l.startsWith("|"));
  check("table emitted with header and separator", rows.length >= 4, markdown);
  check("& separator interpreted as a column", rows[0] === "| Symbole | Définition |", rows[0]);
  check("spec alignment carried over", rows[1] === "| --- | :---: |", rows[1]);
  check("literal \\& kept in the cell", rows.some((r) => r.includes("P&L")), rows.join("\n"));
  check("formula preserved in cell", rows.some((r) => r.includes("$h$")), rows.join("\n"));
});

group("Text, symbols and escapes", () => {
  const { markdown } = texToMarkdown(
    doc("Coût en \\euro{} --- 100\\% de \\textbf{gras} et \\emph{italique}, caf\\'e, na\\\"ive, gar\\c con. Underscore\\_ici. ``Cité''."),
  );
  check("symbole euro", markdown.includes("€"), markdown);
  check("tiret cadratin", markdown.includes("—"), markdown);
  check("escaped percent rendered", markdown.includes("100%"), markdown);
  check("bold and italic", markdown.includes("**gras**") && markdown.includes("*italique*"), markdown);
  check("acute accent recomposed", markdown.includes("café"), markdown);
  check("diaeresis recomposed", markdown.includes("naïve"), markdown);
  check("cedilla recomposed", markdown.includes("garçon"), markdown);
  check("underscore escaped for markdown", markdown.includes("\\_"), markdown);
  check("typographic quotes", markdown.includes("“Cité”"), markdown);
});

group("Math environments", () => {
  const { markdown } = texToMarkdown(
    doc(
      "\\begin{align*} a &= b \\\\ c &= d \\end{align*}\n" +
        "\\begin{equation} \\begin{pmatrix} 1 \\\\ 2 \\end{pmatrix} \\end{equation}\n" +
        "\\begin{equation*} u = v \\end{equation*}\n" +
        "\\[ w = z \\]",
    ),
  );
  check("align* re-wrapped for KaTeX", markdown.includes("\\begin{align*}"), markdown);
  check("\\\\ line breaks preserved", markdown.includes("\\\\"), markdown);
  check("numbered equation", markdown.includes("\\tag{1}"), markdown);
  check("equation* not numbered", !markdown.includes("\\tag{2}"), markdown);
  check("\\[ \\] rendered as display", /^\$\$$/m.test(markdown), markdown);
});

group("Fragment (fence ```latex)", () => {
  const { markdown } = texToMarkdown("\\section{Titre}\nDu texte avec $x^2$.", { fragment: true });
  check("no h1 title added", !markdown.startsWith("# "), markdown.slice(0, 60));
  // `x^2` comes out as `x^{2}`: the parser normalizes implicit groups.
  check("content rendered without \\begin{document}", /Du texte avec \$x\^\{?2\}?\$\./.test(markdown), markdown);
  check("section present", markdown.includes("## 1 Titre"), markdown);
});

group("Robustness", () => {
  for (const [name, src] of [
    ["empty source", ""],
    ["unclosed brace", doc("\\textbf{jamais fermé")],
    ["unclosed environment", doc("\\begin{itemize}\\item a")],
    ["end without begin", "\\end{document}"],
    ["binary"," � \\section{x}"],
  ]) {
    let res;
    try {
      res = texToMarkdown(src, { title: "T" });
    } catch (e) {
      check(`${name}: never throws`, false, e.stack);
      continue;
    }
    check(`${name}: never throws`, true);
    check(`${name}: non-null markdown`, typeof res.markdown === "string", typeof res.markdown);
    check(
      `${name}: valid anchors`,
      Array.isArray(res.anchors) &&
        res.anchors.length > 0 &&
        res.anchors.every((a) => Array.isArray(a) && a.length === 2 && a.every((v) => Number.isFinite(v) && v >= 0)),
      JSON.stringify(res.anchors?.slice(0, 3)),
    );
    check(
      `${name}: sorted anchors`,
      res.anchors.every((a, i, arr) => i === 0 || arr[i - 1][0] <= a[0]),
      JSON.stringify(res.anchors?.slice(0, 6)),
    );
    check(`${name}: no residual internal marker`, !res.markdown.includes(MARKER), name);
  }
});

group("Document language (labels inserted by the plugin)", () => {
  check("without babel: English", docLanguage(doc("x")) === "en");
  const lang = (preamble) => docLanguage(doc("x", preamble));
  check("babel french", lang(String.raw`\usepackage[french]{babel}`) === "fr");
  check("babel: last language = main", lang(String.raw`\usepackage[french,english]{babel}`) === "en");
  check("babel: class option ignored", lang(String.raw`\usepackage[french,a4paper]{babel}`) === "fr");
  check("babel main=", lang(String.raw`\usepackage[main=french,english]{babel}`) === "fr");
  check(
    "language passed as a class option",
    docLanguage(String.raw`\documentclass[11pt,francais]{article} \usepackage{babel} \begin{document}x\end{document}`) === "fr",
  );
  check("polyglossia", lang(String.raw`\usepackage{polyglossia} \setdefaultlanguage{french}`) === "fr");
  check("commented-out babel ignored", lang(String.raw`% \usepackage[french]{babel}`) === "en");
  check("language without labels: English", lang(String.raw`\usepackage[ngerman]{babel}`) === "en");
  const body = [
    String.raw`\begin{abstract}Court.\end{abstract}`,
    String.raw`\part{Cadrage}`,
    String.raw`\section{}`,
    String.raw`\begin{proof}Ok.\end{proof}`,
  ].join("\n");
  const fr = texToMarkdown(doc(body, String.raw`\usepackage{amsthm} \usepackage[french]{babel}`)).markdown;
  check(
    "fr: Résumé, Partie, Démonstration, sans titre",
    fr.includes("**Résumé**") && /^## Première partie — Cadrage$/m.test(fr) && fr.includes("*Démonstration.* Ok.") && fr.includes("(sans titre)"),
    fr,
  );
  const tikz = (nodes) =>
    [String.raw`\begin{tikzpicture}`, nodes ? String.raw`\node (a) at (0,0) {Étape};` : String.raw`\draw (0,0) -- (1,1);`, String.raw`\end{tikzpicture}`].join("\n");
  const frTikz = (nodes) => texToMarkdown(doc(tikz(nodes), String.raw`\usepackage{tikz} \usepackage[french]{babel}`)).markdown;
  check("fr: TikZ with nodes", frTikz(true).includes("<details><summary>Texte des nœuds et source TikZ</summary>"), frTikz(true));
  check("fr: TikZ without nodes", frTikz(false).includes("<details><summary>Source TikZ</summary>"), frTikz(false));
  const en = texToMarkdown(doc(body, String.raw`\usepackage{amsthm}`)).markdown;
  check(
    "en: Abstract, Part, Proof, untitled",
    en.includes("**Abstract**") && /^## Part I — Cadrage$/m.test(en) && en.includes("*Proof.* Ok.") && en.includes("(untitled)"),
    en,
  );
});

group("Interface language (warnings, banner, default title)", () => {
  const src = doc(String.raw`\foo \ref{nulle} \begin{inconnu}x\end{inconnu}`);
  const en = texToMarkdown(src).warnings;
  check(
    "without locale: English",
    en.includes(String.raw`unknown command \foo ignored`) && en.includes("unresolved reference: nulle") &&
      en.includes(`environment "inconnu" rendered without formatting`),
    en,
  );
  const fr = texToMarkdown(src, { locale: "fr" }).warnings;
  check(
    "fr locale: French",
    fr.includes(String.raw`commande inconnue \foo ignorée`) && fr.includes("référence non résolue : nulle") &&
      fr.includes("environnement « inconnu » rendu sans mise en forme"),
    fr,
  );
  // The interface language does not affect the render's labels, which follow the document.
  const proof = texToMarkdown(doc(String.raw`\begin{proof}Ok.\end{proof}`, String.raw`\usepackage{amsthm}`), { locale: "fr" });
  check("fr locale, English document: Proof", proof.markdown.includes("*Proof.* Ok."), proof.markdown);
  check("localized default title", texToMarkdown("x", { locale: "fr" }).markdown.startsWith("# Document LaTeX"), texToMarkdown("x", { locale: "fr" }).markdown);
});

// Discrepancies found by comparing a real document (~40 pages) against its PDF.
group("PDF fidelity: structure", () => {
  const { markdown, anchors } = texToMarkdown(
    doc(
      "\\part{Cadrage}\\label{part:a}\n\\section{Objet}\\label{sec:objet}\nTexte.\n" +
        "\\part{Modèle}\\label{part:b}\n\\section{Suite}\n\\subsection{Détail}\n" +
        "Voir la partie~\\ref{part:b}, §\\ref{sec:objet} et l'annexe~\\ref{app:x}.\n" +
        "\\appendix\n\\section{Annexe}\\label{app:x}\n\\subsection{Sous-annexe}\nFin.",
    ),
  );
  check("part as h2 numbered in roman numerals", /^## Part I — Cadrage$/m.test(markdown), markdown);
  check("sections under a part go down one level", /^### 1 Objet$/m.test(markdown), markdown);
  check("section numbering continues from one part to the next", /^### 2 Suite$/m.test(markdown), markdown);
  check("subsection under a part", /^#### 2\.1 Détail$/m.test(markdown), markdown);
  check("reference to a part in roman numerals", markdown.includes("[II](#part-ii)"), markdown);
  check("lettered appendix", /^### A Annexe$/m.test(markdown) && /^#### A\.1 Sous-annexe$/m.test(markdown), markdown);
  check("reference to an appendix", markdown.includes("[A](#sec-a)"), markdown);
  check("body reference intact after \\appendix", markdown.includes("[1](#sec-1)"), markdown);
  check("no duplicate identifier", new Set(markdown.match(/id="[^"]+"/g)).size === markdown.match(/id="[^"]+"/g).length, markdown);
  check("anchors aligned", misalignedAnchors(markdown, anchors).length === 0, JSON.stringify(misalignedAnchors(markdown, anchors)));

  const plain = texToMarkdown(doc("\\section{Seule}\nTexte.")).markdown;
  check("without \\part, sections still h2", /^## 1 Seule$/m.test(plain), plain);

  const titled = texToMarkdown(
    doc("x", "\\title{Titre principal\\\\[6pt]\n\\large Sous-titre un\\\\\n\\large Sous-titre deux}"),
  ).markdown;
  check("title without its subtitles", titled.startsWith("# Titre principal\n"), titled.slice(0, 120));
  check("subtitles under the title", titled.includes("Sous-titre un  \nSous-titre deux"), titled.slice(0, 120));
});

group("PDF fidelity: theorems", () => {
  const preamble =
    "\\newtheorem{theorem}{Théorème}\n\\theoremstyle{definition}\n\\newtheorem{hypothese}{Hypothèse}\n" +
    "\\theoremstyle{remark}\n\\newtheorem{remark}[theorem]{Remarque}\n";
  const { markdown, anchors } = texToMarkdown(
    doc(
      "\\begin{hypothese}[Agrégation exacte]\\label{h:a}\nPour tout scénario,\n\\[ x = 1 \\]\n\\end{hypothese}\n" +
        "\\begin{remark}[Rangs]\\label{r:a}\nCorps de la remarque.\n\\end{remark}\n" +
        "\\begin{theorem}\n\\[ y = 2 \\]\nPuis du texte.\n\\end{theorem}",
      preamble,
    ),
  );
  check("title of a custom theorem environment", markdown.includes("**Hypothèse 1** (Agrégation exacte). Pour tout scénario,"), markdown);
  check("title brackets absent from the body", !markdown.includes("\\[Agrégation"), markdown);
  check("remark style: italic head", markdown.includes("*Remarque 1* (Rangs). Corps de la remarque."), markdown);
  check("body starting with a formula: header on its own line", /^\*\*Théorème 2\.\*\*\n\n\$\$$/m.test(markdown), markdown);
  check("anchors aligned after header merge", misalignedAnchors(markdown, anchors).length === 0, JSON.stringify(misalignedAnchors(markdown, anchors)));
});

group("PDF fidelity: text and macros", () => {
  const preamble =
    "\\newcommand{\\Kdiff}{K_{\\text{diff}}}\n\\newcommand{\\Sigr}{\\Sigma^{r}}\n\\newcommand{\\al}{\\alpha}\n";
  const { markdown } = texToMarkdown(
    doc(
      "Le c\\oe ur et les n\\oe uds.\n\n" +
        "Route \\texttt{group\\_order/freeze} et \\texttt{a*b}.\n\n" +
        "$\\sqrt{\\sum\\Kdiff^2}+\\sum\\Kdiff$ et $\\al x$ et $\\Sigr w$.\n\n" +
        "0.92 n'est pas une liste.\n\n1. en est une.\n\n" +
        "Formule longue $a = b,\\\n  c = d$ sur deux lignes.\n\n" +
        "\\begin{enumerate}\n\\item[(a)] Premier.\n\\item[(b)] Second.\n\\end{enumerate}",
      preamble,
    ),
  );
  check("space after a command word absorbed", markdown.includes("Le cœur et les nœuds."), markdown);
  check("inline code without escape backslash", markdown.includes("`group_order/freeze`") && markdown.includes("`a*b`"), markdown);
  check("expanded macro glued to a command", markdown.includes("\\sum K_{\\text{diff}}") && !markdown.includes("\\sumK"), markdown);
  check("macro followed by a letter", markdown.includes("\\alpha x"), markdown);
  check("number at paragraph start not escaped", /^0\.92 n’est pas une liste\.$/m.test(markdown), markdown);
  check("real list marker escaped", /^1\\\. en est une\.$/m.test(markdown), markdown);
  check("explicit marker without a duplicated number", /^- <span class="kd-label">\(a\)<\/span> Premier\.$/m.test(markdown) && !/^1\. \(a\)/m.test(markdown), markdown);
  const { errors } = katexErrors(markdown);
  check("formules compilent", errors.length === 0, errors.map((e) => `${e.msg} — ${e.tex}`).join("\n"));
});

group("PDF fidelity: tables, boxes, TikZ", () => {
  const src = doc(
      "\\begin{tabular}{l p{5.0cm} c c p{3.5cm}}\nA & B & C & D & E \\\\\n" +
        "\\multicolumn{5}{l}{\\emph{Groupe}} \\\\\n1 & 2 & 3 & 4 & 5 \\\\\n\\end{tabular}\n\n" +
        "\\begin{center}\n\\fbox{\\parbox{0.92\\textwidth}{\\centering\nEngagement \\textbf{fort}.}}\n\\end{center}\n\n" +
        "\\begin{center}\n\\fbox{\\parbox{0.86\\textwidth}{\\ttfamily\\small\n\\{\\\\\n\\hspace*{1em}\"geo\\_zone\": \"FR\",\\\\\n\\}\n}}\n\\end{center}\n\n" +
        "\\begin{center}\n\\rule{0.4\\textwidth}{0.4pt}\\\\[0.5em]\n\\emph{Pied.}\n\\end{center}\n\n" +
        "\\begin{tikzpicture}[box/.style={draw}]\n\\node[box] (a) at (0,0) {\\textbf{Étape} $x_1$};\n" +
        "\\node[box, below=3mm of a] (b) {Suite\\\\ \\emph{fin}};\n\\draw[->] (a) -- node[above]{non} (b);\n\\end{tikzpicture}\n\n" +
        "\\begin{verbatim}\na\n\n\nb\n\\end{verbatim}\n\n\\section{Après}\nFin.",
  );
  const { markdown, anchors, warnings } = texToMarkdown(src);
  // Exact anchor (not merely "non-empty"): one extra line emitted
  // upstream shifts the sync by one line over the whole rest of the document.
  const secSrc = src.split("\n").findIndex((l) => l.startsWith("\\section{Après}"));
  const secMd = markdown.split("\n").indexOf('<div id="sec-1"></div>');
  check(
    "next section's anchor exactly on its line",
    anchors.some(([m, s]) => m === secMd && s === secSrc),
    JSON.stringify({ secMd, secSrc, anchors: anchors.slice(-4) }),
  );
  check("verbatim blank lines preserved", markdown.includes("\na\n\n\nb\n"), markdown);
  const rows = markdown.split("\n").filter((l) => l.startsWith("|"));
  check("column spec read by tokens (the c of cm ignored)", rows[1] === "| --- | --- | :---: | :---: | --- |", rows[1]);
  check("\\multicolumn reduced to its content", rows.some((r) => r.startsWith("| *Groupe* |")), rows.join("\n"));
  check("box rendered as a quote, without its width", markdown.includes("> Engagement **fort**.") && !markdown.includes("0.92"), markdown);
  check("\\ttfamily box rendered as a code block", markdown.includes('```\n{\n  "geo_zone": "FR",\n}\n```'), markdown);
  check("\\rule without leftover dimensions", !markdown.includes("0.4pt") && /^\*Pied\.\*$/m.test(markdown), markdown);
  check("TikZ: tikz fence emitted", /^```tikz$/m.test(markdown), markdown);
  check("TikZ: node text folded", markdown.includes("<details><summary>Node text and TikZ source</summary>"), markdown);
  check("TikZ: node text restored", markdown.includes("- **Étape** $x_{1}$") || markdown.includes("- **Étape** $x_1$"), markdown);
  check("TikZ: multi-line node", /^- Suite {2}\n {2}\*fin\*$/m.test(markdown), markdown);
  const prose = markdown.replace(/^(`{3,})[a-z]*\n[\s\S]*?\n\1$/gm, "");
  check("TikZ: drawing commands outside code blocks", !/\[->\]|\(a\) –/.test(prose), prose);
  check("TikZ: no warning (rendering depends on the host)", !warnings.some((w) => w.includes("TikZ")), warnings.join(" | "));
  check("anchors aligned", misalignedAnchors(markdown, anchors).length === 0, JSON.stringify(misalignedAnchors(markdown, anchors)));
});

group("Listings (lstlisting, alltt)", () => {
  // Neither is a `verbatim` node for the parser: their content
  // is a list of nodes (alltt even interprets the macros), which used to come out
  // as "[object Object]".
  const { markdown, anchors } = texToMarkdown(
    doc(
      "\\begin{lstlisting}[language=Python]\ndef f(x):\n    return {x: 1}  # 50% $y$\n\\end{lstlisting}\n\n" +
        "\\begin{lstlisting}\nbrut\n\\end{lstlisting}\n\n" +
        "\\begin{itemize}\n\\item un\n\\begin{alltt}\na \\textbf{b} {c}\n  d\n\\end{alltt}\n\\end{itemize}",
    ),
  );
  check("no [object Object]", !markdown.includes("[object Object]"), markdown);
  check(
    "lstlisting: language kept, indentation and special characters intact",
    markdown.includes("```python\ndef f(x):\n    return {x: 1}  # 50% $y$\n```"),
    markdown,
  );
  check("lstlisting without language: text fence", markdown.includes("```text\nbrut\n```"), markdown);
  check("alltt in a list: raw source, line breaks kept", markdown.includes("  ```\n  a \\textbf{b} {c}\n    d\n  ```"), markdown);
  check("anchors aligned", misalignedAnchors(markdown, anchors).length === 0, JSON.stringify(misalignedAnchors(markdown, anchors)));
});

group("Tricky names and malformed preambles", () => {
  // The symbol tables are objects: without a null prototype, these names
  // found the members of Object.prototype there — inside a \ttfamily box,
  // "function Object() { [native code] }" showed up in the render, and elsewhere
  // the macro was swallowed without the unknown-command warning.
  const box = texToMarkdown(
    doc("\\begin{center}\n\\fbox{\\parbox{0.86\\textwidth}{\\ttfamily\na \\constructor b \\toString c\n}}\n\\end{center}"),
  ).markdown;
  check("\\ttfamily box: no function code", box.includes("```\na b c\n```"), box);
  const { markdown, warnings } = texToMarkdown(doc("Avant \\constructor{} après."));
  check("macro named like an Object.prototype member: ignored", /^Avant +après\.$/m.test(markdown), markdown);
  check("... and reported like any unknown command", warnings.some((w) => w.includes("\\constructor")), warnings.join(" | "));
  // `\newcommand\` glued to `\begin{document}`: truncated declaration, the rest
  // of the document renders (before: degraded render of the whole document).
  const tikz = texToMarkdown(
    "\\documentclass{article}\n\\newcommand\\\\begin{document}\n\\begin{tikzpicture}\\draw (0,0) -- (1,1);\\end{tikzpicture}\n\\end{document}",
  ).markdown;
  check("preamble ending with \\: no degraded rendering", !tikz.includes("⚠️") && /^```tikz$/m.test(tikz), tikz);
});

group("TikZ: compilable standalone document", () => {
  const preamble =
    "\\usepackage[utf8]{inputenc}\n\\usepackage[french]{babel}\n\\usepackage{geometry,amsmath}\n" +
    "\\usepackage{tikz}\n\\usetikzlibrary{arrows.meta,positioning}\n% \\usepackage{hyperref}\n" +
    "\\tikzset{box/.style={draw, rounded corners}}\n\\geometry{margin=2cm}\n" +
    "\\newcommand{\\hyp}[1]{H\\ref{#1}}\n\\newcommand\\Bp{\\mathsf{B}}\n" +
    "\\renewcommand{\\contentsname}{Sommaire}\n\\DeclareMathOperator{\\Var}{Var}\n" +
    "\\newtheorem{hypothese}{Hypothèse}";
  const src = doc(
    "\\begin{hypothese}\\label{h:iid}X.\\end{hypothese}\n\\begin{equation}a\\label{eq:a}\\end{equation}\n" +
      "\\begin{tikzpicture}[box/.style={draw}]\n\\node[box] (a) {\\hyp{h:iid}, \\eqref{eq:a}, \\ref{eq:zz}};\n\n" +
      "\\draw (a) -- (1,1);\n\\end{tikzpicture}\n\nFin.",
    preamble,
  ).replace("\\documentclass{article}", "\\documentclass[11pt,a4paper]{article}");
  const { markdown, anchors, warnings } = texToMarkdown(src);
  const figure = /^(`{3,})tikz\n([\s\S]*?)\n\1$/m.exec(markdown)?.[2] ?? "";
  const lines = figure.split("\n");
  check("standalone class, font size carried over", lines[0] === "\\documentclass[11pt,tikz,border=4pt]{standalone}", lines[0]);
  check("whitelisted packages, options kept", lines.includes("\\usepackage[utf8]{inputenc}") && lines.includes("\\usepackage{tikz}"), figure);
  check("package list filtered (geometry removed)", lines.includes("\\usepackage{amsmath}"), figure);
  check("babel, geometry and commented-out packages excluded", !/babel|geometry|hyperref/.test(figure), figure);
  check("TikZ libraries and styles carried over", lines.includes("\\usetikzlibrary{arrows.meta,positioning}") && lines.includes("\\tikzset{box/.style={draw, rounded corners}}"), figure);
  check("user macros carried over", lines.includes("\\newcommand{\\hyp}[1]{H\\ref{#1}}") && lines.includes("\\newcommand\\Bp{\\mathsf{B}}") && lines.includes("\\DeclareMathOperator{\\Var}{Var}"), figure);
  check("\\renewcommand protected by \\providecommand", lines.includes("\\providecommand{\\contentsname}{}\\renewcommand{\\contentsname}{Sommaire}"), figure);
  check("\\newtheorem not carried over", !figure.includes("newtheorem"), figure);
  check("label reached through a macro", lines.includes("\\newlabel{h:iid}{{1}{}}"), figure);
  check("numbered equation label", lines.includes("\\newlabel{eq:a}{{1}{}}"), figure);
  check("unknown label: \"?\" and warning", lines.includes("\\newlabel{eq:zz}{{?}{}}") && warnings.some((w) => w.includes("eq:zz")), figure + "\n" + warnings.join(" | "));
  check("body between \\begin{document} and \\end{document}", /\\begin\{document\}\n\\begin\{tikzpicture\}[\s\S]*\\end\{tikzpicture\}\n\\end\{document\}$/.test(figure), figure);
  check("figure blank line preserved", figure.includes("};\n\n\\draw"), figure);
  check("anchors aligned", misalignedAnchors(markdown, anchors).length === 0, JSON.stringify(misalignedAnchors(markdown, anchors)));

  // A \tikzset spanning lines reached the figure as one entry holding
  // newlines: every anchor below the figure pointed several lines too high.
  const multi = doc(
    "\\begin{tikzpicture}\n\\node[box] {A};\n\\end{tikzpicture}\n\n\\section{Après}\nTexte.",
    "\\usepackage{tikz}\n\\tikzset{\n  box/.style={draw,\n    rounded corners},\n  fl/.style={thick}\n}",
  );
  const m = texToMarkdown(multi);
  const drift = driftedHeadingAnchors(multi, m.markdown, m.anchors);
  check("multi-line \\tikzset: anchors after the figure on their heading", drift.length === 0 && misalignedAnchors(m.markdown, m.anchors).length === 0, JSON.stringify(drift) + "\n" + m.markdown);

  const frag = texToMarkdown("\\begin{tikzpicture}\n\\draw (0,0) -- (1,1);\n\\end{tikzpicture}", { fragment: true }).markdown;
  check("fragment: standalone class without preamble", frag.includes("```tikz\n\\documentclass[tikz,border=4pt]{standalone}\n\\begin{document}\n"), frag);
  check("fragment without nodes: only the source is folded", frag.includes("<details><summary>TikZ source</summary>"), frag);
});

group("Emitted formulas: KaTeX compilation", () => {
  const samples = [
    doc("$\\alpha_i$ et \\begin{equation} \\sum_{i \\in Q} w_i = 1 \\end{equation}"),
    doc("\\begin{align*} \\nabla f &= 0 \\\\ H &\\succ 0 \\end{align*}"),
    doc("Coût $\\theta = 0.75\\,\\text{\\euro}/\\mathrm{MWh}$ et $q^{\\*}$.", ""),
    doc("$\\E[X]$", "\\newcommand{\\E}{\\mathbb{E}}"),
  ];
  samples.forEach((src, i) => {
    const { markdown } = texToMarkdown(src);
    const { errors, total } = katexErrors(markdown);
    check(`sample ${i + 1}: ${total} formula(s) compile`, errors.length === 0, errors.map((e) => `L${e.line} ${e.msg} — ${e.tex}`).join("\n"));
  });
});

// --------------------------------------------------------------------------- //
// `latex-source` highlighting (the application's source code view)
// --------------------------------------------------------------------------- //

group("LaTeX source highlighting", () => {
  const plain = (html) =>
    html.replace(/<[^>]*>/g, "").replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&amp;/g, "&");
  const src = [
    "% commentaire avec un $ isolé et <balise>",
    "\\documentclass{article}",
    "\\begin{align}",
    "  a &= b \\\\", // `&` separator + `\\` end of line
    "\\end{align}",
    "Texte avec $x^2$ et 100\\% & fin.",
    "$$",
    "\\int_0^1 f",
    "$$",
  ].join("\n");
  const html = highlightLatex(src);

  check("text fully preserved", plain(html) === src, plain(html));
  check("HTML escaped", !html.includes("<balise>") && html.includes("&lt;balise&gt;"));
  check("comment colored in full", html.includes('<span class="hljs-comment">% commentaire avec un $ isolé et &lt;balise&gt;</span>'));
  check("structure command = keyword", html.includes('<span class="hljs-keyword">\\documentclass</span>'));
  check("environment name distinguished", html.includes('<span class="hljs-title">align</span>'));
  check("inline formula colored", html.includes('<span class="hljs-string hljs-emphasis">$x^2$</span>'));
  check("multi-line display formula colored", html.includes('<span class="hljs-string hljs-emphasis">$$\n\\int_0^1 f\n$$</span>'));
  check("escaped `\\%` does not open a comment", !html.includes('<span class="hljs-comment">% & fin.'));
  const disp = highlightLatex("avant\n\\[\n  \\sum_k a_k\n\\]\naprès");
  check("display `\\[…\\]` colored as one formula", disp.includes('<span class="hljs-string hljs-emphasis">\\[\n  \\sum_k a_k\n\\]</span>'), disp);
  check("inline `\\(…\\)` colored", highlightLatex("soit \\(x\\) réel").includes('<span class="hljs-string hljs-emphasis">\\(x\\)</span>'));
  check("table separator colored", html.includes('<span class="hljs-operator">&amp;</span>'));
  check("ordinary command ≠ structure", highlightLatex("\\emph{x}").includes('<span class="hljs-built_in">\\emph</span>'));
  check("lone `$` does not contaminate what follows", plain(highlightLatex("prix : 5 $ et suite\nligne 2")) === "prix : 5 $ et suite\nligne 2");
  check("empty input tolerated", highlightLatex("") === "");
});

group("PDF fidelity: compared with pdflatex (numbering, tables, glue)", () => {
  // \providecommand keeps an existing definition; \the<counter> expands user macros.
  {
    const { markdown } = texToMarkdown(
      doc(
        "\\begin{hypothese}\\label{h:a} A. \\end{hypothese}\nVoir \\ref{h:a} et $\\foo$.",
        "\\newcommand{\\prefixehyp}{HN}\n\\providecommand{\\prefixehyp}{H}\n\\providecommand{\\foo}{X}\n" +
          "\\newtheorem{hypothese}{Hypothèse}\n\\renewcommand{\\thehypothese}{\\prefixehyp\\arabic{hypothese}}",
      ),
    );
    check("\\the<counter> expands a user macro (HN1)", markdown.includes("**Hypothèse HN1.** A."), markdown);
    check("\\ref gives the prefixed number", markdown.includes("[HN1](#hypothese-hn1)"), markdown);
    check("\\providecommand defines an absent macro", markdown.includes("$X$"), markdown);
  }
  // One number per row of a numbered align/gather, as amsmath.
  {
    const { markdown } = texToMarkdown(
      doc(
        "\\begin{align} a &= b \\label{eq:a}\\\\ c &= d \\label{eq:b} \\end{align}\n" +
          "\\begin{equation} e \\label{eq:c} \\end{equation}\n" +
          "\\begin{align} f &= g \\nonumber \\\\ h &= \\begin{cases} 1 \\\\ 2 \\end{cases} \\label{eq:d}\\\\ j &= k \\tag{*}\\label{eq:s} \\end{align}\n" +
          "\\begin{gather} u \\\\ v \\notag \\\\ \\end{gather}\n" +
          "Refs \\eqref{eq:a} \\eqref{eq:b} \\ref{eq:c} \\ref{eq:d} \\ref{eq:s}.",
      ),
    );
    check("each align row numbered", /a\s*&= b\s*\\tag\{1\} \\\\\n\s*c\s*&= d\s*\\tag\{2\}/.test(markdown), markdown);
    check("following equations not shifted", markdown.includes("[(2)](#eq-2)") && markdown.includes("[3](#eq-3)") && markdown.includes("[4](#eq-4)"), markdown);
    check("\\nonumber row and nested cases: one number", (markdown.match(/\\tag\{4\}/g) ?? []).length === 1, markdown);
    check("author's \\tag kept, counter untouched", markdown.includes("\\tag{*}") && /\[\*\]\(#eq-tag-[^)]+\)/.test(markdown), markdown);
    check("gather: \\notag and trailing \\\\ give no number", markdown.includes("\\tag{5}") && !markdown.includes("\\tag{6}"), markdown);
    check("multi-row formulas compile", katexErrors(markdown).errors.length === 0, JSON.stringify(katexErrors(markdown).errors));
  }
  // A counter shared with a theorem numbered within sections.
  {
    const { markdown } = texToMarkdown(
      doc(
        "\\section{A}\\begin{definition}x\\end{definition}\\begin{proposition}\\label{p:a}y\\end{proposition}\n" +
          "\\section{B}\\begin{proposition}\\label{p:b}z\\end{proposition}\nVoir \\ref{p:a}, \\ref{p:b}.",
        "\\newtheorem{definition}{Définition}[section]\n\\newtheorem{proposition}[definition]{Proposition}",
      ),
    );
    check("shared counter inherits [section]", markdown.includes("**Proposition 1.2.**") && markdown.includes("**Proposition 2.1.**"), markdown);
    check("\\ref to it too", markdown.includes("[1.2](") && markdown.includes("[2.1]("), markdown);
  }
  // A user macro producing a table row (\noalign + \multicolumn + \\).
  {
    const { markdown } = texToMarkdown(
      doc(
        "\\begin{tabular}{ll}\nA & B \\\\\n\\groupe{G1}\na1 & b1 \\\\\n\\end{tabular}",
        "\\newcommand{\\groupe}[1]{\\noalign{\\vskip 4pt}\\multicolumn{2}{l}{\\emph{#1}}\\\\ \\noalign{\\vskip 2pt}}",
      ),
    );
    check("group row on its own row", markdown.includes("| *G1* |  |") && markdown.includes("| a1 | b1 |"), markdown);
    check("\\noalign content not printed", !/\dpt/.test(markdown), markdown);
  }
  // TeX glue after \vskip, \hskip, \kern, \penalty.
  {
    const { markdown, warnings } = texToMarkdown(
      doc(
        "Avant.\n\\par\\vskip 0pt plus 12\\baselineskip\\penalty-200\\vskip 0pt plus -12\\baselineskip\n" +
          "Après \\kern2pt x \\hskip 1em minus 2pt y.",
      ),
    );
    check("glue specification not printed", !/pt|plus|200|baselineskip/.test(markdown.replace(/^#.*$/m, "")), markdown);
    check("text around glue kept", markdown.includes("Avant.") && /Après x y\./.test(markdown), markdown);
    check("\\par and glue raise no warning", warnings.length === 0, warnings.join(" | "));
  }
  // Unbraced argument inside a sub/superscript group (unified-latex reads "A_").
  {
    const { markdown } = texToMarkdown(
      doc("\\[ x_{d \\in \\mathcal A_\\varepsilon(V)} \\]\n$y^{\\mathbf v_i}$ et $z^{\\mathbf{v_i}}$ et $\\frac12$ et $\\frac{1}{w_{i_0}}$."),
    );
    check("unbraced \\mathcal takes one token", markdown.includes("\\mathcal{A}_\\varepsilon"), markdown);
    check("unbraced \\mathbf takes one token", markdown.includes("\\mathbf{v}_i"), markdown);
    check("braced argument untouched", markdown.includes("\\mathbf{v_i}") && markdown.includes("\\frac{1}{w_{i_0}}"), markdown);
    check("formulas compile", katexErrors(markdown).errors.length === 0, JSON.stringify(katexErrors(markdown).errors));
  }
  // multline: unknown to KaTeX, rendered as gathered, numbered once.
  {
    const { markdown } = texToMarkdown(
      doc("\\begin{multline} a \\\\ b \\end{multline}\n\\begin{multline*} c \\\\ d \\end{multline*}"),
    );
    check("multline rendered through gathered", (markdown.match(/\\begin\{gathered\}/g) ?? []).length === 2 && !markdown.includes("multline"), markdown);
    check("multline numbered once", (markdown.match(/\\tag\{/g) ?? []).length === 1, markdown);
    check("multline compiles", katexErrors(markdown).errors.length === 0, JSON.stringify(katexErrors(markdown).errors));
  }
  // babel-french: ordinals, \part headings.
  {
    const fr = texToMarkdown(
      doc(
        "\\part{Un}\nLe 1\\ier{} janvier, le 2\\ieme{} mois, la 1\\iere{} fois, \\No 5, 3\\fup{e}.\n\\part{Deux}\nFin.",
        "\\usepackage[french]{babel}",
      ),
    ).markdown;
    check("\\ier, \\ieme, \\iere, \\No, \\fup as superscripts",
      fr.includes("1<sup>er</sup> janvier") && fr.includes("2<sup>e</sup> mois") && fr.includes("1<sup>re</sup> fois") &&
        fr.includes("N<sup>o</sup>") && fr.includes("3<sup>e</sup>"), fr);
    check("French \\part: Première/Deuxième partie", /^## Première partie — Un$/m.test(fr) && /^## Deuxième partie — Deux$/m.test(fr), fr);
    const en = texToMarkdown(doc("\\part{One}\nx\n\\part{Two}\ny")).markdown;
    check("English \\part unchanged", /^## Part II — Two$/m.test(en), en);
  }
});

// --------------------------------------------------------------------------- //
// Real documents passed as arguments
group("\\input and \\include", () => {
  const names = inputsOf(
    "\\documentclass{article}\n\\input{preambule}\n% \\input{commented}\n\\usepackage[utf8]{inputenc}\n" +
      "\\begin{document}\n\\include{chap1} et \\input{chap2.tex}\n\\includegraphics{fig}\\includeonly{x}\n" +
      "\\begin{verbatim}\n\\input{verbatim}\n\\end{verbatim}\n\\input{ sp } % \\input{c2}\n\\end{document}",
  );
  check("imports listed in order, comments/verbatim/lookalikes skipped", JSON.stringify(names) === JSON.stringify(["preambule", "chap1", "chap2.tex", "sp"]), JSON.stringify(names));
  check("TeX's lookup order: .tex first", JSON.stringify(inputCandidates("pre")) === JSON.stringify(["pre.tex", "pre"]) && inputCandidates("a/b.tex").length === 1, JSON.stringify(inputCandidates("pre")));

  const preamble =
    "\\newcommand{\\E}{\\mathbb{E}}\n\\newtheorem{hypothese}{Hypothèse}\n" +
    "\\providecommand{\\prefixehyp}{H}\n\\renewcommand{\\thehypothese}{\\prefixehyp\\arabic{hypothese}}\n";
  const master =
    "\\documentclass{article}\n\\newcommand{\\prefixehyp}{HN}\n\\input{preambule}\n\\begin{document}\n" +
    "\\section{Un}\n\\begin{hypothese}\\label{h:a}X.\\end{hypothese}\nVoir \\ref{h:a} et $\\E[X]$.\n" +
    "\\input{corps}\n\\section{Trois}\\label{sec:trois}\nFin.\n\\end{document}\n";
  const corps = "\\section{Deux}\nTexte du corps.\n\n\\input{sous}\n\\endinput\n\\section{Jamais}\n";
  const sous = "Sous-fichier.\n";
  const res = texToMarkdown(master, { files: { preambule: preamble, corps, sous } });
  const md = res.markdown;
  check("preamble macro of an imported file expanded", md.includes("\\mathbb{E}[X]") && katexErrors(md).errors.length === 0, md);
  check("theorem declared in the imported preamble, prefix kept (\\providecommand does not override)", /\*\*Hypothèse HN1\.\*\*/.test(md) && md.includes("[HN1]"), md);
  check("imported body rendered, nested import followed", /^## 2 Deux$/m.test(md) && md.includes("Texte du corps.") && md.includes("Sous-fichier."), md);
  check("\\endinput stops the file", !md.includes("Jamais") && /^## 3 Trois$/m.test(md), md);
  check("no warning when everything is read", res.warnings.length === 0, res.warnings.join(" | "));
  const masterLines = master.split("\n");
  check("anchors point into the main file", res.anchors.every(([, s]) => s < masterLines.length), JSON.stringify(res.anchors));
  const at = (re) => res.anchors.find(([m]) => re.test(md.split("\n")[m] ?? ""))?.[1];
  check("imported section anchored on its \\input line", at(/id="sec-2"/) === 7, JSON.stringify(res.anchors));
  check("section after the import anchored on its own line", at(/id="sec-3"/) === 8, JSON.stringify(res.anchors));
  check("anchors aligned", misalignedAnchors(md, res.anchors).length === 0 && driftedHeadingAnchors(master, md, res.anchors).length === 0, JSON.stringify(res.anchors));
  check("anchors: md lines sorted, source lines non-decreasing", res.anchors.every((a, i, arr) => !i || (arr[i - 1][0] <= a[0] && arr[i - 1][1] <= a[1])), JSON.stringify(res.anchors));

  const inline = texToMarkdown("\\documentclass{article}\n\\begin{document}\nAvant \\input{mot} après.\n\\end{document}", { files: { mot: "milieu" } }).markdown;
  check("import in running text stays in the paragraph", /Avant\s*milieu\s+après\./.test(inline), inline);

  const missing = texToMarkdown(master, { files: { preambule: preamble, corps: null } });
  check("unreadable file: warning naming it", missing.warnings.some((w) => w.includes("\\input{corps}")), missing.warnings.join(" | "));
  check("unreadable file: the rest still rendered", /^## 2 Trois$/m.test(missing.markdown), missing.markdown);
  const loop = texToMarkdown("\\documentclass{article}\n\\begin{document}\n\\input{a}\n\\end{document}", { files: { a: "A\n\\input{a}\n" } });
  check("self-inclusion: followed once, warning", loop.warnings.some((w) => w.includes("\\input{a}")) && loop.markdown.includes("A"), loop.warnings.join(" | "));
  const fr = texToMarkdown("\\documentclass{article}\n\\begin{document}\n\\input{x}\n\\end{document}", { files: {}, locale: "fr" });
  check("warning in the interface language", fr.warnings.some((w) => w.includes("non lu")), fr.warnings.join(" | "));
  const without = texToMarkdown(master);
  check("without files (no read:siblings): imports left alone, as before", !without.warnings.some((w) => w.includes("\\input")) && !without.markdown.includes("Texte du corps."), without.warnings.join(" | "));
});

// The worker entry, driven through a fake `kd`: it must read the imports
// through the host and report what it read as `dependencies` — what the
// host watches to re-render the document when the preamble changes.
{
  /** @type {Record<string, (params: any) => any>} */
  const handlers = {};
  const disk = { "preambule.tex": "\\newcommand{\\E}{\\mathbb{E}}\n\\input{sous/macros}\n", "sous/macros.tex": "\\newcommand{\\V}{\\mathbb{V}}\n" };
  /** @type {string[]} */
  const asked = [];
  globalThis.kd = {
    onRequest: (method, fn) => (handlers[method] = fn),
    request: async (method, { rel, dir }) => {
      asked.push(`${dir}|${rel}`);
      if (method !== "host/readFile" || !Object.hasOwn(disk, rel)) throw Object.assign(new Error("not found"), { code: "not-found" });
      return { text: disk[rel] };
    },
  };
  await import("file:///" + path.join(repo, "plugins/latex-doc/main.js").replace(/\\/g, "/"));
  const text = "\\documentclass{article}\n\\input{preambule}\n\\input{absent}\n\\begin{document}\n$\\E[X] + \\V[X]$\n\\end{document}\n";
  const res = await handlers["document/transform"]({ text, title: "t", locale: "en", dir: "D:/docs" });
  const noDir = await handlers["document/transform"]({ text, title: "t", locale: "en" });
  group("Worker: \\input read through the host, reported as dependencies", () => {
    check("files read relative to the document's folder, nested ones too", asked.includes("D:/docs|preambule.tex") && asked.includes("D:/docs|sous/macros.tex"), asked.join(" "));
    check("macros of both imported files expanded", res.markdown.includes("\\mathbb{E}[X] + \\mathbb{V}[X]"), res.markdown);
    check("dependencies = the files actually read, as relative paths", JSON.stringify(res.dependencies) === JSON.stringify(["preambule.tex", "sous/macros.tex"]), JSON.stringify(res.dependencies));
    check("an unreadable import is warned about, not a dependency", res.warnings.some((w) => w.includes("\\input{absent}")) && !res.dependencies.some((d) => d.includes("absent")), res.warnings.join(" | "));
    check("no folder (unsaved document): nothing read, no dependency", Array.isArray(noDir.dependencies) && noDir.dependencies.length === 0, JSON.stringify(noDir.dependencies));
  });
}

// --------------------------------------------------------------------------- //

const args = process.argv.slice(2);
if (args.length) {
  group("Supplied documents", () => {
    for (const file of args) {
      if (!fs.existsSync(file)) {
        check(`${file}: readable`, false, "file not found");
        continue;
      }
      const src = fs.readFileSync(file, "utf8");
      // Imports read like the worker does (main.js), from the document's folder.
      const files = {};
      for (const queue = inputsOf(src); queue.length; ) {
        const name = queue.shift();
        if (Object.hasOwn(files, name)) continue;
        files[name] = null;
        const found = inputCandidates(name).map((rel) => path.join(path.dirname(file), rel)).find((p) => fs.existsSync(p));
        if (found) queue.push(...inputsOf((files[name] = fs.readFileSync(found, "utf8"))));
      }
      const t0 = Date.now();
      const res = texToMarkdown(src, { title: path.basename(file, path.extname(file)), files });
      const ms = Date.now() - t0;
      const { errors, total } = katexErrors(res.markdown);
      const name = path.basename(file);
      console.log(`  · ${name} — ${ms} ms, ${res.markdown.split("\n").length} lines, ${total} formulas, ${res.anchors.length} anchors`);
      if (res.warnings.length) console.log(`      warnings : ${res.warnings.join(" | ")}`);
      check(`${name}: conversion under 30 s (host timeout)`, ms < 30000, `${ms} ms`);
      check(`${name}: all formulas compile`, errors.length === 0, errors.slice(0, 5).map((e) => `L${e.line} ${e.msg}\n        ${e.tex.slice(0, 140)}`).join("\n      "));
      check(`${name}: no residual internal marker`, !res.markdown.includes(MARKER));
      check(`${name}: no unresolved reference`, !res.markdown.includes("**?**"), res.warnings.join(" | "));
      check(`${name}: anchors sorted and positive`, res.anchors.every((a, i, arr) => (i === 0 || arr[i - 1][0] <= a[0]) && a[0] >= 0 && a[1] >= 0));
      const bad = misalignedAnchors(res.markdown, res.anchors);
      check(`${name}: anchors aligned on content`, bad.length === 0, `${bad.length} anchor(s) on an empty line:${JSON.stringify(bad.slice(0, 5))}`);
      const drift = driftedHeadingAnchors(src.replace(/\r\n?/g, "\n"), res.markdown, res.anchors);
      check(`${name}: section anchors on their heading`, drift.length === 0, `${drift.length} drifted:${JSON.stringify(drift.slice(0, 5))}`);
    }
  });
}

console.log(`\n${failures ? "FAILED" : "OK"} — ${checks - failures}/${checks} checks passed`);
process.exit(failures ? 1 : 0);
