// Claude usage dashboard — vanilla JS + SVG, no external requests.
import { t, lang, setLang, applyStatic, setDictionary, locale } from '/shared/i18n.js';
import { liveEvents } from '/shared/live.js';
import { ES } from './es.js';

setDictionary(ES);

const $ = (s) => document.querySelector(s);
const SVG_NS = 'http://www.w3.org/2000/svg';
const state = { windowMode: localStorage.getItem('windowMode') || 'five_hour', preset: localStorage.getItem('preset') || 'month', from: null, to: null, grain: localStorage.getItem('grain') || 'day', data: null, search: '' };
const tables = { trend: false };

// ---------- formatting ----------
const usd = (v) => {
  const a = Math.abs(v);
  if (a >= 1000) return `$${Math.round(v).toLocaleString('en-US')}`;
  if (a >= 100 || (a >= 10 && Number.isInteger(v))) return `$${v.toFixed(0)}`;
  if (a >= 1) return `$${v.toFixed(2)}`;
  if (a === 0) return '$0';
  return `$${v.toFixed(3)}`;
};
const compact = (v) => {
  const a = Math.abs(v);
  if (a >= 1e9) return `${(v / 1e9).toFixed(a >= 1e10 ? 0 : 1)}B`;
  if (a >= 1e6) return `${(v / 1e6).toFixed(a >= 1e7 ? 0 : 1)}M`;
  if (a >= 1e3) return `${(v / 1e3).toFixed(a >= 1e4 ? 0 : 1)}K`;
  return String(Math.round(v));
};
const ratio = (v) => `${v >= 10 ? v.toFixed(0) : v.toFixed(1)}×`;
const pct = (v) => `${(v * 100).toFixed(v < 0.1 ? 1 : 0)}%`;
const parseDay = (s) => { const [y, m, d] = s.split('-').map(Number); return new Date(y, m - 1, d); };
const fmtDay = (s, opts = { month: 'short', day: 'numeric' }) => parseDay(s).toLocaleDateString(locale(), opts);
const fmtMonth = (m) => parseDay(`${m}-01`).toLocaleDateString(locale(), { month: 'long', year: 'numeric' });
const num = (v) => Number(v).toLocaleString(locale());
const fmtStamp = (iso) => new Date(iso).toLocaleString(locale(), { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' });
const catLabel = (d, k) => t(d?.meta.categories[k] || k);
const isoDay = (d) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}-${String(d.getDate()).padStart(2, '0')}`;
const ago = (iso) => {
  if (!iso) return t('never');
  const s = Math.max(0, Math.round((Date.now() - new Date(iso)) / 1000));
  if (s < 5) return t('just now');
  if (s < 60) return t('{s}s ago', { s });
  if (s < 3600) return t('{m} min ago', { m: Math.round(s / 60) });
  return new Date(iso).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });
};

function el(tag, attrs = {}, ...children) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v == null) continue;
    if (k === 'class') n.className = v;
    else if (k === 'style') n.setAttribute('style', v);
    else if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else n.setAttribute(k, v);
  }
  for (const c of children.flat()) if (c != null) n.append(c instanceof Node ? c : document.createTextNode(String(c)));
  return n;
}
function svg(tag, attrs = {}, ...children) {
  const n = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) if (v != null) n.setAttribute(k, v);
  for (const c of children.flat()) if (c != null) n.append(c instanceof Node ? c : document.createTextNode(String(c)));
  return n;
}
const cssVar = (name) => getComputedStyle($('.viz-root')).getPropertyValue(name).trim();

// ---------- model colours: fixed per model, never by rank ----------
const MODEL_ORDER = ['claude-opus-5-5', 'claude-sonnet-5-5', 'claude-haiku-5-5'];
const OTHER = '__other';
function modelKey(m) { return MODEL_ORDER.includes(m) ? m : OTHER; }
function modelColor(key) {
  const i = MODEL_ORDER.indexOf(key);
  return i >= 0 ? cssVar(`--series-${i + 1}`) : cssVar('--text-tertiary');
}
function modelLabel(key) {
  if (key === OTHER) return t('Other models');
  return state.data?.meta.models[key] || key;
}

// ---------- tooltip ----------
const tip = $('#tooltip');
function showTip(evt, head, rows) {
  tip.replaceChildren(el('div', { class: 't-head' }, head), ...rows.map((r) =>
    el('div', { class: 't-row' }, el('span', { class: 'k' }, r.color ? el('i', { style: `background:${r.color}` }) : null, r.label), el('b', {}, r.value))));
  tip.hidden = false;
  const pad = 14;
  const { innerWidth: w, innerHeight: h } = window;
  const r = tip.getBoundingClientRect();
  let x = evt.clientX + pad;
  let y = evt.clientY + pad;
  if (x + r.width > w - 8) x = evt.clientX - r.width - pad;
  if (y + r.height > h - 8) y = evt.clientY - r.height - pad;
  tip.style.left = `${x}px`;
  tip.style.top = `${y}px`;
}
const hideTip = () => { tip.hidden = true; };

// ---------- range ----------
function rangeFor(preset) {
  const today = new Date();
  const t = isoDay(today);
  const d = (n) => { const x = new Date(today); x.setDate(x.getDate() - n); return isoDay(x); };
  switch (preset) {
    case 'today': return [t, t];
    case '7d': return [d(6), t];
    case '30d': return [d(29), t];
    case 'month': return [`${t.slice(0, 7)}-01`, t];
    case 'lastmonth': {
      const s = new Date(today.getFullYear(), today.getMonth() - 1, 1);
      const e = new Date(today.getFullYear(), today.getMonth(), 0);
      return [isoDay(s), isoDay(e)];
    }
    default: return [null, t];
  }
}
function applyPreset(preset) {
  state.preset = preset;
  localStorage.setItem('preset', preset);
  [state.from, state.to] = rangeFor(preset);
  load();
}

// ---------- data ----------
let loading = false;
let pending = false;
async function load() {
  if (loading) { pending = true; return; }
  loading = true;
  document.body.style.setProperty('--loading', '1');
  try {
    const q = new URLSearchParams();
    if (state.from) q.set('from', state.from);
    if (state.to) q.set('to', state.to);
    const res = await fetch(`/api/claude/summary?${q}`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    state.data = await res.json();
    render();
  } catch (e) {
    $('#live-text').textContent = t('Error: {e}', { e: e.message });
  } finally {
    loading = false;
    if (pending) { pending = false; load(); }
  }
}

function connectLive() {
  const live = $('#live');
  let timer = null;
  let opened = false;
  const refresh = () => { load(); if (!hist.to) loadHistory(); };
  liveEvents('/api/claude/events', (es) => {
    es.onopen = () => live.classList.add('on');
    es.onerror = () => { live.classList.remove('on'); $('#live-text').textContent = t('Reconnecting…'); };
    es.addEventListener('update', () => {
      live.classList.add('flash');
      setTimeout(() => live.classList.remove('flash'), 600);
      clearTimeout(timer);
      timer = setTimeout(refresh, 250);
    });
    if (opened) refresh(); // back from the background: catch up
    opened = true;
  });
}
setInterval(() => {
  if (state.data) $('#live-text').textContent = t('Live · updated {ago}', { ago: ago(state.data.meta.lastIngestAt) });
}, 1000);

// ---------- render ----------
function render() {
  const d = state.data;
  if (!d.range.from) return;
  $('#from').value = d.range.from;
  $('#to').value = d.range.to;
  $('#from').min = $('#to').min = d.range.firstDataDay;
  for (const b of document.querySelectorAll('#presets button')) b.setAttribute('aria-pressed', String(b.dataset.preset === state.preset));
  for (const b of document.querySelectorAll('#grain button')) b.setAttribute('aria-pressed', String(b.dataset.grain === state.grain));
  $('#live-text').textContent = t('Live · updated {ago}', { ago: ago(d.meta.lastIngestAt) });
  renderUsage(d);
  renderWindow(d);
  renderTiles(d);
  renderPlan(d);
  renderTrend(d);
  renderBars('#by-category', d.byCategory, (k) => catLabel(d, k), d.totals.cost);
  renderBars('#by-project', d.byProject, (k) => k, d.totals.cost);
  renderModels(d);
  renderConversations(d);
  renderFoot(d);
}

function tile(label, value, note, good) {
  return el('div', { class: 'tile' }, el('div', { class: 'label' }, label), el('div', { class: 'value' }, value), note ? el('div', { class: `note${good ? ' good' : ''}` }, note) : null);
}

function renderTiles(d) {
  const T = d.totals;
  const days = Math.round((parseDay(d.range.to) - parseDay(d.range.from)) / 864e5) + 1;
  const cacheShare = T.tokens ? T.cache_read / T.tokens : 0;
  $('#tiles').replaceChildren(
    tile(t('API-equivalent cost'), usd(T.cost), t(days > 1 ? '{x} per day over {n} days' : '{x} per day over {n} day', { x: usd(T.cost / days), n: days })),
    tile(t('Tokens processed'), compact(T.tokens), t('{p} were cheap cache reads', { p: pct(cacheShare) })),
    tile(t('Output tokens'), compact(T.output), t('{a} fresh input · {b} cached', { a: compact(T.input + T.cache_write), b: compact(T.cache_read) })),
    tile(t('Conversations'), String(T.sessions), t('{n} model responses', { n: num(T.messages) })),
    tile(t('Done by subagents'), T.cost ? pct(T.subagent_cost / T.cost) : '0%', t('{x} of the cost', { x: usd(T.subagent_cost) })),
  );
}

function renderPlan(d) {
  const p = d.plans;
  const cur = p.plans[p.current];
  const m = p.months.find((x) => x.month === p.month);
  const hero = $('#plan-hero');
  if (!m) { hero.replaceChildren(el('p', { class: 'empty' }, t('No usage yet this month.'))); return; }
  const payoff = m.cost / cur.monthlyUsd;
  const projPayoff = m.projected / cur.monthlyUsd;
  const isCurrentMonth = p.month === d.range.today.slice(0, 7);
  $('#plan-sub').textContent = t('{month} · you pay {price}/month for {plan}. The same usage bought as API credits would cost:', { month: fmtMonth(p.month), price: usd(cur.monthlyUsd), plan: cur.label });

  const verdict = payoff >= 1
    ? t('That is {r} what {plan} costs — the plan is paying for itself.', { r: ratio(payoff), plan: cur.label })
    : isCurrentMonth
      ? t('So far {p} of the {plan} price; on pace for {r} by month end.', { p: pct(payoff), plan: cur.label, r: ratio(projPayoff) })
      : t('So far {p} of the {plan} price.', { p: pct(payoff), plan: cur.label });

  const rows = [];
  rows.push([t('Month to date'), usd(m.cost)]);
  if (isCurrentMonth) rows.push([t('Projected for {month}', { month: parseDay(`${p.month}-01`).toLocaleDateString(locale(), { month: 'long' }) }), `${usd(m.projected)} · ${ratio(projPayoff)} ${cur.label}`]);
  for (const [k, plan] of Object.entries(p.plans)) {
    const day = p.runsOut[k];
    rows.push([t('{x} of credits ({plan} price)', { x: usd(plan.monthlyUsd), plan: plan.label }), day ? t('gone by {day}', { day: fmtDay(day) }) : t('not used up yet')]);
  }
  const pro = p.plans.pro;
  hero.replaceChildren(
    el('div', { class: 'big' }, usd(m.cost), el('small', {}, ` ${isCurrentMonth ? t('so far') : t('total')}`)),
    el('p', { class: 'verdict' }, verdict),
    el('dl', {}, rows.flatMap(([a, b]) => [el('dt', {}, a), el('dd', {}, b)])),
    el('p', { class: 'fine' },
      pro && cur.allowanceVsPro
        ? t('These lines are the plan prices spent as API credits. What each plan would really have let you do depends on its 5-hour limit — see the next section.')
        : ''),
  );
  renderBurnup(d);
  renderMonths(d);
  renderLimits(d);
}

function renderBurnup(d) {
  const p = d.plans;
  const box = $('#burnup');
  const pts = p.burnup;
  box.replaceChildren();
  if (!pts.length) return;
  const W = box.clientWidth || 600;
  const H = box.clientHeight || 240;
  const M = { l: 48, r: 64, t: 10, b: 24 };
  const iw = W - M.l - M.r;
  const ih = H - M.t - M.b;
  const dim = p.months.find((x) => x.month === p.month)?.daysInMonth || pts.length;
  const planVals = Object.values(p.plans).map((x) => x.monthlyUsd);
  const maxY = niceMax(Math.max(pts.at(-1).cumulative, ...planVals) * 1.05);
  const x = (i) => M.l + (dim <= 1 ? 0 : (i / (dim - 1)) * iw);
  const y = (v) => M.t + ih - (v / maxY) * ih;
  const s = svg('svg', { viewBox: `0 0 ${W} ${H}` });
  const grid = svg('g', { class: 'grid' });
  for (const v of ticks(maxY)) {
    grid.append(svg('line', { x1: M.l, x2: W - M.r, y1: y(v), y2: y(v) }), svg('text', { x: M.l - 8, y: y(v) + 4, 'text-anchor': 'end' }, usd(v)));
  }
  s.append(grid);
  // Plan prices as quiet reference lines, labelled at the right edge.
  for (const plan of Object.values(p.plans)) {
    s.append(svg('line', { class: 'ref', x1: M.l, x2: W - M.r, y1: y(plan.monthlyUsd), y2: y(plan.monthlyUsd) }));
    s.append(svg('text', { class: 'ref-label', x: W - M.r + 6, y: y(plan.monthlyUsd) + 4 }, `${plan.label} ${usd(plan.monthlyUsd)}`));
  }
  const color = cssVar('--series-1');
  const area = `M${x(0)},${y(0)} ` + pts.map((pt, i) => `L${x(i)},${y(pt.cumulative)}`).join(' ') + ` L${x(pts.length - 1)},${y(0)} Z`;
  s.append(svg('path', { d: area, fill: color, opacity: 0.1 }));
  s.append(svg('path', { d: 'M' + pts.map((pt, i) => `${x(i)},${y(pt.cumulative)}`).join(' L'), fill: 'none', stroke: color, 'stroke-width': 2, 'stroke-linejoin': 'round', 'stroke-linecap': 'round' }));
  const last = pts.length - 1;
  s.append(svg('circle', { cx: x(last), cy: y(pts[last].cumulative), r: 4.5, fill: color, stroke: cssVar('--surface-1'), 'stroke-width': 2 }));
  s.append(svg('line', { class: 'baseline', x1: M.l, x2: W - M.r, y1: y(0), y2: y(0) }));
  for (const i of [0, Math.floor((dim - 1) / 2), dim - 1]) {
    const day = `${p.month}-${String(i + 1).padStart(2, '0')}`;
    s.append(svg('text', { x: x(i), y: H - 6, 'text-anchor': i === 0 ? 'start' : i === dim - 1 ? 'end' : 'middle' }, fmtDay(day)));
  }
  // Crosshair + tooltip that snaps to the nearest day.
  const cross = svg('line', { class: 'crosshair', y1: M.t, y2: M.t + ih, visibility: 'hidden' });
  s.append(cross);
  const hit = svg('rect', { class: 'hit', x: M.l, y: M.t, width: iw, height: ih });
  hit.addEventListener('pointermove', (e) => {
    const r = s.getBoundingClientRect();
    const px = ((e.clientX - r.left) / r.width) * W;
    const i = Math.max(0, Math.min(last, Math.round(((px - M.l) / iw) * (dim - 1))));
    cross.setAttribute('x1', x(i)); cross.setAttribute('x2', x(i)); cross.setAttribute('visibility', 'visible');
    const pt = pts[i];
    showTip(e, fmtDay(pt.day, { weekday: 'short', month: 'short', day: 'numeric' }), [
      { label: t('Month to date'), value: usd(pt.cumulative), color },
      { label: t('That day'), value: usd(pt.cost) },
    ]);
  });
  hit.addEventListener('pointerleave', () => { cross.setAttribute('visibility', 'hidden'); hideTip(); });
  s.append(hit);
  box.append(s);
  $('#burnup-legend').replaceChildren(
    el('span', { class: 'key' }, el('span', { class: 'line', style: `background:${color}` }), t('API-equivalent cost, cumulative')),
    el('span', { class: 'key' }, el('span', { class: 'line', style: `background:${cssVar('--ref')};opacity:.55` }), t('Plan prices')),
  );
}

const HOUR_MS = 3600 * 1000;
const fmtWhen = (ms) => new Date(ms).toLocaleString(locale(), { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
const fmtHours = (h) => (h < 1 ? `${Math.round(h * 60)} min` : `${h >= 10 ? Math.round(h) : h.toFixed(1)} h`);

function renderLimits(d) {
  const L = d.plans.limits;
  const card = $('.card.limits');
  if (!L || !L.hours) { card.hidden = true; return; }
  card.hidden = false;
  const c = L.calibration || {};
  const colorOf = { ultra: cssVar('--series-1'), max: cssVar('--series-2'), pro: cssVar('--series-3') };
  const drawn = L.plans.filter((p) => colorOf[p.key]);
  $('#limits-sub').textContent = t("Your real usage replayed against each plan. When a 5-hour window reaches the plan's limit, work stops until the window resets.");

  $('#limits-list').replaceChildren(...[...L.plans].reverse().map((p) => {
    let detail;
    if (p.fiveHourUsd === 0) detail = t('{note} — it would not have run at all.', { note: t(p.note || 'No access') });
    else if (p.fiveHourUsd == null) detail = t('{note}: all {x} of your work.', { note: t(p.note || 'No limit'), x: usd(L.total) });
    else if (!p.stops.length) detail = t('Never stopped. Limit ≈ {x} of API use per 5 hours.', { x: usd(p.fiveHourUsd) });
    else detail = t(p.stops.length === 1 ? 'Stopped {n} time, {h} waiting; first on {when}. Limit ≈ {x} per 5 hours.' : 'Stopped {n} times, {h} waiting; first on {when}. Limit ≈ {x} per 5 hours.', { n: p.stops.length, h: fmtHours(p.hoursBlocked), when: fmtWhen(p.firstStop), x: usd(p.fiveHourUsd) });
    return el('div', { class: 'limit-row' },
      el('span', { class: `dot${colorOf[p.key] ? '' : ' none'}`, style: colorOf[p.key] ? `background:${colorOf[p.key]}` : null, 'aria-hidden': 'true' }),
      el('b', {}, p.label),
      el('span', { class: 'share' }, t('{p} done', { p: p.share ? pct(p.share) : '0%' })),
      el('p', {}, detail));
  }));

  // Chart: cumulative work done per plan, hourly.
  const box = $('#limits-chart');
  box.replaceChildren();
  const W = box.clientWidth || 600;
  const H = box.clientHeight || 240;
  const M = { l: 48, r: 64, t: 10, b: 24 };
  const iw = W - M.l - M.r;
  const ih = H - M.t - M.b;
  const [yy, mm] = d.plans.month.split('-').map(Number);
  const monthHours = (new Date(yy, mm, 1) - new Date(yy, mm - 1, 1)) / HOUR_MS;
  const maxY = niceMax(L.total * 1.05 || 1);
  const x = (i) => M.l + (i / monthHours) * iw;
  const y = (v) => M.t + ih - (v / maxY) * ih;
  const s = svg('svg', { viewBox: `0 0 ${W} ${H}` });
  const grid = svg('g', { class: 'grid' });
  for (const v of ticks(maxY)) grid.append(svg('line', { x1: M.l, x2: W - M.r, y1: y(v), y2: y(v) }), svg('text', { x: M.l - 8, y: y(v) + 4, 'text-anchor': 'end' }, usd(v)));
  s.append(grid);
  const line = (vals) => 'M' + vals.map((v, i) => `${x(i + 1)},${y(v)}`).join(' L');
  for (const p of [...drawn].reverse()) {
    const col = colorOf[p.key];
    s.append(svg('path', { d: line(p.cumulative), fill: 'none', stroke: col, 'stroke-width': 2, 'stroke-linejoin': 'round', 'stroke-linecap': 'round' }));
    const lastV = p.cumulative.at(-1);
    s.append(svg('circle', { cx: x(p.cumulative.length), cy: y(lastV), r: 4, fill: col, stroke: cssVar('--surface-1'), 'stroke-width': 2 }));
  }
  // Direct labels at the line ends, nudged apart so they never overlap.
  const labels = drawn.map((p) => ({ p, y: y(p.cumulative.at(-1)) })).sort((a, b) => a.y - b.y);
  for (let i = 1; i < labels.length; i++) if (labels[i].y - labels[i - 1].y < 14) labels[i].y = labels[i - 1].y + 14;
  const lx = x(L.hours) + 10;
  for (const { p, y: ly } of labels) s.append(svg('text', { class: 'ref-label', x: Math.min(lx, W - M.r + 6), y: ly + 4 }, `${p.label} ${usd(p.cumulative.at(-1))}`));
  s.append(svg('line', { class: 'baseline', x1: M.l, x2: W - M.r, y1: y(0), y2: y(0) }));
  const dim = monthHours / 24;
  for (const i of [0, Math.floor((dim - 1) / 2), dim - 1]) {
    s.append(svg('text', { x: x(i * 24), y: H - 6, 'text-anchor': i === 0 ? 'start' : i === dim - 1 ? 'end' : 'middle' }, fmtDay(`${d.plans.month}-${String(i + 1).padStart(2, '0')}`)));
  }
  const cross = svg('line', { class: 'crosshair', y1: M.t, y2: M.t + ih, visibility: 'hidden' });
  s.append(cross);
  const hit = svg('rect', { class: 'hit', x: M.l, y: M.t, width: iw, height: ih });
  const blockedAt = (p, t) => p.stops.find((st) => t >= st.at && t < st.until);
  hit.addEventListener('pointermove', (e) => {
    const r = s.getBoundingClientRect();
    const px = ((e.clientX - r.left) / r.width) * W;
    const i = Math.max(0, Math.min(L.hours - 1, Math.floor(((px - M.l) / iw) * monthHours)));
    cross.setAttribute('x1', x(i + 1)); cross.setAttribute('x2', x(i + 1)); cross.setAttribute('visibility', 'visible');
    const at = L.monthStart + (i + 0.5) * HOUR_MS;
    showTip(e, fmtWhen(L.monthStart + i * HOUR_MS), drawn.map((p) => ({
      label: blockedAt(p, at) ? t('{plan} · stopped', { plan: p.label }) : p.label,
      value: usd(p.cumulative[i]),
      color: colorOf[p.key],
    })));
  });
  hit.addEventListener('pointerleave', () => { cross.setAttribute('visibility', 'hidden'); hideTip(); });
  s.append(hit);
  box.append(s);

  // Lanes: when each limited plan was blocked.
  const pctX = (t) => ((t - L.monthStart) / HOUR_MS / monthHours) * 100;
  const now = L.monthStart + L.hours * HOUR_MS;
  $('#limits-stops').replaceChildren(...drawn.filter((p) => p.fiveHourUsd != null).map((p) =>
    el('div', { class: 'lane' },
      el('span', {}, p.label),
      el('div', { class: 'track' }, ...p.stops.map((st) => {
        const end = Math.min(st.until, now);
        const band = el('div', { class: 'band', tabindex: 0, style: `left:${pctX(st.at)}%;width:${pctX(end) - pctX(st.at)}%;background:${colorOf[p.key]}` });
        const tipFn = (e) => showTip(e, t('{plan} stopped', { plan: p.label }), [
          { label: t('From'), value: fmtWhen(st.at) },
          { label: t('Until'), value: fmtWhen(st.until) },
          { label: t('Waiting'), value: fmtHours((end - st.at) / HOUR_MS) },
        ]);
        band.addEventListener('pointermove', tipFn);
        band.addEventListener('pointerleave', hideTip);
        band.addEventListener('focus', (e) => { const b = e.target.getBoundingClientRect(); tipFn({ clientX: b.right, clientY: b.top }); });
        band.addEventListener('blur', hideTip);
        return band;
      })),
      el('span', {}, t(p.stops.length === 1 ? '{n} stop' : '{n} stops', { n: p.stops.length })))));
  $('#limits-legend').replaceChildren(
    ...drawn.map((p) => el('span', { class: 'key' }, el('span', { class: 'line', style: `background:${colorOf[p.key]}` }), p.label)),
    el('span', { class: 'key' }, t('Bars below: time each plan would have been blocked')),
  );
  $('#limits-fine').textContent = [c.evidence, c.scaling, c.caveat].filter(Boolean).map((x) => t(x)).join(' ');
}

// ---------- plan usage bars ----------
/** Claude Code is missing or signed out: says so, and what to do. */
function renderSetup(s) {
  const box = $('#usage-setup');
  box.hidden = !s;
  if (!s) return box.replaceChildren();
  if (s.need === 'signin') {
    return box.replaceChildren(
      el('b', {}, t('Claude Code is not signed in')),
      el('p', {}, t('Sign in once in the terminal, with your plan, to see the exact percentages.'), ' ', el('code', {}, 'claude auth login')));
  }
  box.replaceChildren(
    el('b', {}, s.used ? t('Claude Code for the terminal is missing') : t('Claude Code was not found')),
    el('p', {}, s.used
      ? t('Your spending already shows. The exact plan percentages need the terminal version too; until then they are an estimate.')
      : t('This page measures its use. If you do not use it, you can turn it off in the settings of MonitorX.')),
    el('p', {}, el('a', { href: 'https://code.claude.com/docs/en/setup', target: '_blank', rel: 'noreferrer' }, t('How to install it'))));
}

function renderUsage(d) {
  const U = d.usage;
  const card = $('.card.usage');
  if (!U || (!U.rows.length && !U.setup)) { card.hidden = true; return; }
  card.hidden = false;
  renderSetup(U.setup);
  const live = U.rows.some((r) => r.source === 'live');
  $('#usage-plan').textContent = d.plans?.plans?.[U.plan]?.label || '';
  $('#usage-source').textContent = live ? t('From Claude Code') : t('Estimated');
  $('#usage-source').className = `badge${live ? ' good' : ''}`;
  $('#usage-sub').textContent = U.readAt
    ? t('Last reading from Claude Code: {ago}.', { ago: ago(new Date(U.readAt).toISOString()) })
    : t('No reading from Claude Code yet.');
  const label = { five_hour: t('Current session'), seven_day: t('Weekly · all models') };
  $('#usage-rows').replaceChildren(...U.rows.map((r) => {
    const used = Math.max(0, Math.min(100, r.percent));
    let resets;
    if (r.startsOnNextMessage) resets = t('Starts with your next message');
    else if (r.key === 'five_hour') resets = t('Resets at {at}', { at: fmtClock(r.resetsAt) });
    else resets = t('Resets {at}', { at: fmtWhen(r.resetsAt) });
    const level = used >= 90 ? ' critical' : used >= 75 ? ' serious' : used >= 50 ? ' warning' : '';
    const bar = el('div', { class: `usage-bar${level}`, role: 'meter', 'aria-label': label[r.key], 'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-valuenow': Math.round(used) },
      el('span', { style: `width:${used}%` }));
    const tk = r.tokens;
    const tipRows = () => [
      { label: t('Used'), value: `${Math.round(used)}%` },
      { label: t('Left'), value: `${Math.round(100 - used)}%` },
      ...(tk ? [
        { label: t('Tokens used'), value: compact(tk.used) },
        { label: `· ${t('Cache reads')}`, value: compact(tk.cacheRead) },
        { label: `· ${t('Cache writes')}`, value: compact(tk.cacheWrite) },
        { label: `· ${t('Output')}`, value: compact(tk.output) },
        { label: `· ${t('Input')}`, value: compact(tk.input) },
        ...(tk.left != null ? [{ label: t('Tokens left (estimate)'), value: `≈${compact(tk.left)}` }] : []),
      ] : []),
      { label: t('Source'), value: r.source === 'live' ? t('Claude Code reading') : t('Estimate from your use') },
    ];
    bar.addEventListener('pointermove', (e) => showTip(e, label[r.key], tipRows()));
    bar.addEventListener('pointerleave', hideTip);
    return el('div', { class: 'usage-row' },
      el('div', { class: 'usage-label' }, el('b', {}, label[r.key]), el('span', {}, resets)),
      bar,
      el('div', { class: 'usage-num' },
        el('b', {}, t('{p}% used', { p: r.source === 'live' ? Math.round(used) : `≈${Math.round(used)}` })),
        el('span', {}, t('{p}% left', { p: Math.round(100 - used) })),
        tk ? el('span', { class: 'usage-tokens' }, tk.left != null
          ? t('{u} tokens used · ≈{l} left', { u: compact(tk.used), l: compact(tk.left) })
          : t('{u} tokens used', { u: compact(tk.used) })) : null));
  }));
  const tokensNote = t('Tokens count everything this Mac sent and received in that window: input, output, cache writes and cache reads (most of it is cheap cache reads; the tooltip breaks it down). Tokens left is an estimate from the share used, shown only with a real reading, because the limit is weighted by cost, not by tokens.');
  $('#usage-fine').textContent = tokensNote + ' ' + (live
    ? (U.stale ? t('The last reading is more than 30 minutes old; the bars show it as it was.') + ' ' : '') + t('Readings come from Claude Code on this Mac, every 5 minutes while this page is open.')
    : t('Estimated from this Mac\'s use against the ceilings in the cards below. For the exact figures, install Claude Code for the terminal and sign in to your plan once with: claude auth login. Use on claude.ai or another device is not counted here.'));
}

// ---------- current 5-hour window ----------
const MIN_MS = 60 * 1000;
const fmtClock = (ms) => new Date(ms).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });
const fmtSpan = (ms) => {
  const m = Math.max(0, Math.round(ms / MIN_MS));
  if (m >= 24 * 60) return t('{d} d {h} h', { d: Math.floor(m / 1440), h: Math.floor((m % 1440) / 60) });
  return m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, '0')} min`;
};
const fmtDate = (ms) => new Date(ms).toLocaleDateString(locale(), { weekday: 'short', day: 'numeric', month: 'short' });
const isWeekly = (W) => W?.kind === 'weekly';
// Times inside a 5-hour window read as clock times; inside a week they need the day too.
const fmtAt = (W, ms) => (isWeekly(W) ? fmtWhen(ms) : fmtClock(ms));
const fmtWindow = (w, W) => (isWeekly(W)
  ? `${fmtDate(w.start)} – ${fmtDate(w.end)}`
  : `${fmtDate(w.start)}, ${fmtClock(w.start)}–${fmtClock(w.end)}`);
const modeWindows = (d) => (state.windowMode === 'weekly' ? d.weeklyWindows : d.windows);

function windowSub(W) {
  const w = W.current;
  if (isWeekly(W)) {
    if (!w) return t('No use this week yet. The week resets at a fixed time each week.');
    let s = t('Week began {a} · resets {b} (in {left}).', { a: fmtWhen(w.start), b: fmtWhen(w.end), left: fmtSpan(w.end - Date.now()) });
    if (W.reading) s += ' ' + t('Claude Code: {p}% used at {at}.', { p: Math.round(W.reading.percent), at: fmtWhen(W.reading.at) });
    return s;
  }
  if (!w) {
    const last = W.recent[0];
    return last
      ? t('No window open. The last one ran {when}; the next opens with your next message.', { when: fmtWindow(last, W) })
      : t('No window open. The next opens with your next message.');
  }
  const now = Date.now();
  const left = w.end - now;
  let s = left > 0
    ? t('Opened {a} · resets {b} (in {left}).', { a: fmtClock(w.start), b: fmtClock(w.end), left: fmtSpan(left) })
    : t('Opened {a} · resets {b}.', { a: fmtClock(w.start), b: fmtClock(w.end) });
  if (W.weekly) s += ' ' + t('Weekly limit: {p}% used, resets {when}.', { p: Math.round(W.weekly.percent), when: fmtWhen(W.weekly.resetsAt) });
  return s;
}

function renderWindow(d) {
  const W = modeWindows(d);
  for (const b of document.querySelectorAll('#window-mode button')) b.setAttribute('aria-pressed', String(b.dataset.mode === state.windowMode));
  const weekly = isWeekly(W);
  const at = (ms) => fmtAt(W, ms);
  const card = $('.card.window');
  if (!W || !W.recent.length) { card.hidden = true; return; }
  card.hidden = false;
  const w = W.current || W.recent[0];
  const colorOf = { ultra: cssVar('--series-1'), max: cssVar('--series-2'), pro: cssVar('--series-3') };
  const yours = W.currentPlan;

  $('#window-title').textContent = weekly
    ? (W.current ? t('This week') : t('Last week'))
    : (W.current ? t('This 5-hour window') : t('Last 5-hour window'));
  $('#window-chart-title').textContent = weekly
    ? t('Use this week against each plan\'s weekly ceiling, at API prices')
    : t('Use in this window against each plan\'s ceiling, at API prices');
  $('#window-sub').textContent = windowSub(W);
  $('#window-source').textContent = W.capSource === 'live' ? t('Ceiling measured live') : t('Ceiling estimated');
  $('#window-source').className = `badge${W.capSource === 'live' ? ' good' : ''}`;

  // Plan rows, most generous first, each with a meter to its ceiling.
  $('#window-plans').replaceChildren(...[...w.plans].reverse().map((p) => {
    const mine = p.key === yours ? ` ${t('(yours)')}` : '';
    let share;
    let detail;
    let fill = 0;
    if (p.cap === 0) {
      share = '—';
      detail = t('{note}: it would not run at all.', { note: t(p.note || 'No access') });
    } else if (p.cap == null) {
      share = t('No limit');
      detail = t('{note}. {x} used so far, keep going.', { note: t(p.note || 'No 5-hour limit'), x: usd(w.cost) });
      fill = 1;
    } else if (p.hitAt != null) {
      share = t('Ran out');
      fill = 1;
      const waiting = w.active
        ? t('you would be waiting {span} more', { span: fmtSpan(w.end - Math.max(Date.now(), p.hitAt)) })
        : t('{span} blocked', { span: fmtSpan(p.waitMs) });
      detail = t('Ceiling ≈ {cap} hit at {at}; {waiting}, until {end}.', { cap: usd(p.cap), at: at(p.hitAt), waiting, end: at(w.end) });
    } else {
      share = pct(p.share);
      fill = p.share;
      detail = t('{used} of ≈ {cap}: {left} left before {end}.', { used: usd(w.cost), cap: usd(p.cap), left: usd(p.cap - w.cost), end: at(w.end) });
      if (w.active) {
        // Straight-line pace since the window opened.
        const rate = w.cost / Math.max(1, Date.now() - w.start);
        const reach = Date.now() + (p.cap - w.cost) / rate;
        if (rate > 0 && reach < w.end) detail += ' ' + t('At this pace you reach it around {at}.', { at: at(reach) });
      }
    }
    const col = colorOf[p.key];
    return el('div', { class: 'limit-row' },
      el('span', { class: `dot${col ? '' : ' none'}`, style: col ? `background:${col}` : null, 'aria-hidden': 'true' }),
      el('b', {}, p.label + mine),
      el('span', { class: 'share' }, share),
      el('div', { class: 'meter', role: 'meter', 'aria-label': t(weekly ? '{plan} share of its weekly ceiling' : '{plan} share of its 5-hour ceiling', { plan: p.label }), 'aria-valuemin': 0, 'aria-valuemax': 100, 'aria-valuenow': Math.round(Math.min(fill, 1) * 100) },
        el('span', { style: `width:${Math.min(fill, 1) * 100}%;background:${col || 'transparent'}` })),
      el('p', {}, detail));
  }));

  renderWindowChart(W, w, colorOf);

  const a = w.activity;
  const tk = w.tokens;
  const topConnectors = Object.entries(a.connectors).sort((x, y) => y[1] - x[1]).slice(0, 3).map(([k, n]) => `${k} ${n}`).join(' · ');
  const sideSessions = a.sessionsStarted ? ` · ${t(a.sessionsStarted === 1 ? '{n} side session' : '{n} side sessions', { n: a.sessionsStarted })}` : '';
  $('#window-stats').replaceChildren(
    tile(t('API-equivalent use'), usd(w.cost), `${t('{n} responses', { n: num(w.messages) })} · ${t(w.sessions === 1 ? '{n} conversation' : '{n} conversations', { n: w.sessions })}`),
    tile(t('Tokens burned'), compact(tk.total), t('{o} out · {i} fresh in · {c} cached', { o: compact(tk.output), i: compact(tk.input + tk.cacheWrite), c: compact(tk.cacheRead) })),
    tile(t('Subagents launched'), String(a.agents), t('{n} responses by subagents', { n: num(w.subagentMessages) }) + sideSessions),
    tile(t('Commits'), String(a.commits), t(a.pushes === 1 ? '{n} push' : '{n} pushes', { n: a.pushes })),
    tile(t('Pull requests opened'), String(a.prs), 'gh pr create'),
    tile(t('Files written'), String(a.files), t('Distinct files created or edited')),
    tile(t('Outputs sent'), String(a.outputs), t('Files sent to you and artifacts')),
    tile(t('Connector calls'), String(a.connectorCalls), topConnectors || t('No MCP connectors used')),
    tile(t('Tool calls'), num(a.toolCalls), t('{n} web searches or fetches', { n: a.webCalls })),
  );

  // Recent windows table.
  const maxKey = W.caps.max != null ? 'max' : yours;
  const head = [t(weekly ? 'Week' : 'Window'), t('Use'), t('Tokens'), t('% of {plan}', { plan: w.plans.find((p) => p.key === maxKey)?.label || maxKey }), t('Pro ran out'), t('Subagents'), t('Commits'), t('Pushes'), 'PRs', t('Files'), t('Connector calls')];
  const cell = (v) => el('td', { class: 'num' }, String(v));
  $('#window-table').replaceChildren(
    el('thead', {}, el('tr', {}, ...head.map((h, i) => el('th', { class: i ? 'num' : null }, h)))),
    el('tbody', {}, ...W.recent.map((r) => {
      const mx = r.plans.find((p) => p.key === maxKey);
      const pro = r.plans.find((p) => p.key === 'pro');
      return el('tr', {},
        el('td', {}, fmtWindow(r, W) + (r.active ? ` · ${t('now')}` : '')),
        cell(usd(r.cost)), cell(compact(r.tokens.total)),
        cell(mx?.share != null ? pct(mx.share) : '—'),
        cell(pro?.hitAt != null ? at(pro.hitAt) : t('never')),
        cell(r.activity.agents), cell(r.activity.commits), cell(r.activity.pushes), cell(r.activity.prs), cell(r.activity.files), cell(r.activity.connectorCalls));
    })),
  );

  if (weekly) {
    const wc = d.plans.limits?.weekly?.calibration || {};
    $('#window-fine').textContent = W.capSource === 'live'
      ? t('Weekly ceilings measured from Claude Code: {p}% of your {plan} week used at {at}. Other plans scale from it (Pro 1×, Max 5×, Ultra 10×).', { p: Math.round(W.reading.percent), plan: yours, at: fmtWhen(W.reading.at) })
      : [t('Weekly ceilings estimated.'), wc.evidence && t(wc.evidence), wc.scaling && t(wc.scaling), wc.anchor && t(wc.anchor)].filter(Boolean).join(' ');
    return;
  }
  const c = d.plans.limits?.calibration || {};
  const windowsNote = t('Windows start at your first message, rounded down to 10 minutes; use elsewhere (claude.ai, another device) is not seen here.');
  $('#window-fine').textContent = W.capSource === 'live'
    ? `${t('Ceilings measured from Claude Code: {p}% of your {plan} window used at {at}. Other plans scale from it (Pro 1×, Max 5×; Ultra has no 5-hour limit).', { p: Math.round(W.reading.percent), plan: yours, at: fmtClock(W.reading.at) })} ${windowsNote}`
    : [t('Ceilings estimated.'), c.evidence && t(c.evidence), c.live && t(c.live), windowsNote].filter(Boolean).join(' ');
}

function renderWindowChart(W, w, colorOf) {
  const box = $('#window-chart');
  box.replaceChildren();
  const Wd = box.clientWidth || 600;
  const H = box.clientHeight || 240;
  const M = { l: 48, r: 132, t: 10, b: 24 };
  const iw = Wd - M.l - M.r;
  const ih = H - M.t - M.b;
  const weekly = isWeekly(W);
  const span = (w.end - w.start) / MIN_MS; // minutes
  const now = Date.now();
  const nowMin = Math.min(span, (now - w.start) / MIN_MS);
  const elapsed = w.active ? Math.max(1, nowMin) : (w.lastAt - w.start) / MIN_MS || 1;
  const pace = w.active ? (w.cost / elapsed) * span : null;
  const ceilings = w.plans.filter((p) => p.cap > 0 && colorOf[p.key]);
  const maxY = niceMax(Math.max(w.cost, pace || 0, ...ceilings.map((p) => p.cap)) * 1.08 || 1);
  const x = (m) => M.l + (m / span) * iw;
  const y = (v) => M.t + ih - (v / maxY) * ih;
  const s = svg('svg', { viewBox: `0 0 ${Wd} ${H}` });
  const grid = svg('g', { class: 'grid' });
  for (const v of ticks(maxY)) grid.append(svg('line', { x1: M.l, x2: Wd - M.r, y1: y(v), y2: y(v) }), svg('text', { x: M.l - 8, y: y(v) + 4, 'text-anchor': 'end' }, usd(v)));
  s.append(grid);
  const step = weekly ? 24 * 60 : 60;
  const nTicks = Math.round(span / step);
  for (let i = 0; i <= nTicks; i++) {
    const tick = w.start + i * step * MIN_MS;
    const label = weekly ? new Date(tick).toLocaleDateString(locale(), { weekday: 'short' }) : fmtClock(tick);
    s.append(svg('text', { x: x(i * step), y: H - 6, 'text-anchor': i === 0 ? 'start' : i === nTicks ? 'end' : 'middle' }, label));
  }

  // Each plan's ceiling, labelled directly at the right edge.
  const labels = [];
  for (const p of ceilings) {
    const col = colorOf[p.key];
    s.append(svg('line', { x1: M.l, x2: Wd - M.r, y1: y(p.cap), y2: y(p.cap), stroke: col, 'stroke-width': 1.5, 'stroke-dasharray': '5 4' }));
    labels.push({ y: y(p.cap), text: t('{plan} ceiling {x}', { plan: p.label, x: usd(p.cap) }) });
  }
  // Use so far, and the pace to the end of the window.
  const pts = [[0, 0], ...w.series];
  const line = 'M' + pts.map(([m, v]) => `${x(m)},${y(v)}`).join(' L') + (w.active ? ` L${x(nowMin)},${y(w.cost)}` : '');
  const blue = colorOf.ultra;
  if (pace != null && nowMin < span) {
    s.append(svg('line', { x1: x(nowMin), y1: y(w.cost), x2: x(span), y2: y(pace), stroke: blue, 'stroke-width': 1.5, 'stroke-dasharray': '2 4', opacity: 0.7 }));
    labels.push({ y: y(pace), text: t('At this pace {x}', { x: usd(pace) }) });
  }
  s.append(svg('path', { d: line, fill: 'none', stroke: blue, 'stroke-width': 2, 'stroke-linejoin': 'round', 'stroke-linecap': 'round' }));
  const endX = w.active ? x(nowMin) : x(pts.at(-1)[0]);
  s.append(svg('circle', { cx: endX, cy: y(w.cost), r: 4, fill: blue, stroke: cssVar('--surface-1'), 'stroke-width': 2 }));
  labels.push({ y: y(w.cost), text: t('Used {x}', { x: usd(w.cost) }), at: endX });
  // Where each plan ran out.
  for (const p of ceilings) {
    if (p.hitAt == null) continue;
    s.append(svg('circle', { cx: x((p.hitAt - w.start) / MIN_MS), cy: y(p.cap), r: 4.5, fill: colorOf[p.key], stroke: cssVar('--surface-1'), 'stroke-width': 2 }));
  }
  if (w.active) s.append(svg('line', { class: 'crosshair', x1: endX, x2: endX, y1: M.t, y2: M.t + ih, opacity: 0.5 }));
  s.append(svg('line', { class: 'baseline', x1: M.l, x2: Wd - M.r, y1: y(0), y2: y(0) }));
  labels.sort((a, b) => a.y - b.y);
  for (let i = 1; i < labels.length; i++) if (labels[i].y - labels[i - 1].y < 14) labels[i].y = labels[i - 1].y + 14;
  for (const l of labels) s.append(svg('text', { class: 'ref-label', x: Wd - M.r + 8, y: l.y + 4 }, l.text));

  // Crosshair tooltip: use at that minute against each ceiling.
  const cross = svg('line', { class: 'crosshair', y1: M.t, y2: M.t + ih, visibility: 'hidden' });
  s.append(cross);
  const hit = svg('rect', { class: 'hit', x: M.l, y: M.t, width: iw, height: ih });
  const usedAt = (m) => { let v = 0; for (const [mm, c] of w.series) { if (mm > m) break; v = c; } return v; };
  hit.addEventListener('pointermove', (e) => {
    const r = s.getBoundingClientRect();
    const px = ((e.clientX - r.left) / r.width) * Wd;
    const m = Math.max(0, Math.min(span, Math.round(((px - M.l) / iw) * span)));
    cross.setAttribute('x1', x(m)); cross.setAttribute('x2', x(m)); cross.setAttribute('visibility', 'visible');
    const future = w.active && m > nowMin;
    const v = future ? null : usedAt(m);
    showTip(e, fmtAt(W, w.start + m * MIN_MS) + (future ? ` · ${t('ahead')}` : ''), future
      ? [{ label: t('At this pace'), value: usd(w.cost + ((pace - w.cost) * (m - nowMin)) / Math.max(1, span - nowMin)), color: blue }]
      : [{ label: t('Used'), value: usd(v), color: blue }, ...ceilings.map((p) => ({ label: t('{plan} ceiling', { plan: p.label }), value: v >= p.cap ? t('reached') : pct(v / p.cap), color: colorOf[p.key] }))]);
  });
  hit.addEventListener('pointerleave', () => { cross.setAttribute('visibility', 'hidden'); hideTip(); });
  s.append(hit);
  box.append(s);
}

// Keep the countdown current between updates.
setInterval(() => {
  const W = state.data && modeWindows(state.data);
  if (W) $('#window-sub').textContent = windowSub(W);
  if (state.data?.usage) renderUsage(state.data);
}, 15000);

function renderMonths(d) {
  const p = d.plans;
  const cur = p.plans[p.current];
  const max = Math.max(...p.months.map((m) => m.cost), cur.monthlyUsd);
  $('#months').replaceChildren(el('div', { class: 'bars' }, p.months.map((m) => {
    const row = el('div', { class: 'bar-row', tabindex: 0 },
      el('span', { class: 'name' }, fmtMonth(m.month)),
      el('div', { class: 'track' }, el('div', { class: 'fill', style: `width:${(m.cost / max) * 100}%` })),
      el('span', { class: 'val' }, `${usd(m.cost)}`, el('small', {}, `${ratio(m.payoff[p.current])} ${cur.label}${m.partial ? ` · ${t('{a} of {b} days', { a: m.trackedDays, b: m.daysInMonth })}` : ''}`)),
    );
    const tipFn = (e) => showTip(e, fmtMonth(m.month), [
      { label: t('API-equivalent'), value: usd(m.cost) },
      ...Object.entries(p.plans).map(([k, pl]) => ({ label: t('vs {plan} {x}', { plan: pl.label, x: usd(pl.monthlyUsd) }), value: ratio(m.payoff[k]) })),
      ...(m.partial ? [{ label: t('Projected full month'), value: usd(m.projected) }] : []),
    ]);
    row.addEventListener('pointermove', tipFn);
    row.addEventListener('focus', (e) => tipFn({ clientX: e.target.getBoundingClientRect().right, clientY: e.target.getBoundingClientRect().top }));
    row.addEventListener('pointerleave', hideTip);
    row.addEventListener('blur', hideTip);
    return row;
  })));
}

function bucketize(daily, grain) {
  const key = (day) => {
    if (grain === 'month') return day.slice(0, 7);
    if (grain === 'week') { const d = parseDay(day); d.setDate(d.getDate() - ((d.getDay() + 6) % 7)); return isoDay(d); }
    return day;
  };
  const map = new Map();
  for (const row of daily) {
    const k = key(row.day);
    if (!map.has(k)) map.set(k, { key: k, cost: 0, tokens: 0, byModel: {} });
    const b = map.get(k);
    b.cost += row.cost;
    b.tokens += row.tokens;
    for (const [m, c] of Object.entries(row.byModel)) { const mk = modelKey(m); b.byModel[mk] = (b.byModel[mk] || 0) + c; }
  }
  return [...map.values()];
}
const bucketLabel = (k, grain, long) => {
  if (grain === 'month') return parseDay(`${k}-01`).toLocaleDateString(locale(), { month: long ? 'long' : 'short', year: long ? 'numeric' : undefined });
  if (grain === 'week') return long ? t('Week of {day}', { day: fmtDay(k) }) : fmtDay(k);
  return fmtDay(k, long ? { weekday: 'short', month: 'short', day: 'numeric' } : { month: 'short', day: 'numeric' });
};

function renderTrend(d) {
  const box = $('#trend');
  box.replaceChildren();
  const buckets = bucketize(d.daily, state.grain);
  const models = [...MODEL_ORDER, OTHER].filter((m) => buckets.some((b) => b.byModel[m] > 0));
  if (!buckets.some((b) => b.cost > 0)) { box.append(el('p', { class: 'empty' }, t('No usage in this range.'))); }
  else {
    const W = box.clientWidth || 800;
    const H = box.clientHeight || 280;
    const M = { l: 52, r: 12, t: 10, b: 26 };
    const iw = W - M.l - M.r;
    const ih = H - M.t - M.b;
    const maxY = niceMax(Math.max(...buckets.map((b) => b.cost)) * 1.08);
    const band = iw / buckets.length;
    const bw = Math.max(2, Math.min(24, band * 0.7));
    const y = (v) => M.t + ih - (v / maxY) * ih;
    const s = svg('svg', { viewBox: `0 0 ${W} ${H}` });
    const grid = svg('g', { class: 'grid' });
    for (const v of ticks(maxY)) grid.append(svg('line', { x1: M.l, x2: W - M.r, y1: y(v), y2: y(v) }), svg('text', { x: M.l - 8, y: y(v) + 4, 'text-anchor': 'end' }, usd(v)));
    s.append(grid);
    const surface = cssVar('--surface-1');
    const labelEvery = Math.ceil(buckets.length / Math.max(1, Math.floor(iw / 64)));
    buckets.forEach((b, i) => {
      const cx = M.l + band * i + band / 2;
      const g = svg('g', { class: 'col' });
      let acc = 0;
      const segs = models.filter((m) => b.byModel[m] > 0);
      segs.forEach((m, j) => {
        const v = b.byModel[m];
        const y0 = y(acc);
        const y1 = y(acc + v);
        const top = j === segs.length - 1;
        const h = Math.max(0, y0 - y1 - (j > 0 ? 2 : 0)); // 2px surface gap between stacked segments
        if (h <= 0) { acc += v; return; }
        g.append(svg('path', { d: roundedTop(cx - bw / 2, y1, bw, h, top ? Math.min(4, h, bw / 2) : 0), fill: modelColor(m) }));
        acc += v;
      });
      s.append(g);
      if (i % labelEvery === 0) s.append(svg('text', { x: cx, y: H - 8, 'text-anchor': 'middle' }, bucketLabel(b.key, state.grain)));
      const hit = svg('rect', { class: 'hit', x: M.l + band * i, y: M.t, width: band, height: ih, tabindex: 0 });
      const tipFn = (e) => showTip(e, bucketLabel(b.key, state.grain, true), [
        { label: t('Total'), value: usd(b.cost) },
        ...models.map((m) => ({ label: modelLabel(m), value: usd(b.byModel[m] || 0), color: modelColor(m) })),
        { label: t('Tokens'), value: compact(b.tokens) },
      ]);
      hit.addEventListener('pointermove', (e) => { g.classList.add('hover'); tipFn(e); });
      hit.addEventListener('pointerleave', () => { g.classList.remove('hover'); hideTip(); });
      hit.addEventListener('focus', () => { const r = hit.getBoundingClientRect(); g.classList.add('hover'); tipFn({ clientX: r.right, clientY: r.top }); });
      hit.addEventListener('blur', () => { g.classList.remove('hover'); hideTip(); });
      s.append(hit);
    });
    s.append(svg('line', { class: 'baseline', x1: M.l, x2: W - M.r, y1: y(0), y2: y(0) }));
    void surface;
    box.append(s);
  }
  $('#trend-legend').replaceChildren(...(models.length > 1 ? models : []).map((m) =>
    el('span', { class: 'key' }, el('span', { class: 'swatch', style: `background:${modelColor(m)}` }), modelLabel(m))));
  if (models.length === 1) $('#trend-legend').replaceChildren(el('span', {}, t('All {model}', { model: modelLabel(models[0]) })));

  const tv = $('#trend-table');
  tv.hidden = !tables.trend;
  $('[data-table-toggle="trend"]').setAttribute('aria-pressed', String(tables.trend));
  if (tables.trend) {
    tv.replaceChildren(el('div', { class: 'table-scroll' }, el('table', { class: 'data' },
      el('thead', {}, el('tr', {}, el('th', {}, t('Period')), models.map((m) => el('th', { class: 'num' }, modelLabel(m))), el('th', { class: 'num' }, t('Total')), el('th', { class: 'num' }, t('Tokens')))),
      el('tbody', {}, buckets.filter((b) => b.cost > 0).reverse().map((b) => el('tr', {},
        el('td', {}, bucketLabel(b.key, state.grain, true)),
        models.map((m) => el('td', { class: 'num' }, usd(b.byModel[m] || 0))),
        el('td', { class: 'num' }, usd(b.cost)), el('td', { class: 'num' }, compact(b.tokens))))))));
  }
}

function renderBars(sel, rows, label, total) {
  const box = $(sel);
  if (!rows.length) { box.replaceChildren(el('p', { class: 'empty' }, t('Nothing in this range.'))); return; }
  const max = Math.max(...rows.map((r) => r.cost));
  box.replaceChildren(...rows.map((r) => {
    const row = el('div', { class: 'bar-row', tabindex: 0 },
      el('span', { class: 'name', title: label(r.key) }, label(r.key)),
      el('div', { class: 'track' }, el('div', { class: 'fill', style: `width:${max ? (r.cost / max) * 100 : 0}%` })),
      el('span', { class: 'val' }, usd(r.cost), el('small', {}, total ? pct(r.cost / total) : '')),
    );
    const tipFn = (e) => showTip(e, label(r.key), [
      { label: t('Cost'), value: usd(r.cost) },
      { label: t('Share'), value: total ? pct(r.cost / total) : '–' },
      { label: t('Tokens'), value: compact(r.tokens) },
      { label: t('Responses'), value: num(r.messages) },
    ]);
    row.addEventListener('pointermove', tipFn);
    row.addEventListener('pointerleave', hideTip);
    row.addEventListener('focus', (e) => { const b = e.target.getBoundingClientRect(); tipFn({ clientX: b.right, clientY: b.top }); });
    row.addEventListener('blur', hideTip);
    return row;
  }));
}

function renderModels(d) {
  const total = d.totals.cost;
  $('#pricing-note').textContent = t('List prices checked {day} · config/pricing.json', { day: d.meta.pricingCheckedOn });
  $('#by-model').replaceChildren(
    el('thead', {}, el('tr', {}, ['Model', 'Responses', 'Input', 'Cache write', 'Cache read', 'Output', 'Cost', 'Share'].map((h, i) => el('th', { class: i ? 'num' : null }, t(h))))),
    el('tbody', {}, d.byModel.map((r) => el('tr', {},
      el('td', {}, el('span', { class: 'key', style: 'display:inline-flex;align-items:center;gap:8px' }, el('span', { class: 'swatch', style: `width:10px;height:10px;border-radius:3px;display:inline-block;background:${modelColor(modelKey(r.key))}` }), d.meta.models[r.key] || r.key)),
      el('td', { class: 'num' }, num(r.messages)),
      el('td', { class: 'num' }, compact(r.input)),
      el('td', { class: 'num' }, compact(r.cache_write)),
      el('td', { class: 'num' }, compact(r.cache_read)),
      el('td', { class: 'num' }, compact(r.output)),
      el('td', { class: 'num' }, usd(r.cost)),
      el('td', { class: 'num' }, total ? pct(r.cost / total) : '–'),
    ))),
  );
}

function renderConversations(d) {
  const q = state.search.toLowerCase();
  const rows = d.conversations.filter((c) => !q || [c.name, c.project, ...c.categories.map((x) => catLabel(d, x.key))].join(' ').toLowerCase().includes(q));
  $('#conversations').replaceChildren(
    el('thead', {}, el('tr', {}, ['Conversation', 'Project', 'Mostly', 'Cost', 'Subagents', 'Tokens', 'Last active'].map((h, i) => el('th', { class: i >= 3 ? 'num' : null }, t(h))))),
    el('tbody', {}, rows.length ? rows.map((c) => el('tr', {},
      el('td', { class: 'conv-name' }, el('span', { class: 'title', title: c.name }, c.name), el('span', { class: 'meta' }, t('{n} responses · since {day}', { n: num(c.messages), day: fmtDay(c.firstTs.slice(0, 10)) }))),
      el('td', { class: 'proj' }, c.project || '–'),
      el('td', {}, c.categories.map((x) => el('span', { class: 'chip' }, `${catLabel(d, x.key)} ${c.cost ? pct(x.cost / c.cost) : ''}`))),
      el('td', { class: 'num' }, usd(c.cost)),
      el('td', { class: 'num' }, c.subagentCost ? usd(c.subagentCost) : '–'),
      el('td', { class: 'num' }, compact(c.tokens)),
      el('td', { class: 'num' }, fmtStamp(c.lastTs)),
    )) : el('tr', {}, el('td', { colspan: 7, class: 'empty' }, t('No conversations match.')))),
  );
}

function renderFoot(d) {
  $('#foot').replaceChildren(
    el('div', {}, t('Costs are what the same tokens would cost at Anthropic API list prices (checked {day}), including cache writes and reads. Your subscription bills a flat fee instead.', { day: d.meta.pricingCheckedOn })),
    el('div', {}, t('Source: Claude Code transcripts in ~/.claude/projects, read-only, stored in a local SQLite file in ~/Library/Application Support/claude-uso. Nothing leaves this Mac.')
      + (d.totals.unpriced ? ` ${t('{n} responses use a model missing from pricing.json and count as $0.', { n: d.totals.unpriced })}` : '')),
  );
}

// ---------- history ----------
const hist = { days: Number(localStorage.getItem('histDays') ?? 30), from: null, to: null, q: '', data: null, open: null, detail: null, limit: 50 };

function histRange() {
  if (hist.from || hist.to) return { from: hist.from, to: hist.to };
  if (!hist.days) return { from: null, to: null };
  const d = new Date();
  d.setDate(d.getDate() - (hist.days - 1));
  return { from: isoDay(d), to: isoDay(new Date()) };
}

let histSeq = 0;
async function loadHistory() {
  const { from, to } = histRange();
  const qs = new URLSearchParams({ q: hist.q, limit: String(hist.limit) });
  if (from) qs.set('from', from);
  if (to) qs.set('to', to);
  const seq = ++histSeq;
  try {
    const res = await fetch(`/api/claude/history?${qs}`);
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    if (seq !== histSeq) return;
    hist.data = data;
    if (hist.open && !data.conversations.some((c) => c.id === hist.open)) hist.open = hist.detail = null;
    renderHistory();
  } catch (e) {
    $('#hist-total').textContent = t('Error: {e}', { e: e.message });
  }
}

async function openConversation(id) {
  if (hist.open === id) { hist.open = hist.detail = null; renderHistory(); return; }
  hist.open = id;
  hist.detail = null;
  renderHistory();
  const { from, to } = histRange();
  const qs = new URLSearchParams({ id });
  if (from) qs.set('from', from);
  if (to) qs.set('to', to);
  try {
    const res = await fetch(`/api/claude/history/conversation?${qs}`);
    if (hist.open !== id) return;
    hist.detail = res.ok ? await res.json() : { error: true };
  } catch {
    hist.detail = { error: true };
  }
  renderHistory();
}

function mb(bytes) {
  return bytes >= 1024 ** 3 ? `${(bytes / 1024 ** 3).toFixed(1)} GB` : `${Math.max(0.1, bytes / 1024 ** 2).toFixed(1)} MB`;
}

function renderHistory() {
  const d = hist.data;
  if (!d) return;
  const { from, to } = histRange();
  for (const b of document.querySelectorAll('#hist-span button')) b.setAttribute('aria-pressed', String(!hist.from && !hist.to && Number(b.dataset.days) === hist.days));
  $('#hist-from').value = from || d.firstDay || '';
  $('#hist-to').value = to || isoDay(new Date());
  $('#hist-sub').textContent = t('Every conversation saved on this Mac, kept even after Claude Code deletes old transcripts · {size} in {dir}', { size: mb(d.diskBytes), dir: d.dir });
  const n = d.total.conversations;
  $('#hist-total').textContent = n
    ? t(n === 1 ? '{n} conversation · {cost} · {m} responses' : '{n} conversations · {cost} · {m} responses', { n: num(n), cost: usd(d.total.cost), m: num(d.total.messages) })
    : '';
  const head = ['Conversation', 'Project', 'First', 'Last active', 'Cost', 'Subagents', 'Tokens', 'Responses'];
  const rows = [];
  for (const c of d.conversations) {
    const open = hist.open === c.id;
    const toggle = () => openConversation(c.id);
    rows.push(el('tr', { class: 'hist-row', tabindex: 0, 'aria-expanded': String(open), onclick: toggle, onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); toggle(); } } },
      el('td', { class: 'conv-name' }, el('span', { class: 'title', title: c.name }, c.name)),
      el('td', { class: 'proj' }, c.project || '–'),
      el('td', { class: 'num' }, fmtStamp(c.firstTs)),
      el('td', { class: 'num' }, fmtStamp(c.lastTs)),
      el('td', { class: 'num' }, usd(c.cost)),
      el('td', { class: 'num' }, c.subagentCost ? usd(c.subagentCost) : '–'),
      el('td', { class: 'num' }, compact(c.tokens)),
      el('td', { class: 'num' }, num(c.messages))));
    if (open) rows.push(el('tr', { class: 'hist-detail' }, el('td', { colspan: head.length }, historyDetail(hist.detail))));
  }
  const empty = hist.q ? t('Nothing matches “{q}” in this period.', { q: hist.q }) : t('Nothing saved in this period yet.');
  $('#hist-table').replaceChildren(
    el('thead', {}, el('tr', {}, head.map((h, i) => el('th', { class: i >= 2 ? 'num' : null }, t(h))))),
    el('tbody', {}, rows.length ? rows : el('tr', {}, el('td', { colspan: head.length, class: 'empty' }, empty))),
  );
  if (hist.open && hist.detail?.daily) drawDetailChart(hist.detail);
  const more = $('#hist-more');
  more.hidden = d.conversations.length >= n;
  more.textContent = t('Show more');
}

function historyDetail(det) {
  if (!det) return el('p', { class: 'fine' }, t('Loading…'));
  if (det.error) return el('p', { class: 'fine' }, t('Could not load this conversation.'));
  const list = (items) => el('ul', {}, items.map(([k, v]) => el('li', {}, el('span', {}, k), el('b', {}, v))));
  return el('div', { class: 'detail-grid' },
    el('div', {}, el('h4', {}, t('Cost per day')), el('div', { class: 'chart small', id: 'hist-detail-chart', role: 'img', 'aria-label': t('Cost per day of this conversation') })),
    el('div', {}, el('h4', {}, t('Kind of work')), list(det.categories.map((c) => [catLabel(state.data, c.key), usd(c.cost)]))),
    el('div', {}, el('h4', {}, t('Most used tools')), det.tools.length ? list(det.tools.map((x) => [x.name, num(x.count)])) : el('p', { class: 'fine' }, t('No tool calls'))));
}

function drawDetailChart(det) {
  const box = document.getElementById('hist-detail-chart');
  if (!box) return;
  const pts = det.daily;
  const W = box.clientWidth || 400;
  const H = box.clientHeight || 120;
  const M = { l: 44, r: 8, t: 6, b: 20 };
  const iw = W - M.l - M.r;
  const ih = H - M.t - M.b;
  const maxY = niceMax(Math.max(...pts.map((p) => p.cost)) * 1.08);
  const band = iw / pts.length;
  const bw = Math.max(2, Math.min(18, band * 0.7));
  const y = (v) => M.t + ih - (v / maxY) * ih;
  const s = svg('svg', { viewBox: `0 0 ${W} ${H}` });
  const grid = svg('g', { class: 'grid' });
  for (const v of ticks(maxY).filter((_, i, a) => i === 0 || i === a.length - 1 || a.length <= 3)) {
    grid.append(svg('line', { x1: M.l, x2: W - M.r, y1: y(v), y2: y(v) }), svg('text', { x: M.l - 6, y: y(v) + 4, 'text-anchor': 'end' }, usd(v)));
  }
  s.append(grid);
  const color = cssVar('--series-1');
  const labelEvery = Math.ceil(pts.length / Math.max(1, Math.floor(iw / 56)));
  pts.forEach((p, i) => {
    const cx = M.l + band * i + band / 2;
    const h = Math.max(1, y(0) - y(p.cost));
    s.append(svg('path', { d: roundedTop(cx - bw / 2, y(0) - h, bw, h, Math.min(3, h, bw / 2)), fill: color }));
    if (i % labelEvery === 0) s.append(svg('text', { x: cx, y: H - 4, 'text-anchor': 'middle' }, fmtDay(p.day)));
    const hit = svg('rect', { class: 'hit', x: M.l + band * i, y: M.t, width: band, height: ih });
    hit.addEventListener('pointermove', (e) => showTip(e, fmtDay(p.day, { weekday: 'short', month: 'short', day: 'numeric' }), [{ label: t('Cost'), value: usd(p.cost), color }]));
    hit.addEventListener('pointerleave', hideTip);
    s.append(hit);
  });
  s.append(svg('line', { class: 'baseline', x1: M.l, x2: W - M.r, y1: y(0), y2: y(0) }));
  box.replaceChildren(s);
}

document.querySelectorAll('#hist-span button').forEach((b) => b.addEventListener('click', () => {
  hist.days = Number(b.dataset.days);
  hist.from = hist.to = null;
  hist.limit = 50;
  localStorage.setItem('histDays', String(hist.days));
  loadHistory();
}));
function onHistDates() {
  let f = $('#hist-from').value || null;
  let to = $('#hist-to').value || null;
  if (f && to && f > to) [f, to] = [to, f];
  hist.from = f;
  hist.to = to;
  hist.limit = 50;
  loadHistory();
}
$('#hist-from').addEventListener('change', onHistDates);
$('#hist-to').addEventListener('change', onHistDates);
let histT = null;
$('#hist-search').addEventListener('input', (e) => {
  clearTimeout(histT);
  histT = setTimeout(() => { hist.q = e.target.value.trim(); hist.limit = 50; loadHistory(); }, 250);
});
$('#hist-more').addEventListener('click', () => { hist.limit = Math.min(200, hist.limit + 50); loadHistory(); });
$('#hist-import').addEventListener('click', () => $('#hist-file').click());
$('#hist-file').addEventListener('change', async (e) => {
  const file = e.target.files[0];
  e.target.value = '';
  if (!file) return;
  try {
    const res = await fetch('/api/claude/history/import', { method: 'POST', body: file, headers: { 'content-type': 'application/octet-stream' } });
    const r = await res.json();
    if (!res.ok) throw new Error(r.error || res.statusText);
    alert(t('Imported {m} responses and {c} conversations. Anything already here was kept as is.', { m: num(r.messages), c: num(r.sessions) }));
    loadHistory();
    load();
  } catch (err) {
    alert(t('Import failed: {e}', { e: err.message }));
  }
});

// ---------- chart helpers ----------
function niceMax(v) {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10]) if (m * p >= v) return m * p;
  return 10 * p;
}
function ticks(max) {
  const step = niceStep(max / 4);
  const out = [];
  for (let v = 0; v <= max + 1e-9; v += step) out.push(v);
  return out;
}
function niceStep(v) {
  const p = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 2, 2.5, 5, 10]) if (m * p >= v) return m * p;
  return 10 * p;
}
function roundedTop(x, y, w, h, r) {
  if (!r) return `M${x},${y}h${w}v${h}h${-w}Z`;
  return `M${x},${y + h}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${y + h}Z`;
}

// ---------- events ----------
document.querySelectorAll('#presets button').forEach((b) => b.addEventListener('click', () => applyPreset(b.dataset.preset)));
document.querySelectorAll('#window-mode button').forEach((b) => b.addEventListener('click', () => {
  state.windowMode = b.dataset.mode;
  localStorage.setItem('windowMode', state.windowMode);
  if (state.data) renderWindow(state.data);
}));
document.querySelectorAll('#grain button').forEach((b) => b.addEventListener('click', () => {
  state.grain = b.dataset.grain;
  localStorage.setItem('grain', state.grain);
  render();
}));
for (const id of ['from', 'to']) {
  $(`#${id}`).addEventListener('change', (e) => {
    if (!e.target.value) return;
    state.preset = 'custom';
    state[id] = e.target.value;
    if (state.from && state.to && state.from > state.to) [state.from, state.to] = [state.to, state.from];
    load();
  });
}
$('[data-table-toggle="trend"]').addEventListener('click', () => { tables.trend = !tables.trend; render(); });
$('#conv-search').addEventListener('input', (e) => { state.search = e.target.value; renderConversations(state.data); });
const themeBtn = $('#theme-toggle');
const syncThemeBtn = () => { themeBtn.textContent = document.documentElement.dataset.theme === 'dark' ? t('Light') : t('Dark'); };
themeBtn.addEventListener('click', () => {
  const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
  document.documentElement.dataset.theme = next;
  localStorage.setItem('theme', next);
  syncThemeBtn();
  if (state.data) render();
  renderHistory();
});
const langBtn = $('#lang-toggle');
const syncLangBtn = () => { langBtn.textContent = lang === 'es' ? 'English' : 'Español'; };
langBtn.addEventListener('click', () => {
  setLang(lang === 'es' ? 'en' : 'es');
  applyStatic();
  syncLangBtn();
  syncThemeBtn();
  if (state.data) render();
  renderHistory();
});
let resizeT = null;
window.addEventListener('resize', () => { clearTimeout(resizeT); resizeT = setTimeout(() => { if (state.data) render(); renderHistory(); }, 120); });

applyStatic();
syncLangBtn();
syncThemeBtn();
if (state.preset === 'custom') state.preset = 'month';
applyPreset(state.preset);
loadHistory();
connectLive();
