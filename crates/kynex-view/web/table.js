// Bulk equipment parameter table editor: spreadsheet-style inspection and
// batch editing for flow stations, sources/buffers/conveyors, and AMR/operator
// fleets, with CSV export/import and fleet-wide AMR tuning.

import { tFor, tr } from './i18n.js';
import { post, saveBlob } from './ui.js';
import { csvText } from './stats.js';

const t = tFor('panels');

const DIST_OPTS = [
  [0, t('고정')],
  [1, t('균등')],
  [2, t('삼각')],
  [3, t('정규')],
  [4, t('지수')],
  [5, t('로그정규')],
  [6, t('감마')],
  [7, t('와이블')],
];
const RULE_OPTS = [
  [0, t('번갈아')],
  [1, t('대기 적은 곳')],
  [2, t('무작위')],
  [3, t('비율')],
];
const CREW_OPTS = [
  [0, t('없음')],
  [1, t('필요')],
];
const BOOL_OPTS = [
  [0, t('아니오')],
  [1, t('예')],
];
const KIND_NAMES = {
  source: t('소재 공급'),
  station: t('스테이션'),
  buffer: t('버퍼'),
  sink: t('배출 (Sink)'),
  conveyor: t('컨베이어'),
  amr: 'AMR',
  amr_stop: t('AMR 정지'),
  operator: t('작업자'),
};

const COLUMNS = {
  station: [
    { key: 'cycle', label: t('처리(s)'), scale: 1, step: 0.5 },
    { key: 'dist', label: t('분포'), scale: 1, choices: DIST_OPTS },
    { key: 'spread', label: t('폭·σ'), scale: 1, step: 0.5 },
    { key: 'setup', label: t('교체(s)'), scale: 1, step: 1 },
    { key: 'mtbf', label: 'MTBF(s)', scale: 1, step: 60 },
    { key: 'mttr', label: 'MTTR(s)', scale: 1, step: 10 },
    { key: 'fail_shape', label: t('고장 형상'), scale: 1, step: 0.1 },
    { key: 'mttr_cv', label: t('수리 변동(%)'), scale: 100, step: 10 },
    { key: 'pm_every', label: t('보전간격(s)'), scale: 1, step: 60 },
    { key: 'pm_time', label: t('보전시간(s)'), scale: 1, step: 10 },
    { key: 'scrap', label: t('불량(%)'), scale: 100, step: 0.5 },
    { key: 'crew', label: t('작업자'), scale: 1, choices: CREW_OPTS },
    { key: 'holds', label: t('동시투입'), scale: 1, step: 1 },
    { key: 'capacity', label: t('대기 자리'), scale: 1, step: 1 },
    { key: 'takes', label: t('투입 수'), scale: 1, step: 1 },
    { key: 'makes', label: t('배출 수'), scale: 1, step: 1 },
    { key: 'power', label: t('전력(kW)'), scale: 1, step: 0.5 },
    { key: 'standby', label: t('대기(kW)'), scale: 1, step: 0.1 },
    { key: '_price', label: t('투자비(만원)'), scale: 1, step: 100 },
  ],
  flow: [
    { key: 'feed', label: t('공급(s)'), scale: 1, step: 0.5, kinds: ['source', 'conveyor'] },
    { key: 'kanban', label: t('칸반'), scale: 1, step: 1, kinds: ['source'] },
    { key: 'capacity', label: t('용량'), scale: 1, step: 1, kinds: ['source', 'buffer'] },
    { key: 'speed', label: t('속도(mm/s)'), scale: 1000, step: 50, kinds: ['source', 'buffer', 'conveyor'] },
    { key: 'rule', label: t('분기'), scale: 1, choices: RULE_OPTS, kinds: ['source', 'buffer', 'conveyor'] },
    { key: 'power', label: t('전력(kW)'), scale: 1, step: 0.5, kinds: ['conveyor'] },
    { key: 'standby', label: t('대기(kW)'), scale: 1, step: 0.1, kinds: ['conveyor'] },
    { key: '_price', label: t('투자비(만원)'), scale: 1, step: 100 },
  ],
  fleet: [
    { key: 'speed', label: t('속도(m/s)'), scale: 1, step: 0.1, kinds: ['amr', 'operator'] },
    { key: 'accel', label: t('가감속(m/s²)'), scale: 1, step: 0.1, kinds: ['amr'] },
    { key: 'capacity', label: t('적재량'), scale: 1, step: 1, kinds: ['amr', 'operator'] },
    { key: 'gather', label: t('모아싣기(s)'), scale: 1, step: 5, kinds: ['amr'] },
    { key: 'battery', label: t('배터리(분)'), scale: 1, step: 10, kinds: ['amr'] },
    { key: 'charge', label: t('충전(분)'), scale: 1, step: 5, kinds: ['amr'] },
    { key: 'power', label: t('전력(kW)'), scale: 1, step: 0.1, kinds: ['amr'] },
    { key: 'standby', label: t('대기(kW)'), scale: 1, step: 0.1, kinds: ['amr'] },
    { key: 'wage', label: t('임금(원/시)'), scale: 1, step: 1000, kinds: ['operator'] },
    { key: 'shift_from', label: t('시작(시)'), scale: 1, step: 1, kinds: ['operator'] },
    { key: 'shift_to', label: t('종료(시)'), scale: 1, step: 1, kinds: ['operator'] },
    { key: 'charger', label: t('충전소'), scale: 1, choices: BOOL_OPTS, kinds: ['amr_stop'] },
    { key: '_price', label: t('투자비(만원)'), scale: 1, step: 100 },
  ],
};

function parseCsv(text) {
  const clean = text.replace(/^\uFEFF/, '');
  const rows = [];
  let row = [];
  let cell = '';
  let quoted = false;
  for (let i = 0; i < clean.length; i++) {
    const ch = clean[i];
    if (quoted) {
      if (ch === '"' && clean[i + 1] === '"') {
        cell += '"';
        i++;
      } else if (ch === '"') {
        quoted = false;
      } else {
        cell += ch;
      }
    } else if (ch === '"') {
      quoted = true;
    } else if (ch === ',') {
      row.push(cell.trim());
      cell = '';
    } else if (ch === '\n' || ch === '\r') {
      if (ch === '\r' && clean[i + 1] === '\n') i++;
      row.push(cell.trim());
      if (row.some((c) => c !== '')) rows.push(row);
      row = [];
      cell = '';
    } else {
      cell += ch;
    }
  }
  row.push(cell.trim());
  if (row.some((c) => c !== '')) rows.push(row);
  return rows;
}

export class TablePanel {
  // ctx: { cell(), library(), itemOf(uid), running(), select(uid), frame(uid), toast, escapeHtml }
  constructor(ctx) {
    this.ctx = ctx;
    this.modal = document.getElementById('table-modal');
    this.body = document.getElementById('table-body');
    this.foot = document.getElementById('table-foot');
    this.applyBtn = document.getElementById('table-apply');
    this.tab = 'station';
    this.dirty = new Map(); // uid -> { props: {}, price?: number }
    this.fleetDirty = null; // { amr_load, amr_near, amr_low, amr_dispatch }

    document.getElementById('table-close').addEventListener('click', () => this.close());
    this.modal.addEventListener('click', (e) => {
      if (e.target === this.modal) this.close();
    });
    document.getElementById('table-tabs').addEventListener('click', (e) => {
      const b = e.target.closest('[data-ttab]');
      if (!b) return;
      this.tab = b.dataset.ttab;
      for (const x of document.querySelectorAll('#table-tabs [data-ttab]')) x.classList.toggle('on', x === b);
      this.render();
    });
    this.body.addEventListener('change', (e) => {
      const el = e.target;
      if (el.dataset.fleetKey) {
        this.editFleet(el);
        return;
      }
      const uid = el.dataset.uid;
      const key = el.dataset.key;
      if (!uid || !key || String(el.value).trim() === '') return;
      const v = Number(el.value);
      if (!Number.isFinite(v)) return;
      const scale = Number(el.dataset.scale || 1);
      const entry = this.dirty.get(uid) ?? { props: {} };
      if (key === '_price') entry.price = Math.max(0, v);
      else entry.props[key] = v / scale;
      this.dirty.set(uid, entry);
      el.closest('td')?.classList.add('dirty');
      this.syncApply();
    });
    this.body.addEventListener('click', (e) => {
      const focus = e.target.closest('[data-focus]')?.dataset.focus;
      if (!focus) return;
      this.close();
      this.ctx.select(focus, { frame: true });
    });
    this.applyBtn.addEventListener('click', () => this.applyAll());
    document.getElementById('table-csv-export').addEventListener('click', () => this.exportCsv());
    const fileInput = document.getElementById('table-csv-file');
    document.getElementById('table-csv-import').addEventListener('click', () => {
      if (this.ctx.running()) return this.ctx.toast(t('실행 중에는 편집할 수 없습니다'));
      fileInput.click();
    });
    fileInput.addEventListener('change', async () => {
      const file = fileInput.files?.[0];
      fileInput.value = '';
      if (file) await this.importCsv(file);
    });
  }

  displayName(c) {
    const item = this.ctx.itemOf?.(c.object);
    if (item && String(item.root) !== String(c.object) && item.name) return tr(item.name);
    return tr(c.name);
  }

  open() {
    this.dirty.clear();
    this.fleetDirty = null;
    // Choose a tab that has components if station is empty.
    const comps = this.ctx.cell()?.components ?? [];
    if (!this.rowsFor(this.tab, comps).length) {
      for (const tab of ['station', 'flow', 'fleet']) {
        if (this.rowsFor(tab, comps).length) {
          this.tab = tab;
          break;
        }
      }
    }
    for (const x of document.querySelectorAll('#table-tabs [data-ttab]')) x.classList.toggle('on', x.dataset.ttab === this.tab);
    this.modal.hidden = false;
    this.render();
  }

  close() {
    this.modal.hidden = true;
    this.dirty.clear();
    this.fleetDirty = null;
  }

  rowsFor(tab, comps = this.ctx.cell()?.components ?? []) {
    const sets = {
      station: new Set(['station']),
      flow: new Set(['source', 'buffer', 'conveyor', 'sink']),
      fleet: new Set(['amr', 'operator', 'amr_stop']),
    };
    return comps.filter((c) => sets[tab].has(c.kind));
  }

  editFleet(el) {
    if (String(el.value).trim() === '') return;
    const cfg = this.ctx.cell()?.flow?.settings ?? {};
    this.fleetDirty ??= {
      amr_load: cfg.amr_load || 5,
      amr_near: cfg.amr_near || 4,
      amr_low: cfg.amr_low ? Math.round(cfg.amr_low * 100) : 20,
      amr_dispatch: cfg.amr_dispatch || 0,
    };
    const v = Number(el.value);
    if (!Number.isFinite(v)) return;
    this.fleetDirty[el.dataset.fleetKey] = v;
    el.classList.add('dirty');
    this.syncApply();
  }

  syncApply() {
    const count = this.dirty.size + (this.fleetDirty ? 1 : 0);
    this.applyBtn.disabled = count === 0 || this.ctx.running();
    this.applyBtn.textContent = count > 0 ? t('일괄 적용 ({n})', { n: count }) : t('일괄 적용');
  }

  render() {
    const { escapeHtml } = this.ctx;
    const ro = this.ctx.running();
    const comps = this.rowsFor(this.tab);
    const cols = COLUMNS[this.tab];
    let html = '';
    if (!comps.length) {
      html = `<p class="muted tl-empty">${t('이 분류에 해당하는 설비가 없습니다. 3D 화면에서 설비에 셀 역할을 지정하면 여기에 나타납니다.')}</p>`;
    } else {
      const head = `<tr><th>${t('설비')}</th>${this.tab !== 'station' ? `<th>${t('역할')}</th>` : ''}${cols.map((c) => `<th>${escapeHtml(c.label)}</th>`).join('')}</tr>`;
      const rows = comps
        .map((c) => {
          const item = this.ctx.itemOf?.(c.object);
          const pending = this.dirty.get(c.object);
          const cells = cols
            .map((col) => {
              if (col.kinds && !col.kinds.includes(c.kind)) return '<td class="tbl-na">—</td>';
              if (col.key === '_price') {
                if (!item) return '<td class="tbl-na">—</td>';
                const val = pending?.price ?? item.price ?? 0;
                const cls = pending?.price !== undefined ? ' class="dirty"' : '';
                return `<td${cls}><input type="number" class="num" data-uid="${escapeHtml(c.object)}" data-key="_price" data-scale="1" value="${val}" min="0" step="${col.step}"${ro ? ' disabled' : ''}></td>`;
              }
              const raw = pending?.props?.[col.key] ?? c.props?.[col.key] ?? 0;
              const v = raw * col.scale;
              const cls = pending?.props?.[col.key] !== undefined ? ' class="dirty"' : '';
              if (col.choices) {
                const opts = col.choices
                  .map(([cv, label]) => `<option value="${cv}"${cv === Math.round(v) ? ' selected' : ''}>${escapeHtml(label)}</option>`)
                  .join('');
                return `<td${cls}><select data-uid="${escapeHtml(c.object)}" data-key="${col.key}" data-scale="${col.scale}"${ro ? ' disabled' : ''}>${opts}</select></td>`;
              }
              const shown = Number.isInteger(v) ? v : Number(v.toFixed(2));
              return `<td${cls}><input type="number" class="num" data-uid="${escapeHtml(c.object)}" data-key="${col.key}" data-scale="${col.scale}" value="${shown}" min="0" step="${col.step}"${ro ? ' disabled' : ''}></td>`;
            })
            .join('');
          return `<tr><td class="tbl-name"><button class="tbl-link" data-focus="${escapeHtml(c.object)}" title="${t('3D 화면에서 보기')}">${escapeHtml(this.displayName(c))}</button></td>${
            this.tab !== 'station' ? `<td class="tbl-kind">${escapeHtml(KIND_NAMES[c.kind] ?? c.kind)}</td>` : ''
          }${cells}</tr>`;
        })
        .join('');
      html = `<div class="tbl-wrap"><table class="param-table"><thead>${head}</thead><tbody>${rows}</tbody></table></div>`;
    }
    if (this.tab === 'fleet') {
      const cfg = this.ctx.cell()?.flow?.settings ?? {};
      const f = this.fleetDirty ?? {
        amr_load: cfg.amr_load || 5,
        amr_near: cfg.amr_near || 4,
        amr_low: cfg.amr_low ? Math.round(cfg.amr_low * 100) : 20,
        amr_dispatch: cfg.amr_dispatch || 0,
      };
      html += `<div class="fleet-cfg-box">
        <span class="section-title">${t('AMR 플릿 공통 설정')}</span>
        <label>${t('상·하차 시간')}<input type="number" class="num" data-fleet-key="amr_load" value="${f.amr_load}" min="0.5" max="600" step="0.5"${ro ? ' disabled' : ''}><span>s</span></label>
        <label>${t('정지 위치 인식 반경')}<input type="number" class="num" data-fleet-key="amr_near" value="${f.amr_near}" min="0.5" max="50" step="0.5"${ro ? ' disabled' : ''}><span>m</span></label>
        <label>${t('충전 복귀 기준')}<input type="number" class="num" data-fleet-key="amr_low" value="${f.amr_low}" min="5" max="90" step="5"${ro ? ' disabled' : ''}><span>%</span></label>
        <label>${t('배차 정책')}<select data-fleet-key="amr_dispatch"${ro ? ' disabled' : ''}>
          <option value="0"${f.amr_dispatch === 0 ? ' selected' : ''}>${t('최단 거리 우선')}</option>
          <option value="1"${f.amr_dispatch === 1 ? ' selected' : ''}>${t('선입선출 (FIFO)')}</option>
          <option value="2"${f.amr_dispatch === 2 ? ' selected' : ''}>${t('배터리 여유순')}</option>
        </select></label>
      </div>`;
    }
    this.body.innerHTML = html;
    this.foot.textContent = ro
      ? t('실행 중에는 읽기 전용입니다 · 정지(■) 후 편집할 수 있습니다 (CSV 내보내기는 가능)')
      : t('총 {n}개 설비 · 셀을 수정한 뒤 일괄 적용을 누르세요 · 설비 이름을 누르면 3D 화면으로 이동합니다', { n: comps.length });
    this.syncApply();
  }

  async applyAll() {
    if (this.ctx.running()) return this.ctx.toast(t('실행 중에는 편집할 수 없습니다'));
    const comps = this.ctx.cell()?.components ?? [];
    let ok = 0;
    let failed = 0;
    for (const [uid, entry] of this.dirty) {
      const c = comps.find((x) => x.object === uid);
      if (c && Object.keys(entry.props).length) {
        try {
          const ans = await post({ op: 'role', object: uid, kind: c.kind, props: entry.props });
          if (ans.ok) ok++;
          else failed++;
        } catch {
          failed++;
        }
      }
      if (entry.price !== undefined) {
        const item = this.ctx.itemOf?.(uid);
        if (item) {
          try {
            const ans = await post({ op: 'price', item: item.id, price: entry.price });
            if (ans.ok) ok++;
            else failed++;
          } catch {
            failed++;
          }
        }
      }
    }
    if (this.fleetDirty) {
      try {
        const ans = await post({
          op: 'flow_settings',
          amr_load: Math.max(0, this.fleetDirty.amr_load),
          amr_near: Math.max(0, this.fleetDirty.amr_near),
          amr_low: Math.max(0, Math.min(0.95, this.fleetDirty.amr_low / 100)),
          amr_dispatch: this.fleetDirty.amr_dispatch,
        });
        if (ans.ok) ok++;
        else failed++;
      } catch {
        failed++;
      }
    }
    this.dirty.clear();
    this.fleetDirty = null;
    this.render();
    if (failed) this.ctx.toast(t('{ok}건 적용, {failed}건 실패', { ok, failed }));
    else if (ok) this.ctx.toast(t('설비 파라미터 {n}건을 일괄 적용했습니다', { n: ok }));
  }

  exportCsv() {
    const comps = this.rowsFor(this.tab);
    if (!comps.length) return this.ctx.toast(t('내보낼 설비가 없습니다'));
    const cols = COLUMNS[this.tab];
    const q = (v) => {
      const s = csvText(v);
      return /[",\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
    };
    const header = ['uid', 'name', 'kind', ...cols.map((c) => c.key)].map(q).join(',');
    const lines = [header];
    for (const c of comps) {
      const item = this.ctx.itemOf?.(c.object);
      const pending = this.dirty.get(c.object);
      const vals = cols.map((col) => {
        if (col.kinds && !col.kinds.includes(c.kind)) return '';
        if (col.key === '_price') return item ? (pending?.price ?? item.price ?? 0) : '';
        const raw = pending?.props?.[col.key] ?? c.props?.[col.key] ?? 0;
        const v = raw * col.scale;
        return Number.isInteger(v) ? v : Number(v.toFixed(3));
      });
      lines.push([c.object, this.displayName(c), c.kind, ...vals].map(q).join(','));
    }
    const filename = `kynex-params-${this.tab}.csv`;
    saveBlob(`\ufeff${lines.join('\r\n')}\r\n`, filename, 'text/csv;charset=utf-8');
    this.ctx.toast(t('{file}을(를) 내려받았습니다', { file: filename }));
  }

  async importCsv(file) {
    if (file.size > 4 * 1024 * 1024) return this.ctx.toast(t('파일이 너무 큽니다 (4 MB까지)'));
    const rows = parseCsv(await file.text());
    if (rows.length < 2) return this.ctx.toast(t('CSV에 데이터 줄이 없습니다'));
    const header = rows[0].map((h) => h.trim().toLowerCase());
    const uidIdx = header.indexOf('uid');
    const nameIdx = header.indexOf('name');
    if (uidIdx < 0 && nameIdx < 0) return this.ctx.toast(t('CSV 첫 줄에 uid 또는 name 열이 필요합니다'));
    const tabComps = this.rowsFor(this.tab);
    const colMap = new Map(COLUMNS[this.tab].map((c) => [c.key.toLowerCase(), c]));
    let matched = 0;
    for (const r of rows.slice(1)) {
      const uidVal = uidIdx >= 0 ? r[uidIdx] : '';
      const nameVal = nameIdx >= 0 ? r[nameIdx] : '';
      const comp =
        tabComps.find((c) => uidVal && String(c.object) === uidVal) ??
        tabComps.find((c) => {
          if (!nameVal) return false;
          const disp = this.displayName(c);
          const item = this.ctx.itemOf?.(c.object);
          return c.name === nameVal || tr(c.name) === nameVal || disp === nameVal || item?.name === nameVal;
        });
      if (!comp) continue;
      const entry = this.dirty.get(comp.object) ?? { props: {} };
      let touched = false;
      for (let i = 0; i < header.length; i++) {
        const col = colMap.get(header[i]);
        if (!col || (col.kinds && !col.kinds.includes(comp.kind))) continue;
        const raw = r[i];
        if (raw === undefined || raw === '') continue;
        const num = Number(raw);
        if (!Number.isFinite(num)) continue;
        if (col.key === '_price') entry.price = Math.max(0, num);
        else entry.props[col.key] = num / col.scale;
        touched = true;
      }
      if (touched) {
        this.dirty.set(comp.object, entry);
        matched++;
      }
    }
    if (!matched) return this.ctx.toast(t('현재 탭의 설비와 일치하는 행을 찾지 못했습니다'));
    this.render();
    this.ctx.toast(t('CSV에서 {n}개 설비를 불러왔습니다 · 일괄 적용을 누르면 반영됩니다', { n: matched }));
  }
}
