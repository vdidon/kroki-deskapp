# Changelog

All notable changes to this plugin are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and
versioning follows [semver](https://semver.org/spec/v2.0.0.html).

## [1.7.0] - 2026-12-06

Found by comparing the rendering of fifteen real documents with pdflatex's
(`.aux` labels, table of contents, formulas, text).

### Added

- **`\input` and `\include` are followed**: a document that shares its
  preamble (`\input{preambule}`) lost every macro, theorem and TikZ style
  declared there — formulas in red, unnumbered statements, wrong `\ref`s.
  The plugin now reads the imported files through Kroki Desk (new
  `read:siblings` capability, `.tex` files of the document's folder or
  below only) and reads them in place of the command as TeX does: nested
  imports, `.tex` added to a bare name, `\endinput` honored, imports in
  comments and `verbatim` ignored. A file that cannot be read, or that
  includes itself, is named in a warning. The source view still shows the
  main file, and what an import brought points to its `\input` line.
  The files read are reported as `dependencies`: with Kroki Desk 3.32.0
  or later, editing the preamble refreshes the document, as editing the
  document itself does.

### Fixed

- **One number per row** of a numbered `align`, `alignat`, `gather`: the
  block got a single `\tag`, so its second row shared the first one's number
  and every following equation was one short of the PDF. `\nonumber`,
  `\notag` and an author's `\tag{…}` (which leaves the counter alone) are
  honored per row; a nested `cases` or `pmatrix` is not a row.
- **Shared counter numbered within sections**: after
  `\newtheorem{definition}{…}[section]`, a
  `\newtheorem{proposition}[definition]{…}` is numbered "3.2" like the
  definitions, not "2".
- **`\the<counter>` using a user macro**:
  `\renewcommand{\thehypothese}{\prefixehyp\arabic{hypothese}}` gave "1"
  instead of "HN1"; the macro is now expanded, in headings and `\ref`s.
- **`\providecommand`** was never read (its arguments were misaligned) and,
  read, would have overwritten an existing definition: it now defines only
  what does not exist yet.
- **`multline`, `multline*`** reached KaTeX, which does not know them: the
  formula was displayed in red. Rendered through `gathered` (lines
  centered), numbered once.
- **Unbraced argument inside a sub/superscript**:
  `x_{d \in \mathcal A_\varepsilon}` became `\mathcal{A_}\varepsilon` (red
  formula) and `y^{\mathbf v_i}` set `v_i` in bold; as in TeX, the argument
  is now the first token only.
- **TeX glue printed as text**: `\vskip 0pt plus 12\baselineskip\penalty-200`
  showed "0pt plus 12-200"; the lengths of `\vskip`, `\hskip`, `\kern`,
  `\mskip` and the number of `\penalty` are consumed, and `\par` ends the
  paragraph instead of raising a warning.
- **A macro that writes table rows** (`\noalign{\vskip 4pt}\multicolumn{3}{l}{…}\\`)
  merged its title into the next row behind a stray "4pt": user macros of a
  table are expanded before rows and cells are split, and `\noalign` content
  is dropped.
- **babel-french**: `\ier`, `\iere`, `\ieme`, `\No`, `\fup{…}`… render as
  superscripts (1<sup>er</sup>, n<sup>o</sup>) instead of disappearing, and a
  `\part` heading reads "Première partie", "Deuxième partie"… (`\ref` still
  gives the roman number, as in LaTeX).
- **Preview ↔ source sync drifted below a TikZ figure** whose preamble
  declares a `\tikzset{…}` spanning several lines: the figure counted as
  one line, so every anchor below it pointed several lines too high — the
  source view scrolled to the wrong place, and an anchor could land on an
  empty line.

## [1.6.0] - 2026-11-04

### Added

- **tcolorbox boxes.** An environment declared by `\newtcolorbox` (or a bare
  `tcolorbox`) renders as a quote headed by its `title=` in bold, `#1`…
  replaced by the arguments of the `\begin` — "Attention — …" instead of a
  bracketed argument followed by unframed text.
- **enumitem labels.** The `label=` option of a list (`label=\textbf{OP\arabic*}`,
  `label=(\alph*)`) gives the items their marker, and a `\ref` to an item of
  an ordered list now gives its number or label instead of the enclosing
  section's.
- **Inline lists** (`enumerate*`, `itemize*`, `description*`) render in the
  flow of the paragraph: "(a) … (b) …".
- `\hyperref[label]{text}` renders as a link to the label's target; the
  label was displayed as text ("op:1 OP1").
- `\textsuperscript` / `\textsubscript` (1<sup>er</sup>), and the bold of a
  `>{\bfseries}` table column.
- **Rendering closer to the PDF** with Kroki Desk 3.31.0 or later: an item
  label replaces the bullet and hangs in the margin (`kd-label`), and a
  booktabs table (`\toprule`…) is drawn with horizontal rules only
  (`kd-booktabs`), with no header row unless a `\midrule` follows the first
  row. An older Kroki Desk keeps the bullet and the grid.
- **File icon**: `.tex` and `.latex` files show a TeX document icon in the
  Windows Explorer once Kroki Desk 3.31.0 or later installs the plugin
  (`fileIcons` manifest field).

### Fixed

- A theorem whose `\the<counter>` is redefined
  (`\renewcommand{\thehypothese}{H\arabic{hypothese}}`) was numbered "1"
  instead of "H1", in its heading as in every `\ref` to it.
- The column spec of a `tabularx` or `tabular*` (`@{}>{\bfseries}l X@{}`)
  leaked into the first cell.

## [1.5.1] - 2026-10-22

### Fixed

- **`lstlisting` and `alltt` showed `[object Object]`** instead of their
  content. Both now render as code blocks keeping line breaks and indentation
  (`alltt` as its raw source); the `language=` option of a `lstlisting`
  becomes the language of the block, colored by Kroki Desk.
- A monospace box (`\fbox{\parbox{…}{\ttfamily …}}`) containing a command
  named like a JavaScript built-in (`\constructor`, `\toString`…) showed the
  source of a function; elsewhere such a command was silently dropped instead
  of being reported as unknown.
- A preamble ending with a lone `\` right before `\begin{document}` no longer
  turns the whole document into the degraded rendering.

## [1.5.0] - 2026-10-16

### Added

- **Labels in the document's language.** The words the plugin writes itself
  — "Proof", "Part", "Abstract", "(untitled)", and the "TikZ source" /
  "Node text and TikZ source" folds under a figure — follow the main language
  selected by `babel` or `polyglossia`, as LaTeX does: French
  ("Démonstration", "Partie", "Résumé", "(sans titre)") for a French document,
  English otherwise. They used to be French for every document.

- **Messages in the interface language.** Warnings, the degraded-rendering
  banner and the default title follow the language of the Kroki Desk
  interface (`locale`, sent since Kroki Desk 3.25.0): French or English. With
  an older Kroki Desk they are in English.

### Changed

- The plugin's name and description are now in English.

## [1.4.1] - 2026-10-09

### Fixed

- **Table wrapped in a group.** An environment placed inside a layout group
  (`{\small \begin{longtable}…}`) was flattened into text: the column spec
  and `&` were displayed as-is. The group is now unrolled.
- **`longtable`.** Its column spec (and its `[c]` option) no longer leaks into
  the first cell; `\endhead`/`\endfirsthead` no longer produce a warning, the
  repeated header of the following pages and the page footers
  (`\endfoot`, `\endlastfoot`) are removed.

## [1.4.0] - 2026-09-16

### Added

- **Drawn TikZ figures.** A `tikzpicture` becomes a ` ```tikz ` fence
  containing a standalone LaTeX document, which Kroki Desk ≥ 3.18.0 compiles
  with the workstation's TeX distribution (or which the configured Kroki
  server renders). The document carries over from the preamble what a figure
  can use — math and graphics packages, `\usetikzlibrary`, `\tikzset`,
  `\newcommand` macros, colors, the class font size — and fixes the number of
  the `\ref`/`\eqref` it contains (including through a macro such as
  `\hyp{…}`). `babel` and layout packages are dropped: they are of no use to
  the figure and may be missing from the workstation's distribution.
- The text of the nodes and the TikZ source remain available, folded under the
  figure: they take over on a workstation without a TeX distribution, where
  the application displays an error in place of the drawing. The
  "TikZ figure not drawn" warning disappears, since the plugin cannot know
  whether the host will draw it.

## [1.3.0] - 2026-09-16

Discrepancies found by comparing the rendering of a 40-page document with its PDF.

### Added

- **`\part`**: roman numbering ("Part II", picked up by `\ref`), without
  resetting the sections; these go down one heading level.
- **Framed boxes** `\fbox{\parbox{…}{…}}` rendered as a quote, or as a code
  block if the content is in `\ttfamily`.
- **`tikzpicture`**: visible warning, text of the `\node`s restored and TikZ
  source folded, instead of the drawing commands dumped as text.
- **Subtitles**: `\title{Title \\ \large Subtitle}` renders the subtitle
  under the h1 instead of folding everything into the title.

### Fixed

- **Section numbering broken by `\part`**: each part consumed a section number
  ("5 The model" instead of "Part II"), shifting all the sections and
  references that followed.
- **Appendices numbered 1, 2… instead of A, B…** — and their `sec-1` anchors
  overwrote those of the body sections: a link to "§3" opened appendix C.
- **Title of custom theorem environments** (`\begin{hypothese}[…]`)
  displayed in brackets in the body.
- **Theorem headers**: amsthm format "**Proposition 8** (Title)."
  merged into the first paragraph, italic head for `\theoremstyle{remark}`.
- **Macro expansion**: `\sum\Kdiff` produced `\sumK_{…}` (unknown command,
  formula in red); `\foo x` with body `\alpha` produced `\alphax`.
- **Space after a command word** not swallowed: `c\oe ur` was displayed
  "cœ ur".
- **Paragraph starting with a number** (`0.92 …`) prefixed with a visible
  backslash.
- **Visible backslashes in inline code**: `\texttt{B2B\_Market}`.
- **Column specification** read character by character: the `c` of
  `p{5cm}` was taken for a centered column.
- **`\multicolumn{3}{l}{…}`** rendered "3 l …"; **`\rule{…}{…}`** rendered as
  dimensions.
- **Double marker** "1. (a)" on the `\item[(a)]`s of an `enumerate`.
- **Inline formula cut** when it contains `\` + line end.
- **Shifted anchors**: the final merge of blank lines shifted the
  preview ↔ source synchronization of everything that followed (and emptied the
  blank lines of `verbatim` blocks).

## [1.2.1] - 2026-08-21

### Changed

- **Twice as fast transformation on large documents.** The first of the two
  parses only serves to collect the preamble definitions
  (`\newcommand`, `\newtheorem`, `\DeclareMathOperator`, `\title`…): it now
  covers only the few kilobytes that precede `\begin{document}`
  instead of the whole document. The LaTeX parser dominates the cost of
  rendering, and this pass paid it twice. Automatic fallback to the full
  source as soon as a declaration appears in the body (`\newtheorem` after
  `\begin{document}` is legal): the markdown produced is unchanged, byte for
  byte. Measured on a 100 KB document (2,340 lines, 933 formulas):
  `document/transform` goes from ~770 ms to ~390 ms, and the full rendering in
  the application from ~1,870 ms to ~1,400 ms.

## [1.2.0] - 2026-08-04

### Added

- **Anchors named after the `\label{}`s**: each numbered object (equation,
  section, theorem, float) now carries, in addition to its numbered anchor
  (`#eq-3`), an anchor reproducing **verbatim** the label(s) that target it
  (`#eq:sigmaU`). Another document can therefore point to a **stable** target
  of a `.tex` — `[σ_U](../doc/modele.tex#eq:sigmaU)` — where the numbered
  anchor used to shift with the slightest insertion upstream. The anchor is
  grafted onto the existing line: the preview ↔ source synchronization is
  unchanged.

## [1.1.0] - 2026-07-31

### Added

- `tex-source` / `latex-source` highlighting (`highlight:code` capability): the
  application's "source code" view now colors `.tex` files — comments, formulas
  (`$…$`, `$$…$$`, `\[…\]`), structure commands, environment names,
  ordinary commands, table separators. Home-made single-pass highlighter
  (`texhl.js`), without bundled highlight.js.

## [1.0.0] - 2026-07-22

### Added

- Rendering of standalone `.tex` / `.latex` documents (`document:markdown`
  capability) and of ` ```latex ` fences (`fence:markdown` capability).
- Structure: numbered sections, `abstract`, `\title`/`\author`/`\date`.
- Math delegated to the application's KaTeX; non-starred environments numbered
  with `\tag{n}`.
- `amsthm` theorems: shared counters (`[theorem]`) and parents
  (`[section]`), unnumbered starred environments, `proof` with ∎.
- `\label`/`\ref`/`\eqref` cross-references resolved into anchor links,
  including forward ones; reference inside a formula rendered as bare text.
- Expansion of preamble macros: `\newcommand` (arguments and optional
  argument) and `\DeclareMathOperator`.
- Lists, tables (`tabular`, `array`, `longtable`), floats with a numbered
  caption, `verbatim`, `quote`, footnotes.
- Text: LaTeX accents, typographic ligatures, `textcomp` symbols, links,
  images.

[1.0.0]: https://github.com/vdidon/kroki-deskapp/releases/tag/latex-doc-1.0.0
