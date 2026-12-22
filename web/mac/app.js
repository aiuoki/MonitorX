// Mac resources dashboard — vanilla JS + SVG, fed by Server-Sent Events every 2 s.

import { t, lang, setLang, applyStatic, setDictionary, locale } from '/shared/i18n.js';
import { liveEvents } from '/shared/live.js';
import { ES } from './es.js';

setDictionary(ES);
const $ = (s) => document.querySelector(s);
const SVG_NS = 'http://www.w3.org/2000/svg';
const state = {
  windowSec: Number(localStorage.getItem('window') || 300),
  sort: localStorage.getItem('sortBy') || 'memory',
  metric: localStorage.getItem('mostMetric') || 'memory',
  span: localStorage.getItem('span') || 'window',
  search: '',
  open: new Set(),
  snapshot: null,
  history: [],
  lastAt: 0,
};

// ---------- formatting ----------
const GB = 1024 ** 3;
const bytes = (v, digits = 1) => {
  if (v == null) return '–';
  if (v >= GB) return `${(v / GB).toFixed(v >= 100 * GB ? 0 : digits)} GB`;
  if (v >= 1024 ** 2) return `${(v / 1024 ** 2).toFixed(v >= 100 * 1024 ** 2 ? 0 : digits)} MB`;
  if (v >= 1024) return `${(v / 1024).toFixed(0)} KB`;
  return `${Math.round(v)} B`;
};
const rate = (v) => (v == null ? '–' : `${bytes(v)}/s`);
const pct = (v) => (v == null ? '–' : `${v >= 10 || v === 0 ? v.toFixed(0) : v.toFixed(1)}%`);
const duration = (s) => {
  if (s < 60) return `${s.toFixed(s < 10 ? 1 : 0)} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min ${Math.round(s % 60)} s`;
  return `${Math.floor(s / 3600)} h ${Math.round((s % 3600) / 60)} min`;
};
const uptime = (s) => {
  const d = Math.floor(s / 86400);
  const h = Math.floor((s % 86400) / 3600);
  return d ? t('up {d} d {h} h', { d, h }) : t('up {h} h {m} min', { h, m: Math.floor((s % 3600) / 60) });
};
const clock = (t) => new Date(t).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit', second: '2-digit' });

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

// ---------- tooltip ----------
const tip = $('#tooltip');
function showTip(evt, head, rows) {
  tip.replaceChildren(el('div', { class: 't-head' }, head), ...rows.map((r) =>
    el('div', { class: 't-row' }, el('span', { class: 'k' }, r.color ? el('i', { style: `background:${r.color}` }) : null, r.label), el('b', {}, r.value))));
  tip.hidden = false;
  const r = tip.getBoundingClientRect();
  let x = evt.clientX + 14;
  let y = evt.clientY + 14;
  if (x + r.width > innerWidth - 8) x = evt.clientX - r.width - 14;
  if (y + r.height > innerHeight - 8) y = evt.clientY - r.height - 14;
  tip.style.left = `${x}px`;
  tip.style.top = `${y}px`;
}
const hideTip = () => { tip.hidden = true; };

// ---------- time-series chart ----------
/**
 * series: [{ key, label, color, value(p) }]. stacked: fills stack in order (2px gaps are not needed
 * between areas; each band is a flat wash under its own 2px line).
 */
function timeChart(box, points, series, { max, fmt, stacked = false, refs = [], minMax = 1, from = null, to = null, tipTime = clock, edges = null, empty = null }) {
  box.replaceChildren();
  const W = box.clientWidth || 500;
  const H = box.clientHeight || 190;
  const M = { l: 50, r: refs.length ? 70 : 10, t: 8, b: 22 };
  const iw = W - M.l - M.r;
  const ih = H - M.t - M.b;
  const now = to ?? Date.now();
  const t0 = from ?? now - state.windowSec * 1000;
  const pts = points.filter((p) => p.t >= t0 && p.t <= now);
  const s = svg('svg', { viewBox: `0 0 ${W} ${H}` });
  if (pts.length < 2) {
    s.append(svg('text', { x: W / 2, y: H / 2, 'text-anchor': 'middle' }, empty ?? t('Collecting samples…')));
    box.append(s);
    return;
  }
  const stackedVals = pts.map((p) => {
    let acc = 0;
    return series.map((sr) => { const v = sr.value(p) ?? 0; acc = stacked ? acc + v : v; return acc; });
  });
  const dataMax = Math.max(minMax, ...stackedVals.flat(), ...refs.map((r) => r.value));
  const yMax = max ?? niceMax(dataMax * 1.1);
  const x = (t) => M.l + ((t - t0) / (now - t0)) * iw;
  const y = (v) => M.t + ih - (Math.min(v, yMax) / yMax) * ih;

  const grid = svg('g', { class: 'grid' });
  for (const v of ticks(yMax)) grid.append(svg('line', { x1: M.l, x2: W - M.r, y1: y(v), y2: y(v) }), svg('text', { x: M.l - 8, y: y(v) + 4, 'text-anchor': 'end' }, fmt(v)));
  s.append(grid);
  for (const r of refs) {
    s.append(svg('line', { class: 'ref', x1: M.l, x2: W - M.r, y1: y(r.value), y2: y(r.value) }));
    s.append(svg('text', { class: 'ref-label', x: W - M.r + 6, y: y(r.value) + 4 }, r.label));
  }
  // Draw from the top band down so lower bands' lines sit on top.
  for (let i = series.length - 1; i >= 0; i--) {
    const sr = series[i];
    const top = pts.map((p, j) => [x(p.t), y(stackedVals[j][i])]);
    const bottom = pts.map((p, j) => [x(p.t), y(stacked && i > 0 ? stackedVals[j][i - 1] : 0)]).reverse();
    const line = 'M' + top.map((a) => a.join(',')).join(' L');
    s.append(svg('path', { d: `${line} L${bottom.map((a) => a.join(',')).join(' L')} Z`, fill: sr.color, opacity: stacked ? 0.22 : 0.1 }));
    s.append(svg('path', { d: line, fill: 'none', stroke: sr.color, 'stroke-width': 2, 'stroke-linejoin': 'round', 'stroke-linecap': 'round' }));
  }
  s.append(svg('line', { class: 'baseline', x1: M.l, x2: W - M.r, y1: y(0), y2: y(0) }));
  const label = (sec) => (sec >= 60 ? `−${sec / 60} min` : `−${sec} s`);
  const [left, right] = edges || [label(state.windowSec), 'now'];
  s.append(svg('text', { x: M.l, y: H - 6, 'text-anchor': 'start' }, left));
  s.append(svg('text', { x: W - M.r, y: H - 6, 'text-anchor': 'end' }, right));

  const cross = svg('line', { class: 'crosshair', y1: M.t, y2: M.t + ih, visibility: 'hidden' });
  s.append(cross);
  const hit = svg('rect', { class: 'hit', x: M.l, y: M.t, width: iw, height: ih });
  hit.addEventListener('pointermove', (e) => {
    const r = s.getBoundingClientRect();
    const t = t0 + (((e.clientX - r.left) / r.width) * W - M.l) / iw * (now - t0);
    let best = 0;
    for (let j = 1; j < pts.length; j++) if (Math.abs(pts[j].t - t) < Math.abs(pts[best].t - t)) best = j;
    const p = pts[best];
    cross.setAttribute('x1', x(p.t)); cross.setAttribute('x2', x(p.t)); cross.setAttribute('visibility', 'visible');
    showTip(e, tipTime(p.t), series.map((sr) => ({ label: sr.label, value: fmt(sr.value(p) ?? 0), color: sr.color })).reverse()
      .concat(stacked && series.length > 1 ? [{ label: t('Total'), value: fmt(stackedVals[best].at(-1)) }] : []));
  });
  hit.addEventListener('pointerleave', () => { cross.setAttribute('visibility', 'hidden'); hideTip(); });
  s.append(hit);
  box.append(s);
}

function legend(target, series) {
  $(target).replaceChildren(...series.map((s) => el('span', { class: 'key' }, el('span', { class: 'line', style: `background:${s.color}` }), s.label)));
}

function niceMax(v) {
  if (v <= 0) return 1;
  const p = 10 ** Math.floor(Math.log10(v));
  for (const m of [1, 1.2, 1.5, 2, 2.5, 3, 4, 5, 6, 8, 10]) if (m * p >= v) return m * p;
  return 10 * p;
}
function ticks(max) {
  const raw = max / 4;
  const p = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * p).find((v) => v >= raw);
  const out = [];
  for (let v = 0; v <= max + 1e-9; v += step) out.push(v);
  return out;
}

// ---------- render ----------
function render() {
  const s = state.snapshot;
  if (!s || !s.cpu) return;
  const m = s.machine;
  $('#machine').textContent = `${m.model} · ${m.cores} cores · ${bytes(m.memory, 0)} memory · ${uptime(m.uptimeSec)} · ${s.processCount} processes`;
  for (const b of document.querySelectorAll('#window button')) b.setAttribute('aria-pressed', String(Number(b.dataset.window) === state.windowSec));
  for (const b of document.querySelectorAll('#sort button')) b.setAttribute('aria-pressed', String(b.dataset.sort === state.sort));
  for (const b of document.querySelectorAll('#most-metric button')) b.setAttribute('aria-pressed', String(b.dataset.metric === state.metric));
  for (const b of document.querySelectorAll('#most-span button')) b.setAttribute('aria-pressed', String(b.dataset.span === state.span));
  renderHealth(s);
  renderTiles(s);
  renderCharts(s);
  renderCores(s);
  renderGroups(s);
}

function renderHealth(s) {
  const mem = s.memory;
  const box = $('#health');
  const swapShare = mem.swapTotal ? mem.swapUsed / mem.swapTotal : 0;
  if (mem.pressure !== 'warning' && mem.pressure !== 'critical') { box.replaceChildren(); return; }
  const top = [...s.groups].sort((a, b) => b.memory - a.memory).slice(0, 3).map((g) => `${g.name} (${bytes(g.memory)})`).join(', ');
  box.replaceChildren(el('div', { class: `health ${mem.pressure}`, role: 'status' },
    el('span', { class: 'icon', 'aria-hidden': 'true' }, '!'),
    el('div', {},
      el('b', {}, t('Memory pressure: {p}', { p: t(mem.pressure) })),
      el('p', {}, t('macOS is short of RAM: it is compressing {c} and has {s} swapped to disk{full}. That slows everything down. Biggest users right now: {top}.', { c: bytes(mem.compressed), s: bytes(mem.swapUsed), full: swapShare > 0.8 ? t(' (swap almost full)') : '', top })))));
}

function tile(label, value, note) {
  return el('div', { class: 'tile' }, el('div', { class: 'label' }, label), el('div', { class: 'value' }, value), note ? el('div', { class: 'note' }, note) : null);
}

function renderTiles(s) {
  const mem = s.memory;
  const topMem = [...s.groups].sort((a, b) => b.memory - a.memory)[0];
  const topGpu = [...s.groups].sort((a, b) => (b.gpu || 0) - (a.gpu || 0)).find((g) => g.gpu >= 0.5);
  $('#tiles').replaceChildren(
    el('div', { class: 'tile' }, el('div', { class: 'label' }, t('Memory used')), el('div', { class: 'value' }, bytes(mem.used)),
      el('div', { class: 'note' }, `${t('of {x}', { x: bytes(mem.total, 0) })} · `, el('span', { class: `status ${mem.pressure}` }, el('i'), t('pressure {p}', { p: t(mem.pressure) })))),
    tile(t('Top memory app'), topMem ? bytes(topMem.memory) : '–', topMem ? topMem.name : ''),
    tile(t('Swap'), bytes(mem.swapUsed), t('of {x} on disk', { x: bytes(mem.swapTotal) })),
    tile('GPU', s.gpu.utilization == null ? '–' : pct(s.gpu.utilization), [s.gpu.memoryBytes != null ? t('{x} GPU memory', { x: bytes(s.gpu.memoryBytes) }) : null, topGpu ? t('top: {name} {p}', { name: topGpu.name, p: pct(topGpu.gpu) }) : null].filter(Boolean).join(' · ') || t('Not available on this Mac')),
    tile('CPU', pct(s.cpu.total), t('{u} apps · {s} system · load {l}', { u: pct(s.cpu.user), s: pct(s.cpu.system), l: s.machine.load[0].toFixed(1) })),
    tile(t('Network'), `↓ ${rate(s.network.rx)}`, `↑ ${rate(s.network.tx)}`),
    tile(t('Disk'), rate(s.disk.io), s.disk.free != null ? t('{f} free of {t}', { f: bytes(s.disk.free, 0), t: bytes(s.disk.total, 0) }) : ''),
    s.power ? powerTile(s.power) : null,
  );
}

const watts = (w) => (w == null ? '–' : `${w.toFixed(1)} W`);
function powerTile(p) {
  const temps = [p.cpuTemp != null ? `CPU ${Math.round(p.cpuTemp)}°C` : null, p.gpuTemp != null ? `GPU ${Math.round(p.gpuTemp)}°C` : null];
  const fans = p.fans.length ? t('fans {r} rpm', { r: p.fans.map((f) => f.rpm).join(' / ') }) : null;
  return tile(t('Power'), watts(p.system), [t('chip {w}', { w: watts(p.chip) }), ...temps, fans].filter(Boolean).join(' · '));
}

function renderCharts(s) {
  const h = state.history;
  const c1 = cssVar('--series-1');
  const c2 = cssVar('--series-2');
  const c3 = cssVar('--series-3');
  const cpuSeries = [
    { key: 'user', label: t('Apps'), color: c1, value: (p) => p.user },
    { key: 'system', label: t('System'), color: c2, value: (p) => p.system },
  ];
  timeChart($('#chart-cpu'), h, cpuSeries, { max: 100, fmt: (v) => `${Math.round(v)}%`, stacked: true });
  legend('#legend-cpu', cpuSeries);

  const memSeries = [
    { key: 'app', label: t('App'), color: c1, value: (p) => p.app / GB },
    { key: 'wired', label: t('Wired'), color: c2, value: (p) => p.wired / GB },
    { key: 'compressed', label: t('Compressed'), color: c3, value: (p) => p.compressed / GB },
  ];
  const ramGb = s.memory.total / GB;
  timeChart($('#chart-mem'), h, memSeries, { max: Math.ceil((ramGb * 1.05) / 4) * 4, fmt: (v) => `${Number.isInteger(v) ? v : v.toFixed(1)} GB`, stacked: true, refs: [{ value: ramGb, label: t('RAM {x} GB', { x: Math.round(ramGb) }) }] });
  legend('#legend-mem', memSeries);
  $('#mem-sub').textContent = t('{x} more is file cache macOS can free', { x: bytes(s.memory.cached) });

  const gpuNow = [...s.groups].filter((g) => g.gpu >= 0.5).sort((a, b) => b.gpu - a.gpu).slice(0, 3);
  $('#gpu-sub').textContent = gpuNow.length ? t('Device utilisation · now: {list}', { list: gpuNow.map((g) => `${g.name} ${pct(g.gpu)}`).join(', ') }) : t('Device utilisation · no app using it right now');
  timeChart($('#chart-gpu'), h, [{ key: 'gpu', label: 'GPU', color: c1, value: (p) => p.gpu }], { max: 100, fmt: (v) => `${Math.round(v)}%` });

  const netSeries = [
    { key: 'rx', label: t('Download'), color: c1, value: (p) => (p.rx ?? 0) / 1024 },
    { key: 'tx', label: t('Upload'), color: c2, value: (p) => (p.tx ?? 0) / 1024 },
  ];
  // Plotted in KB/s so the axis gets round ticks.
  timeChart($('#chart-net'), h, netSeries, { fmt: (v) => (v >= 1024 ? `${(v / 1024).toFixed(v >= 10240 ? 0 : 1)} MB/s` : `${v >= 10 || v === 0 ? Math.round(v) : v.toFixed(1)} KB/s`), minMax: 50 });
  legend('#legend-net', netSeries);
}

function renderCores(s) {
  $('#cores-sub').textContent = t('{n} cores · 100% = that core fully busy', { n: s.cpu.cores.length });
  const box = $('#cores');
  if (box.children.length !== s.cpu.cores.length) {
    box.replaceChildren(...s.cpu.cores.map((_, i) => el('div', { class: 'core', tabindex: 0, 'aria-label': t('Core {n}', { n: i + 1 }) }, el('div', { class: 'col' }, el('span')), el('small'))));
  }
  s.cpu.cores.forEach((v, i) => {
    const c = box.children[i];
    c.querySelector('span').style.height = `${Math.max(2, Math.min(100, v))}%`;
    c.querySelector('small').textContent = `${Math.round(v)}`;
    c.title = `${t('Core {n}', { n: i + 1 })}: ${pct(v)}`;
  });
}

function renderGroups(s) {
  const q = state.search.toLowerCase();
  const key = state.sort;
  const groups = [...s.groups]
    .filter((g) => !q || g.name.toLowerCase().includes(q) || g.procs.some((p) => p.name.toLowerCase().includes(q)))
    .sort((a, b) => (b[key] || 0) - (a[key] || 0))
    .slice(0, q ? 200 : 40);
  const maxCpu = Math.max(100, ...groups.map((g) => g.cpu));
  const maxMem = Math.max(...groups.map((g) => g.memory), 1);
  const maxGpu = Math.max(100, ...groups.map((g) => g.gpu || 0));
  const rows = [];
  for (const g of groups) {
    const open = state.open.has(g.name);
    rows.push(el('tr', { class: `group-row${open ? ' open' : ''}`, tabindex: 0, 'aria-expanded': String(open), onclick: () => toggle(g.name), onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); toggle(g.name); } } },
      el('td', {}, g.name),
      el('td', { class: 'num' }, bytes(g.memory), el('span', { class: 'inline-bar' }, el('span', { style: `width:${(g.memory / maxMem) * 100}%` }))),
      el('td', { class: 'num' }, pct(g.gpu || 0), el('span', { class: 'inline-bar' }, el('span', { style: `width:${((g.gpu || 0) / maxGpu) * 100}%` }))),
      el('td', { class: 'num' }, pct(g.cpu), el('span', { class: 'inline-bar' }, el('span', { style: `width:${(g.cpu / maxCpu) * 100}%` }))),
      el('td', { class: 'num' }, String(g.processes)),
    ));
    if (open) {
      for (const p of g.procs) rows.push(el('tr', { class: 'proc-row' }, el('td', { title: p.name }, `${p.name} · pid ${p.pid}`), el('td', { class: 'num' }, bytes(p.memory)), el('td', { class: 'num' }, pct(p.gpu || 0)), el('td', { class: 'num' }, pct(p.cpu)), el('td')));
      if (g.processes > g.procs.length) rows.push(el('tr', { class: 'proc-row' }, el('td', {}, t('+ {n} more processes', { n: g.processes - g.procs.length })), el('td'), el('td'), el('td'), el('td')));
    }
  }
  $('#groups').replaceChildren(
    el('thead', {}, el('tr', {}, el('th', {}, t('App or process')), el('th', { class: 'num' }, t('Memory')), el('th', { class: 'num' }, 'GPU'), el('th', { class: 'num' }, t('CPU (1 core = 100%)')), el('th', { class: 'num' }, t('Processes')))),
    el('tbody', {}, rows.length ? rows : el('tr', {}, el('td', { colspan: 5, class: 'empty' }, t('Nothing matches.')))),
  );
}
function toggle(name) {
  if (state.open.has(name)) state.open.delete(name); else state.open.add(name);
  renderGroups(state.snapshot);
}

const METRICS = {
  memory: {
    title: () => t('What used the most memory'),
    sub: (span) => t('Average resident memory {span}', { span }),
    value: (r) => r.memoryAvg,
    main: (r) => bytes(r.memoryAvg),
    small: (r) => t('peak {x}', { x: bytes(r.memoryPeak) }),
    tip: (r, d) => [
      { label: t('Average'), value: bytes(r.memoryAvg) },
      { label: t('Peak'), value: bytes(r.memoryPeak) },
      { label: t('Right now'), value: bytes(state.snapshot?.groups.find((g) => g.name === r.name)?.memory ?? 0) },
      { label: t('Share of RAM (average)'), value: state.snapshot ? pct((r.memoryAvg / state.snapshot.memory.total) * 100) : '–' },
    ],
  },
  gpu: {
    title: () => t('What used the most GPU'),
    sub: (span) => t('GPU time {span} · 100% = GPU fully busy', { span }),
    value: (r) => r.gpuSeconds,
    main: (r, d) => duration(r.gpuSeconds),
    small: (r, d, total) => (total ? t('{p} of all', { p: pct((r.gpuSeconds / total) * 100) }) : ''),
    tip: (r, d, total) => [
      { label: t('GPU time'), value: duration(r.gpuSeconds) },
      { label: t('Average'), value: d.seconds ? t('{p} of the GPU', { p: pct((r.gpuSeconds / d.seconds) * 100) }) : '–' },
      { label: t('Share of all GPU used'), value: total ? pct((r.gpuSeconds / total) * 100) : '–' },
    ],
  },
  cpu: {
    title: () => t('What used the most CPU'),
    sub: (span) => t('CPU time {span}', { span }),
    value: (r) => r.cpuSeconds,
    main: (r) => duration(r.cpuSeconds),
    small: (r, d, total) => (total ? t('{p} of all', { p: pct((r.cpuSeconds / total) * 100) }) : ''),
    tip: (r, d, total) => [
      { label: t('CPU time'), value: duration(r.cpuSeconds) },
      { label: t('Average'), value: d.seconds ? t('{p} of a core', { p: pct((r.cpuSeconds / d.seconds) * 100) }) : '–' },
      { label: t('Share of all CPU used'), value: total ? pct((r.cpuSeconds / total) * 100) : '–' },
    ],
  },
};

async function loadMost() {
  const q = state.span === 'start' ? 'start' : String(state.windowSec);
  const m = METRICS[state.metric] || METRICS.memory;
  try {
    const res = await fetch(`/api/mac/window?seconds=${q}`);
    const data = await res.json();
    const rows = [...data.groups].filter((r) => m.value(r) > 0).sort((a, b) => m.value(b) - m.value(a)).slice(0, 10);
    const total = data.groups.reduce((a, g) => a + m.value(g), 0);
    const span = state.span === 'start' ? t('since the agent started {x} ago', { x: duration(data.seconds) }) : t('over the last {x}', { x: duration(Math.max(0, data.seconds)) });
    $('#most-title').textContent = m.title();
    $('#most-sub').textContent = m.sub(span);
    const max = Math.max(...rows.map(m.value), 1e-9);
    $('#most').replaceChildren(...rows.map((r) => {
      const row = el('div', { class: 'bar-row', tabindex: 0 },
        el('span', { class: 'name', title: r.name }, r.name),
        el('div', { class: 'track' }, el('div', { class: 'fill', style: `width:${(m.value(r) / max) * 100}%` })),
        el('span', { class: 'val' }, m.main(r, data), el('small', {}, m.small(r, data, total))),
      );
      const t = (e) => showTip(e, r.name, m.tip(r, data, total));
      row.addEventListener('pointermove', t);
      row.addEventListener('pointerleave', hideTip);
      row.addEventListener('focus', (e) => { const b = e.target.getBoundingClientRect(); t({ clientX: b.right, clientY: b.top }); });
      row.addEventListener('blur', hideTip);
      return row;
    }));
    if (!rows.length) $('#most').replaceChildren(el('p', { class: 'empty' }, state.metric === 'gpu' ? t('No app used the GPU in this period.') : t('Collecting samples…')));
  } catch { /* next refresh retries */ }
}

// ---------- history ----------
const DAY = 86_400_000;
const hist = { days: Number(localStorage.getItem('macHistDays') || 1), from: null, to: null, q: '', app: null, data: null };
const when = (t, withDate = true) => new Date(t).toLocaleString(locale(), withDate ? { day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' } : { hour: '2-digit', minute: '2-digit' });
const dateInput = (t) => { const d = new Date(t); const p = (n) => String(n).padStart(2, '0'); return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}`; };

function histRange() {
  if (hist.from != null) return { from: hist.from, to: hist.to };
  const to = Date.now();
  return { from: to - hist.days * DAY, to };
}

async function loadHistory() {
  const { from, to } = histRange();
  const qs = new URLSearchParams({ from: String(from), to: String(to), q: hist.q });
  if (hist.app) qs.set('app', hist.app);
  try {
    const res = await fetch(`/api/mac/history?${qs}`);
    hist.data = await res.json();
    renderHistory();
  } catch { /* retried on the next refresh */ }
}

function renderHistory() {
  const d = hist.data;
  if (!d) return;
  for (const b of document.querySelectorAll('#hist-span button')) b.setAttribute('aria-pressed', String(hist.from == null && Number(b.dataset.days) === hist.days));
  $('#hist-from').value = dateInput(d.from);
  $('#hist-to').value = dateInput(d.to - 1);
  const first = d.bounds.first;
  $('#hist-sub').textContent = first
    ? t('Recorded since {w} · {s} on disk · every minute for {d} days, then a summary for good · in {dir}', { w: when(first), s: bytes(d.diskBytes), d: d.keepDays, dir: d.dir })
    : t('Nothing recorded yet: the first minute is saved one minute after the agent starts.');
  const multiDay = d.to - d.from > 1.5 * DAY;
  const fmtT = (t) => when(t, multiDay);
  const edges = [when(d.from, true), when(d.to, true)];
  const c1 = cssVar('--series-1'); const c2 = cssVar('--series-2'); const c3 = cssVar('--series-3');
  const memSeries = [
    { key: 'app', label: t('App'), color: c1, value: (p) => (p.app ?? 0) / GB },
    { key: 'wired', label: t('Wired'), color: c2, value: (p) => (p.wired ?? 0) / GB },
    { key: 'compressed', label: t('Compressed'), color: c3, value: (p) => (p.compressed ?? 0) / GB },
  ];
  const ramGb = (state.snapshot?.memory.total ?? 0) / GB;
  const gbFmt = (v) => `${Number.isInteger(v) ? v : v.toFixed(1)} GB`;
  timeChart($('#hist-mem'), d.system, memSeries, { from: d.from, to: d.to, max: ramGb ? Math.ceil((ramGb * 1.05) / 4) * 4 : undefined, fmt: gbFmt, stacked: true, refs: ramGb ? [{ value: ramGb, label: t('RAM {x} GB', { x: Math.round(ramGb) }) }] : [], tipTime: fmtT, edges, empty: t('No history in this period yet') });
  legend('#hist-legend', memSeries);

  // Selected app over time
  const appBox = $('#hist-app');
  if (d.app && d.series) {
    appBox.hidden = false;
    const few = d.series.length === 1 ? t('This far back there is one figure per day: choose a longer period') : t('Not recorded in this period');
    $('#hist-app-title').textContent = t('{name} over time', { name: d.app });
    timeChart($('#hist-app-mem'), d.series, [{ key: 'memory', label: t('Memory (average)'), color: c1, value: (p) => p.memory / GB }], { from: d.from, to: d.to, fmt: gbFmt, tipTime: fmtT, edges, minMax: 0.1, empty: few });
    timeChart($('#hist-app-cpu'), d.series, [
      { key: 'cpu', label: t('CPU (1 core = 100%)'), color: c1, value: (p) => p.cpu },
      { key: 'gpu', label: 'GPU', color: c2, value: (p) => p.gpu },
    ], { from: d.from, to: d.to, fmt: (v) => `${Math.round(v)}%`, tipTime: fmtT, edges, minMax: 5, empty: few });
    legend('#hist-app-legend', [{ label: t('CPU (1 core = 100%)'), color: c1 }, { label: 'GPU', color: c2 }]);
  } else appBox.hidden = true;

  const maxMem = Math.max(1, ...d.apps.map((a) => a.memoryAvg));
  const rows = d.apps.slice(0, 60).map((a) => {
    const sel = a.name === d.app;
    return el('tr', { class: `group-row${sel ? ' open' : ''}`, tabindex: 0, 'aria-pressed': String(sel), onclick: () => selectApp(a.name), onkeydown: (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); selectApp(a.name); } } },
      el('td', {}, a.name),
      el('td', { class: 'num' }, bytes(a.memoryAvg), el('span', { class: 'inline-bar' }, el('span', { style: `width:${(a.memoryAvg / maxMem) * 100}%` }))),
      el('td', { class: 'num' }, bytes(a.memoryPeak)),
      el('td', { class: 'num' }, duration(a.gpuSeconds || 0)),
      el('td', { class: 'num' }, duration(a.cpuSeconds || 0)),
      el('td', { class: 'num' }, when(a.lastSeen)),
    );
  });
  $('#hist-table').replaceChildren(
    el('thead', {}, el('tr', {}, el('th', {}, t('App or process')), el('th', { class: 'num' }, t('Memory (average)')), el('th', { class: 'num' }, t('Memory (peak)')), el('th', { class: 'num' }, t('GPU time')), el('th', { class: 'num' }, t('CPU time')), el('th', { class: 'num' }, t('Last seen')))),
    el('tbody', {}, rows.length ? rows : el('tr', {}, el('td', { colspan: 6, class: 'empty' }, hist.q ? t('No app matching “{q}” in this period.', { q: hist.q }) : t('Nothing recorded in this period yet.')))),
  );
}

function selectApp(name) {
  hist.app = hist.app === name ? null : name;
  loadHistory();
}

document.querySelectorAll('#hist-span button').forEach((b) => b.addEventListener('click', () => {
  hist.days = Number(b.dataset.days);
  hist.from = hist.to = null;
  localStorage.setItem('macHistDays', String(hist.days));
  loadHistory();
}));
const onDates = () => {
  const f = $('#hist-from').value; const t = $('#hist-to').value;
  if (!f || !t) return;
  const [fy, fm, fd] = f.split('-').map(Number); const [ty, tm, td] = t.split('-').map(Number);
  const from = new Date(fy, fm - 1, fd).getTime(); const to = new Date(ty, tm - 1, td + 1).getTime();
  if (!(from < to)) return;
  hist.from = from; hist.to = Math.min(to, Date.now());
  loadHistory();
};
$('#hist-from').addEventListener('change', onDates);
$('#hist-to').addEventListener('change', onDates);
let histT = null;
$('#hist-search').addEventListener('input', (e) => { clearTimeout(histT); histT = setTimeout(() => { hist.q = e.target.value.trim(); loadHistory(); }, 250); });
setInterval(() => { if (hist.from == null && !document.hidden) loadHistory(); if (day.start === midnight(Date.now()) && !document.hidden) loadDay(); }, 60_000);
$('#hist-import').addEventListener('click', () => $('#hist-file').click());
$('#hist-file').addEventListener('change', async (e) => {
  const file = e.target.files[0];
  e.target.value = '';
  if (!file) return;
  try {
    const res = await fetch('/api/mac/history/import', { method: 'POST', body: file, headers: { 'content-type': 'application/octet-stream' } });
    const r = await res.json();
    if (!res.ok) throw new Error(r.error || res.statusText);
    alert(t('Imported {n} rows.', { n: Object.values(r).reduce((a, b) => a + b, 0) }));
    loadHistory();
    loadDay();
  } catch (err) {
    alert(t('Import failed: {e}', { e: err.message }));
  }
});

// ---------- peaks of a day ----------
const HOUR = 3_600_000;
const midnight = (t, days = 0) => { const d = new Date(t); return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days).getTime(); };
const day = { start: midnight(Date.now()), metric: localStorage.getItem('macDayMetric') || 'cpu', hour: null, data: null };
const hourOnly = (t) => new Date(t).toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' });

/** Every metric in the unit of its axis; apps in the same one, so they compare with the peak. */
const DAY_METRICS = {
  cpu: { value: (v) => v, app: (v) => v / (state.snapshot?.machine.cores || 1), fmt: (v) => `${Math.round(v)}%`, max: 100 },
  gpu: { value: (v) => v, app: (v) => v, fmt: (v) => `${Math.round(v)}%`, max: 100 },
  memory: { value: (v) => v / GB, app: (v) => v / GB, fmt: (v) => `${Number.isInteger(v) ? v : v.toFixed(1)} GB` },
};

async function loadDay() {
  const start = day.start;
  try {
    const res = await fetch(`/api/mac/peaks?${new URLSearchParams({ from: String(start), to: String(midnight(start, 1)) })}`);
    const data = await res.json();
    if (!res.ok || start !== day.start) return; // another day was chosen meanwhile
    day.data = data;
    renderDay();
  } catch { /* retried on the next refresh */ }
}

function renderDay() {
  const d = day.data;
  if (!d) return;
  const m = DAY_METRICS[day.metric];
  for (const b of document.querySelectorAll('#day-metric button')) b.setAttribute('aria-pressed', String(b.dataset.metric === day.metric));
  const today = midnight(Date.now());
  $('#day-date').value = dateInput(day.start);
  $('#day-date').max = dateInput(today);
  if (d.first) $('#day-date').min = dateInput(d.first);
  $('#day-next').disabled = $('#day-today').disabled = day.start >= today;
  $('#day-prev').disabled = !d.first || day.start <= midnight(d.first);

  const hours = d.hours.filter((h) => h[day.metric].peak != null);
  const top = hours.reduce((a, h) => (!a || h[day.metric].peak > a[day.metric].peak ? h : a), null);
  const chosen = hours.find((h) => h.t === day.hour) || top;
  const name = new Date(day.start).toLocaleDateString(locale(), { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' });
  $('#day-sub').textContent = top
    ? t('{day} · highest: {v} at {h}', { day: name, v: m.fmt(m.value(top[day.metric].peak)), h: hourOnly(top[day.metric].at) })
    : name;
  dayChart(hours, chosen, m);
  dayHour(chosen, m);
}

function dayChart(hours, chosen, m) {
  const box = $('#day-chart');
  const focused = box.contains(document.activeElement) ? document.activeElement.dataset.t : null;
  box.replaceChildren();
  const W = box.clientWidth || 900;
  const H = box.clientHeight || 190;
  const M = { l: 50, r: 10, t: 8, b: 22 };
  const s = svg('svg', { viewBox: `0 0 ${W} ${H}`, role: 'group', 'aria-label': t('Peak of each hour') });
  box.append(s);
  $('#day-legend').hidden = !hours.length;
  if (!hours.length) {
    s.append(svg('text', { x: W / 2, y: H / 2, 'text-anchor': 'middle' }, t('Nothing recorded on this day')));
    return;
  }
  const peak = (h) => m.value(h[day.metric].peak);
  const yMax = m.max ?? niceMax(Math.max(1, ...hours.map(peak)) * 1.05);
  const ih = H - M.t - M.b;
  const y = (v) => M.t + ih - (Math.min(v, yMax) / yMax) * ih;
  const slots = Math.round((day.data.to - day.data.from) / HOUR); // 23 or 25 when the clocks change
  const w = (W - M.l - M.r) / slots;
  const grid = svg('g', { class: 'grid' });
  for (const v of ticks(yMax)) grid.append(svg('line', { x1: M.l, x2: W - M.r, y1: y(v), y2: y(v) }), svg('text', { x: M.l - 8, y: y(v) + 4, 'text-anchor': 'end' }, m.fmt(v)));
  s.append(grid);
  const every = w < 32 ? 4 : 2;
  for (let i = 0; i < slots; i += every) s.append(svg('text', { x: M.l + (i + 0.5) * w, y: H - 6, 'text-anchor': 'middle' }, hourOnly(day.data.from + i * HOUR)));
  const bar = Math.min(24, w - 4);
  for (const h of hours) {
    const x = M.l + Math.floor((h.t - day.data.from) / HOUR + 0.5) * w;
    const v = h[day.metric];
    const col = (cls, value) => { const top = y(m.value(value)); return svg('rect', { class: cls, x: x + (w - bar) / 2, y: top, width: bar, height: Math.max(1, M.t + ih - top), rx: 3 }); };
    const who = v.apps[0]?.[0];
    const g = svg('g', { class: `col${h === chosen ? ' sel' : ''}`, tabindex: 0, role: 'button', 'data-t': h.t, 'aria-pressed': String(h === chosen),
      'aria-label': `${hourOnly(h.t)}: ${t('Peak')} ${m.fmt(peak(h))}${who ? `, ${who}` : ''}` },
    svg('rect', { class: 'area', x, y: M.t, width: w, height: ih, rx: 4 }), col('peak', v.peak), col('avg', v.avg));
    const pick = () => { day.hour = h.t; hideTip(); renderDay(); };
    g.addEventListener('click', pick);
    g.addEventListener('keydown', (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); pick(); } });
    g.addEventListener('pointermove', (e) => showTip(e, `${hourOnly(h.t)} – ${hourOnly(h.t + HOUR)}`, [
      { label: t('Peak'), value: `${m.fmt(peak(h))} · ${hourOnly(v.at)}` }, { label: t('Average'), value: m.fmt(m.value(v.avg)) }, ...(who ? [{ label: t('Most used by'), value: who }] : [])]));
    g.addEventListener('pointerleave', hideTip);
    s.append(g);
  }
  s.append(svg('line', { class: 'baseline', x1: M.l, x2: W - M.r, y1: y(0), y2: y(0) }));
  if (focused) box.querySelector(`[data-t="${focused}"]`)?.focus();
  $('#day-legend').replaceChildren(
    el('span', { class: 'key' }, el('span', { class: 'swatch', style: 'background:var(--series-1)' }), t('Average')),
    el('span', { class: 'key' }, el('span', { class: 'swatch faint', style: 'background:var(--series-1)' }), t('Peak: the busiest minute')));
}

/** What was behind the chosen hour's peak. */
function dayHour(h, m) {
  if (!h) return $('#day-hour').replaceChildren();
  const v = h[day.metric];
  const max = m.value(v.peak) || 1;
  $('#day-hour').replaceChildren(
    el('h3', { class: 'sub-title' }, t('{a} – {b}: peak of {v} at {h}', { a: hourOnly(h.t), b: hourOnly(h.t + HOUR), v: m.fmt(m.value(v.peak)), h: hourOnly(v.at) })),
    el('p', { class: 'card-sub' }, v.apps.length ? (v.seconds === 60 ? t('What used the most in that minute') : t('What used the most then · average of those 5 minutes')) : t('No app stood out at that moment.')),
    el('div', { class: 'bars' }, v.apps.map(([name, used]) => el('div', { class: 'bar-row' },
      el('span', { class: 'name', title: name }, name),
      el('div', { class: 'track' }, el('div', { class: 'fill', style: `width:${Math.min(100, (m.app(used) / max) * 100)}%` })),
      el('span', { class: 'val' }, m.app(used) < 1 && day.metric !== 'memory' ? '<1%' : m.fmt(m.app(used)))))));
}

function goToDay(start) {
  day.start = Math.min(start, midnight(Date.now()));
  day.hour = null;
  loadDay();
}
$('#day-prev').addEventListener('click', () => goToDay(midnight(day.start, -1)));
$('#day-next').addEventListener('click', () => goToDay(midnight(day.start, 1)));
$('#day-today').addEventListener('click', () => goToDay(midnight(Date.now())));
$('#day-date').addEventListener('change', (e) => {
  const [y, mo, d] = e.target.value.split('-').map(Number);
  if (y > 2000) goToDay(new Date(y, mo - 1, d).getTime());
});
document.querySelectorAll('#day-metric button').forEach((b) => b.addEventListener('click', () => {
  day.metric = b.dataset.metric;
  day.hour = null;
  localStorage.setItem('macDayMetric', day.metric);
  renderDay();
}));

// ---------- data flow ----------
function addPoint(point) {
  state.history.push(point);
  const cutoff = Date.now() - 1800 * 1000;
  while (state.history.length && state.history[0].t < cutoff) state.history.shift();
}

async function loadState() {
  const data = await (await fetch('/api/mac/state')).json();
  state.history = data.history;
  if (!data.snapshot) return;
  state.snapshot = data.snapshot;
  state.lastAt = data.snapshot.t;
  render();
}

async function init() {
  await loadState();
  loadMost();
  loadHistory();
  loadDay();
  const live = $('#live');
  let opened = false;
  liveEvents('/api/mac/events', (es) => {
    es.onopen = () => live.classList.add('on');
    es.onerror = () => { live.classList.remove('on'); $('#live-text').textContent = t('Reconnecting…'); };
    es.addEventListener('sample', (e) => {
      const { snapshot, point } = JSON.parse(e.data);
      state.snapshot = snapshot;
      state.lastAt = Date.now();
      if (point && point.t !== state.history.at(-1)?.t) addPoint(point);
      if (!document.hidden) render();
    });
    if (opened) loadState(); // back from the background: fill the gap
    opened = true;
  });
}
setInterval(() => {
  const s = Math.round((Date.now() - state.lastAt) / 1000);
  if (state.lastAt) $('#live-text').textContent = s < 4 ? t('Live · every 2 s') : t('Last sample {s} s ago', { s });
}, 1000);
setInterval(() => { if (!document.hidden) loadMost(); }, 10000);

// ---------- events ----------
document.querySelectorAll('#window button').forEach((b) => b.addEventListener('click', () => {
  state.windowSec = Number(b.dataset.window);
  localStorage.setItem('window', String(state.windowSec));
  render();
  loadMost();
}));
document.querySelectorAll('#sort button').forEach((b) => b.addEventListener('click', () => {
  state.sort = b.dataset.sort;
  localStorage.setItem('sortBy', state.sort);
  render();
}));
document.querySelectorAll('#most-metric button').forEach((b) => b.addEventListener('click', () => {
  state.metric = b.dataset.metric;
  localStorage.setItem('mostMetric', state.metric);
  render();
  loadMost();
}));
document.querySelectorAll('#most-span button').forEach((b) => b.addEventListener('click', () => {
  state.span = b.dataset.span;
  localStorage.setItem('span', state.span);
  render();
  loadMost();
}));
$('#search').addEventListener('input', (e) => { state.search = e.target.value; renderGroups(state.snapshot); });
const themeBtn = $('#theme-toggle');
const syncThemeBtn = () => { themeBtn.textContent = document.documentElement.dataset.theme === 'dark' ? t('Light') : t('Dark'); };
const langBtn = $('#lang-toggle');
const syncLangBtn = () => { langBtn.textContent = lang === 'es' ? 'English' : 'Español'; };
langBtn.addEventListener('click', () => {
  setLang(lang === 'es' ? 'en' : 'es');
  applyStatic();
  syncLangBtn();
  syncThemeBtn();
  render();
  loadMost();
  renderHistory();
  renderDay();
});
themeBtn.addEventListener('click', () => {
  const next = document.documentElement.dataset.theme === 'dark' ? 'light' : 'dark';
  document.documentElement.dataset.theme = next;
  localStorage.setItem('theme', next);
  syncThemeBtn();
  render();
});
let rT = null;
window.addEventListener('resize', () => { clearTimeout(rT); rT = setTimeout(() => { render(); renderHistory(); renderDay(); }, 120); });
document.addEventListener('visibilitychange', () => { if (!document.hidden) render(); });

applyStatic();
syncLangBtn();
syncThemeBtn();
init();
