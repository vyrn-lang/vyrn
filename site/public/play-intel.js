// What play.wasm says about the text of one editor: hover, signature help, problems and their fixes, and where else the
// name at the caret stands. Lines and columns sent to it are 1-based, columns in code points.
import { editsOf, indexOf, lineCol } from "./play-edit.js";
import { openMenu } from "./play-menu.js";
import { highlight } from "./play-paint.js";
import { bindSuggest, floating, place } from "./play-suggest.js";
import { WORD } from "./play-text.js";

const HOVER_DELAY_MS = 300;
const LEAVE_MS = 200;
const SAME_DELAY_MS = 250;
let reported = false;

// A failure of play.wasm is a defect, so the first one reaches the console; the editor keeps working without the answer.
function report(err) {
  if (reported) return;
  reported = true;
  console.error("play-intel: play.wasm failed", err);
}

// The signature split around its 0-based argument `arg`: [before, active, after], or null without one.
export function splitParams(sig, arg) {
  const open = sig.indexOf("(");
  if (open < 0) return null;
  let depth = 0;
  let from = open + 1;
  let n = 0;
  for (let i = from; i < sig.length; i++) {
    const c = sig[i];
    if ("([{<".includes(c)) depth++;
    else if (c === ">" && sig[i - 1] === "-") continue;
    else if (")]}>".includes(c) && depth > 0) depth--;
    else if ((c === "," || c === ")") && depth === 0) {
      if (n === arg) return [sig.slice(0, from), sig.slice(from, i), sig.slice(i)];
      if (c === ")") return null;
      n++;
      from = i + 1;
    }
  }
  return null;
}

export const escapeHtml = (s) => s.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
export const proseHtml = (s) => escapeHtml(s).replace(/`([^`\n]+)`/g, "<code>$1</code>");
// The paragraphs of a doc, which breaks its lines anywhere.
export const docHtml = (s) => s.split(/\n{2,}/).map((p) => `<p>${proseHtml(p)}</p>`).join("");

async function codeHtml(api, src) {
  try {
    return highlight(src, (await api.tokens(src, "vyrn")).spans || []);
  } catch (err) {
    report(err);
    return escapeHtml(src);
  }
}

async function signatureHtml(api, sig, arg) {
  const parts = arg === undefined ? null : splitParams(sig, arg);
  if (!parts) return codeHtml(api, sig);
  return (await codeHtml(api, parts[0])) + "<b>" + (await codeHtml(api, parts[1])) + "</b>" + (await codeHtml(api, parts[2]));
}

async function infoHtml(api, info, prose) {
  let out = "";
  if (info.signature) out += '<pre class="sig">' + (await signatureHtml(api, info.signature, info.arg)) + "</pre>";
  if (info.doc) out += '<div class="doc">' + prose(info.doc) + "</div>";
  return out;
}

// The 1-based columns [from, to) a diagnostic marks on its line `text`: its own span, else the line's non-blank
// run. null when there is nothing to mark.
export function markOf(d, text) {
  const chars = [...text];
  if (d.col > 0) return [d.col, d.endCol > d.col ? Math.min(d.endCol, chars.length + 1) : chars.length + 1];
  const lead = chars.findIndex((c) => c.trim() !== "");
  if (lead < 0) return null;
  return [lead + 1, [...text.trimEnd()].length + 1];
}

// The hover box's markup at 1-based (line, col) of `text`: each diagnostic marking that cell, then the hover of the
// name there, which a null `play` has none of. `more` is what else is known of the function declared at
// [line, col]. Empty when there is neither.
export async function hoverHtml(play, text, project, line, col, diags, prose = docHtml, more = () => undefined) {
  const row = text.split("\n")[line - 1];
  if (row === undefined || col < 1) return "";
  let html = "";
  for (const d of diags) {
    const mark = d.line === line ? markOf(d, row) : null;
    if (mark && col >= mark[0] && col < mark[1]) {
      html += '<div class="diag ' + d.severity + '">' + proseHtml(d.message) + (d.note ? '<span class="note">' + proseHtml(d.note) + "</span>" : "") + "</div>";
    }
  }
  if (play && WORD.test([...row][col - 1] || "")) {
    try {
      const info = await play.hover(text, project, line, col);
      const says = info.at && more(info.at);
      html += await infoHtml(play, says ? { ...info, doc: [info.doc, says].filter(Boolean).join("\n\n") } : info, prose);
    } catch (err) {
      report(err);
    }
  }
  return html;
}

// `ctx` answers for the tab `ed` shows: `api()`, `vyrn()` whether the compiler reads it, `project()`, `prose(doc)` as
// markup, which is whole once `markdown()` is done, `others(play)`, what it can import and the snippets, `reveal(line)`, which goes to a
// line, and `explain(line)`, which shows all the compiler says of one, if the page has a place for it.
export function bindIntel(ed, ctx) {
  const vyrn = () => (ctx.vyrn() ? ctx.api() : null);
  let diags = [];
  const quoted = (at) => ed.spans.some(([start, len, cls]) => (cls === "s" && at > start && at < start + len) || (cls === "c" && at > start && at <= start + len));
  const suggest = bindSuggest(ed, {
    play: vyrn,
    project: ctx.project,
    others: ctx.others,
    prose: ctx.prose,
    quoted,
    report,
    code: (src) => (ctx.api() ? codeHtml(ctx.api(), src) : escapeHtml(src)),
    called: () => showSignature(),
  });

  // The problems of the text, underlined. Each may have fixes: `[{title, edits}]`.
  function problems(found) {
    diags = found.filter((d) => d.line > 0);
    const lines = ed.value.split("\n");
    const marks = [];
    for (const d of diags) {
      const span = lines[d.line - 1] === undefined ? null : markOf(d, lines[d.line - 1]);
      if (span) marks.push([indexOf(ed.value, d.line, span[0]), indexOf(ed.value, d.line, span[1]), "squig " + d.severity]);
    }
    ed.mark("problems", marks);
    lamp();
  }
  const fixesAt = (line) => diags.filter((d) => d.line === line).flatMap((d) => d.fixes ?? []);
  const lineNow = () => lineCol(ed.value, ed.selectionStart).line;
  function lamp() {
    const line = lineNow();
    ed.gutterMarks("lamp", new Set(!ed.readOnly && fixesAt(line).length ? [line - 1] : []));
  }
  const fix = ({ edits }) => {
    closeHover();
    ed.edit(editsOf(ed.value, edits));
    ed.focus();
  };
  function quickFix() {
    const fixes = fixesAt(lineNow());
    const at = ed.pointAt(ed.selectionStart);
    const items = fixes.map((f) => ({ label: f.title.replace(/`/g, ""), act: () => fix(f) }));
    openMenu(at.x, at.y + at.lh, items.length ? items : [{ label: "No quick fix here", act: () => ed.focus() }]);
  }

  const tip = floating("tip");
  const sigTip = floating("tip sigtip");
  let sigAsk = 0;
  let hoverAsk = 0;
  let hoverTimer = 0;
  let leaveTimer = 0;
  let over = null;

  function closeSignature() {
    sigAsk++;
    sigTip.hidden = true;
  }
  async function showSignature() {
    const play = vyrn();
    if (!play) return;
    const mine = ++sigAsk;
    const at = ed.selectionStart;
    const { line, col } = lineCol(ed.value, at);
    let info = {};
    try {
      info = await play.signature(ed.value, ctx.project(), line, col);
    } catch (err) {
      report(err);
    }
    const html = await infoHtml(play, info, ctx.prose);
    if (mine !== sigAsk) return;
    if (!html) return closeSignature();
    sigTip.innerHTML = html;
    place(sigTip, ed.pointAt(at), true);
  }

  function closeHover() {
    clearTimeout(hoverTimer);
    clearTimeout(leaveTimer);
    hoverAsk++;
    over = null;
    tip.hidden = true;
  }
  // What a glyph says of the code before it.
  async function tellGlyph(hint) {
    const mine = ++hoverAsk;
    await ctx.markdown();
    if (mine !== hoverAsk) return;
    tip.innerHTML = `<div class="doc">${ctx.prose(hint.tip)}</div>`;
    for (const a of tip.querySelectorAll('a[href^="#line="]')) {
      a.addEventListener("click", (e) => {
        e.preventDefault();
        closeHover();
        ctx.reveal(Number(a.hash.slice("#line=".length)));
      });
    }
    if (ctx.explain) {
      const more = Object.assign(document.createElement("button"), { type: "button", className: "more", textContent: hint.more });
      more.addEventListener("click", () => {
        closeHover();
        ctx.explain(lineCol(ed.value, hint.at).line);
      });
      tip.append(more);
    }
    over = hint;
    place(tip, ed.pointAt(hint.at), true);
  }
  async function hoverAt(at) {
    const mine = ++hoverAsk;
    const text = ed.value;
    const { line, col } = lineCol(text, at);
    const html = await hoverHtml(vyrn(), text, ctx.project(), line, col, diags, ctx.prose, (to) => ed.lensOf(indexOf(text, ...to)));
    if (!html || mine !== hoverAsk || ed.value !== text) return;
    tip.innerHTML = html;
    const here = diags.filter((d) => {
      const mark = d.line === line && markOf(d, text.split("\n")[line - 1]);
      return mark && col >= mark[0] && col < mark[1];
    });
    const fixes = ed.readOnly ? [] : here.flatMap((d) => d.fixes ?? []);
    if (fixes.length) {
      const row = Object.assign(document.createElement("div"), { className: "fixes" });
      for (const f of fixes) {
        const b = Object.assign(document.createElement("button"), { type: "button", innerHTML: proseHtml(f.title) });
        b.addEventListener("click", () => fix(f));
        row.append(b);
      }
      tip.append(row);
    }
    let from = at;
    while (from > 0 && WORD.test(text[from]) && WORD.test(text[from - 1])) from--;
    over = [from, at];
    place(tip, ed.pointAt(from), true);
  }
  // The pointer may go into the box, to read on or to take a fix.
  const leave = () => {
    clearTimeout(leaveTimer);
    leaveTimer = setTimeout(closeHover, LEAVE_MS);
  };
  tip.addEventListener("mouseenter", () => clearTimeout(leaveTimer));
  tip.addEventListener("mouseleave", leave);
  ed.addEventListener("mousemove", (e) => {
    clearTimeout(hoverTimer);
    if (e.buttons || sigTip.contains(e.target)) return;
    const drawn = e.target.closest(".hint.cost");
    if (drawn) {
      const hint = ed.hintOf(drawn);
      if (hint && hint === over) return clearTimeout(leaveTimer);
      if (hint) hoverTimer = setTimeout(() => tellGlyph(hint), HOVER_DELAY_MS);
      return;
    }
    const at = ed.positionAt(e.clientX, e.clientY, true);
    ed.toggleAttribute("data-link", (e.ctrlKey || e.metaKey) && at !== null && WORD.test(ed.value[at]));
    if (Array.isArray(over) && at !== null && at >= over[0] && at <= over[1]) return clearTimeout(leaveTimer);
    if (!tip.hidden) leave();
    if (at !== null) hoverTimer = setTimeout(() => hoverAt(at), HOVER_DELAY_MS);
  });
  ed.addEventListener("mouseleave", () => {
    clearTimeout(hoverTimer);
    if (!tip.hidden) leave();
  });

  ed.addEventListener("input", (e) => {
    closeHover();
    diags = [];
    const typed = e.inputType === "insertText" && /[(,]$/.test(e.data ?? "") && !quoted(ed.selectionStart);
    if (typed || !sigTip.hidden) showSignature();
  });

  // The other places of the name at the caret.
  let sameTimer = 0;
  ed.addEventListener("select", () => {
    lamp();
    if (!sigTip.hidden) showSignature();
    clearTimeout(sameTimer);
    ed.mark("same", []);
    sameTimer = setTimeout(showSame, SAME_DELAY_MS);
  });
  async function showSame() {
    const [text, at] = [ed.value, ed.selectionStart];
    if (!vyrn() || !ed.focused || ed.selections.length > 1 || !(WORD.test(text[at] ?? "") || WORD.test(text[at - 1] ?? "")) || quoted(at)) return;
    const project = ctx.project();
    const { line, col } = lineCol(text, at);
    const { files } = await vyrn().references(text, project, line, col).catch(() => ({}));
    const own = files?.[project.path || "play.vyrn"];
    if (!own || ed.value !== text || ed.selectionStart !== at) return;
    ed.mark("same", own.map(([l, from, to]) => [indexOf(text, l, from), indexOf(text, l, to), "same"]));
  }

  ed.addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || (sigTip.hidden && tip.hidden)) return;
    closeSignature();
    closeHover();
    e.preventDefault();
    e.stopImmediatePropagation();
  }, true);
  ed.addEventListener("mousedown", (e) => {
    closeHover();
    if (!e.target.closest(".lamp")) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    quickFix();
  }, true);
  ed.addEventListener("blur", closeSignature);
  ed.addEventListener("scroll", () => {
    closeHover();
    closeSignature();
  });

  // At the caret: the glyph there, otherwise the name.
  const hoverHere = () => {
    const at = ed.selectionStart;
    const glyph = ed.hints.find((h) => h.tip && h.at === at);
    return glyph ? tellGlyph(glyph) : hoverAt(at);
  };
  const close = () => {
    suggest.close();
    closeHover();
    closeSignature();
  };
  return { problems, list: () => diags, commands: { complete: suggest.open, quickFix, hover: hoverHere, signature: showSignature, close } };
}
