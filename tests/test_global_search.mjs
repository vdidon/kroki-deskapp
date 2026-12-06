// Test of the search across all open documents (ui/js/globalsearch.js).
// Usage: node tests/test_global_search.mjs [port]
// Prerequisite: app launched with WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=<port>
// Standalone: creates its test documents in a temporary folder, opens them via
// the Tauri commands (no global mouse/keyboard simulation), closes their
// tabs at the end. The app's already-open tabs are left untouched (the
// panel will search them too: the assertions target only the test documents).

import { mkdtempSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const port = process.argv[2] ?? "9222";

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
  const r = await send("Runtime.evaluate", {
    expression: expr,
    awaitPromise: true,
    returnByValue: true,
  });
  if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails));
  return r.result?.result?.value;
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

let failures = 0;
function check(name, cond, detail = "") {
  console.log(`${cond ? "OK " : "FAIL"} ${name}${detail ? " — " + detail : ""}`);
  if (!cond) failures++;
}

// --- Fixtures: a short doc (alpha) and a long doc (beta, target at the end of the file)
const dir = mkdtempSync(join(tmpdir(), "kroki-search-test-"));
const alphaPath = join(dir, "recherche_alpha.md");
const betaPath = join(dir, "recherche_beta.md");
writeFileSync(
  alphaPath,
  "# Alpha\n\nPremière ligne avec zoxitron dedans.\n\nSans le mot.\n\n" +
    "## Suite\n\nEncore zoxitron ici, et même deux : zoxitron.\n",
);
const filler = Array.from(
  { length: 80 },
  (_, i) => `Ligne de remplissage numéro ${i + 1}.`,
).join("\n\n");
const betaContent = `# Beta\n\n${filler}\n\n## Zone cible\n\nLa ligne cible contient ZoXiTron en casse mélangée.\n`;
writeFileSync(betaPath, betaContent);
// Expected 1-based lines: alpha 3 and 9; beta derived from the content (robust).
const betaTargetLine = betaContent.split("\n").findIndex((l) => l.includes("ZoXiTron")) + 1;

const esc = (s) => JSON.stringify(s);
await evaluate(
  `window.__TAURI__.core.invoke('open_link', { baseDir: ${esc(dir)}, href: 'recherche_alpha.md' })`,
);
await evaluate(
  `window.__TAURI__.core.invoke('open_link', { baseDir: ${esc(dir)}, href: 'recherche_beta.md' })`,
);
await sleep(800);

try {
  // 1. Opening the panel via the magnifier button
  await evaluate(`document.getElementById('btn-search').click()`);
  const opened = await evaluate(`(() => ({
    hidden: document.getElementById('search-panel').hidden,
    focused: document.activeElement === document.getElementById('search-input'),
  }))()`);
  check("panel opens on magnifier click", opened.hidden === false);
  check("search field focused", opened.focused === true);

  // 2. Case-insensitive search across all tabs
  await evaluate(`(() => {
    const i = document.getElementById('search-input');
    i.value = 'zoxitron';
    i.dispatchEvent(new Event('input', { bubbles: true }));
  })()`);
  await sleep(800);
  const res = await evaluate(`(() =>
    [...document.querySelectorAll('.search-group')].map(g => ({
      doc: g.querySelector('.search-doc').firstChild.textContent,
      count: g.querySelector('.search-count')?.textContent,
      hits: [...g.querySelectorAll('.search-hit')].map(h => ({
        line: h.querySelector('.search-lineno').textContent,
        marks: h.querySelectorAll('mark').length,
      })),
    })))()`);
  const alpha = res.find((g) => g.doc === "recherche_alpha.md");
  const beta = res.find((g) => g.doc === "recherche_beta.md");
  check("alpha: 3 occurrences on 2 lines", alpha?.count === "3" && alpha?.hits.length === 2,
    JSON.stringify(alpha));
  check("alpha: 1-based lines (3 and 9)",
    alpha?.hits[0]?.line === "3" && alpha?.hits[1]?.line === "9",
    JSON.stringify(alpha?.hits.map((h) => h.line)));
  check("alpha: 2 marks on the double line", alpha?.hits[1]?.marks === 2);
  check("beta: 1 occurrence (mixed case)", beta?.count === "1" && beta?.hits.length === 1,
    JSON.stringify(beta));
  check(`beta: target line ${betaTargetLine}`, beta?.hits[0]?.line === String(betaTargetLine),
    beta?.hits[0]?.line);

  // 3. Jump to the beta tab (inactive): activation + scroll + highlight
  await evaluate(`(() => {
    const g = [...document.querySelectorAll('.search-group')]
      .find(g => g.querySelector('.search-doc').firstChild.textContent === 'recherche_beta.md');
    g.querySelector('.search-hit').click();
  })()`);
  await sleep(900);
  const afterJump = await evaluate(`(() => {
    const active = document.querySelector('.tab.active .tab-title').textContent;
    const view = [...document.querySelectorAll('.doc-view')].find(v => !v.classList.contains('inactive'));
    const hl = CSS.highlights.get('search-occurrences');
    return { active, scrolled: view.scrollTop > 0, highlights: hl ? hl.size : 0,
             panelOpen: !document.getElementById('search-panel').hidden };
  })()`);
  check("beta tab activated by the click", afterJump.active === "recherche_beta.md", afterJump.active);
  check("view scrolled to the target", afterJump.scrolled === true);
  check("occurrence highlighted in the view", afterJump.highlights === 1, `ranges=${afterJump.highlights}`);
  check("panel still open after the jump", afterJump.panelOpen === true);

  // 4. Escape: closing + highlight cleared
  await evaluate(
    `window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))`,
  );
  await sleep(200);
  const closed = await evaluate(`(() => ({
    hidden: document.getElementById('search-panel').hidden,
    hl: !!CSS.highlights.get('search-occurrences'),
  }))()`);
  check("Escape closes the panel", closed.hidden === true);
  check("highlight cleared on close", closed.hl === false);

  // 5. Ctrl+Shift+F reopens and relaunches the remembered search
  await evaluate(
    `window.dispatchEvent(new KeyboardEvent('keydown', { key: 'F', ctrlKey: true, shiftKey: true, bubbles: true }))`,
  );
  await sleep(800);
  const reopened = await evaluate(`(() => ({
    hidden: document.getElementById('search-panel').hidden,
    groups: [...document.querySelectorAll('.search-doc')].map(d => d.firstChild.textContent),
  }))()`);
  check("Ctrl+Shift+F reopens the panel", reopened.hidden === false);
  check("search re-run on reopen",
    reopened.groups.includes("recherche_alpha.md") && reopened.groups.includes("recherche_beta.md"),
    JSON.stringify(reopened.groups));
  await evaluate(
    `window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))`,
  );
} finally {
  // Close the test tabs then delete the fixtures.
  await evaluate(`(async () => {
    const st = await window.__TAURI__.core.invoke('get_window_state');
    for (const t of st.tabs) {
      if (t.title === 'recherche_alpha.md' || t.title === 'recherche_beta.md') {
        await window.__TAURI__.core.invoke('close_tab', { docId: t.id });
      }
    }
  })()`).catch(() => {});
  rmSync(dir, { recursive: true, force: true });
}

console.log(failures === 0 ? "\nALL TESTS PASS" : `\n${failures} FAILURE(S)`);
process.exit(failures === 0 ? 0 : 1);
