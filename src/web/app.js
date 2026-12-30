"use strict";
// Squirreel web app: Overview, Queue and Settings over one JSON API.

const $ = id => document.getElementById(id);
const esc = t => String(t ?? "").replace(/[&<>"']/g, c => ({"&":"&amp;","<":"&lt;",">":"&gt;",'"':"&quot;","'":"&#39;"}[c]));
const css = n => getComputedStyle(document.documentElement).getPropertyValue(n).trim();
const NS = "http://www.w3.org/2000/svg";
const HDR = {"X-Requested-With": "squirreel"};

let S = null;      // /api/state
let D = null;      // /api/stats
let B = [];        // 15-minute buckets built from D
let SET = null;    // /api/settings
let draft = {};    // unsaved settings
let view = "overview", sub = "", qfilter = "all", qlimit = 100, range = "all";

/* ---------- formatting ---------- */
const nf = new Intl.NumberFormat();
const dtF = new Intl.DateTimeFormat(undefined, {month: "short", day: "numeric", hour: "numeric", minute: "2-digit"});
const mdF = new Intl.DateTimeFormat(undefined, {month: "short", day: "numeric"});
const tF = new Intl.DateTimeFormat(undefined, {hour: "numeric", minute: "2-digit"});
const dayKey = t => { const d = new Date(t * 1000); return d.getFullYear() + "-" + String(d.getMonth() + 1).padStart(2, "0") + "-" + String(d.getDate()).padStart(2, "0"); };
const dayLabel = k => mdF.format(new Date(k + "T12:00:00"));
const fmtGB = g => g >= 1000 ? (g / 1000).toFixed(2) + " TB" : g >= 10 ? Math.round(g) + " GB" : g.toFixed(1) + " GB";
const dur = s => { s = Math.max(0, s); const d = Math.floor(s / 86400), h = Math.floor(s % 86400 / 3600), m = Math.round(s % 3600 / 60); return d ? `${d}d ${h}h` : h ? `${h}h ${m}m` : `${m}m`; };
function label(i) {
  if (i.type === "movie") return i.year ? `${i.name} (${i.year})` : i.name;
  if (i.type === "episode") return `${i.show} · S${String(i.season).padStart(2, "0")}E${String(i.episode || 0).padStart(2, "0")} · ${i.name.replace(/^(Season|Series)\s+\d+,\s*(Episode\s+\d+\s*[:,]\s*)?/i, "")}`;
  return `${i.show} · ${i.name}`;
}

/* ---------- api ---------- */
async function api(path) { const r = await fetch(path); if (!r.ok) throw new Error(r.status); return r.json(); }
async function post(path, body) {
  const r = await fetch(path, {method: "POST", headers: body ? {...HDR, "Content-Type": "application/json"} : HDR, body: body ? JSON.stringify(body) : undefined});
  let j = {}; try { j = await r.json(); } catch (_) {}
  if (!r.ok) throw new Error(j.error || `HTTP ${r.status}`);
  return j;
}
function toast(msg, kind = "") {
  const t = document.createElement("div"); t.className = "toast " + kind; t.textContent = msg;
  $("toasts").appendChild(t); setTimeout(() => t.remove(), 4200);
}
async function act(path, ok, body) {
  try { const j = await post(path, body); if (ok) toast(typeof ok === "function" ? ok(j) : ok, "ok"); return j; }
  catch (e) { toast(e.message, "bad"); }
}

/* ---------- routing ---------- */
function route() {
  const [v, s] = (location.hash.slice(1) || "overview").split("/");
  view = ["overview", "queue", "settings"].includes(v) ? v : "overview";
  sub = s || "";
  for (const a of $("nav").children) a.classList.toggle("on", a.dataset.v === view);
  for (const n of ["overview", "queue", "settings"]) $("v-" + n).hidden = n !== view;
  if (view === "queue" && sub) { qfilter = sub; qlimit = 100; }
  if (view === "settings") openSettings();
  render();
  if (view === "settings" && sub) setTimeout(() => document.getElementById("set-" + sub)?.scrollIntoView({behavior: "smooth"}), 60);
  else window.scrollTo(0, 0);
}
addEventListener("hashchange", route);

/* ---------- header ---------- */
function renderTop() {
  if (!S) return;
  const p = $("pill"); p.className = "pill " + S.control;
  p.querySelector("b").textContent = {running: "Running", paused: "Paused", stopped: "Stopped"}[S.control];
  $("b-start").classList.toggle("on", S.control === "running");
  $("b-pause").classList.toggle("on", S.control === "paused");
  $("b-stop").classList.toggle("on", S.control === "stopped");
  $("b-start").querySelector("span").textContent = S.control === "paused" ? "Continue" : "Start";
}
$("b-start").onclick = () => act("api/control/start", "Downloads started.");
$("b-pause").onclick = () => act("api/control/pause", "Paused. Current downloads will finish.");
$("b-stop").onclick = () => act("api/control/stop", "Stopped. Current downloads will finish.");

/* ---------- overview ---------- */
const COLORS = () => ({done: css("--ok"), already_have: css("--have"), downloading: css("--brand"), failed: css("--bad")});
const cnt = k => (S.counts[k] || [0, 0]);

function etaSeconds() {
  const left = S.remaining_gb * 1e9;
  if (!left) return 0;
  const recent = B.slice(-24).filter(b => b.bytes > 0);       // last 6 hours with data
  const rate = recent.length ? recent.reduce((a, b) => a + b.bytes, 0) / (recent.length * 900) : 0;
  let s = rate ? left / rate : Infinity;
  if (S.daily_gb > 0 && !S.override) s = Math.max(s, (S.remaining_gb / S.daily_gb) * 86400);
  return s;
}

function renderOverview() {
  if (!S) return;
  const total = S.items.length;
  const banner = $("banner");
  if (!total) {
    banner.hidden = false; banner.className = "banner";
    banner.innerHTML = `<b>Welcome.</b> No purchases loaded yet. Open <a href="#settings/health">Settings</a>, check the setup, then press <b>Read purchases</b>.`;
  } else if (S.job) {
    banner.hidden = false; banner.className = "banner"; banner.textContent = S.job;
  } else banner.hidden = true;

  const onDisk = cnt("done")[0] + cnt("already_have")[0];
  const pct = total ? Math.floor(1000 * onDisk / total) / 10 : 0;
  $("h-pct").textContent = pct + "%";
  $("h-of").textContent = `${nf.format(onDisk)} of ${nf.format(total)} titles stashed`;
  const C = COLORS();
  const parts = [["done", "Downloaded"], ["already_have", "Already had"], ["downloading", "Downloading"], ["failed", "Failed"]];
  $("h-bar").innerHTML = parts.map(([k]) => `<i style="width:${total ? 100 * cnt(k)[0] / total : 0}%;background:${C[k]}"></i>`).join("");
  const pend = cnt("pending")[0] + cnt("queued")[0];
  $("h-legend").innerHTML = parts.map(([k, n]) => cnt(k)[0] ? `<li><i style="background:${C[k]}"></i>${n} <b>${nf.format(cnt(k)[0])}</b></li>` : "").join("")
    + (pend ? `<li><i style="background:var(--pending)"></i>Waiting <b>${nf.format(pend)}</b></li>` : "")
    + (cnt("skipped")[0] ? `<li><i style="background:var(--line-2)"></i>Skipped <b>${cnt("skipped")[0]}</b></li>` : "");

  const lim = S.daily_gb > 0 && !S.override;
  const eta = etaSeconds();
  $("h-side").innerHTML =
    `<div><dt>Today</dt><dd>${fmtGB(S.today_gb)}${lim ? ` <span style="color:var(--muted);font-weight:500">of ${S.daily_gb} GB</span>` : ""}</dd></div>`
    + (lim ? `<div class="meter" style="margin-top:-8px"><i style="width:${Math.min(100, 100 * S.today_gb / S.daily_gb)}%"></i></div>` : `<div style="margin-top:-10px;color:var(--muted);font-size:12px">${S.daily_gb > 0 ? "Cheeks unlimited: daily limit off" : "No daily limit"}</div>`)
    + `<div><dt>Left to gather</dt><dd>${S.remaining_gb ? fmtGB(S.remaining_gb) : "Nothing"}</dd></div>`
    + `<div><dt>Time left</dt><dd>${!S.remaining_gb ? (cnt("failed")[0] ? "Done, bar the tough nuts" : "All stashed") : isFinite(eta) && eta ? "≈ " + dur(eta) : "–"}</dd></div>`
    + (S.free_gb != null ? `<div><dt>Room in the nest</dt><dd>${fmtGB(S.free_gb)}</dd></div>` : "");

  const dl = S.items.filter(i => i.status === "downloading");
  $("now").hidden = !dl.length;
  $("now").innerHTML = `<div class="card-h" style="margin:0"><div><h3>Foraging now</h3></div></div>` + dl.map(i => {
    const p = i.gb ? Math.min(100, 100 * i.done_gb / i.gb) : 0;
    return `<div class="now-row"><span class="t">${esc(label(i))}</span><span class="s">${fmtGB(i.done_gb)} of ${fmtGB(i.gb)} · ${Math.round(p)}%</span><div class="meter"><i style="width:${p}%"></i></div></div>`;
  }).join("");

  const f = cnt("failed")[0];
  $("attn").hidden = !f;
  $("attn").innerHTML = `<span class="ic">!</span><span><b>${f} tough nut${f === 1 ? "" : "s"} to crack</b><small>The TV app could not download ${f === 1 ? "this title" : "these titles"}. Retry, or skip so ${f === 1 ? "it stops" : "they stop"} counting as left to do.</small></span><span class="go">Review →</span>`;
}

/* ---------- stats ---------- */
const BUCKET = 900;
function buildBuckets() {
  B = [];
  if (!D || !D.downloads.length) return;
  const dl = D.downloads;
  const t0 = Math.floor(Math.min(...dl.map(d => d[0])) / BUCKET) * BUCKET, t1 = Math.ceil(D.now / BUCKET) * BUCKET, n = Math.max(1, (t1 - t0) / BUCKET);
  B = Array.from({length: n}, (_, i) => ({t: t0 + i * BUCKET, bytes: 0, n: 0}));
  for (const [s, e, by] of dl) {
    const len = Math.max(e - s, 1), i0 = Math.max(0, Math.floor((s - t0) / BUCKET)), i1 = Math.min(n - 1, Math.floor((e - t0) / BUCKET));
    for (let i = i0; i <= i1; i++) { const a = Math.max(s, B[i].t), b = Math.min(e, B[i].t + BUCKET); if (b > a) B[i].bytes += by * (b - a) / len; }
    B[Math.min(n - 1, Math.max(0, Math.floor((e - t0) / BUCKET)))].n++;
  }
  let c = 0, cn = 0;
  for (const b of B) { c += b.bytes; cn += b.n; b.cum = c / 1e12; b.cn = cn; b.mbs = b.bytes / BUCKET / 1e6; }
  D.spans = []; let from = null;
  for (const [t, now] of D.ctl) {
    if (now !== "running" && from === null && t >= t0) from = t;
    else if (now === "running" && from !== null) { D.spans.push([from, t]); from = null; }
  }
  if (from !== null) D.spans.push([from, D.now]);
}

function el(n, a, p) { const e = document.createElementNS(NS, n); for (const k in a) e.setAttribute(k, a[k]); if (p) p.appendChild(e); return e; }
const tip = $("tip");
function showTip(ev, html) {
  tip.innerHTML = html; tip.style.display = "block";
  let x = ev.clientX + 14, y = ev.clientY - 12;
  if (x + tip.offsetWidth > innerWidth - 8) x = ev.clientX - tip.offsetWidth - 14;
  tip.style.left = x + "px"; tip.style.top = y + "px";
}
const hideTip = () => tip.style.display = "none";
function niceStep(v) { if (v <= 0) return 1; const p = Math.pow(10, Math.floor(Math.log10(v))), m = v / p; return (m <= 1 ? 1 : m <= 2 ? 2 : m <= 2.5 ? 2.5 : m <= 5 ? 5 : 10) * p; }
function niceMax(v) { const st = niceStep(v / 4); return Math.max(st, Math.ceil(v / st) * st); }
const tickFmt = (v, st) => st < 0.1 ? v.toFixed(2) : st < 1 ? v.toFixed(1) : nf.format(Math.round(v));

function timeChart(host, {key, color, yfmt, tipfmt}) {
  host.innerHTML = "";
  const all = range === "all" ? B : B.filter(b => b.t >= D.now - ({"24h": 86400, "6h": 21600}[range]));
  if (all.length < 2) { host.innerHTML = `<div class="empty">Not enough data yet.</div>`; return; }
  const W = host.clientWidth || 800, H = 230, m = {l: 44, r: 8, t: 10, b: 26}, iw = W - m.l - m.r, ih = H - m.t - m.b;
  const x0 = all[0].t, x1 = all[all.length - 1].t + BUCKET, max = niceMax(Math.max(...all.map(b => b[key])) * 1.05);
  const X = t => m.l + (t - x0) / (x1 - x0) * iw, Y = v => m.t + ih - v / max * ih;
  const svg = el("svg", {viewBox: `0 0 ${W} ${H}`, height: H}, host);
  const g = el("g", {class: "grid"}, svg), ax = el("g", {class: "ax"}, svg);
  const st = niceStep(max / 4);
  for (let v = 0; v <= max + 1e-9; v += st) { const y = Y(v); el("line", {x1: m.l, x2: W - m.r, y1: y, y2: y}, g); el("text", {x: m.l - 8, y: y + 4, "text-anchor": "end"}, ax).textContent = tickFmt(v, st); }
  const nt = Math.max(2, Math.floor(iw / 150));
  for (let i = 0; i <= nt; i++) { const t = x0 + (x1 - x0) * i / nt; el("text", {x: X(t), y: H - 6, "text-anchor": i === 0 ? "start" : i === nt ? "end" : "middle"}, ax).textContent = (x1 - x0 > 172800 ? mdF : x1 - x0 > 43200 ? dtF : tF).format(t * 1000); }
  for (const [a, b] of D.spans) { const s = Math.max(a, x0), e = Math.min(b, x1); if (e > s) el("rect", {x: X(s), y: m.t, width: Math.max(1, X(e) - X(s)), height: ih, fill: css("--shade")}, svg); }
  let d = ""; all.forEach((b, i) => { d += (i ? "L" : "M") + X(b.t + BUCKET / 2).toFixed(1) + "," + Y(b[key]).toFixed(1); });
  const gid = "g" + key;
  const lg = el("linearGradient", {id: gid, x1: 0, x2: 0, y1: 0, y2: 1}, el("defs", {}, svg));
  el("stop", {offset: "0%", "stop-color": color, "stop-opacity": .32}, lg); el("stop", {offset: "100%", "stop-color": color, "stop-opacity": 0}, lg);
  el("path", {d: d + `L${X(all[all.length - 1].t + BUCKET / 2)},${Y(0)}L${X(all[0].t + BUCKET / 2)},${Y(0)}Z`, fill: `url(#${gid})`}, svg);
  el("path", {d, fill: "none", stroke: color, "stroke-width": 1.8, "stroke-linejoin": "round"}, svg);
  const cur = el("g", {style: "display:none"}, svg);
  const ln = el("line", {y1: m.t, y2: m.t + ih, stroke: css("--muted"), "stroke-dasharray": "3 3"}, cur);
  const dot = el("circle", {r: 4.5, fill: color, stroke: css("--surface"), "stroke-width": 2}, cur);
  const ov = el("rect", {x: m.l, y: m.t, width: iw, height: ih, fill: "transparent"}, svg);
  ov.onmousemove = ev => {
    const r = svg.getBoundingClientRect(), px = (ev.clientX - r.left) * W / r.width, t = x0 + (px - m.l) / iw * (x1 - x0);
    const b = all[Math.min(all.length - 1, Math.max(0, Math.floor((t - x0) / BUCKET)))], cx = X(b.t + BUCKET / 2);
    cur.style.display = ""; ln.setAttribute("x1", cx); ln.setAttribute("x2", cx); dot.setAttribute("cx", cx); dot.setAttribute("cy", Y(b[key]));
    showTip(ev, tipfmt(b));
  };
  ov.onmouseleave = () => { cur.style.display = "none"; hideTip(); };
}

function dayChart(host) {
  host.innerHTML = "";
  const days = {};
  for (const b of B) { const k = dayKey(b.t + BUCKET / 2); (days[k] = days[k] || {k, gb: 0, n: 0}).gb += b.bytes / 1e9; days[k].n += b.n; }
  const arr = Object.values(days).slice(-14);
  if (!arr.length) { host.innerHTML = `<div class="empty">No data yet.</div>`; return; }
  const W = host.clientWidth || 400, H = 220, m = {l: 40, r: 4, t: 18, b: 26}, iw = W - m.l - m.r, ih = H - m.t - m.b, max = niceMax(Math.max(...arr.map(d => d.gb)));
  const svg = el("svg", {viewBox: `0 0 ${W} ${H}`, height: H}, host), g = el("g", {class: "grid"}, svg), ax = el("g", {class: "ax"}, svg);
  const st = niceStep(max / 4);
  for (let v = 0; v <= max + 1e-9; v += st) { const y = m.t + ih - v / max * ih; el("line", {x1: m.l, x2: W - m.r, y1: y, y2: y}, g); el("text", {x: m.l - 8, y: y + 4, "text-anchor": "end"}, ax).textContent = tickFmt(v, st); }
  const bw = iw / arr.length, col = css("--brand");
  arr.forEach((d, i) => {
    const h = d.gb / max * ih, w = Math.min(64, bw * .62), x = m.l + i * bw + (bw - w) / 2, y = m.t + ih - h;
    const r = el("rect", {x, y, width: w, height: Math.max(h, 1), rx: 6, fill: col, opacity: .85}, svg);
    el("text", {x: x + w / 2, y: H - 6, "text-anchor": "middle"}, ax).textContent = dayLabel(d.k);
    el("text", {x: x + w / 2, y: y - 6, "text-anchor": "middle", style: `fill:${css("--text-2")};font-size:11px;font-weight:600`}, svg).textContent = Math.round(d.gb);
    r.onmousemove = ev => { r.setAttribute("opacity", 1); showTip(ev, `<b>${dayLabel(d.k)}</b>${fmtGB(d.gb)} · ${d.n} titles`); };
    r.onmouseleave = () => { r.setAttribute("opacity", .85); hideTip(); };
  });
}

function heatmap(host) {
  host.innerHTML = "";
  const cell = {}, days = [];
  for (const b of B) { const t = b.t + BUCKET / 2, k = dayKey(t), h = new Date(t * 1000).getHours(); if (!days.includes(k)) days.push(k); cell[k + "|" + h] = (cell[k + "|" + h] || 0) + b.bytes / 1e9; }
  if (!days.length) { host.innerHTML = `<div class="empty">No data yet.</div>`; return; }
  const rowH = days.length <= 4 ? 30 : days.length <= 8 ? 24 : 20;
  const max = Math.max(...Object.values(cell), 1), brand = css("--brand"), base = css("--heat0");
  const grid = document.createElement("div"); grid.className = "heat"; grid.style.gridTemplateColumns = "52px repeat(24,1fr)";
  grid.appendChild(document.createElement("div"));
  for (let h = 0; h < 24; h++) { const l = document.createElement("div"); l.textContent = h % 6 === 0 ? (h === 0 ? "12a" : h === 12 ? "12p" : h < 12 ? h + "a" : h - 12 + "p") : ""; grid.appendChild(l); }
  for (const k of days.slice(-14)) {
    const l = document.createElement("div"); l.className = "l"; l.textContent = dayLabel(k); grid.appendChild(l);
    for (let h = 0; h < 24; h++) {
      const v = cell[k + "|" + h] || 0, c = document.createElement("div"); c.className = "c"; c.style.height = rowH + "px";
      if (v > 0) c.style.background = `color-mix(in srgb, ${brand} ${Math.round(15 + 85 * Math.sqrt(v / max))}%, ${base})`;
      c.onmousemove = ev => showTip(ev, `<b>${dayLabel(k)}, ${h}:00</b>${v ? fmtGB(v) : "Idle"}`);
      c.onmouseleave = hideTip; grid.appendChild(c);
    }
  }
  host.appendChild(grid);
}

function renderStats() {
  if (!D || !D.downloads.length) {
    $("kpis").innerHTML = ""; $("s-sub").textContent = "Charts appear once the first acorn is stashed.";
    for (const id of ["c-speed", "c-cum", "c-day", "heat"]) $(id).innerHTML = `<div class="empty">No downloads yet.</div>`;
    $("t-big").innerHTML = $("t-fast").innerHTML = ""; return;
  }
  const dl = D.downloads, tot = dl.reduce((a, d) => a + d[2], 0) / 1e9, first = Math.min(...dl.map(d => d[0]));
  const active = B.filter(b => b.bytes > 0).length * BUCKET, avg = tot * 1000 / Math.max(active, 1);
  const hours = {}; B.forEach(b => { const k = Math.floor(b.t / 3600); hours[k] = (hours[k] || 0) + b.bytes / 1e9; });
  const peakH = Object.entries(hours).sort((a, b) => b[1] - a[1])[0];
  const days = {}; B.forEach(b => { const k = dayKey(b.t + BUCKET / 2); days[k] = (days[k] || 0) + b.bytes / 1e9; });
  const bestDay = Object.entries(days).sort((a, b) => b[1] - a[1])[0];
  const peakB = B.reduce((a, b) => b.mbs > a.mbs ? b : a, B[0]);
  const sorted = [...dl].sort((a, b) => a[0] - b[0]); let best = 0, cs = sorted[0][0], ce = sorted[0][1];
  for (const [s, e] of sorted) { if (s - ce > 1200) { best = Math.max(best, ce - cs); cs = s; } ce = Math.max(ce, e); } best = Math.max(best, ce - cs);
  const k = (l, v, e) => `<div class="kpi"><span>${l}</span><b>${v}</b><em>${e}</em></div>`;
  $("kpis").innerHTML = k("Stashed", fmtGB(tot), `${nf.format(dl.length)} titles`)
    + k("Average speed", avg.toFixed(0) + " MB/s", `≈ ${Math.round(avg * 8)} Mbps while downloading`)
    + k("Peak 15 minutes", peakB.mbs.toFixed(0) + " MB/s", dtF.format(peakB.t * 1000))
    + k("Longest scamper", dur(best), "without a 20-minute break")
    + k("Best hour", Math.round(peakH[1]) + " GB", dtF.format(peakH[0] * 3600000))
    + k("Best day", fmtGB(bestDay[1]), dayLabel(bestDay[0]))
    + k("On the clock", dur(D.now - first), "since the first download")
    + k("Tough nuts", nf.format(D.failed.length), "failed attempts, retried or flagged");
  $("s-sub").textContent = `Updated ${tF.format(D.now * 1000)} · refreshes every 5 minutes`;
  timeChart($("c-speed"), {key: "mbs", color: css("--brand"), yfmt: v => v.toFixed(v < 10 ? 1 : 0), tipfmt: b => `<b>${dtF.format(b.t * 1000)}</b>${b.mbs.toFixed(1)} MB/s · ${Math.round(b.mbs * 8)} Mbps<br>${fmtGB(b.bytes / 1e9)} in 15 min`});
  timeChart($("c-cum"), {key: "cum", color: css("--ok"), yfmt: v => v.toFixed(2), tipfmt: b => `<b>${dtF.format(b.t * 1000)}</b>${fmtGB(b.cum * 1000)} total · ${nf.format(b.cn)} titles`});
  dayChart($("c-day")); heatmap($("heat"));
  const row = r => `<tr><td class="t" title="${esc(r[0])}">${esc(r[0])}</td><td class="n">${r[1]}</td><td class="n">${r[2]}</td></tr>`;
  const big = [...dl].sort((a, b) => b[2] - a[2]).slice(0, 8).map(d => [d[3], fmtGB(d[2] / 1e9), dur(d[1] - d[0])]);
  const fast = dl.filter(d => d[2] > 2e9 && d[1] - d[0] >= 180).map(d => [d[3], fmtGB(d[2] / 1e9), d[2] / (d[1] - d[0]) / 1e6]).sort((a, b) => b[2] - a[2]).slice(0, 8).map(r => [r[0], r[1], r[2].toFixed(0) + " MB/s"]);
  $("t-big").innerHTML = `<tr><th>Title</th><th class="n">Size</th><th class="n">Took</th></tr>` + big.map(row).join("");
  $("t-fast").innerHTML = `<tr><th>Title</th><th class="n">Size</th><th class="n">Speed</th></tr>` + fast.map(row).join("");
}
const rng = $("rng");
[["all", "All"], ["24h", "24 h"], ["6h", "6 h"]].forEach(([k, n]) => { const b = document.createElement("button"); b.textContent = n; b.dataset.k = k; rng.appendChild(b); });
const markRange = () => [...rng.children].forEach(b => b.classList.toggle("on", b.dataset.k === range));
rng.onclick = e => { if (e.target.dataset.k) { range = e.target.dataset.k; markRange(); renderStats(); } };
markRange();

/* ---------- queue ---------- */
const FILTERS = [["all", "All", null], ["downloading", "Downloading", ["downloading", "queued"]], ["pending", "Waiting", ["pending"]],
  ["failed", "Failed", ["failed"]], ["done", "Downloaded", ["done"]], ["already_have", "Already had", ["already_have"]], ["skipped", "Skipped", ["skipped"]]];
const BADGE = {done: "Downloaded", already_have: "Already had", downloading: "Downloading", queued: "Queued", failed: "Failed", pending: "Waiting", skipped: "Skipped"};
const ORDER = {downloading: 0, queued: 0, failed: 1, pending: 2, done: 3, already_have: 4, skipped: 5};

function renderQueue() {
  if (!S) return;
  $("chips").innerHTML = FILTERS.map(([k, n, sts]) => {
    const c = sts ? sts.reduce((a, s) => a + cnt(s)[0], 0) : S.items.length;
    return (k === "all" || c) ? `<button class="chip ${k === qfilter ? "on" : ""}" data-f="${k}">${n}<b>${nf.format(c)}</b></button>` : "";
  }).join("");
  const sts = (FILTERS.find(f => f[0] === qfilter) || FILTERS[0])[2];
  const q = $("q").value.trim().toLowerCase();
  let rows = S.items.filter(i => (!sts || sts.includes(i.status)) && (!q || label(i).toLowerCase().includes(q)));
  if (!sts) rows = rows.map((r, i) => [r, i]).sort((a, b) => (ORDER[a[0].status] - ORDER[b[0].status]) || a[1] - b[1]).map(r => r[0]);
  const f = cnt("failed")[0];
  $("bulk").hidden = !(qfilter === "failed" && f);
  $("bulk").innerHTML = `<span>${f} failed. The TV app could not download these; retry them, or skip them to take them out of the queue (no files are deleted).</span>
    <button class="btn" data-a="retry" data-id="failed">Retry all</button><button class="btn danger" data-a="skip" data-id="failed">Skip all</button>`;
  if (!rows.length) { $("list").innerHTML = `<div class="empty">${S.items.length ? "Nothing here." : "No purchases loaded yet."}</div>`; return; }
  const kind = {movie: "Movie", episode: "Episode", extra: "Extra"};
  $("list").innerHTML = rows.slice(0, qlimit).map(i => {
    const acts = i.status === "failed" ? `<button class="btn sm" data-a="retry" data-id="${i.id}">Retry</button><button class="btn sm danger" data-a="skip" data-id="${i.id}">Skip</button>`
      : i.status === "pending" ? `<button class="btn sm ghost" data-a="skip" data-id="${i.id}">Skip</button>`
      : i.status === "skipped" ? `<button class="btn sm" data-a="restore" data-id="${i.id}">Restore</button>`
      : i.status === "already_have" ? `<button class="btn sm" data-a="restore" data-id="${i.id}" title="Download it into the TV app folder too">Download anyway</button>`
      : i.status === "done" ? `<button class="btn sm ghost" data-a="again" data-id="${i.id}" title="Queue it again, for example after changing the download quality">Download again</button>` : "";
    const p = i.status === "downloading" && i.gb ? Math.min(100, 100 * i.done_gb / i.gb) : null;
    const meta = [fmtGB(i.gb), p != null ? Math.round(p) + "%" : "", i.status === "failed" && i.attempts && !/attempt/.test(i.note) ? `attempt ${i.attempts} of ${S.max_attempts}` : "", i.note].filter(Boolean).map(esc).join(" · ");
    return `<div class="item"><span class="kind">${kind[i.type] || ""}</span><span class="t" title="${esc(label(i))}">${esc(label(i))}</span>
      <span class="acts">${acts}</span><span class="st"><span class="status ${i.status}">${BADGE[i.status] || i.status}</span></span>
      <span class="m" title="${esc(i.note)}">${meta}</span>${p != null ? `<div class="meter"><i style="width:${p}%"></i></div>` : ""}</div>`;
  }).join("") + (rows.length > qlimit ? `<button class="btn more" data-more>Show ${Math.min(200, rows.length - qlimit)} more of ${nf.format(rows.length - qlimit)}</button>` : "");
}
$("chips").onclick = e => { const b = e.target.closest("[data-f]"); if (b) location.hash = "queue/" + b.dataset.f; };
$("q").oninput = () => { qlimit = 100; renderQueue(); };
document.addEventListener("click", async e => {
  const b = e.target.closest("[data-a]");
  if (b && b.dataset.id) {
    const a = b.dataset.a, id = b.dataset.id;
    if (a === "skip" && id === "failed" && !confirm("Skip every failed title? They leave the queue; you can restore them from the Skipped filter.")) return;
    if (a === "again" && !confirm("Download this title again?\n\nFirst remove the old download in the TV app (right-click the title > Remove Download). The TV app will not fetch a title it still has.")) return;
    await act(`api/title/${a}/${encodeURIComponent(id)}`, j => `${{retry: "Queued again", skip: "Skipped", restore: "Back in the queue", again: "Queued to download again"}[a]}: ${j.changed} title${j.changed === 1 ? "" : "s"}.`);
  }
  if (e.target.closest("[data-more]")) { qlimit += 200; renderQueue(); }
});

/* ---------- settings ---------- */
const SECTIONS = [
  {id: "storage", title: "Storage", desc: "Where downloads go. The TV app must be set to save into the same folder (TV > Settings > Files).", fields: [
    {k: "mount_root", l: "Media location", h: "A mounted share or a local disk, for example /Volumes/video.", t: "text"},
    {k: "tv_folder", l: "TV app folder", h: "The folder inside the media location that the TV app saves into.", t: "text"},
    {k: "library_folder", l: "Movies you already have", h: "Optional folder inside the media location. Purchases that match a file here are skipped. Leave empty to download everything.", t: "text"},
    {k: "nas_host", l: "NAS ssh host", h: "Optional. Lets the library scan work over ssh when the share is not mounted.", t: "text"},
    {k: "nas_root", l: "Share path on the NAS", h: "Used with the ssh host, for example /volume1/video.", t: "text"}]},
  {id: "downloads", title: "Downloads", desc: "How fast and how much. Changes apply within a few seconds.", fields: [
    {k: "daily_gb", l: "Daily limit", h: "Stops starting new titles once this much has been downloaded today. 0 means no limit.", t: "number", u: "GB", step: 10, min: 0},
    {k: "_override", l: "Ignore the limit for now", h: "Keeps downloading past the daily limit until you turn this off.", t: "switch", live: true},
    {k: "parallel", l: "Downloads at once", h: "Titles handed to the TV app together (1 to 3). It usually works on one at a time anyway.", t: "number", min: 1, max: 3},
    {k: "max_attempts", l: "Attempts per title", h: "After this many failures a title waits for you to retry it.", t: "number", min: 1, max: 20},
    {k: "retry_after_min", l: "Wait before retrying", h: "Minutes between automatic retries of a failed title.", t: "number", u: "min", min: 0},
    {k: "start_grace_s", l: "Start timeout", h: "Seconds the TV app gets to begin a download before it counts as failed.", t: "number", u: "s", min: 30},
    {k: "stall_min", l: "Stall timeout", h: "Minutes without new data before a download counts as stuck.", t: "number", u: "min", min: 1},
    {k: "keep_awake", l: "Keep the Mac awake", h: "Stops the Mac from sleeping while the service runs. Applies after a restart.", t: "switch"}],
    actions: [["Reset today's counter", "budget"]]},
  {id: "notify", title: "Notifications", desc: "Push messages to your phone through ntfy (ntfy.sh or your own server). Install the ntfy app and subscribe to the same topic.", fields: [
    {k: "ntfy_url", l: "ntfy server", h: "For example https://ntfy.sh", t: "text"},
    {k: "ntfy_topic", l: "Topic", h: "Anyone who knows the topic can read the messages, so pick something hard to guess. Leave empty for no notifications.", t: "password"},
    {k: "notify_each", l: "A message for every title", h: "Off: only failures, warnings and start/stop changes.", t: "switch"}],
    actions: [["Send a test message", "test"]]},
  {id: "library", title: "Purchases", desc: "The list of purchases comes from the TV app on this Mac.", fields: [],
    actions: [["Read purchases again", "refresh"], ["Rescan movies you already have", "rescan"]]},
  {id: "access", title: "Web access", desc: "Where this page is served. 127.0.0.1 means this Mac only; 0.0.0.0 means every device on your network. The page has no login of its own.", fields: [
    {k: "bind", l: "Listen address", h: "An IP address of this Mac, 127.0.0.1, or 0.0.0.0.", t: "text"},
    {k: "port", l: "Port", h: "Changes apply after a restart.", t: "number", min: 1, max: 65535}],
    actions: [["Restart the service", "restart"]]},
];

async function openSettings() {
  try { SET = await api("api/settings"); } catch (_) { return; }
  draft = {};
  renderSettings();
  loadDoctor(); loadLog();
}

function fieldHtml(f) {
  const v = f.k === "_override" ? S?.override : (f.k in draft ? draft[f.k] : SET.settings[f.k]);
  let inp;
  if (f.t === "switch") inp = `<label class="sw"><input type="checkbox" data-k="${f.k}" ${v ? "checked" : ""}><i></i></label>`;
  else if (f.t === "password") inp = `<input type="password" data-k="${f.k}" autocomplete="off" placeholder="${SET.settings.ntfy_topic_set ? "Saved. Type to replace" : "Not set"}" value="${esc(draft[f.k] ?? "")}">`;
  else inp = `<input type="${f.t}" data-k="${f.k}" value="${esc(v)}" ${f.min != null ? `min="${f.min}"` : ""} ${f.max != null ? `max="${f.max}"` : ""} ${f.step ? `step="${f.step}"` : ""} style="${f.t === "number" ? "max-width:120px" : ""}">${f.t === "number" ? `<span class="unit">${f.u || ""}</span>` : ""}`;
  return `<div class="field ${f.k in draft ? "changed" : ""}" data-field="${f.k}"><label>${f.l}</label><div class="in">${inp}</div><div class="help">${f.h}</div></div>`;
}

function renderSettings() {
  if (!SET) return;
  const body = $("set-body");
  const scroll = scrollY;
  body.innerHTML = `<div class="card" id="set-health"><header><h3>Setup checks</h3><p>What this Mac needs for downloads to work.</p></header><div id="doctor"><div class="empty">Checking…</div></div>
      <div class="actions"><button class="btn" data-do="doctor">Check again</button></div></div>`
    + SECTIONS.map(s => `<div class="card" id="set-${s.id}"><header><h3>${s.title}</h3><p>${s.desc}</p></header>${s.fields.map(fieldHtml).join("")}
      ${s.id === "library" ? `<div class="field"><label>Loaded</label><div class="in"><b>${S ? nf.format(S.items.length) : "–"} titles</b></div><div class="help">${esc(S?.job || "Read again after buying something new.")}</div></div>` : ""}
      ${s.actions ? `<div class="actions">${s.actions.map(([n, a]) => `<button class="btn" data-do="${a}">${n}</button>`).join("")}</div>` : ""}</div>`).join("")
    + `<div class="card" id="set-activity"><header><h3>Activity log</h3><p>The latest events, newest first. Useful when something looks wrong.</p></header>
      <div class="actions"><input id="log-q" type="search" placeholder="Filter, e.g. failed" style="flex:1;padding:7px 11px;border:1px solid var(--line-2);border-radius:9px;background:var(--surface)"><button class="btn" data-do="log">Refresh</button></div><div class="log" id="log"></div></div>`
    + `<div class="card" id="set-about"><header><h3>About</h3><p>Squirreel ${esc(S?.version || "")}. Queues your Apple TV purchases for download through Apple's own TV app; it never touches the files' copy protection.</p></header>
      <dl class="kv"><dt>Settings file</dt><dd>${esc(SET.file)}</dd><dt>Data folder</dt><dd>${esc(SET.data_dir)}</dd><dt>Logs</dt><dd>${esc(SET.logs_dir)}</dd>
      <dt>Background service</dt><dd>${SET.supervised ? "yes (launchd)" : "no (started from a terminal)"}</dd>
      ${SET.env_overrides.length ? `<dt>Overridden by env</dt><dd>${esc(SET.env_overrides.join(", "))}</dd>` : ""}</dl></div>`;
  window.scrollTo(0, scroll);
  markSetNav();
  if (window._doctor) paintDoctor(window._doctor);
  if (window._log) paintLog();
}
function markSetNav() { for (const a of $("set-nav").children) a.classList.toggle("on", a.getAttribute("href") === "#settings/" + (sub || "health")); }

$("set-body").addEventListener("input", e => {
  const k = e.target.dataset.k; if (!k) return;
  if (k === "_override") { act("api/override/" + (e.target.checked ? "on" : "off"), e.target.checked ? "Daily limit ignored until you turn it back on." : "Daily limit applies again."); return; }
  let v = e.target.type === "checkbox" ? e.target.checked : e.target.type === "number" ? Number(e.target.value) : e.target.value;
  if (k === "ntfy_topic" && v === "") { delete draft[k]; }
  else if (k !== "ntfy_topic" && v === SET.settings[k]) delete draft[k];
  else draft[k] = v;
  e.target.closest(".field").classList.toggle("changed", k in draft);
  $("savebar").hidden = !Object.keys(draft).length;
});
$("discard").onclick = () => { draft = {}; $("savebar").hidden = true; renderSettings(); };
$("save").onclick = async () => {
  const j = await act("api/settings", "Settings saved.", draft);
  if (!j) return;
  draft = {}; $("savebar").hidden = true;
  if (j.restart_needed) toast(j.supervised ? "Address or port changed: press Restart the service." : "Address or port changed: restart the program to apply.");
  await openSettings();
};

$("set-body").addEventListener("click", async e => {
  const a = e.target.closest("[data-do]")?.dataset.do; if (!a) return;
  if (a === "doctor") { $("doctor").innerHTML = `<div class="empty">Checking…</div>`; loadDoctor(); }
  if (a === "log") loadLog();
  if (a === "budget" && confirm("Reset today's download counter to zero?")) act("api/budget/reset", "Today's counter is back to zero.");
  if (a === "test") { if (Object.keys(draft).some(k => k.startsWith("ntfy"))) return toast("Save your changes first, then send the test."); const j = await act("api/notify-test"); if (j) toast(j.ok ? "Test sent. Check your phone." : "Not sent: " + j.error, j.ok ? "ok" : "bad"); }
  if (a === "refresh" && confirm("Read the purchase list from the TV app again? The service restarts when it is done.")) act("api/library/refresh", "Reading purchases… this can take a minute.");
  if (a === "rescan") act("api/library/rescan", "Scanning your movie folder…");
  if (a === "restart" && confirm("Restart the service now? Downloads in progress continue in the TV app.")) { const j = await act("api/restart", "Restarting…"); if (j) setTimeout(() => location.reload(), 4000); }
});
document.addEventListener("input", e => { if (e.target.id === "log-q") paintLog(); });

async function loadDoctor() { try { window._doctor = await api("api/doctor"); paintDoctor(window._doctor); } catch (_) {} }
function paintDoctor(list) {
  const box = $("doctor"); if (!box) return;
  box.innerHTML = list.map(c => `<div class="check ${c.state}"><span class="dot">${c.state === "ok" ? "✓" : c.state === "warn" ? "!" : "×"}</span><b>${esc(c.label)}</b>
    <p>${esc(c.detail)}</p>${c.state !== "ok" && c.fix ? `<p class="fix">${esc(c.fix)}</p>` : ""}</div>`).join("");
}
async function loadLog() { try { window._log = await api("api/log?n=400"); paintLog(); } catch (_) {} }
function paintLog() {
  const box = $("log"); if (!box || !window._log) return;
  const q = ($("log-q")?.value || "").toLowerCase();
  const rows = window._log.filter(e => e.event !== "heartbeat" || q === "heartbeat").filter(e => !q || JSON.stringify(e).toLowerCase().includes(q)).slice(0, 250);
  box.innerHTML = rows.map(e => {
    const d = e.data || {}, txt = d.name || d.title || d.msg || d.why || d.result || "";
    const extra = d.why && d.name ? " — " + d.why : d.pct ? ` ${d.pct}%` : d.status && e.event === "ntfy" ? ` (HTTP ${d.status})` : d.now ? " → " + d.now : "";
    return `<div><span class="ts">${esc(e.ts.replace("T", " "))}</span>  <span class="ev ${esc(e.event)}">${esc(e.event)}</span>  ${esc(txt)}${esc(extra)}</div>`;
  }).join("") || `<div class="empty">No events.</div>`;
}
$("set-nav").onclick = e => { const a = e.target.closest("a"); if (a && location.hash === a.getAttribute("href")) { e.preventDefault(); route(); } };

/* ---------- data flow ---------- */
function render() {
  renderTop();
  if (view === "overview") { renderOverview(); renderStats(); }
  if (view === "queue") renderQueue();
  if (view === "settings") markSetNav();
}
async function loadState() {
  try { S = await api("api/state"); } catch (_) { toast("Cannot reach the service.", "bad"); return; }
  renderTop();
  if (view === "overview") renderOverview();
  if (view === "queue") renderQueue();
  if (view === "settings" && SET && !Object.keys(draft).length && !document.activeElement?.closest?.("#set-body")) {
    const lib = document.querySelector("#set-library .field .help"); if (lib) lib.textContent = S.job || "Read again after buying something new.";
  }
}
async function loadStats() { try { D = await api("api/stats"); buildBuckets(); if (view === "overview") { renderOverview(); renderStats(); } } catch (_) {} }

let pend = null;
function onEvent() { clearTimeout(pend); pend = setTimeout(loadState, 400); }
const es = new EventSource("api/events"); es.onmessage = onEvent;
let rz; addEventListener("resize", () => { clearTimeout(rz); rz = setTimeout(() => view === "overview" && renderStats(), 150); });

(async () => { await loadState(); route(); loadStats(); })();
setInterval(loadStats, 300000);
