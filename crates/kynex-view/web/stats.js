// Statistics of a run, from the timeline KYNEX records: how each robot and
// machine spent its time, parts made over time and the time between them —
// as charts on the page, a CSV file for a spreadsheet, or a page to print
// or keep as a PDF.

import { tFor, tr, getLang } from './i18n.js';

const t = tFor('panels');

// What counts as at work: moving, gripping, machining, changeover setup,
// driving, turning, walking, working. Waiting, blocked and idle do not.
const BUSY = ['move', 'grip', 'cut', 'setup', 'drive', 'turn', 'walk', 'work'];

// What a timeline says, worked out: each lane's seconds and share per
// activity and at work, the moments parts were made (a machine's cut that
// ended), and the bottleneck: what was most constrained (at work + down).
export function figures(d, activities) {
  const elapsed = Math.max(d?.elapsed || 0, 0);
  const lanes = (d?.lanes || []).map((l) => {
    const totals = l.totals || {};
    const order = Object.keys(activities).filter((a) => a in totals);
    for (const a of Object.keys(totals)) if (!order.includes(a)) order.push(a);
    const shares = l.shares || {};
    const busy = BUSY.reduce((s, a) => s + (shares[a] || 0), 0);
    const down = shares.down || 0;
    return { key: l.key, name: l.name, group: l.group, totals, shares, order, busy, down };
  });
  const bottleneck = lanes.reduce(
    (best, l) => (l.busy + l.down > ((best?.busy ?? 0) + (best?.down ?? 0)) ? l : best),
    null,
  );
  // A cut followed by something else is a part made, when it ended. Of a long
  // run only the last spans are told of: how many were made is KYNEX's count.
  const made = [];
  for (const l of d?.lanes || []) {
    l.spans.forEach(([, to, a], i) => {
      if (a === 'cut' && i + 1 < l.spans.length) made.push({ at: to, lane: l.name });
    });
  }
  made.sort((a, b) => a.at - b.at);
  let [least, most] = [Infinity, 0];
  for (let i = 1; i < made.length; i++) {
    const gap = made[i].at - made[i - 1].at;
    least = Math.min(least, gap);
    most = Math.max(most, gap);
  }
  const count = made.length - 1;
  const parts = Math.max(d?.parts ?? 0, made.length);
  return {
    elapsed,
    parts,
    perHour: elapsed > 0 ? (parts / elapsed) * 3600 : 0,
    lanes,
    made,
    bottleneck,
    gaps: count > 0 ? { mean: (made[count].at - made[0].at) / count, min: least, max: most, count } : null,
  };
}

// A cell's text, never a formula: a name a spreadsheet would run as one
// (=, +, -, @ first) is kept as text with a leading '. Numbers stay numbers.
export function csvText(v) {
  const s = String(v ?? '');
  if (/^[=+\-@\t\r]/.test(s) && !/^-?\d+(\.\d+)?$/.test(s)) return `'${s}`;
  return s;
}

const pct = (x) => `${Math.round((x || 0) * 100)}%`;
const secs = (s) => (s >= 60 ? t('{m}분 {s}초', { m: Math.floor(s / 60), s: Math.round(s % 60) }) : t('{s}초', { s: s.toFixed(1) }));

// Each lane's time as one bar, its activities side by side in their colours.
export function stateChart(f, activities, escapeHtml) {
  return f.lanes
    .map((l) => {
      const parts = l.order
        .filter((a) => (l.shares[a] || 0) > 0)
        .map((a) => {
          const [label, color] = activities[a] || [a, '#555'];
          const w = (l.shares[a] * 100).toFixed(2);
          const text = l.shares[a] >= 0.08 ? pct(l.shares[a]) : '';
          return `<span style="width:${w}%;background:${color}" title="${escapeHtml(label)} ${pct(l.shares[a])} · ${secs(l.totals[a] || 0)}">${text}</span>`;
        })
        .join('');
      return `<div class="st-row"><span class="st-name" title="${escapeHtml(tr(l.name))}">${escapeHtml(tr(l.name))}</span><div class="st-bar">${parts}</div></div>`;
    })
    .join('');
}

// Parts made against time, from the start to now: a step for each cut; or,
// where a process flow ran, the parts out of it.
export function throughputChart(f, flow, { width = 560, height = 160 } = {}) {
  const series = flowed(flow) ? (flow.series ?? []) : [];
  const out = series.length > 1;
  const total = out ? flow.sunk : f.parts;
  const pad = { l: 34, r: 10, t: 10, b: 22 };
  const w = width - pad.l - pad.r;
  const h = height - pad.t - pad.b;
  const T = Math.max(out ? flow.elapsed : f.elapsed, 1e-9);
  const N = Math.max(total, 1);
  const x = (t) => pad.l + (t / T) * w;
  const y = (n) => pad.t + h - (n / N) * h;
  let path = `M${x(0)},${y(0)}`;
  if (out) {
    for (const [at, , n] of series) path += ` L${x(Math.min(at, T)).toFixed(1)},${y(n).toFixed(1)}`;
    path += ` L${x(T).toFixed(1)},${y(total).toFixed(1)}`;
  } else {
    // Those before the spans told of are at their first.
    const before = f.parts - f.made.length;
    f.made.forEach((m, i) => {
      path += ` H${x(m.at).toFixed(1)} V${y(before + i + 1).toFixed(1)}`;
    });
    path += ` H${x(T).toFixed(1)}`;
  }
  // The pace a whole run would keep: from the start to now, straight.
  const pace = total ? `<line x1="${x(0)}" y1="${y(0)}" x2="${x(T)}" y2="${y(total)}" class="st-pace"/>` : '';
  // Seconds for a short run, minutes for a longer one: six ticks or so.
  const short = T < 120;
  const unit = short ? 1 : 60;
  const span = T / unit;
  const step = (short ? [1, 2, 5, 10, 15, 30] : [1, 2, 5, 10, 15, 30, 60, 120, 240, 480]).find((s) => span / s <= 6) || 960;
  let ticks = '';
  for (let m = 0; m <= span + 1e-9; m += step) {
    ticks += `<line x1="${x(m * unit)}" y1="${pad.t + h}" x2="${x(m * unit)}" y2="${pad.t + h + 4}" class="st-axis"/><text x="${x(m * unit)}" y="${height - 6}" text-anchor="middle">${short ? t('{n}초', { n: m }) : t('{n}분', { n: m })}</text>`;
  }
  const ny = [0, Math.ceil(N / 2), N];
  for (const n of [...new Set(ny)]) {
    ticks += `<text x="${pad.l - 6}" y="${y(n) + 4}" text-anchor="end">${n}</text><line x1="${pad.l}" y1="${y(n)}" x2="${pad.l + w}" y2="${y(n)}" class="st-grid"/>`;
  }
  return `<svg class="st-chart" viewBox="0 0 ${width} ${height}" width="100%" role="img" aria-label="${t('시간에 따른 누적 완성 수')}">
    ${ticks}
    <line x1="${pad.l}" y1="${pad.t + h}" x2="${pad.l + w}" y2="${pad.t + h}" class="st-axis"/>
    ${pace}
    <path d="${path}" class="st-line"/>
  </svg>`;
}

// Whether a process flow ran: its figures say more than machines' cuts.
export const flowed = (flow) => flow && (flow.sunk > 0 || flow.on || flow.wip > 0);

// The summary as figures to show: a process flow's, if one ran — parts
// out, an hour, in process, lead time — else the machines'; and the
// bottleneck.
export function summary(f, flow) {
  const n = (v) => t('{n}개', { n: v });
  const out = [[t('경과 시간'), secs(f.elapsed)]];
  if (flowed(flow)) {
    out.push(
      [t('배출'), n(flow.sunk)],
      [t('시간당'), n(flow.per_hour.toFixed(1))],
      [t('공정 중 (WIP)'), n(flow.wip)],
      [t('평균 / 최대 WIP'), flow.wip_mean != null ? `${flow.wip_mean.toFixed(1)} / ${flow.wip_most}` : '—'],
      [t('리드타임 평균'), flow.lead_mean != null ? secs(flow.lead_mean) : '—'],
      [t('리드타임 최소 / 최대'), flow.lead_min != null ? `${secs(flow.lead_min)} / ${secs(flow.lead_max)}` : '—'],
    );
  } else {
    out.push(
      [t('완성'), n(f.parts)],
      [t('시간당'), n(f.perHour.toFixed(1))],
      [t('완성 간격 (평균)'), f.gaps ? secs(f.gaps.mean) : '—'],
      [t('간격 최소 / 최대'), f.gaps ? `${secs(f.gaps.min)} / ${secs(f.gaps.max)}` : '—'],
    );
  }
  const bnText = f.bottleneck
    ? f.bottleneck.down > 0.005
      ? `${tr(f.bottleneck.name)} (${pct(f.bottleneck.busy)} + ${t('고장')} ${pct(f.bottleneck.down)})`
      : `${tr(f.bottleneck.name)} (${pct(f.bottleneck.busy)})`
    : '—';
  out.push([t('병목'), bnText]);
  return out;
}

// One line over time: `points` [t, value], against `t` from 0 to its
// last, the value from 0 to its most.
function lineChart(points, { width = 520, height = 130, unit = '' } = {}) {
  if (points.length < 2) return '';
  const pad = { l: 34, r: 10, t: 8, b: 20 };
  const w = width - pad.l - pad.r;
  const h = height - pad.t - pad.b;
  const T = Math.max(points[points.length - 1][0], 1e-9);
  const V = Math.max(1e-9, ...points.map((p) => p[1]));
  const x = (t) => pad.l + (t / T) * w;
  const y = (v) => pad.t + h - (v / V) * h;
  const path = points.map((p, i) => `${i ? 'L' : 'M'}${x(p[0]).toFixed(1)},${y(p[1]).toFixed(1)}`).join(' ');
  const minutes = T / 60;
  const step = [1, 2, 5, 10, 15, 30, 60, 120, 240, 480].find((s) => minutes / s <= 6) || 960;
  let ticks = '';
  for (let m = 0; m <= minutes + 1e-9; m += step) {
    ticks += `<text x="${x(m * 60)}" y="${height - 5}" text-anchor="middle">${t('{n}분', { n: m })}</text>`;
  }
  ticks += `<text x="${pad.l - 6}" y="${y(V) + 4}" text-anchor="end">${Math.round(V)}${unit}</text><text x="${pad.l - 6}" y="${y(0) + 4}" text-anchor="end">0</text><line x1="${pad.l}" y1="${y(V)}" x2="${pad.l + w}" y2="${y(V)}" class="st-grid"/>`;
  return `<svg class="st-chart" viewBox="0 0 ${width} ${height}" width="100%">${ticks}<line x1="${pad.l}" y1="${y(0)}" x2="${pad.l + w}" y2="${y(0)}" class="st-axis"/><path d="${path}" class="st-line"/></svg>`;
}

// Of a part's time in the flow: what it was at, in the colours the timeline
// has for the same, stepped to stand apart on its dark ground.
const SPENT = [
  ['worked', t('가공·작업'), '#199e70'],
  ['carried', t('운반·이동'), '#8a6cf0'],
  ['waited', t('기다림'), '#c98500'],
];

// How parts' times in the flow are spread: a bar for each stretch of time,
// and where half, nine in ten and nineteen in twenty were through.
function leadChart(lead, { width = 520, height = 150 } = {}) {
  const { from, each, counts, over = 0 } = lead.bars;
  if (counts.length < 2 || !(each > 0)) return `<p class="muted">${t('모든 부품의 리드타임이 거의 같습니다 ({s})', { s: secs(lead.p50) })}</p>`;
  const pad = { l: 34, r: 10, t: 24, b: 20 };
  const w = width - pad.l - pad.r;
  const h = height - pad.t - pad.b;
  const all = counts.reduce((s, n) => s + n, 0) + over;
  const most = Math.max(...counts, over);
  // The few that took far longer are one bar past the rest, a gap between.
  const slots = counts.length + (over ? 1.5 : 0);
  const step = w / slots;
  const end = from + each * counts.length;
  const x = (s) => pad.l + ((s - from) / each) * step;
  const bars = (over ? [...counts, over] : counts)
    .map((n, at) => {
      const rest = at === counts.length;
      const i = rest ? at + 0.5 : at;
      const tall = (n / most) * h;
      const range = rest ? t('{s} 넘음', { s: secs(end) }) : `${secs(from + i * each)} – ${secs(from + (i + 1) * each)}`;
      const says = `${range}: ${t('{n}개', { n })} (${pct(n / all)})`;
      return `<g><title>${says}</title><rect x="${(pad.l + i * step).toFixed(1)}" y="${pad.t}" width="${step.toFixed(1)}" height="${h}" fill="transparent"/>${
        n ? `<rect x="${(pad.l + i * step + 1).toFixed(1)}" y="${(pad.t + h - tall).toFixed(1)}" width="${Math.max(1, step - 2).toFixed(1)}" height="${tall.toFixed(1)}" rx="${Math.min(3, step / 4).toFixed(1)}" class="st-column${rest ? ' rest' : ''}"/>` : ''
      }</g>`;
    })
    .join('');
  // Their names beside one another, however near the lines are to each
  // other or to the end.
  const lines = [
    ['P50', lead.p50],
    ['P90', lead.p90],
    ['P95', lead.p95],
  ].map(([name, s]) => ({ name, at: Math.min(Math.max(x(s), pad.l), pad.l + w) }));
  let free = pad.l;
  for (const m of lines) free = (m.left = Math.max(m.at - 14, free)) + 30;
  let edge = pad.l + w - 26;
  for (const m of [...lines].reverse()) edge = (m.left = Math.min(m.left, edge)) - 30;
  const marks = lines
    .map((m) => `<line x1="${m.at.toFixed(1)}" y1="${pad.t - 4}" x2="${m.at.toFixed(1)}" y2="${pad.t + h}" class="st-pace"/><text x="${m.left.toFixed(1)}" y="${pad.t - 9}">${m.name}</text>`)
    .join('');
  const last = step * counts.length;
  const ticks =
    [0, 0.5, 1]
      .map((k) => `<text x="${(pad.l + k * last).toFixed(1)}" y="${height - 5}" text-anchor="${k === 0 ? 'start' : k === 1 && !over ? 'end' : 'middle'}">${secs(from + k * each * counts.length)}</text>`)
      .join('') + (over ? `<text x="${pad.l + w}" y="${(pad.t + h - (over / most) * h - 4).toFixed(1)}" text-anchor="end">${t('넘음 {n}', { n: over })}</text>` : '');
  return `<svg class="st-chart" viewBox="0 0 ${width} ${height}" width="100%" role="img" aria-label="${t('리드타임 분포')}">
    <line x1="${pad.l}" y1="${pad.t}" x2="${pad.l + w}" y2="${pad.t}" class="st-grid"/><text x="${pad.l - 6}" y="${pad.t + 4}" text-anchor="end">${most}</text>
    ${bars}<line x1="${pad.l}" y1="${pad.t + h}" x2="${pad.l + w}" y2="${pad.t + h}" class="st-axis"/>${marks}${ticks}</svg>`;
}

// What a part's time went on, as one bar with its key.
function spentBar(lead) {
  const total = SPENT.reduce((s, [k]) => s + lead[k], 0);
  if (!(total > 0)) return '';
  const share = (k) => lead[k] / total;
  return `<div class="st-bar st-spent">${SPENT.filter(([k]) => lead[k] > 0)
    .map(([k, label, color]) => `<span style="width:${(share(k) * 100).toFixed(2)}%;background:${color}" title="${label} ${pct(share(k))} · ${secs(lead[k])}">${share(k) >= 0.08 ? pct(share(k)) : ''}</span>`)
    .join('')}</div><div class="tl-legend">${SPENT.map(([k, label, color]) => `<span><i style="background:${color}"></i>${label} ${secs(lead[k])}</span>`).join('')}</div>`;
}

// What stood at each piece of the flow over the run, the fullest first.
function heldTable(flow, escapeHtml) {
  const rows = (flow.held ?? []).filter((h) => h.most > 0).sort((a, b) => b.full - a.full || b.mean - a.mean);
  if (!rows.length) return '';
  return `<section><h3>${t('대기 재공')} <span class="muted">· ${t('가득 찬 시간이 길면 앞 공정이 막힙니다')}</span></h3><table class="st-table"><thead><tr><th>${t('위치')}</th><th title="${t('작업 중인 부품도 셉니다')}">${t('평균')}</th><th title="${t('작업 중인 부품도 셉니다')}">${t('최대')}</th><th title="${t('다 됐지만 AMR·사람·로봇이나 다음 자리를 기다리는 부품 (평균). 많으면 운반이 모자랍니다')}">${t('운반 대기')}</th><th title="${t('스테이션은 작업 자리를 뺀 앞쪽 대기 자리입니다')}">${t('대기 자리')}</th><th>${t('가득 찬 시간')}</th></tr></thead><tbody>${rows
    .map((h) => `<tr><td>${escapeHtml(tr(h.name))}</td><td>${h.mean.toFixed(1)}</td><td>${h.most}</td><td>${h.leaving > 0.005 ? h.leaving.toFixed(1) : '—'}</td><td>${h.capacity || '—'}</td><td>${pct(h.full)}</td></tr>`)
    .join('')}</tbody></table></section>`;
}

// The power the line drew, what it cost and gave off, and who drew most.
function powerCards(flow, escapeHtml) {
  const p = flow.power;
  if (!p) return '';
  const kwh = (x) => `${x >= 100 ? Math.round(x).toLocaleString('ko-KR') : x.toFixed(x >= 1 ? 1 : 3)} kWh`;
  const cards = [
    [t('전력량'), `${kwh(p.kwh)} (${t('평균')} ${p.mean_kw.toFixed(1)} kW)`],
    [t('개당 전력'), p.per_part != null ? kwh(p.per_part) : '—'],
    [t('전기 요금'), t('{n}원', { n: Math.round(p.cost).toLocaleString('ko-KR') })],
    [t('CO₂ 배출'), `${p.carbon.toFixed(1)} kg${p.carbon_per_part != null ? ` (${t('개당')} ${p.carbon_per_part.toFixed(3)} kg)` : ''}`],
    [t('가장 많이 쓴 곳'), (p.by ?? []).slice(0, 3).map((x) => `${tr(x.name)} ${pct(p.kwh > 0 ? x.kwh / p.kwh : 0)}`).join(', ')],
  ];
  return `<section><h3>${t('전력')} <span class="muted">· ${t('{tariff}원/kWh, {factor} kgCO₂/kWh', { tariff: p.tariff, factor: p.factor })}</span></h3><div class="st-cards">${cards
    .map(([k, v]) => `<div><span>${escapeHtml(k)}</span><b class="num">${escapeHtml(v)}</b></div>`)
    .join('')}</div></section>`;
}

// What a process flow's run was like, past its counts: how long parts took
// and on what, where they stood, and the power drawn.
export function flowSections(flow, escapeHtml) {
  if (!flowed(flow)) return '';
  const lead = flow.lead;
  const times = lead
    ? `<div class="st-cols"><section><h3>${t('리드타임 분포')} <span class="muted">· P50 ${secs(lead.p50)} · P90 ${secs(lead.p90)} · P95 ${secs(lead.p95)}</span></h3>${leadChart(lead)}</section>
      <section><h3>${t('부품 하나의 시간')} <span class="muted">· ${t('실제 작업 비율 {pct}', { pct: `${(lead.efficiency * 100).toFixed(1)}%` })}</span></h3>${spentBar(lead)}</section></div>`
    : '';
  return `${times}${heldTable(flow, escapeHtml)}${powerCards(flow, escapeHtml)}`;
}

// A figure over the run, a stretch at a time, settling: what is before
// `warmup` shaded, the mean of the rest across it.
export function settleChart(values, each, warmup, { width = 520, height = 130 } = {}) {
  if (!values || values.length < 2) return '';
  const pad = { l: 40, r: 10, t: 10, b: 20 };
  const w = width - pad.l - pad.r;
  const h = height - pad.t - pad.b;
  const T = values.length * each;
  const top = Math.max(1e-9, ...values);
  const x = (s) => pad.l + (s / T) * w;
  const y = (v) => pad.t + h - (v / top) * h;
  const at = (i) => (i + 0.5) * each;
  const line = values.map((v, i) => `${i ? 'L' : 'M'}${x(at(i)).toFixed(1)},${y(v).toFixed(1)}`).join(' ');
  const rest = warmup == null ? [] : values.filter((_, i) => i * each >= warmup - 1e-6);
  const mean = rest.length ? rest.reduce((s, v) => s + v, 0) / rest.length : null;
  const shade = warmup > 0 ? `<rect x="${pad.l}" y="${pad.t}" width="${(x(warmup) - pad.l).toFixed(1)}" height="${h}" class="st-shade"/>` : '';
  const level = mean != null ? `<line x1="${x(warmup || 0).toFixed(1)}" y1="${y(mean).toFixed(1)}" x2="${pad.l + w}" y2="${y(mean).toFixed(1)}" class="st-pace"/>` : '';
  const n = (v) => (v >= 100 ? Math.round(v) : Number(v.toFixed(1)));
  const over = values
    .map((v, i) => `<rect x="${x(i * each).toFixed(1)}" y="${pad.t}" width="${(w / values.length).toFixed(1)}" height="${h}" fill="transparent"><title>${t('{n}분', { n: Number((at(i) / 60).toFixed(1)) })}: ${n(v)}</title></rect>`)
    .join('');
  const hours = T >= 7200;
  const ticks = [0, 0.25, 0.5, 0.75, 1]
    .map((k) => `<text x="${pad.l + k * w}" y="${height - 5}" text-anchor="${k === 1 ? 'end' : 'middle'}">${hours ? t('{n}시간', { n: Number(((k * T) / 3600).toFixed(1)) }) : t('{n}분', { n: Math.round((k * T) / 60) })}</text>`)
    .join('');
  return `<svg class="st-chart" viewBox="0 0 ${width} ${height}" width="100%" role="img">${shade}<line x1="${pad.l}" y1="${pad.t}" x2="${pad.l + w}" y2="${pad.t}" class="st-grid"/><text x="${pad.l - 6}" y="${pad.t + 4}" text-anchor="end">${n(top)}</text><text x="${pad.l - 6}" y="${pad.t + h}" text-anchor="end">0</text><line x1="${pad.l}" y1="${pad.t + h}" x2="${pad.l + w}" y2="${pad.t + h}" class="st-axis"/>${level}<path d="${line}" class="st-line"/>${ticks}${over}</svg>`;
}

// A process flow over time: its parts in process, and parts out an hour
// (over each stretch between samples, smoothed over a few).
export function seriesCharts(flow) {
  const s = flow?.series ?? [];
  if (s.length < 3) return '';
  const wip = s.map(([t, w]) => [t, w]);
  const rate = [];
  const k = Math.max(1, Math.round(s.length / 30));
  for (let i = k; i < s.length; i++) {
    const dt = s[i][0] - s[i - k][0];
    if (dt > 0) rate.push([s[i][0], ((s[i][2] - s[i - k][2]) / dt) * 3600]);
  }
  return `<div class="st-cols"><section><h3>${t('공정 중 (WIP) 추이')}</h3>${lineChart(wip, { unit: t('개') })}</section><section><h3>${t('시간당 배출 추이')}</h3>${lineChart(rate, { unit: '' })}</section></div>`;
}

// A sweep's parts an hour at each value tried, with its 95 % interval.
export function sweepChart(runs, { width = 520, height = 150 } = {}) {
  const ok = runs.filter((r) => r.ok !== false);
  if (ok.length < 2) return '';
  const pad = { l: 40, r: 12, t: 10, b: 22 };
  const w = width - pad.l - pad.r;
  const h = height - pad.t - pad.b;
  const top = Math.max(1e-9, ...ok.map((r) => r.per_hour + (r.per_hour_ci || 0)));
  const x = (i) => pad.l + (ok.length === 1 ? w / 2 : (i / (ok.length - 1)) * w);
  const y = (v) => pad.t + h - (v / top) * h;
  const path = ok.map((r, i) => `${i ? 'L' : 'M'}${x(i).toFixed(1)},${y(r.per_hour).toFixed(1)}`).join(' ');
  const marks = ok
    .map((r, i) => {
      const ci = r.per_hour_ci || 0;
      const bar = ci > 0 ? `<line x1="${x(i)}" y1="${y(r.per_hour + ci)}" x2="${x(i)}" y2="${y(Math.max(0, r.per_hour - ci))}" class="st-axis"/>` : '';
      return `${bar}<circle cx="${x(i)}" cy="${y(r.per_hour)}" r="3" class="st-dot"/><text x="${x(i)}" y="${height - 6}" text-anchor="middle">${r.shown}</text>`;
    })
    .join('');
  return `<svg class="st-chart" viewBox="0 0 ${width} ${height}" width="100%"><text x="${pad.l - 6}" y="${y(top) + 4}" text-anchor="end">${Math.round(top)}</text><text x="${pad.l - 6}" y="${y(0) + 4}" text-anchor="end">0</text><line x1="${pad.l}" y1="${y(0)}" x2="${pad.l + w}" y2="${y(0)}" class="st-axis"/><path d="${path}" class="st-line"/>${marks}</svg>`;
}

// What the line costs: invested, an hour (write-off and wages), a part, and
// the years to pay it back.
export function costCards(flow, escapeHtml) {
  const c = flow?.cost;
  if (!c || (!c.investment && !c.wages)) return '';
  const won = (x) => t('{n}원', { n: (Math.round(x) || 0).toLocaleString('ko-KR') });
  const cards = [
    [t('투자비'), t('{n}만원', { n: Math.round(c.investment).toLocaleString('ko-KR') })],
    [t('시간당 비용'), c.power > 0 ? t('{total} (감가 {writeOff} + 인건비 {wages} + 전기 {power})', { total: won(c.per_hour), writeOff: won(c.write_off), wages: won(c.wages), power: won(c.power) }) : t('{total} (감가 {writeOff} + 인건비 {wages})', { total: won(c.per_hour), writeOff: won(c.write_off), wages: won(c.wages) })],
    [t('개당 원가'), c.per_part != null ? won(c.per_part) : '—'],
    [t('회수 기간'), c.payback != null ? t('{n}년', { n: c.payback.toFixed(1) }) : c.margin ? t('벌어 오는 돈이 인건비보다 적음') : t('부품당 이익을 넣으면')],
  ];
  return `<section><h3>${t('비용')} <span class="muted">· ${t('연간 {hours}시간, {years}년 감가', { hours: c.hours, years: c.years })}</span></h3><div class="st-cards">${cards
    .map(([k, v]) => `<div><span>${escapeHtml(k)}</span><b class="num">${escapeHtml(v)}</b></div>`)
    .join('')}</div></section>`;
}

// Each station's OEE — availability × performance × quality — and its
// parts good and scrapped, when a process flow ran.
export function oeeTable(flow, escapeHtml) {
  const rows = (flow?.stations ?? []).filter((s) => s.good + s.bad > 0 || (s.blocked ?? 0) + (s.starved ?? 0) > 0);
  if (!rows.length) return '';
  return `<section><h3>${t('스테이션 OEE')} <span class="muted">· ${t('가용성 × 성능 × 품질 · 막힘/결핍')}</span></h3><table class="st-table"><thead><tr><th>${t('스테이션')}</th><th>OEE</th><th>${t('가용성')}</th><th>${t('성능')}</th><th>${t('품질')}</th><th>${t('막힘')}</th><th>${t('결핍')}</th><th>${t('양품')}</th><th>${t('불량')}</th></tr></thead><tbody>${rows
    .map(
      (s) =>
        `<tr><td>${escapeHtml(tr(s.name))}</td><td><b>${pct(s.oee)}</b></td><td>${pct(s.availability)}</td><td>${pct(s.performance)}</td><td>${pct(s.quality)}</td><td>${pct(s.blocked)}</td><td>${pct(s.starved)}</td><td>${s.good}</td><td>${s.bad}</td></tr>`,
    )
    .join('')}</tbody></table></section>`;
}

// Each lane's shares: at work, blocked, waiting, idle — the table.
export function laneTable(f, escapeHtml) {
  const row = (l) => {
    const s = l.shares;
    const wait = (s.wait || 0) + (s.pause || 0);
    const top = f.bottleneck && l.key === f.bottleneck.key;
    return `<tr${top ? ' class="st-top"' : ''}><td>${escapeHtml(tr(l.name))}${top ? ` <span class="st-tag">${t('병목')}</span>` : ''}</td><td>${pct(l.busy)}</td><td>${pct(s.blocked)}</td><td>${pct(wait)}</td><td>${pct(s.idle)}</td></tr>`;
  };
  return `<table class="st-table"><thead><tr><th>${t('장비·사람')}</th><th>${t('작업')}</th><th>${t('막힘')}</th><th>${t('대기')}</th><th>${t('쉼')}</th></tr></thead><tbody>${[...f.lanes]
    .sort((a, b) => b.busy - a.busy)
    .map(row)
    .join('')}</tbody></table>`;
}

// The whole of it as CSV: the summary, each lane's seconds and share per
// activity, the parts made, and every span — for a spreadsheet.
export function csv(d, activities, flow) {
  const f = figures(d, activities);
  const q = (v) => {
    const s = csvText(v);
    return /[",\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
  };
  const row = (...cells) => cells.map(q).join(',');
  const label = (a) => activities[a]?.[0] ?? a;
  const used = [...new Set(f.lanes.flatMap((l) => l.order))];
  const lines = [
    row(t('KYNEX 통계')),
    row(t('경과 시간 (s)'), f.elapsed.toFixed(2)),
    row(t('완성 (개)'), f.parts),
    row(t('시간당 (개)'), f.perHour.toFixed(2)),
    row(t('완성 간격 평균 (s)'), f.gaps ? f.gaps.mean.toFixed(2) : ''),
    row(t('완성 간격 최소 (s)'), f.gaps ? f.gaps.min.toFixed(2) : ''),
    row(t('완성 간격 최대 (s)'), f.gaps ? f.gaps.max.toFixed(2) : ''),
    row(t('병목'), f.bottleneck ? tr(f.bottleneck.name) : '', f.bottleneck ? (f.bottleneck.busy * 100).toFixed(1) : ''),
    ...(flowed(flow)
      ? [
          row(t('공정 흐름 배출 (개)'), flow.sunk),
          row(t('공정 흐름 시간당 (개)'), flow.per_hour.toFixed(2)),
          row(t('공정 중 (개)'), flow.wip),
          row(t('리드타임 평균 (s)'), flow.lead_mean != null ? flow.lead_mean.toFixed(2) : ''),
          row(t('리드타임 최소 (s)'), flow.lead_min != null ? flow.lead_min.toFixed(2) : ''),
          row(t('리드타임 최대 (s)'), flow.lead_max != null ? flow.lead_max.toFixed(2) : ''),
          row(t('평균 WIP'), flow.wip_mean != null ? flow.wip_mean.toFixed(2) : ''),
          row(t('최대 WIP'), flow.wip_most ?? ''),
          ...(flow.lead
            ? [
                row(t('리드타임 P50 (s)'), flow.lead.p50.toFixed(2)),
                row(t('리드타임 P90 (s)'), flow.lead.p90.toFixed(2)),
                row(t('리드타임 P95 (s)'), flow.lead.p95.toFixed(2)),
                ...SPENT.map(([k, label]) => row(t('개당 {what} (s)', { what: label }), flow.lead[k].toFixed(2))),
                row(t('실제 작업 비율 (%)'), (flow.lead.efficiency * 100).toFixed(2)),
              ]
            : []),
          ...(flow.power
            ? [
                row(t('전력량 (kWh)'), flow.power.kwh.toFixed(3)),
                row(t('개당 전력 (kWh)'), flow.power.per_part != null ? flow.power.per_part.toFixed(4) : ''),
                row(t('전기 요금 (원)'), flow.power.cost.toFixed(0)),
                row(t('CO₂ 배출 (kg)'), flow.power.carbon.toFixed(3)),
              ]
            : []),
          row(t('불량 (개)'), flow.scrapped ?? 0),
          ...(flow.cost && (flow.cost.investment || flow.cost.wages)
            ? [
                row(t('투자비 (만원)'), flow.cost.investment),
                row(t('시간당 비용 (원)'), flow.cost.per_hour.toFixed(0)),
                row(t('개당 원가 (원)'), flow.cost.per_part != null ? flow.cost.per_part.toFixed(1) : ''),
                row(t('회수 기간 (년)'), flow.cost.payback != null ? flow.cost.payback.toFixed(2) : ''),
              ]
            : []),
          ...(flow.orders
            ? [
                row(t('주문 (건)'), flow.orders.total),
                row(t('주문 완료 (건)'), flow.orders.done),
                row(t('납기 준수 (건)'), flow.orders.on_time),
                row(t('평균 지연 (s)'), flow.orders.late_mean != null ? flow.orders.late_mean.toFixed(1) : ''),
              ]
            : []),
          '',
          row(t('스테이션'), 'OEE (%)', t('가용성 (%)'), t('성능 (%)'), t('품질 (%)'), t('양품'), t('불량')),
          ...(flow.stations ?? []).map((s) =>
            row(tr(s.name), (s.oee * 100).toFixed(1), (s.availability * 100).toFixed(1), (s.performance * 100).toFixed(1), (s.quality * 100).toFixed(1), s.good, s.bad),
          ),
          '',
          row(t('대기 재공'), t('평균'), t('최대'), t('운반 대기'), t('대기 자리'), t('가득 찬 시간 (%)')),
          ...(flow.held ?? []).map((h) => row(tr(h.name), h.mean.toFixed(3), h.most, h.leaving.toFixed(3), h.capacity || '', (h.full * 100).toFixed(1))),
          ...(flow.power ? ['', row(t('전력 사용처'), 'kWh'), ...flow.power.by.map((x) => row(tr(x.name), x.kwh.toFixed(3)))] : []),
        ]
      : []),
    '',
    row(t('장비'), t('구분'), t('작업 (%)'), ...used.flatMap((a) => [`${label(a)} (s)`, `${label(a)} (%)`])),
    ...f.lanes.map((l) =>
      row(
        tr(l.name),
        l.group === 'machine' ? t('장비') : t('로봇'),
        (l.busy * 100).toFixed(1),
        ...used.flatMap((a) => [(l.totals[a] || 0).toFixed(2), ((l.shares[a] || 0) * 100).toFixed(1)]),
      ),
    ),
    '',
    row(t('완성 시각 (s)'), t('장비')),
    ...f.made.map((m) => row(m.at.toFixed(2), tr(m.lane))),
    '',
    row(t('장비'), t('시작 (s)'), t('끝 (s)'), t('시간 (s)'), t('상태')),
    ...(d?.lanes || []).flatMap((l) =>
      l.spans.map(([from, to, a]) => row(tr(l.name), from.toFixed(2), to.toFixed(2), (to - from).toFixed(2), label(a))),
    ),
  ];
  // With its byte order mark, so a spreadsheet reads the Korean as such.
  return `﻿${lines.join('\r\n')}\r\n`;
}

// A page of it to print, or keep as a PDF.
export function reportHtml(d, activities, escapeHtml, title, flow) {
  const f = figures(d, activities);
  const legend = Object.entries(activities)
    .filter(([a]) => f.lanes.some((l) => (l.shares[a] || 0) > 0))
    .map(([, [label, color]]) => `<span><i style="background:${color}"></i>${escapeHtml(label)}</span>`)
    .join('');
  const used = [...new Set(f.lanes.flatMap((l) => l.order))];
  const rows = f.lanes
    .map(
      (l) =>
        `<tr><td>${escapeHtml(tr(l.name))}</td>${used.map((a) => `<td>${pct(l.shares[a])}<small> ${secs(l.totals[a] || 0)}</small></td>`).join('')}</tr>`,
    )
    .join('');
  const en = getLang() === 'en';
  const when = new Date().toLocaleString(en ? 'en-US' : 'ko-KR');
  return `<!doctype html><html lang="${en ? 'en' : 'ko'}"><head><meta charset="utf-8"><title>${escapeHtml(title)}</title>
<style>
  body { font: 13px/1.5 system-ui, 'Malgun Gothic', sans-serif; color: #1b1f24; margin: 24px; }
  h1 { font-size: 20px; margin: 0 0 2px; } h2 { font-size: 15px; margin: 22px 0 8px; }
  .muted { color: #6b7380; }
  .cards { display: flex; flex-wrap: wrap; gap: 10px; }
  .cards div { border: 1px solid #d8dde4; border-radius: 6px; padding: 8px 12px; min-width: 120px; }
  .cards b { display: block; font-size: 17px; }
  .st-row { display: flex; align-items: center; gap: 8px; margin: 4px 0; }
  .st-name { width: 160px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .st-bar { flex: 1; display: flex; height: 18px; border-radius: 3px; overflow: hidden; background: #eef1f4; }
  .st-bar span { display: flex; align-items: center; justify-content: center; color: #fff; font-size: 10.5px; -webkit-print-color-adjust: exact; print-color-adjust: exact; }
  .legend { display: flex; flex-wrap: wrap; gap: 12px; margin-top: 6px; font-size: 12px; }
  .legend i { display: inline-block; width: 10px; height: 10px; border-radius: 2px; margin-right: 4px; -webkit-print-color-adjust: exact; print-color-adjust: exact; }
  .st-chart text { font-size: 10px; fill: #6b7380; }
  .st-line { fill: none; stroke: #2f7de1; stroke-width: 2; }
  .st-pace { stroke: #9aa3ad; stroke-dasharray: 4 4; }
  .st-axis { stroke: #9aa3ad; } .st-grid { stroke: #e6e9ed; }
  table { border-collapse: collapse; width: 100%; } th, td { border-bottom: 1px solid #e3e7ec; padding: 4px 6px; text-align: left; }
  td small { color: #6b7380; }
  .st-top td { font-weight: 600; }
  .st-column { fill: #2f7de1; }
  .st-cols section { margin-top: 14px; } section h3 { font-size: 15px; margin: 22px 0 8px; }
  .st-cards { display: flex; flex-wrap: wrap; gap: 10px; }
  .st-cards div { border: 1px solid #d8dde4; border-radius: 6px; padding: 6px 12px; } .st-cards span { display: block; color: #6b7380; font-size: 12px; }
  .tl-legend { display: flex; gap: 14px; margin-top: 6px; font-size: 12px; } .tl-legend i { display: inline-block; width: 10px; height: 10px; border-radius: 2px; margin-right: 4px; -webkit-print-color-adjust: exact; print-color-adjust: exact; }
  .st-tag { font-size: 11px; color: #b4441f; border: 1px solid #b4441f; border-radius: 3px; padding: 0 4px; }
  .print { position: fixed; top: 16px; right: 24px; padding: 6px 14px; }
  @media print { .print { display: none; } body { margin: 10mm; } h2 { break-after: avoid; } tr { break-inside: avoid; } }
</style></head><body>
<button class="print" onclick="print()">${t('인쇄 / PDF로 저장')}</button>
<h1>${escapeHtml(title)}</h1>
<p class="muted">${t('KYNEX 시뮬레이션 통계')} · ${escapeHtml(when)}</p>
<div class="cards">${summary(f, flow)
    .map(([k, v]) => `<div><span class="muted">${escapeHtml(k)}</span><b>${escapeHtml(v)}</b></div>`)
    .join('')}</div>
<h2>${t('장비별 상태')}</h2>
${stateChart(f, activities, escapeHtml)}
<div class="legend">${legend}</div>
<h2>${t('누적 완성 수')}</h2>
${throughputChart(f, flow, { width: 680, height: 200 })}
<p class="muted">${t('점선: 처음부터 지금까지의 평균 속도')}</p>
${flowSections(flow, escapeHtml)}
<h2>${t('작업·막힘·대기')}</h2>
${laneTable(f, escapeHtml)}
${oeeTable(flow, escapeHtml).replace('<section><h3>', '<h2>').replace('</h3>', '</h2>').replace('</section>', '')}
<h2>${t('장비별 시간')}</h2>
<table><thead><tr><th>${t('장비')}</th>${used.map((a) => `<th>${escapeHtml(activities[a]?.[0] ?? a)}</th>`).join('')}</tr></thead><tbody>${rows}</tbody></table>
</body></html>`;
}
