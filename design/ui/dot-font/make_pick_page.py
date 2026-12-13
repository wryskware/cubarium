"""Write pick.html beside this file: every glyph of the three passes side by side, a pick (A, B or C)
and a note for each, a live preview of words in the picked mix, and the picks as text to copy.

    python3 design/ui/dot-font/make_pick_page.py

A = hand/pass1-u.txt (first pass, U redrawn), B = hand/pass2.txt, C = hand/pass3.txt if it exists,
else hand/glyphs.txt. The page is one file with nothing loaded from outside it.
"""
import json, os, sys
HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE); sys.dont_write_bytecode = True
from build_font import read_table

c_path = os.path.join(HERE, "hand", "pass3.txt")
if not os.path.exists(c_path):
    c_path = os.path.join(HERE, "hand", "glyphs.txt")
tables = {"A": read_table(os.path.join(HERE, "hand", "pass1-u.txt")), "B": read_table(os.path.join(HERE, "hand", "pass2.txt")), "C": read_table(c_path)}
cps = sorted(c for c in set().union(*tables.values()) if c != 0x20)
data = [{"cp": c, "ch": chr(c), **{k: tables[k].get(c) for k in "ABC"}} for c in cps]

PAGE = r"""<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Dot font: pick the glyphs</title>
<meta name="viewport" content="width=device-width, initial-scale=1">
<style>
  :root { --bg:#0d0722; --panel:#170b3a; --tile:#1d0f48; --line:#3b2a72; --ink:#ece6f6; --dim:#9c90bd; --lit:#ffd6f6; --unlit:#3a2470; --pick:#3fd0ff; --same:#7fd69a; --warn:#ffb14a; }
  * { box-sizing: border-box; }
  body { margin:0; background:var(--bg); color:var(--ink); font:15px/1.45 system-ui, sans-serif; }
  header { position:sticky; top:0; z-index:5; background:#0d0722f2; border-bottom:1px solid var(--line); padding:14px 22px 12px; }
  h1 { font-size:19px; margin:0 0 4px; font-weight:650; }
  .how { color:var(--dim); margin:0 0 10px; max-width:1100px; }
  .how b { color:var(--ink); font-weight:600; }
  .row { display:flex; gap:14px; align-items:center; flex-wrap:wrap; }
  input[type=text], textarea { background:#0a0519; color:var(--ink); border:1px solid var(--line); border-radius:6px; padding:7px 9px; font:inherit; }
  input[type=text]:focus, textarea:focus, button:focus-visible, .card:focus-visible { outline:2px solid var(--pick); outline-offset:1px; }
  button { background:var(--tile); color:var(--ink); border:1px solid var(--line); border-radius:6px; padding:7px 12px; font:inherit; cursor:pointer; }
  button:hover { border-color:var(--pick); }
  button.on { background:#123a56; border-color:var(--pick); }
  #preview { display:block; margin-top:10px; max-width:100%; background:var(--panel); border-radius:6px; }
  #count { color:var(--dim); margin-left:auto; }
  main { padding:8px 22px 60px; }
  h2 { font-size:14px; letter-spacing:.08em; text-transform:uppercase; color:var(--dim); margin:26px 0 10px; font-weight:600; }
  .grid { display:grid; grid-template-columns:repeat(auto-fill, minmax(248px, 1fr)); gap:12px; }
  .card { background:var(--panel); border:1px solid var(--line); border-radius:8px; padding:10px 10px 9px; }
  .card.done { border-color:#2c6f8f; }
  .card.hide { display:none; }
  .head { display:flex; align-items:baseline; gap:8px; margin-bottom:7px; }
  .head .ch { font:600 18px ui-monospace, monospace; }
  .head .cp { color:var(--dim); font-size:12px; }
  .head .tag { margin-left:auto; font-size:12px; color:var(--same); }
  .tiles { display:flex; gap:8px; }
  .tile { flex:1; background:var(--tile); border:2px solid transparent; border-radius:6px; padding:5px 0 3px; cursor:pointer; text-align:center; color:var(--dim); font-size:12px; }
  .tile:hover { border-color:var(--line); }
  .tile.on { border-color:var(--pick); color:var(--ink); background:#17265c; }
  .tile.none { cursor:default; opacity:.35; }
  .tile canvas { display:block; margin:0 auto 2px; }
  .tile .eq { color:var(--same); }
  .card input { width:100%; margin-top:8px; font-size:13px; padding:5px 7px; }
  #out { width:100%; height:230px; font:13px/1.4 ui-monospace, monospace; margin-top:8px; }
  .exp { margin-top:34px; background:var(--panel); border:1px solid var(--line); border-radius:8px; padding:14px; }
  .exp h2 { margin-top:0; }
  #general { width:100%; height:64px; }
  #copied { color:var(--same); }
</style>
</head>
<body>
<header>
  <h1>Dot font: pick the glyphs</h1>
  <p class="how"><b>A</b> is the first pass, <b>B</b> the second, <b>C</b> the third. Click a drawing to pick it, or click a card and press <b>A</b>, <b>B</b> or <b>C</b> (the same key again clears it). Add a note where none is right or one needs a change. The words below redraw in your mix; a glyph with no pick shows as C. When done, copy the text at the bottom of the page.</p>
  <div class="row">
    <input type="text" id="text" size="46" spellcheck="false" aria-label="Preview text">
    <button id="differ" title="Hide glyphs that are the same in every pass">Only where they differ</button>
    <button id="todo">Only unpicked</button>
    <span id="count"></span>
  </div>
  <canvas id="preview" height="10"></canvas>
</header>
<main>
  <div id="groups"></div>
  <section class="exp">
    <h2>Your picks, as text</h2>
    <textarea id="general" placeholder="General notes for the final pass (overall feel, things that apply to many letters)"></textarea>
    <div class="row" style="margin-top:10px">
      <button id="copy">Copy the text</button>
      <button id="reset">Clear every pick and note</button>
      <span id="copied"></span>
    </div>
    <textarea id="out" readonly spellcheck="false"></textarea>
  </section>
</main>
<script>
const GLYPHS = __DATA__;
const KEY = "cubarium-dot-font-picks-v1";
const PASS = {A: "1st pass", B: "2nd pass", C: "3rd pass"};
const css = n => getComputedStyle(document.documentElement).getPropertyValue(n).trim();
const LIT = css("--lit"), UNLIT = css("--unlit");
let state = {picks: {}, notes: {}, general: "", text: "Cubarium  LOAD NEW WORLD  Lanternjaw 0123"};
try { Object.assign(state, JSON.parse(localStorage.getItem(KEY) || "{}")); } catch (e) {}
const save = () => { try { localStorage.setItem(KEY, JSON.stringify(state)); } catch (e) {} };
const byCh = Object.fromEntries(GLYPHS.map(g => [g.ch, g]));
const hex = cp => "U+" + cp.toString(16).toUpperCase().padStart(4, "0");

function drawGlyph(ctx, rows, x0, y0, pitch, dot, field) {
  for (let i = 0; i < 13; i++) for (let j = 0; j < 7; j++) {
    const on = rows && rows[i][j] === "#";
    if (!on && !field) continue;
    const s = on ? dot : Math.max(1, Math.round(dot / 3));
    ctx.fillStyle = on ? LIT : UNLIT;
    ctx.fillRect(x0 + j * pitch + Math.round((pitch - s) / 2), y0 + i * pitch + Math.round((pitch - s) / 2), s, s);
  }
}
function rowsFor(ch) {
  const g = byCh[ch];
  if (!g) return null;
  return g[state.picks[g.cp] || "C"] || g.C || g.A || g.B;
}
function drawPreview() {
  const cv = document.getElementById("preview"), text = state.text || "";
  const P = 6, p = 2, n = Math.max(text.length, 1);
  cv.width = Math.max(n * 7 * P, n * 7 * p * 2) + 16; cv.height = 13 * P + 13 * p * 2 + 26;
  const ctx = cv.getContext("2d");
  ctx.fillStyle = css("--panel"); ctx.fillRect(0, 0, cv.width, cv.height);
  [...text].forEach((ch, k) => drawGlyph(ctx, rowsFor(ch), 8 + k * 7 * P, 6, P, 4, true));
  // the label size: upper case, 2 px between dots, drawn twice its size
  ctx.save(); ctx.translate(8, 13 * P + 16); ctx.scale(2, 2); ctx.globalAlpha = .82;
  [...text.toUpperCase()].forEach((ch, k) => { const r = rowsFor(ch) || rowsFor(text[k]); drawGlyph(ctx, r, k * 7 * p, 0, p, 1.5, false); });
  ctx.restore();
}

const GROUPS = [["Capitals", c => /[A-Z]/.test(c)], ["Lower case", c => /[a-z]/.test(c)], ["Figures", c => /[0-9]/.test(c)],
  ["Punctuation and symbols", c => c.charCodeAt(0) < 127 && !/[A-Za-z0-9]/.test(c)], ["Extra characters (third pass only)", c => c.charCodeAt(0) > 127]];
const cards = {};
let onlyDiffer = false, onlyTodo = false;

function build() {
  const host = document.getElementById("groups");
  for (const [title, test] of GROUPS) {
    const list = GLYPHS.filter(g => test(g.ch));
    if (!list.length) continue;
    const h = document.createElement("h2"); h.textContent = title; host.appendChild(h);
    const grid = document.createElement("div"); grid.className = "grid"; host.appendChild(grid);
    for (const g of list) grid.appendChild(card(g));
  }
}
function same(a, b) { return a && b && a.join("") === b.join(""); }
function card(g) {
  const el = document.createElement("div"); el.className = "card"; el.tabIndex = 0;
  const have = ["A", "B", "C"].filter(k => g[k]);
  const allSame = have.length > 1 && have.every(k => same(g[k], g[have[0]]));
  const head = document.createElement("div"); head.className = "head";
  head.innerHTML = `<span class="ch"></span><span class="cp">${hex(g.cp)}</span><span class="tag">${allSame ? "same in every pass" : ""}</span>`;
  head.querySelector(".ch").textContent = g.ch;
  el.appendChild(head);
  const tiles = document.createElement("div"); tiles.className = "tiles"; el.appendChild(tiles);
  const tileEls = {};
  for (const k of ["A", "B", "C"]) {
    const t = document.createElement("div"); t.className = "tile" + (g[k] ? "" : " none");
    const cv = document.createElement("canvas"); cv.width = 7 * 9; cv.height = 13 * 9;
    drawGlyph(cv.getContext("2d"), g[k], 0, 0, 9, 7, !!g[k]);
    t.appendChild(cv);
    const lab = document.createElement("div");
    const twin = !allSame && g[k] ? ["A", "B", "C"].find(o => o < k && same(g[o], g[k])) : null;
    lab.innerHTML = `<b>${k}</b>` + (g[k] ? (twin ? ` <span class="eq">= ${twin}</span>` : "") : " none");
    t.appendChild(lab);
    if (g[k]) { t.title = PASS[k]; t.addEventListener("click", () => pick(g, k)); }
    tiles.appendChild(t); tileEls[k] = t;
  }
  const note = document.createElement("input"); note.type = "text"; note.placeholder = "Note"; note.value = state.notes[g.cp] || "";
  note.setAttribute("aria-label", "Note for " + g.ch);
  note.addEventListener("input", () => { if (note.value.trim()) state.notes[g.cp] = note.value; else delete state.notes[g.cp]; refresh(g); });
  el.appendChild(note);
  el.addEventListener("keydown", e => {
    if (e.target !== el || e.ctrlKey || e.metaKey || e.altKey) return;
    const k = e.key.toUpperCase();
    if (g[k] && "ABC".includes(k)) { pick(g, k); e.preventDefault(); }
  });
  cards[g.cp] = {el, tileEls, g, allSame};
  return el;
}
function pick(g, k) {
  if (state.picks[g.cp] === k) delete state.picks[g.cp]; else state.picks[g.cp] = k;
  refresh(g);
}
function refresh(g) {
  if (g) paint(cards[g.cp]);
  save(); filter(); drawPreview(); exportText();
}
function paint(c) {
  for (const k of "ABC") c.tileEls[k].classList.toggle("on", state.picks[c.g.cp] === k);
  c.el.classList.toggle("done", !!state.picks[c.g.cp] || !!state.notes[c.g.cp]);
}
function filter() {
  let done = 0;
  for (const c of Object.values(cards)) {
    const touched = !!state.picks[c.g.cp] || !!state.notes[c.g.cp];
    if (touched) done++;
    c.el.classList.toggle("hide", (onlyDiffer && c.allSame) || (onlyTodo && touched));
  }
  document.getElementById("count").textContent = `${done} of ${GLYPHS.length} picked or noted`;
}
function exportText() {
  const lines = ["DOT FONT PICKS", "A = 1st pass, B = 2nd pass, C = 3rd pass. One line per glyph: code, character, pick, note.", ""];
  const rest = [];
  for (const g of GLYPHS) {
    const p = state.picks[g.cp], n = (state.notes[g.cp] || "").trim();
    if (!p && !n) { rest.push(g.ch); continue; }
    lines.push(`${hex(g.cp)}  ${g.ch}  ${p || "-"}${n ? "  | " + n : ""}`);
  }
  lines.push("", "No pick or note (" + rest.length + "): " + (rest.join(" ") || "none"));
  if ((state.general || "").trim()) lines.push("", "GENERAL: " + state.general.trim());
  document.getElementById("out").value = lines.join("\n");
}

build();
for (const c of Object.values(cards)) paint(c);
const text = document.getElementById("text"); text.value = state.text;
text.addEventListener("input", () => { state.text = text.value; save(); drawPreview(); });
const general = document.getElementById("general"); general.value = state.general || "";
general.addEventListener("input", () => { state.general = general.value; save(); exportText(); });
document.getElementById("differ").addEventListener("click", e => { onlyDiffer = !onlyDiffer; e.target.classList.toggle("on", onlyDiffer); filter(); });
document.getElementById("todo").addEventListener("click", e => { onlyTodo = !onlyTodo; e.target.classList.toggle("on", onlyTodo); filter(); });
document.getElementById("copy").addEventListener("click", async () => {
  const out = document.getElementById("out"); let ok = false;
  try { await navigator.clipboard.writeText(out.value); ok = true; } catch (e) { out.select(); try { ok = document.execCommand("copy"); } catch (e2) {} }
  document.getElementById("copied").textContent = ok ? "Copied." : "Select the text below and copy it by hand.";
});
document.getElementById("reset").addEventListener("click", () => {
  if (!confirm("Clear every pick and note?")) return;
  state.picks = {}; state.notes = {}; state.general = ""; general.value = "";
  for (const c of Object.values(cards)) { c.el.querySelector("input").value = ""; paint(c); }
  refresh(null);
});
filter(); drawPreview(); exportText();
</script>
</body>
</html>
"""

out = os.path.join(HERE, "pick.html")
open(out, "w", encoding="utf-8").write(PAGE.replace("__DATA__", json.dumps(data, ensure_ascii=False).replace("</", "<\\/")))
print("wrote", out, len(data), "glyphs; C is", os.path.relpath(c_path, HERE))
