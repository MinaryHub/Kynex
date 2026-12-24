// The timeline: what the robot and each machine did while the program ran,
// as a Gantt chart over the run, with how much of it each machine was
// cutting, how much the robot worked and waited, and the parts made an
// hour. KYNEX records it (the `timeline` event); this draws it.
//
// Beside it, scenarios: the cell saved as it stands, several times over —
// one CNC machine, two, another gripper — run for hours away from the view
// and compared (the `scenarios` event).

import { costCards, csv, csvText, figures, flowed, flowSections, laneTable, oeeTable, reportHtml, seriesCharts, settleChart, stateChart, summary, sweepChart, throughputChart } from './stats.js';
import { FIELDS } from './cell.js';
import { tFor, tr } from './i18n.js';
import { post, saveBlob } from './ui.js';

const t = tFor('panels');

// Hands `text` to the browser (or Android export bridge) as a file called `name`.
function download(name, text, type) {
  saveBlob(text, name, type);
}

// Today and now, for a file's name: 20261016-1530.
function stamp() {
  const d = new Date();
  const p = (n) => String(n).padStart(2, '0');
  return `${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}`;
}


const ACTIVITIES = {
  move: [t('이동'), '#5aa9ff'],
  grip: [t('그리퍼'), '#ff8a3d'],
  wait: [t('신호 대기'), '#f2b53c'],
  pause: [t('시간 대기'), '#8a93a1'],
  alarm: [t('알람'), '#ff5f5f'],
  cut: [t('가공'), '#3fcf8e'],
  setup: [t('품종 교체'), '#e8833a'],
  door: [t('문 개폐'), '#7d8fa6'],
  blocked: [t('언로드 대기'), '#e0a43a'],
  drive: [t('주행'), '#9b7bff'],
  walk: [t('보행'), '#c08bff'],
  down: [t('고장'), '#d9534f'],
  maint: [t('보전'), '#4f8fd9'],
  rest: [t('휴식'), '#556070'],
  charge: [t('충전'), '#d4b83a'],
  off: [t('근무 외'), '#3a3f48'],
  work: [t('작업'), '#2fbfa0'],
  idle: [t('쉼'), '#2f353f'],
};

const pct = (v) => `${Math.round((v || 0) * 100)}%`;

function clock(s) {
  const m = Math.floor(s / 60);
  return `${m}:${String(Math.floor(s % 60)).padStart(2, '0')}`;
}

// The bars of a lane as drawn: what is thinner than a hair of the track goes
// into one bar with its neighbours, of what filled most of it, so that a day
// of short cycles does not draw thousands.
const HAIR = 1 / 1200;
export function drawn(spans, total) {
  const least = total * HAIR;
  const out = [];
  let thin = null;
  const close = () => {
    if (!thin) return;
    const [a] = [...thin.by].sort((x, y) => y[1] - x[1])[0];
    out.push([thin.from, thin.to, a, thin.n]);
    thin = null;
  };
  for (const [from, to, a] of spans) {
    // An alarm stops the run where it happens: it shows as a mark.
    if (a === 'alarm') {
      close();
      out.push([from, to, a, 1]);
      continue;
    }
    if (to <= from) continue;
    if (to - from >= least) {
      close();
      out.push([from, to, a, 1]);
      continue;
    }
    thin ??= { from, to, by: new Map(), n: 0 };
    thin.to = to;
    thin.n += 1;
    thin.by.set(a, (thin.by.get(a) || 0) + to - from);
    if (thin.to - thin.from >= least) close();
  }
  close();
  return out;
}

const mean = (list, key) => (list?.length ? list.reduce((s, x) => s + (x[key] || 0), 0) / list.length : 0);

export class TimelinePanel {
  // ctx: { escapeHtml, toast, toggle(on), refuseWhileRunning?() }
  constructor(ctx) {
    this.ctx = ctx;
    this.box = document.getElementById('timeline');
    this.data = null;
    this.scenarios = { list: [], compared: [], comparing: false };
    this.tab = 'timeline';
    document.getElementById('tl-close').addEventListener('click', () => this.ctx.toggle(false));
    for (const b of this.box.querySelectorAll('[data-tl-tab]')) {
      b.addEventListener('click', () => this.showTab(b.dataset.tlTab));
    }
    document.getElementById('sc-save').addEventListener('click', () => {
      const name = document.getElementById('sc-name');
      this.send({ action: 'save', name: name.value }, () => {
        this.ctx.toast(t('시나리오를 저장했습니다'));
        name.value = '';
      });
    });
    document.getElementById('sc-name').addEventListener('keydown', (e) => {
      if (e.key === 'Enter') document.getElementById('sc-save').click();
      e.stopPropagation();
    });
    document.getElementById('sc-run').addEventListener('click', () => {
      // Nothing saved: said so, not a button that does nothing.
      if (!this.scenarios.list.length) return this.ctx.toast(t('먼저 현재 구성 저장으로 시나리오를 저장하세요'));
      this.send({
        action: 'run',
        ...this.how(),
      });
    });
    document.getElementById('sc-stop').addEventListener('click', () => this.send({ action: 'stop' }));
    document.getElementById('sc-list').addEventListener('click', (e) => {
      const b = e.target.closest('[data-sc]');
      if (!b) return;
      const index = Number(b.closest('[data-index]').dataset.index);
      // Gone for good, and its comparison with it: asked first, as every
      // removal that cannot be undone is.
      if (b.dataset.sc === 'remove') {
        const name = tr(this.scenarios?.list?.[index]?.name ?? '');
        if (confirm(t('시나리오 "{name}"를 지울까요? 되돌릴 수 없고, 비교 결과도 함께 지워집니다.', { name }))) this.send({ action: 'remove', index });
      }
      if (b.dataset.sc === 'load') {
        if (this.ctx.refuseWhileRunning?.()) return;
        this.send({ action: 'load', index }, () => this.ctx.toast(t('시나리오의 장비, 셀 역할, 프로그램을 불러왔습니다')));
      }
    });
    document.getElementById('st-csv').addEventListener('click', () => {
      if (!this.data?.lanes?.length) return this.ctx.toast(t('먼저 프로그램을 실행하세요'));
      download(`kynex-${t('통계')}-${stamp()}.csv`, csv(this.data, ACTIVITIES, this.flowState), 'text/csv;charset=utf-8');
    });
    document.getElementById('st-report').addEventListener('click', () => {
      if (!this.data?.lanes?.length) return this.ctx.toast(t('먼저 프로그램을 실행하세요'));
      const title = t('KYNEX 통계 보고서');
      const html = reportHtml(this.data, ACTIVITIES, this.ctx.escapeHtml, title, this.flowState);
      if (window.KynexAndroid?.printHtml) {
        window.KynexAndroid.printHtml(title, html);
        return;
      }
      const win = window.open('', '_blank');
      if (!win) return this.ctx.toast(t('새 창을 열 수 없습니다. 팝업 차단을 확인하세요'));
      win.document.write(html);
      win.document.close();
    });
    document.getElementById('sc-csv').addEventListener('click', () => this.scenariosCsv());
    // A sweep: one setting of one component at several values.
    this.components = [];
    document.getElementById('sw-object').addEventListener('change', () => this.sweepProps());
    document.getElementById('sw-run').addEventListener('click', () => {
      const object = document.getElementById('sw-object').value;
      const field = this.sweepFields(object).find((f) => f[0] === document.getElementById('sw-prop').value);
      if (!field) return this.ctx.toast(t('탐색할 컴포넌트와 설정을 고르세요'));
      const shown = document
        .getElementById('sw-values')
        .value.split(/[,\s]+/)
        .filter(Boolean)
        .map(Number);
      if (!shown.length || shown.some((v) => !Number.isFinite(v))) return this.ctx.toast(t('값을 쉼표로 나눠 넣으세요 (예: 20, 30, 40)'));
      if (shown.length > 12) return this.ctx.toast(t('값은 12개까지입니다'));
      const [prop, label, unit, scale] = field;
      this.send({
        action: 'sweep',
        object,
        prop,
        label,
        unit,
        scale,
        values: shown.map((v) => v / scale),
        ...this.how(),
      });
    });
    this.mountStudies();
    // The process flow as it stands: run, stopped and reset by the run
    // badge over the view and the toolbar's 처음으로, not here.
    this.flowState = null;
    // The flow's settings, all of them each time: the calendar, cost and AMR
    // fleet figures.
    for (const id of ['flow-work', 'flow-rest', 'flow-warmup', 'cost-hours', 'cost-years', 'cost-margin', 'cost-tariff', 'cost-carbon', 'amr-load', 'amr-near', 'amr-low', 'amr-dispatch']) {
      document.getElementById(id)?.addEventListener('change', (e) => {
        if (this.ctx.refuseWhileRunning?.()) {
          e.target.blur();
          if (this.flowState) this.setFlow({ components: this.components, flow: this.flowState });
          return;
        }
        const n = (elId) => Number(document.getElementById(elId)?.value) || 0;
        post({
          op: 'flow_settings',
          work: n('flow-work'),
          rest: n('flow-rest'),
          warmup: n('flow-warmup') * 60,
          hours: n('cost-hours'),
          years: n('cost-years'),
          margin: n('cost-margin'),
          tariff: n('cost-tariff'),
          carbon: n('cost-carbon'),
          amr_load: n('amr-load'),
          amr_near: n('amr-near'),
          amr_low: n('amr-low') > 0 ? Math.min(0.95, n('amr-low') / 100) : 0,
          amr_dispatch: n('amr-dispatch'),
        }).then((a) => {
          if (!a.ok) this.ctx.toast(tr(a.error) || t('설정을 바꾸지 못했습니다'));
        });
      });
    }
    document.getElementById('tl-legend').innerHTML = Object.entries(ACTIVITIES)
      .map(([, [label, color]]) => `<span><i style="background:${color}"></i>${label}</span>`)
      .join('');
  }

  show(on) {
    this.box.hidden = !on;
    if (on) this.render();
  }

  showTab(tab) {
    this.tab = tab;
    for (const b of this.box.querySelectorAll('[data-tl-tab]')) b.classList.toggle('on', b.dataset.tlTab === tab);
    document.getElementById('tl-view-timeline').hidden = tab !== 'timeline';
    document.getElementById('tl-view-scenarios').hidden = tab !== 'scenarios';
    document.getElementById('tl-view-stats').hidden = tab !== 'stats';
    this.render();
  }

  async send(request, then) {
    try {
      const answer = await post({ op: 'scenario', ...request });
      if (!answer.ok) this.ctx.toast(tr(answer.error) || t('요청을 처리하지 못했습니다'));
      else then?.(answer);
    } catch (err) {
      this.ctx.toast(t('KYNEX에 요청하지 못했습니다: {error}', { error: err.message }));
    }
  }

  // The simulation's clock: its speed is shown on the run badge.
  setClock() {}

  // How long each run is and how many of them, as chosen: so many, or as
  // many as it takes to be sure to within so much.
  how() {
    const reps = document.getElementById('sc-reps').value;
    const auto = reps.match(/^auto-(.+)$/);
    return {
      seconds: Number(document.getElementById('sc-hours').value) * 3600,
      ...(auto ? { reps: 10, precision: Number(auto[1]) } : { reps: Number(reps) }),
    };
  }

  // ---- studies: how long it takes to settle, what is worth changing, and
  // the best of several settings together ------------------------------------

  mountStudies() {
    this.vary = [];
    const study = (kind, more) => this.send({ action: 'study', study: kind, ...this.how(), ...more });
    document.getElementById('an-warmup').addEventListener('click', () => study('warmup', { reps: Math.max(5, this.how().reps) }));
    document.getElementById('an-sense').addEventListener('click', () => study('sensitivity', { by: 0.1, reps: Math.max(3, this.how().reps) }));
    const box = document.getElementById('an-opt');
    const open = document.getElementById('an-opt-open');
    open.addEventListener('click', () => {
      box.hidden = !box.hidden;
      open.setAttribute('aria-expanded', String(!box.hidden));
      if (!box.hidden && !this.vary.length) this.addVary();
    });
    document.getElementById('an-add').addEventListener('click', () => {
      if (this.vary.length >= 8) return this.ctx.toast(t('변수는 8개까지입니다'));
      this.addVary();
    });
    const rows = document.getElementById('an-vary');
    rows.addEventListener('change', (e) => {
      const row = this.vary[Number(e.target.closest('[data-vary]')?.dataset.vary)];
      const key = e.target.dataset.key;
      if (!row || !key) return;
      row[key] = e.target.value;
      if (key === 'object') row.prop = '';
      if (key === 'object' || key === 'prop') {
        this.fillVary(row);
        this.drawVary();
      }
    });
    rows.addEventListener('click', (e) => {
      const drop = e.target.closest('[data-vary-drop]');
      if (!drop) return;
      this.vary.splice(Number(drop.closest('[data-vary]').dataset.vary), 1);
      this.drawVary();
    });
    document.getElementById('an-opt-run').addEventListener('click', () => {
      const vary = [];
      for (const row of this.vary) {
        const field = this.sweepFields(row.object).find((f) => f[0] === row.prop);
        const [from, to, step] = [row.from, row.to, row.step].map(Number);
        if (!field || ![from, to, step].every(Number.isFinite) || to < from || !(step > 0)) return this.ctx.toast(t('변수마다 최소 ≤ 최대, 간격은 0보다 크게 넣으세요'));
        const scale = field[3];
        vary.push({ object: row.object, prop: row.prop, from: from / scale, to: to / scale, step: step / scale });
      }
      if (!vary.length) return this.ctx.toast(t('바꿀 변수를 하나 이상 넣으세요'));
      if (new Set(vary.map((v) => `${v.object}/${v.prop}`)).size < vary.length) return this.ctx.toast(t('같은 설정을 두 번 넣었습니다'));
      const least = Number(document.getElementById('an-least').value) || 0;
      const goal = document.getElementById('an-goal').value;
      study('optimise', { vary, goal, least_rate: least, tries: Number(document.getElementById('an-tries').value) || 60, reps: Math.max(3, this.how().reps) });
    });
    document.getElementById('an-list').addEventListener('click', (e) => {
      const at = e.target.closest('[data-an-use]');
      const results = this.scenarios.studied?.results;
      if (!at || !results) return;
      if (this.ctx.refuseWhileRunning?.()) return;
      if (at.dataset.anUse === 'warmup') {
        post({ op: 'flow_settings', warmup: results.warmup }).then((a) => this.ctx.toast(a.ok ? t('워밍업을 설정했습니다') : tr(a.error)));
        return;
      }
      this.useSettings(results.vary, results.rows[Number(at.dataset.anUse)].values);
    });
  }

  addVary() {
    // The next setting not in the list: the busiest station's first.
    const busiest = this.data?.lanes ? figures(this.data, ACTIVITIES).bottleneck?.name : null;
    const rank = (c) => (c.name === busiest ? 0 : c.kind === 'station' ? 1 : 2);
    const list = this.components.filter((c) => this.sweepFields(c.object).length).sort((a, b) => rank(a) - rank(b));
    if (!list.length) return this.ctx.toast(t('설정을 바꿔 볼 컴포넌트가 없습니다'));
    const taken = (c, prop) => this.vary.some((v) => v.object === c.object && v.prop === prop);
    let row = null;
    for (let i = 0; !row && i < Math.max(...list.map((c) => this.sweepFields(c.object).length)); i++) {
      const c = list.find((c) => this.sweepFields(c.object)[i] && !taken(c, this.sweepFields(c.object)[i][0]));
      if (c) row = { object: c.object, prop: this.sweepFields(c.object)[i][0] };
    }
    if (!row) return this.ctx.toast(t('더 넣을 설정이 없습니다'));
    this.fillVary(row);
    this.vary.push(row);
    this.drawVary();
  }

  // A row's setting if it has none, and a range about what it is now.
  fillVary(row) {
    const fields = this.sweepFields(row.object);
    const field = fields.find((f) => f[0] === row.prop) ?? fields[0];
    if (!field) return;
    const [prop, , unit, scale] = field;
    row.prop = prop;
    const now = (this.components.find((c) => c.object === row.object)?.props?.[prop] ?? 0) * scale;
    const whole = !unit || unit === t('개');
    const round = (x) => (whole ? Math.round(x) : Number(x.toPrecision(3)));
    if (whole) [row.from, row.to, row.step] = [Math.max(1, Math.floor(now / 2)), Math.max(2, Math.ceil(now * 2)), Math.max(1, Math.round(now / 4))];
    else [row.from, row.to, row.step] = now > 0 ? [round(now * 0.5), round(now * 1.5), round(now * 0.25)] : [0, 10, 5];
  }

  drawVary() {
    const { escapeHtml } = this.ctx;
    const list = this.components.filter((c) => this.sweepFields(c.object).length);
    document.getElementById('an-vary').innerHTML = this.vary
      .map((row, i) => {
        const fields = this.sweepFields(row.object);
        const unit = fields.find((f) => f[0] === row.prop)?.[2] ?? '';
        const num = (key, label) => `<label class="muted">${label}<input type="number" class="num" data-key="${key}" value="${row[key]}" step="any"></label>`;
        return `<div class="sc-bar an-row" data-vary="${i}">
          <select data-key="object" aria-label="${t('컴포넌트')}">${list.map((c) => `<option value="${escapeHtml(c.object)}"${c.object === row.object ? ' selected' : ''}>${escapeHtml(tr(this.named(c.object, c.name)))}</option>`).join('')}</select>
          <select data-key="prop" aria-label="${t('설정')}">${fields.map(([k, label]) => `<option value="${k}"${k === row.prop ? ' selected' : ''}>${escapeHtml(label)}</option>`).join('')}</select>
          ${num('from', t('최소'))}${num('to', t('최대'))}${num('step', t('값 간격'))}<span class="muted">${escapeHtml(unit)}</span>
          <button class="chip-btn" data-vary-drop aria-label="${t('변수 빼기')}">✕</button></div>`;
      })
      .join('');
  }

  // What component `object` is called: a conveyor's role is named for its
  // belt, so by its equipment's name instead.
  named(object, name) {
    return name === 'belt' ? this.ctx.nameOf(object) : name;
  }

  // The label, unit and scale of setting `prop` of a component of `kind`.
  fieldOf(kind, prop) {
    const f = (FIELDS[kind] || []).find((f) => f[0] === prop);
    return { label: f?.[1] ?? prop, unit: f?.[2] ?? '', scale: f?.[3] ?? 1 };
  }

  shownValue(kind, prop, value) {
    const { unit, scale } = this.fieldOf(kind, prop);
    return `${Number((value * scale).toPrecision(4))}${unit ? ` ${unit}` : ''}`;
  }

  // The settings found, taken for the cell's own: each product's time with
  // its station's.
  async useSettings(vary, values) {
    for (const [i, v] of vary.entries()) {
      const c = this.components.find((c) => c.object === v.object);
      if (!c) return this.ctx.toast(t('컴포넌트가 없어졌습니다: {name}', { name: tr(this.named(v.object, v.name)) }));
      const was = c.props?.[v.prop] ?? 0;
      const requests = [{ op: 'role_many', objects: [v.object], props: { [v.prop]: values[i] } }];
      const cycles = c.flow?.cycles ?? [];
      if (v.prop === 'cycle' && was > 0 && cycles.some((x) => x > 0)) requests.push({ op: 'flow_products', object: v.object, cycles: cycles.map((x) => (x * values[i]) / was) });
      for (const request of requests) {
        const a = await post(request);
        if (!a.ok) return this.ctx.toast(tr(a.error) || t('설정을 바꾸지 못했습니다'));
      }
    }
    this.ctx.toast(t('찾은 설정을 적용했습니다'));
  }

  // What is running away from the view, and how far it is.
  renderProgress() {
    const { comparing, sweeping, studying, progress } = this.scenarios;
    const what = comparing ? t('시나리오 비교') : sweeping ? t('변수 탐색') : studying ? { warmup: t('워밍업 찾기'), sensitivity: t('개선 효과 순위'), optimise: t('최적 조합 찾기') }[studying] : null;
    document.getElementById('sc-progress').hidden = !what;
    for (const id of ['an-warmup', 'an-sense', 'an-opt-run', 'sw-run', 'sc-run']) document.getElementById(id).disabled = !!what;
    if (!what) return;
    document.getElementById('sc-progress-what').textContent = what;
    document.getElementById('sc-progress-bar').value = progress ?? 0;
    document.getElementById('sc-progress-at').textContent = `${progress ?? 0}%`;
  }

  // The last study's answer.
  renderStudy() {
    const { escapeHtml } = this.ctx;
    const box = document.getElementById('an-list');
    const studied = this.scenarios.studied;
    // Drawn once, not with every hundredth of the next.
    const key = JSON.stringify(studied ?? null);
    if (key === this.studyKey) return;
    this.studyKey = key;
    if (!studied) return void (box.innerHTML = '');
    if (studied.error) return void (box.innerHTML = `<p class="sc-alarm">${escapeHtml(tr(studied.error))}</p>`);
    const r = studied.results;
    if (studied.study === 'warmup') box.innerHTML = this.warmupHtml(r);
    if (studied.study === 'sensitivity') box.innerHTML = this.senseHtml(r);
    if (studied.study === 'optimise') box.innerHTML = this.optimiseHtml(r);
  }

  warmupHtml(r) {
    const minutes = (s) => Number((s / 60).toFixed(1));
    const said = r.settled
      ? r.warmup > 0
        ? t('워밍업 <b>{n}분</b> 뒤에는 정상 상태입니다. 실행 시간은 <b>{h}시간</b> 이상을 권합니다.', { n: minutes(r.warmup), h: Math.max(1, Math.ceil(r.at_least / 3600)) })
        : t('처음부터 정상 상태입니다. 워밍업이 필요 없습니다.')
      : t('이 실행 시간 안에 정상 상태가 되지 않았습니다. 더 길게 실행하거나, 재공이 계속 쌓이는 병목이 있는지 보세요.');
    return `<h3 class="sw-title">${t('워밍업 찾기')} <span class="muted">· ${t('{n}회 평균', { n: r.reps })}</span></h3>
      <p class="an-said">${said}${r.settled ? ` <button class="chip-btn" data-an-use="warmup">${t('이 워밍업으로 설정')}</button>` : ''}</p>
      <div class="st-cols"><section><h4>${t('공정 중 (WIP)')}</h4>${settleChart(r.wip, r.each, r.warmup)}</section><section><h4>${t('시간당 배출')}</h4>${settleChart(r.rate, r.each, r.warmup)}</section></div>`;
  }

  senseHtml(r) {
    const { escapeHtml } = this.ctx;
    const most = Math.max(1e-9, ...r.rows.map((x) => Math.abs(x.diff)));
    const signed = (x, n) => {
      const s = x.toFixed(n);
      return Number(s) === 0 ? (0).toFixed(n) : `${x > 0 ? '+' : ''}${s}`;
    };
    const rows = r.rows
      .map((x) => {
        const width = Math.round((Math.abs(x.diff) / most) * 80);
        return `<tr class="${x.sure ? '' : 'an-unsure'}"><td>${escapeHtml(tr(this.named(x.object, x.name)))} · ${escapeHtml(this.fieldOf(x.kind, x.prop).label)}</td>
          <td>${escapeHtml(this.shownValue(x.kind, x.prop, x.from))} → ${escapeHtml(this.shownValue(x.kind, x.prop, x.to))}</td>
          <td class="an-diff"><span class="sc-bar-rate${x.diff < 0 ? ' down' : ''}" style="width:${width}px"></span></td>
          <td>${signed(x.diff, 1)}<small> ±${x.ci.toFixed(1)}</small></td>
          <td>${signed(x.share * 100, 1)}%</td>
          <td>${x.lead_diff != null ? `${signed(x.lead_diff, 0)} s` : '—'}</td>
          <td>${x.sure ? t('확실') : t('차이 불분명')}</td></tr>`;
      })
      .join('');
    const top = r.rows.find((x) => x.sure && x.diff > 0);
    const said = top
      ? t('가장 효과가 큰 곳: <b>{name}</b>의 <b>{prop}</b>. {pct}% 좋게 하면 시간당 {diff}개 늘어납니다.', { name: escapeHtml(tr(this.named(top.object, top.name))), prop: escapeHtml(this.fieldOf(top.kind, top.prop).label), pct: Math.round(r.by * 100), diff: top.diff.toFixed(1) })
      : t('하나씩 {pct}% 바꿔서는 시간당 생산량이 확실히 늘지 않습니다. 최적 조합 찾기로 여러 설정을 함께 바꿔 보세요.', { pct: Math.round(r.by * 100) });
    return `<h3 class="sw-title">${t('개선 효과 순위')} <span class="muted">· ${t('지금 시간당 {rate} ±{ci}, {n}회 반복', { rate: r.per_hour.toFixed(1), ci: r.per_hour_ci.toFixed(1), n: r.reps })}</span></h3>
      <p class="an-said">${said}</p>
      <table class="sc-table"><thead><tr><th>${t('설정')}</th><th>${t('바꾼 값')}</th><th colspan="2">${t('시간당 증가')}</th><th>${t('비율')}</th><th>${t('리드타임')}</th><th>${t('판정')}</th></tr></thead><tbody>${rows}</tbody></table>
      ${r.left_out ? `<p class="muted">${t('설정이 많아 {n}개는 실행하지 않았습니다', { n: r.left_out })}</p>` : ''}`;
  }

  optimiseHtml(r) {
    const { escapeHtml } = this.ctx;
    const head = r.vary.map((v) => `<th>${escapeHtml(tr(this.named(v.object, v.name)))}<br>${escapeHtml(this.fieldOf(v.kind, v.prop).label)}</th>`).join('');
    const cells = (x) => `<td>${x.per_hour.toFixed(1)}<small> ±${(x.per_hour_ci ?? 0).toFixed(1)}</small></td>
      <td>${x.lead_mean != null ? `${x.lead_mean.toFixed(0)} s` : '—'}</td>
      <td>${x.per_part ? t('{n}원', { n: Math.round(x.per_part).toLocaleString('ko-KR') }) : '—'}</td>
      <td>${x.wip_mean != null ? x.wip_mean.toFixed(1) : '—'}</td>`;
    const rows = r.rows
      .map(
        (x, i) => `<tr class="${i === 0 && r.found ? 'best' : ''}">${x.values.map((v, k) => `<td>${escapeHtml(this.shownValue(r.vary[k].kind, r.vary[k].prop, v))}</td>`).join('')}${cells(x)}
          <td>${!x.enough ? t('조건 미달') : i === 0 ? t('가장 좋음') : x.even ? t('1위와 차이 불분명') : ''}</td>
          <td class="sc-acts"><button data-an-use="${i}">${t('적용')}</button></td></tr>`,
      )
      .join('');
    const now = `<tr class="muted">${r.vary.map((v) => `<td>${escapeHtml(this.shownValue(v.kind, v.prop, v.was))}</td>`).join('')}${cells(r.base)}<td>${t('지금')}</td><td></td></tr>`;
    const goal = { rate: [t('시간당'), 1, (x) => x.toFixed(1)], cost: [t('개당 원가'), -1, (x) => t('{n}원', { n: Math.round(x).toLocaleString('ko-KR') })], lead: [t('리드타임'), -1, (x) => `${x.toFixed(0)} s`] }[r.goal];
    let said;
    if (!r.found) said = t('시간당 {n}개를 넘는 조합이 없습니다. 범위를 넓혀 보세요.', { n: r.least_rate });
    else if (!r.vs) said = '';
    else if (!r.vs.sure) said = t('지금보다 확실히 나은 조합을 찾지 못했습니다. 반복 횟수를 늘리거나 범위를 넓혀 보세요.');
    else {
      const better = r.vs.diff * goal[1] > 0;
      said = better
        ? t('지금보다 {what} <b>{diff}</b> (±{ci}) 좋아집니다.', { what: goal[0], diff: goal[2](Math.abs(r.vs.diff)), ci: goal[2](r.vs.ci) })
        : t('지금 설정이 찾은 조합보다 낫습니다. 범위를 바꿔 보세요.');
    }
    const how = r.whole ? t('조합 {n}개 모두 실행', { n: r.tried }) : t('조합 {all}개 중 {n}개 실행', { all: Number(r.all).toLocaleString('ko-KR'), n: r.tried });
    return `<h3 class="sw-title">${t('최적 조합 찾기')} <span class="muted">· ${how} · ${t('{n}회 반복', { n: r.reps })}</span></h3>
      <p class="an-said">${said}</p>
      <table class="sc-table an-best"><thead><tr>${head}<th>${t('시간당')}</th><th>${t('리드타임')}</th><th>${t('개당 원가')}</th><th>${t('평균 WIP')}</th><th></th><th></th></tr></thead><tbody>${now}${rows}</tbody></table>`;
  }

  // The `scenarios` event.
  setScenarios(data) {
    this.scenarios = data;
    if (!this.box.hidden) this.render();
  }

  // The settings of component `object` a sweep may vary: numbers, not
  // choices.
  sweepFields(object) {
    const c = this.components.find((c) => c.object === object);
    return ((c && FIELDS[c.kind]) || []).filter((f) => !f[4]);
  }

  // The sweep's components: those with settings to vary.
  sweepObjects() {
    const box = document.getElementById('sw-object');
    const list = this.components.filter((c) => this.sweepFields(c.object).length);
    const key = list.map((c) => `${c.object}:${c.name}`).join('|');
    if (key === this.sweepKey) return;
    this.sweepKey = key;
    const was = box.value;
    const { escapeHtml } = this.ctx;
    box.innerHTML = list.map((c) => `<option value="${escapeHtml(c.object)}">${escapeHtml(tr(this.named(c.object, c.name)))}</option>`).join('');
    if (list.some((c) => c.object === was)) box.value = was;
    this.sweepProps();
  }

  sweepProps() {
    const box = document.getElementById('sw-prop');
    const was = box.value;
    const { escapeHtml } = this.ctx;
    const fields = this.sweepFields(document.getElementById('sw-object').value);
    box.innerHTML = fields.map(([k, label, unit]) => `<option value="${k}">${escapeHtml(tr(label))}${unit ? ` (${escapeHtml(tr(unit))})` : ''}</option>`).join('');
    if (fields.some((f) => f[0] === was)) box.value = was;
  }

  // The last sweep: a row and a point for each value.
  renderSweep() {
    const { escapeHtml } = this.ctx;
    const { sweeping, swept } = this.scenarios;
    this.sweepObjects();
    const box = document.getElementById('sw-list');
    if (sweeping) {
      box.innerHTML = `<p class="muted tl-empty">${t('탐색 실행 중…')}</p>`;
      return;
    }
    if (!swept) {
      box.innerHTML = '';
      return;
    }
    if (swept.error) {
      box.innerHTML = `<p class="sc-alarm">${escapeHtml(tr(swept.error))}</p>`;
      return;
    }
    const scale = swept.scale || 1;
    const runs = (swept.results ?? []).map((r) => ({ ...r, shown: Math.round(r.value * scale * 1000) / 1000 }));
    const best = Math.max(0, ...runs.filter((r) => r.ok !== false).map((r) => r.per_hour));
    const unit = swept.unit ? ` (${escapeHtml(tr(swept.unit))})` : '';
    const rows = runs
      .map((r) =>
        r.ok === false
          ? `<tr><td>${r.shown}</td><td colspan="5" class="sc-alarm">${escapeHtml(tr(r.alarm || ''))}</td></tr>`
          : `<tr class="${r.per_hour === best && runs.length > 1 ? 'best' : ''}"><td>${r.shown}</td>
             <td>${r.per_hour.toFixed(1)}${r.reps > 1 ? `<small> ±${r.per_hour_ci.toFixed(1)}</small>` : ''}</td>
             <td>${r.lead_mean != null ? `${r.lead_mean.toFixed(0)} s` : '—'}</td>
             <td>${r.bottleneck ? `${escapeHtml(tr(r.bottleneck.name))} ${pct(r.bottleneck.busy)}` : '—'}</td>
             <td>${r.per_part != null ? t('{n}원', { n: Math.round(r.per_part).toLocaleString('ko-KR') }) : '—'}</td>
             <td class="sc-alarm">${r.alarm ? escapeHtml(tr(r.alarm)) : ''}</td></tr>`,
      )
      .join('');
    box.innerHTML = `<h3 class="sw-title">${escapeHtml(tr(swept.name))} · ${escapeHtml(tr(swept.label))}${unit}</h3>
      <table class="sc-table"><thead><tr><th>${escapeHtml(tr(swept.label))}${unit}</th><th>${t('시간당')}</th><th>${t('리드타임')}</th><th>${t('병목')}</th><th>${t('개당 원가')}</th><th>${t('알람')}</th></tr></thead><tbody>${rows}</tbody></table>
      ${sweepChart(runs)}`;
  }

  renderScenarios() {
    const { escapeHtml } = this.ctx;
    const { list, compared, comparing, sweeping } = this.scenarios;
    this.renderSweep();
    this.renderStudy();
    this.renderProgress();
    const stats = document.getElementById('tl-stats');
    stats.textContent = comparing ? t('비교 실행 중…') : sweeping ? t('탐색 실행 중…') : t('시나리오 {n}개', { n: list.length });
    const run = document.getElementById('sc-run');
    run.textContent = comparing ? t('실행 중…') : t('▶ 모두 실행');
    const box = document.getElementById('sc-list');
    if (!list.length) {
      box.innerHTML =
        `<p class="muted tl-empty">${t('장비를 배치하고 프로그램을 만든 뒤 <b>현재 구성 저장</b>을 누르세요. CNC 대수나 그리퍼를 바꿔 다시 저장하고 <b>모두 실행</b>으로 비교합니다.')}</p>`;
      return;
    }
    const byName = new Map(compared.map((r) => [r.name, r]));
    const best = Math.max(0, ...compared.map((r) => r.per_hour || 0));
    const rows = list
      .map((s, i) => {
        const r = byName.get(s.name);
        const cells = r
          ? r.ok === false
            ? `<td colspan="10"></td><td class="sc-alarm">${escapeHtml(tr(r.alarm || ''))}</td>`
            : `<td>${r.parts}</td>
               <td class="sc-rate"><span class="sc-bar-rate" style="width:${best ? Math.round((r.per_hour / best) * 60) : 0}px"></span>${r.per_hour.toFixed(1)}${r.reps > 1 ? `<small> ±${r.per_hour_ci.toFixed(1)}</small>` : ''}</td>
               <td>${this.versusHtml(r)}</td>
               <td title="${escapeHtml(r.machine_lanes.map((m) => `${tr(m.name)} ${pct(m.utilization)}`).join(', '))}">${pct(mean(r.machine_lanes, 'utilization'))}</td>
               <td>${r.robot_lanes.length ? pct(mean(r.robot_lanes, 'work')) : '—'}</td>
               <td>${r.lead_mean != null ? `${r.lead_mean.toFixed(0)} s${r.reps > 1 && r.lead_ci != null ? `<small> ±${r.lead_ci.toFixed(0)}</small>` : ''}` : '—'}${r.lead_p95 != null ? `<small> · P95 ${r.lead_p95.toFixed(0)}</small>` : ''}</td>
               <td>${r.wip_mean != null ? r.wip_mean.toFixed(1) : '—'}</td>
               <td>${r.bottleneck ? `${escapeHtml(tr(r.bottleneck.name))} ${pct(r.bottleneck.busy)}` : '—'}</td>
               <td>${r.investment ? t('{n}만원', { n: Math.round(r.investment).toLocaleString('ko-KR') }) : '—'}</td>
               <td>${r.per_part != null ? t('{n}원', { n: Math.round(r.per_part).toLocaleString('ko-KR') }) : '—'}</td>
               <td class="sc-alarm">${r.alarm ? escapeHtml(tr(r.alarm)) : ''}</td>`
          : `<td colspan="11" class="muted">${t('아직 실행하지 않음')}</td>`;
        const top = r && r.ok !== false && best > 0 && r.per_hour === best && compared.length > 1;
        return `<tr data-index="${i}" class="${top ? 'best' : ''}">
          <td>${escapeHtml(tr(s.name))}</td><td>${s.machines}</td>${cells}
          <td class="sc-acts"><button data-sc="load" title="${t('이 구성으로 되돌리기')}">${t('불러오기')}</button><button data-sc="remove" title="${t('삭제')}">✕</button></td>
        </tr>`;
      })
      .join('');
    box.innerHTML = `<table class="sc-table">
      <thead><tr><th>${t('시나리오')}</th><th>${t('장비')}</th><th>${t('완성')}</th><th>${t('시간당')}</th><th title="${t('같은 난수로 짝지어 비교한 시간당 차이')}">${t('첫 시나리오 대비')}</th><th>${t('장비 가동률')}</th><th>${t('로봇 작업')}</th><th>${t('리드타임')}</th><th>${t('평균 WIP')}</th><th>${t('병목')}</th><th>${t('투자비')}</th><th>${t('개당 원가')}</th><th>${t('알람')}</th><th></th></tr></thead>
      <tbody>${rows}</tbody></table>`;
  }

  // How much more or fewer an hour than the first scenario, the same runs
  // compared one by one; and whether that is more than chance.
  versusHtml(r) {
    const v = r.vs;
    if (!v) return r.sure && !r.sure.reached ? `<small>${t('목표 정밀도 미달 ({n}회)', { n: r.reps })}</small>` : '—';
    const d = `${v.diff > 0 ? '+' : ''}${v.diff.toFixed(1)}`;
    if (!v.sure) return `<span class="an-unsure" title="${t('{n}회로는 우연과 구별되지 않습니다', { n: v.reps })}">${d}<small> ±${v.ci.toFixed(1)} · ${t('차이 불분명')}</small></span>`;
    return `<b class="${v.diff > 0 ? 'an-up' : 'an-down'}">${d}</b><small> ±${v.ci.toFixed(1)}</small>`;
  }

  // The run so far, in a line: what came out of the process flow if one ran,
  // or what its machines made.
  head(d, f) {
    const flow = this.flowState;
    const out = flowed(flow);
    const [parts, rate] = out ? [flow.sunk, flow.per_hour] : [f?.parts ?? d.parts, f?.perHour ?? d.per_hour];
    return t('경과 {time} · 완성 {parts}개 · 시간당 {rate}개', { time: clock(d.elapsed), parts, rate: rate.toFixed(1) });
  }

  // The `timeline` event.
  setTimeline(data) {
    this.data = data;
    if (!this.box.hidden) this.render();
  }

  async flowOp(action, duration = 0) {
    try {
      const req = { op: 'flow', action };
      if (action === 'start' && duration > 0) req.duration = duration;
      const answer = await post(req);
      if (!answer.ok) this.ctx.toast(tr(answer.error) || t('요청을 처리하지 못했습니다'));
    } catch (err) {
      this.ctx.toast(t('KYNEX에 요청하지 못했습니다: {error}', { error: err.message }));
    }
  }

  // The `cell` event's process flow: shown when the cell has one.
  setFlow(cell) {
    const any = (cell.components ?? []).some((c) => c.flow);
    const hasAmr = (cell.components ?? []).some((c) => c.kind === 'amr' || (c.flow?.carriers ?? []).some((k) => k.by === 1));
    const f = cell.flow;
    // As the page names them: a belt by its conveyor.
    const named = (list) => list?.map((x) => ({ ...x, name: this.named(x.object, x.name) }));
    this.flowState = f && { ...f, held: named(f.held), power: f.power && { ...f.power, by: named(f.power.by) } };
    this.components = cell.components ?? [];
    document.getElementById('flow-bar').hidden = !any;
    const amrBox = document.getElementById('flow-amr-cfg');
    if (amrBox) amrBox.hidden = !hasAmr;
    if (!any || !f) return;
    const lead = f.lead_mean != null ? t(' · 리드타임 평균 {mean} s (최소 {min}, 최대 {max})', { mean: f.lead_mean.toFixed(1), min: f.lead_min.toFixed(1), max: f.lead_max.toFixed(1) }) : '';
    const amr = f.carrying ? t(' · 운반 {n}건', { n: f.carrying }) : '';
    // The calendar's fields, as KYNEX has them, unless being typed in.
    const set = (id, v) => {
      const el = document.getElementById(id);
      if (el && document.activeElement !== el) el.value = v ? Math.round(v * 100) / 100 : '';
    };
    set('flow-work', f.settings?.work);
    set('flow-rest', f.settings?.rest);
    set('flow-warmup', (f.settings?.warmup ?? 0) / 60);
    set('cost-hours', f.settings?.hours);
    set('cost-years', f.settings?.years);
    set('cost-margin', f.settings?.margin);
    set('cost-tariff', f.settings?.tariff);
    set('cost-carbon', f.settings?.carbon);
    set('amr-load', f.settings?.amr_load);
    set('amr-near', f.settings?.amr_near);
    set('amr-low', f.settings?.amr_low ? Math.round(f.settings.amr_low * 100) : 0);
    const disp = document.getElementById('amr-dispatch');
    if (disp && document.activeElement !== disp) disp.value = String(f.settings?.amr_dispatch ?? 0);
    const now = f.resting ? t(' · 휴식 중') : f.warming ? t(' · 워밍업 중') : '';
    const by = (f.products ?? []).length > 1 ? ` · ${f.products.map((p) => `${tr(p.product)} ${p.sunk}`).join(' ')}` : '';
    const o = f.orders;
    const late = o && o.late_mean != null ? t(', 평균 지연 {n}분', { n: (o.late_mean / 60).toFixed(1) }) : '';
    const ord = o ? t(' · 주문 {total}건 중 {done} 완료, 납기 준수 {onTime}', { total: o.total, done: o.done, onTime: o.on_time }) + late : '';
    const problem = f.problem ? ` · ⚠ ${tr(f.problem)}` : '';
    document.getElementById('flow-state').textContent =
      t('배출 {sunk}개', { sunk: f.sunk }) + by + t(' · 시간당 {rate}개 · 공정 중 {wip}개', { rate: f.per_hour.toFixed(1), wip: f.wip }) + `${amr}${lead}${ord}${now}${problem}`;
  }

  // The scenarios compared, as CSV.
  scenariosCsv() {
    const { list, compared } = this.scenarios;
    if (!compared?.length) return this.ctx.toast(t('먼저 시나리오를 실행하세요'));
    const q = (v) => {
      const s = csvText(v);
      return /[",\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
    };
    const byName = new Map(compared.map((r) => [r.name, r]));
    const lines = [[t('시나리오'), t('장비'), t('완성'), t('시간당'), t('시간당 ±95%'), t('반복'), t('첫 시나리오 대비'), t('차이 ±95%'), t('차이 확실'), t('장비 가동률 (%)'), t('로봇 작업 (%)'), t('로봇 대기 (%)'), t('리드타임 (s)'), t('리드타임 ±95%'), t('리드타임 P95 (s)'), t('평균 WIP'), t('개당 전력 (kWh)'), t('병목'), t('병목 작업 (%)'), t('투자비 (만원)'), t('개당 원가 (원)'), t('알람')].map(q).join(',')];
    for (const s of list) {
      const r = byName.get(s.name);
      if (!r) continue;
      const ok = r.ok !== false;
      lines.push(
        [
          tr(s.name),
          s.machines,
          ok ? r.parts : '',
          ok ? r.per_hour.toFixed(2) : '',
          ok && r.per_hour_ci != null ? r.per_hour_ci.toFixed(2) : '',
          ok ? (r.reps ?? 1) : '',
          ok && r.vs ? r.vs.diff.toFixed(2) : '',
          ok && r.vs ? r.vs.ci.toFixed(2) : '',
          ok && r.vs ? (r.vs.sure ? t('예') : t('아니오')) : '',
          ok ? (mean(r.machine_lanes, 'utilization') * 100).toFixed(1) : '',
          ok ? (mean(r.robot_lanes, 'work') * 100).toFixed(1) : '',
          ok ? (mean(r.robot_lanes, 'wait') * 100).toFixed(1) : '',
          ok && r.lead_mean != null ? r.lead_mean.toFixed(1) : '',
          ok && r.lead_ci != null ? r.lead_ci.toFixed(1) : '',
          ok && r.lead_p95 != null ? r.lead_p95.toFixed(1) : '',
          ok && r.wip_mean != null ? r.wip_mean.toFixed(2) : '',
          ok && r.kwh_per_part != null ? r.kwh_per_part.toFixed(4) : '',
          ok && r.bottleneck ? tr(r.bottleneck.name) : '',
          ok && r.bottleneck ? (r.bottleneck.busy * 100).toFixed(1) : '',
          ok ? (r.investment ?? 0) : '',
          ok && r.per_part != null ? r.per_part.toFixed(1) : '',
          tr(r.alarm || ''),
        ]
          .map(q)
          .join(','),
      );
    }
    download(`kynex-${t('시나리오')}-${stamp()}.csv`, `\ufeff${lines.join('\r\n')}\r\n`, 'text/csv;charset=utf-8');
  }

  // The statistics of the last run: figures, each one's time by state,
  // and parts made against time.
  renderStats() {
    const { escapeHtml } = this.ctx;
    const d = this.data;
    const body = document.getElementById('st-body');
    const stats = document.getElementById('tl-stats');
    if (!d || !d.lanes?.length) {
      stats.textContent = '';
      body.innerHTML = `<p class="muted tl-empty">${t('프로그램을 실행하면 장비별 상태와 생산 추이가 여기에 나옵니다.')}</p>`;
      return;
    }
    const f = figures(d, ACTIVITIES);
    stats.textContent = this.head(d, f);
    body.innerHTML = `
      <div class="st-cards">${summary(f, this.flowState)
        .map(([k, v]) => `<div><span>${escapeHtml(k)}</span><b class="num">${escapeHtml(v)}</b></div>`)
        .join('')}</div>
      ${flowSections(this.flowState, escapeHtml)}
      <div class="st-cols">
        <section><h3>${t('장비별 상태')}</h3>${stateChart(f, ACTIVITIES, escapeHtml)}</section>
        <section><h3>${t('누적 완성 수')} <span class="muted">· ${t('점선: 평균 속도')}</span></h3>${throughputChart(f, this.flowState)}</section>
      </div>
      <section><h3>${t('작업·막힘·대기')} <span class="muted">· ${t('작업이 가장 많은 곳이 병목')}</span></h3>${laneTable(f, escapeHtml)}</section>
      ${costCards(this.flowState, escapeHtml)}
      ${seriesCharts(this.flowState)}
      ${oeeTable(this.flowState, escapeHtml)}`;
  }

  render() {
    if (this.tab === 'scenarios') return this.renderScenarios();
    if (this.tab === 'stats') return this.renderStats();
    const { escapeHtml } = this.ctx;
    const d = this.data;
    const stats = document.getElementById('tl-stats');
    const lanes = document.getElementById('tl-lanes');
    if (!d || !d.lanes?.length) {
      stats.textContent = '';
      lanes.innerHTML = `<p class="muted tl-empty">${t('프로그램을 실행하면 로봇과 장비가 한 일이 여기에 쌓입니다.')}</p>`;
      return;
    }
    stats.textContent = this.head(d);
    const span = Math.max(d.elapsed, 1e-9);
    lanes.innerHTML = d.lanes
      .map((l) => {
        const bars = drawn(l.spans, span)
          .map(([from, to, a, n]) => {
            const [label, color] = ACTIVITIES[a] || [a, '#555'];
            const mark = a === 'alarm' ? ';min-width:3px;transform:translateX(-3px)' : '';
            return `<span style="left:${((from / span) * 100).toFixed(3)}%;width:${(((to - from) / span) * 100).toFixed(3)}%;background:${color}${mark}" title="${escapeHtml(label)} ${n > 1 ? t('등 {n}번', { n }) : ''} ${(to - from).toFixed(1)} s"></span>`;
          })
          .join('');
        const s = l.shares;
        const share =
          l.group === 'machine'
            ? s.drive != null || s.turn != null || s.walk != null || s.work != null
              ? t('가동률 <b>{pct}</b>', { pct: pct((s.drive || 0) + (s.turn || 0) + (s.walk || 0) + (s.work || 0)) })
              : t('가동률 <b>{pct}</b>', { pct: pct(s.cut) })
            : t('작업 <b>{work}</b> · 대기 {wait}', { work: pct((s.move || 0) + (s.grip || 0)), wait: pct((s.wait || 0) + (s.pause || 0)) });
        return `<div class="tl-lane"><span class="tl-name" title="${escapeHtml(tr(l.name))}">${escapeHtml(tr(l.name))}</span><div class="tl-track">${bars}</div><span class="tl-share">${share}</span></div>`;
      })
      .join('');
  }
}
