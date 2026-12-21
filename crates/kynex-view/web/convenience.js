// Modeling convenience hub:
// 1. Standard Line & Cell Blueprint Wizard (serial line, robot machine-tending,
//    AMR closed loop, parallel split/merge line)
// 2. 1-Click Robot Pick & Place / Machine-Tending Auto-Teach Wizard
// 3. Ctrl+K / Cmd+K Quick Command & Equipment Launcher Palette

import { STRUCTURE } from './cell.js';
import { tFor, tr } from './i18n.js';
import { post } from './ui.js';

const t = tFor('panels');

const BLUEPRINTS = [
  {
    id: 'serial_line',
    title: '직렬 가공 라인',
    desc: '공급 → (컨베이어) → 스테이션×N → 버퍼 → 배출 자동 배치·연결',
  },
  {
    id: 'robot_tending',
    title: '로봇 머신 텐딩 셀',
    desc: '투입대 → 로봇+그리퍼 → CNC/사출기 → 배출대 + 원클릭 자동 티칭',
  },
  {
    id: 'amr_loop',
    title: 'AMR 순환 물류 루프',
    desc: '공급·스테이션·배출 + 일방통행 정지위치 루프·충전소·AMR 플릿',
  },
  {
    id: 'parallel_cell',
    title: '병렬 분기·합류 라인',
    desc: '공급(대기 적은 곳 분기) → 병렬 가공기×N → 버퍼 → 배출',
  },
];

const FLOW_MACHINES = [
  ['flow_station', '공정 스테이션'],
  ['cnc_vmc', 'CNC 머시닝센터 (수직형)'],
  ['cnc_lathe', 'CNC 선반'],
  ['injection_molder', '사출 성형기'],
  ['metal_3d_printer', '3D 메탈 프린터'],
  ['laser_cutter', '대형 레이저 컷팅기'],
  ['press', '프레스'],
];

const TENDING_ROBOTS = [
  ['ur10e_tending', 'UR10e + 그리퍼'],
  ['irb1600_tending', 'ABB IRB 1600 + 그리퍼'],
  ['m1013_tending', '두산 M1013 + 그리퍼'],
  ['lrmate200id7l_tending', 'FANUC LR Mate 200iD/7L + 그리퍼'],
];

const TENDING_MACHINES = [
  ['cnc_lathe', 'CNC 선반'],
  ['cnc_vmc', 'CNC 머시닝센터 (수직형)'],
  ['injection_molder', '사출 성형기'],
];

export class ConvenienceHub {
  // ctx: { libraryPanel, cellPanel, robotPanel, floorPanel, tablePanel,
  //        running(), refuseWhileRunning(), select(uid, opts), frame(target), frameRoots?(roots),
  //        cameraTarget(), actions(), escapeHtml, toast }
  constructor(ctx) {
    this.ctx = ctx;
    this.blueprint = 'serial_line';
    this.paletteItems = [];
    this.paletteIndex = 0;
    this.mountWizard();
    this.mountAutoTeach();
    this.mountPalette();
  }

  anyOpen() {
    return !this.wizardModal.hidden || !this.teachModal.hidden || !this.paletteModal.hidden;
  }

  closeAll() {
    this.wizardModal.hidden = true;
    this.teachModal.hidden = true;
    this.paletteModal.hidden = true;
  }

  // ---- 1. Line & Cell Blueprint Wizard --------------------------------------

  mountWizard() {
    const modal = document.createElement('div');
    modal.className = 'table-modal conv-modal';
    modal.id = 'wizard-modal';
    modal.hidden = true;
    modal.innerHTML = `
      <div class="table-card conv-card" role="dialog" aria-modal="true">
        <div class="table-head">
          <strong>${t('표준 라인·셀 마법사')}</strong>
          <span class="muted">${t('원클릭으로 설비 배치·물류 연결·로봇 티칭까지 완성된 골격을 만듭니다')}</span>
          <button class="icon-btn small" data-wiz-close aria-label="${t('닫기')}" style="margin-left:auto">
            <svg viewBox="0 0 20 20"><path d="M5 5l10 10M15 5L5 15"/></svg>
          </button>
        </div>
        <div class="conv-body">
          <div class="wiz-cards" id="wiz-cards"></div>
          <div class="wiz-form" id="wiz-form"></div>
        </div>
        <div class="conv-foot">
          <span class="muted">${t('기존 설비와 겹치지 않는 빈 위치에 놓이며 Ctrl+Z 한 번으로 되돌릴 수 있습니다')}</span>
          <button class="text-btn quiet" data-wiz-close>${t('취소')}</button>
          <button class="text-btn" id="wiz-create">${t('생성')}</button>
        </div>
      </div>`;
    document.body.appendChild(modal);
    this.wizardModal = modal;

    modal.addEventListener('click', (e) => {
      if (e.target === modal || e.target.closest('[data-wiz-close]')) {
        modal.hidden = true;
        return;
      }
      const card = e.target.closest('[data-bp]');
      if (card) {
        this.blueprint = card.dataset.bp;
        this.renderWizard();
      }
    });
    modal.querySelector('#wiz-create').addEventListener('click', () => this.runWizard());
  }

  openWizard() {
    if (this.ctx.refuseWhileRunning()) return;
    this.closeAll();
    this.renderWizard();
    this.wizardModal.hidden = false;
  }

  renderWizard() {
    const { escapeHtml } = this.ctx;
    const cardsEl = this.wizardModal.querySelector('#wiz-cards');
    cardsEl.innerHTML = BLUEPRINTS.map(
      (b) => `
      <button type="button" class="wiz-card${b.id === this.blueprint ? ' on' : ''}" data-bp="${b.id}">
        <b>${escapeHtml(t(b.title))}</b>
        <span>${escapeHtml(t(b.desc))}</span>
      </button>`,
    ).join('');

    const formEl = this.wizardModal.querySelector('#wiz-form');
    const machOpts = FLOW_MACHINES.map(([k, l]) => `<option value="${k}">${escapeHtml(tr(l))}</option>`).join('');
    if (this.blueprint === 'serial_line') {
      formEl.innerHTML = `
        <label class="insp-field">${t('설비 종류')}<select id="wiz-machine">${machOpts}</select></label>
        <label class="insp-field">${t('스테이션 수')}<input type="number" class="num" id="wiz-stations" value="3" min="1" max="12"></label>
        <label class="insp-field">${t('처리 시간')}<input type="number" class="num" id="wiz-cycle" value="20" min="1" step="1"><span>s</span></label>
        <label class="insp-field">${t('공급 간격')}<input type="number" class="num" id="wiz-feed" value="20" min="1" step="1"><span>s</span></label>
        <label class="check"><input type="checkbox" id="wiz-belts" checked> ${t('벨트 컨베이어 포함')}</label>
        <label class="check"><input type="checkbox" id="wiz-buffer" checked> ${t('중간 버퍼 포함')}</label>`;
    } else if (this.blueprint === 'robot_tending') {
      const robOpts = TENDING_ROBOTS.map(([k, l]) => `<option value="${k}">${escapeHtml(t(l))}</option>`).join('');
      const tendMachs = TENDING_MACHINES.map(([k, l]) => `<option value="${k}">${escapeHtml(tr(l))}</option>`).join('');
      formEl.innerHTML = `
        <label class="insp-field">${t('로봇 기종')}<select id="wiz-robot">${robOpts}</select></label>
        <label class="insp-field">${t('가공 설비')}<select id="wiz-machine">${tendMachs}</select></label>
        <label class="insp-field">${t('가공 시간')}<input type="number" class="num" id="wiz-cycle" value="15" min="1" step="1"><span>s</span></label>
        <label class="check"><input type="checkbox" id="wiz-autoteach" checked> ${t('Pick & Place / 도어·척 프로그램 자동 티칭')}</label>`;
    } else if (this.blueprint === 'amr_loop') {
      formEl.innerHTML = `
        <label class="insp-field">${t('AMR 대수')}<input type="number" class="num" id="wiz-amrs" value="2" min="1" max="8"></label>
        <label class="insp-field">${t('스테이션 수')}<input type="number" class="num" id="wiz-stations" value="2" min="1" max="6"></label>
        <label class="insp-field">${t('처리 시간')}<input type="number" class="num" id="wiz-cycle" value="25" min="1" step="1"><span>s</span></label>
        <label class="insp-field">${t('공급 간격')}<input type="number" class="num" id="wiz-feed" value="15" min="1" step="1"><span>s</span></label>`;
    } else {
      formEl.innerHTML = `
        <label class="insp-field">${t('설비 종류')}<select id="wiz-machine">${machOpts}</select></label>
        <label class="insp-field">${t('병렬 대수')}<input type="number" class="num" id="wiz-branches" value="3" min="2" max="8"></label>
        <label class="insp-field">${t('처리 시간')}<input type="number" class="num" id="wiz-cycle" value="45" min="1" step="1"><span>s</span></label>
        <label class="insp-field">${t('공급 간격')}<input type="number" class="num" id="wiz-feed" value="15" min="1" step="1"><span>s</span></label>`;
    }
  }

  async runWizard() {
    if (this.ctx.refuseWhileRunning()) return;
    const val = (id, def) => {
      const raw = this.wizardModal.querySelector(`#${id}`)?.value;
      if (raw == null || String(raw).trim() === '') return def;
      const n = Number(raw);
      return Number.isFinite(n) ? n : def;
    };
    const str = (id, def) => this.wizardModal.querySelector(`#${id}`)?.value ?? def;
    const chk = (id, def = true) => this.wizardModal.querySelector(`#${id}`)?.checked ?? def;

    const req = {
      op: 'wizard',
      blueprint: this.blueprint,
      cycle: val('wiz-cycle', 20),
      feed: val('wiz-feed', 20),
    };
    if (this.blueprint === 'serial_line') {
      req.machine_tpl = str('wiz-machine', 'flow_station');
      req.stations = val('wiz-stations', 3);
      req.conveyors = chk('wiz-belts', true);
      req.buffer = chk('wiz-buffer', true);
    } else if (this.blueprint === 'robot_tending') {
      req.robot_tpl = str('wiz-robot', 'ur10e_tending');
      req.machine_tpl = str('wiz-machine', 'cnc_lathe');
      req.auto_teach = chk('wiz-autoteach', true);
    } else if (this.blueprint === 'amr_loop') {
      req.amrs = val('wiz-amrs', 2);
      req.stations = val('wiz-stations', 2);
    } else if (this.blueprint === 'parallel_cell') {
      req.machine_tpl = str('wiz-machine', 'cnc_vmc');
      req.branches = val('wiz-branches', 3);
    }

    const btn = this.wizardModal.querySelector('#wiz-create');
    btn.disabled = true;
    try {
      const a = await post(req);
      if (!a.ok) {
        this.ctx.toast(tr(a.error) || t('마법사 실행에 실패했습니다'));
        return;
      }
      this.wizardModal.hidden = true;
      const roots = a.roots ?? [];
      const extra = a.taught_steps ? ` · ${t('자동 티칭 {n}단계', { n: a.taught_steps })}` : '';
      this.ctx.toast(t('표준 구성을 생성했습니다 (설비 {n}개){extra}', { n: roots.length, extra }));
      if (roots.length) {
        this.ctx.libraryPanel.selectWhenHere(roots);
        setTimeout(() => (this.ctx.frameRoots ? this.ctx.frameRoots(roots) : this.ctx.frame()), 180);
      }
    } catch (err) {
      this.ctx.toast(err.message);
    } finally {
      btn.disabled = false;
    }
  }

  // ---- 2. 1-Click Robot Auto-Teach Wizard -----------------------------------

  mountAutoTeach() {
    const modal = document.createElement('div');
    modal.className = 'table-modal conv-modal';
    modal.id = 'autoteach-modal';
    modal.hidden = true;
    modal.innerHTML = `
      <div class="table-card conv-card conv-narrow" role="dialog" aria-modal="true">
        <div class="table-head">
          <strong>${t('로봇 자동 티칭 마법사')}</strong>
          <span class="muted" id="at-robot-name"></span>
          <button class="icon-btn small" data-at-close aria-label="${t('닫기')}" style="margin-left:auto">
            <svg viewBox="0 0 20 20"><path d="M5 5l10 10M15 5L5 15"/></svg>
          </button>
        </div>
        <div class="conv-body">
          <div class="wiz-form" id="at-form"></div>
          <p class="muted conv-note">${t('설비의 팔레트 슬롯·척·금형 좌표와 역기구학(IK)을 계산해 접근·파지·도어/척 I/O·배출·팔레트 인덱스 프로그램을 한 번에 생성합니다.')}</p>
        </div>
        <div class="conv-foot">
          <button class="text-btn quiet" data-at-close>${t('취소')}</button>
          <button class="text-btn" id="at-run">${t('프로그램 자동 생성')}</button>
        </div>
      </div>`;
    document.body.appendChild(modal);
    this.teachModal = modal;
    modal.addEventListener('click', (e) => {
      if (e.target === modal || e.target.closest('[data-at-close]')) modal.hidden = true;
    });
    modal.querySelector('#at-run').addEventListener('click', () => this.runAutoTeach());
  }

  openAutoTeach(robot = null) {
    if (this.ctx.refuseWhileRunning()) return;
    const r = robot ?? this.ctx.robotPanel.robots.find((x) => x.root === this.ctx.robotPanel.activeRoot) ?? this.ctx.robotPanel.robots[0];
    if (!r) {
      this.ctx.toast(t('장면에 로봇이 없습니다. 먼저 로봇을 배치하세요'));
      return;
    }
    this.teachRobot = r;
    this.closeAll();

    const { escapeHtml, cellPanel, libraryPanel, robotPanel } = this.ctx;
    this.teachModal.querySelector('#at-robot-name').textContent = tr(r.name);
    const comps = cellPanel.cell.components ?? [];
    const robotRoots = new Set((robotPanel.robots ?? []).map((rb) => String(rb.root)));

    const places = [];
    const seen = new Set();
    const seenItemRoots = new Set();
    const pushPlace = (uid, kindLabel, displayName, kind) => {
      if (!uid || seen.has(String(uid))) return;
      seen.add(String(uid));
      const item = libraryPanel.itemOf(uid);
      if (item?.root != null) seenItemRoots.add(String(item.root));
      places.push({ uid: String(uid), label: `[${kindLabel}] ${displayName}`, kind });
    };
    const kindNames = {
      infeed: t('투입대'),
      outfeed: t('배출대'),
      conveyor: t('컨베이어'),
      source: t('공급'),
      station: t('스테이션'),
      buffer: t('버퍼'),
      sink: t('배출'),
      cnc: 'CNC',
      molder: t('사출기'),
    };
    for (const c of comps) {
      if (!kindNames[c.kind]) continue;
      if (robotRoots.has(String(c.object))) continue;
      pushPlace(c.object, kindNames[c.kind], cellPanel.nameOf(c.object), c.kind);
    }
    for (const item of libraryPanel.library.items ?? []) {
      const rootStr = String(item.root);
      if (robotRoots.has(rootStr) || seenItemRoots.has(rootStr)) continue;
      if (STRUCTURE.has(item.template) || item.template === 'operator' || item.template === 'amr' || cellPanel.isRobot(item.root) || cellPanel.isAmr(item.root)) continue;
      const tpl = libraryPanel.library.templates?.find((tp) => tp.key === item.template);
      if (tpl?.group === '로봇') continue;
      pushPlace(item.root, t('설비'), tr(item.name), 'item');
    }

    const machines = comps.filter((c) => c.kind === 'cnc' || c.kind === 'molder');
    const defSrc = places.find((p) => p.kind === 'infeed')
      ?? places.find((p) => p.kind === 'source' || p.kind === 'conveyor')
      ?? places.find((p) => p.kind === 'molder')
      ?? places[0];
    const defMach = machines[0]?.object ?? '';
    const defDst = places.find((p) => p.kind === 'outfeed' && p.uid !== defSrc?.uid)
      ?? places.find((p) => (p.kind === 'sink' || p.kind === 'conveyor') && p.uid !== defSrc?.uid)
      ?? places.find((p) => p.uid !== defSrc?.uid)
      ?? places[0];

    const srcOpts = places.map((p) => `<option value="${escapeHtml(p.uid)}"${p.uid === defSrc?.uid ? ' selected' : ''}>${escapeHtml(p.label)}</option>`).join('');
    const dstOpts = places.map((p) => `<option value="${escapeHtml(p.uid)}"${p.uid === defDst?.uid ? ' selected' : ''}>${escapeHtml(p.label)}</option>`).join('');
    const machOpts = `<option value="">${escapeHtml(t('없음 (단순 Pick & Place)'))}</option>` +
      machines.map((m) => `<option value="${escapeHtml(String(m.object))}"${String(m.object) === String(defMach) ? ' selected' : ''}>[${m.kind === 'cnc' ? 'CNC' : escapeHtml(t('사출기'))}] ${escapeHtml(cellPanel.nameOf(m.object))}</option>`).join('');

    this.teachModal.querySelector('#at-form').innerHTML = `
      <label class="insp-field">${t('공급 (집을 곳)')}<select id="at-source">${srcOpts}</select></label>
      <label class="insp-field">${t('가공 설비')}<select id="at-machine">${machOpts}</select></label>
      <label class="insp-field">${t('배출 (놓을 곳)')}<select id="at-target">${dstOpts}</select></label>
      <label class="insp-field">${t('안전 접근 높이')}<input type="number" class="num" id="at-approach" value="150" min="30" max="500" step="10"><span>mm</span></label>
      <label class="check"><input type="checkbox" id="at-clear" checked> ${t('기존 단계 비우고 새로 생성')}</label>
      <label class="check"><input type="checkbox" id="at-close" checked> ${t('순환 재생 (반복 실행)')}</label>`;
    this.teachModal.hidden = false;
  }

  async runAutoTeach() {
    if (this.ctx.refuseWhileRunning() || !this.teachRobot) return;
    const r = this.teachRobot;
    const source = this.teachModal.querySelector('#at-source')?.value;
    const machine = this.teachModal.querySelector('#at-machine')?.value;
    const target = this.teachModal.querySelector('#at-target')?.value;
    const rawApproach = this.teachModal.querySelector('#at-approach')?.value;
    const parsedApproach = rawApproach != null && String(rawApproach).trim() !== '' ? Number(rawApproach) : 150;
    const approachMm = Number.isFinite(parsedApproach) ? parsedApproach : 150;
    const clear = !!this.teachModal.querySelector('#at-clear')?.checked;
    const close = !!this.teachModal.querySelector('#at-close')?.checked;
    if (!source || !target) {
      this.ctx.toast(t('공급 설비와 배출 설비를 선택하세요'));
      return;
    }
    const samePlace = (a, b) => {
      if (!a || !b) return false;
      if (String(a) === String(b)) return true;
      const ia = this.ctx.libraryPanel.itemOf(a)?.root;
      const ib = this.ctx.libraryPanel.itemOf(b)?.root;
      return ia != null && ib != null && String(ia) === String(ib);
    };
    if (samePlace(source, target)) {
      this.ctx.toast(t('공급 설비와 배출 설비는 서로 다른 설비여야 합니다'));
      return;
    }
    if (machine && (samePlace(machine, source) || samePlace(machine, target))) {
      this.ctx.toast(t('가공 설비는 공급·배출 설비와 다른 설비여야 합니다'));
      return;
    }
    const btn = this.teachModal.querySelector('#at-run');
    btn.disabled = true;
    try {
      const a = await post({
        op: 'auto_teach',
        robot: r.root,
        tool: this.ctx.robotPanel.toolOf(r),
        source,
        machine: machine || null,
        target,
        approach: Math.max(0.02, approachMm / 1000),
        clear,
        close,
      });
      if (!a.ok) {
        this.ctx.toast(tr(a.error) || t('자동 티칭에 실패했습니다'));
        return;
      }
      this.teachModal.hidden = true;
      const warn = a.missed > 0 ? ` · ${t('도달 주의 {n}점 (배치 거리를 확인하세요)', { n: a.missed })}` : '';
      this.ctx.toast(t('자동 티칭 완료: {n}단계 생성{warn}', { n: a.steps, warn }));
    } catch (err) {
      this.ctx.toast(err.message);
    } finally {
      btn.disabled = false;
    }
  }

  // ---- 3. Ctrl+K Quick Command & Equipment Palette --------------------------

  mountPalette() {
    const modal = document.createElement('div');
    modal.className = 'table-modal conv-modal palette-modal';
    modal.id = 'palette-modal';
    modal.hidden = true;
    modal.innerHTML = `
      <div class="palette-card" role="dialog" aria-modal="true">
        <div class="palette-search">
          <svg viewBox="0 0 20 20"><circle cx="9" cy="9" r="5.5"/><path d="M13.2 13.2L17 17"/></svg>
          <input id="palette-input" type="search" placeholder="${t('명령 실행, 라이브러리 장비 배치, 장면 설비로 이동…')}" autocomplete="off" spellcheck="false">
          <kbd>Esc</kbd>
        </div>
        <ul class="palette-list" id="palette-list"></ul>
      </div>`;
    document.body.appendChild(modal);
    this.paletteModal = modal;
    this.paletteInput = modal.querySelector('#palette-input');
    this.paletteList = modal.querySelector('#palette-list');

    modal.addEventListener('click', (e) => {
      if (e.target === modal) {
        modal.hidden = true;
        return;
      }
      const li = e.target.closest('[data-pidx]');
      if (li) {
        this.paletteIndex = Number(li.dataset.pidx);
        this.executePaletteItem(e.shiftKey);
      }
    });
    this.paletteInput.addEventListener('input', () => {
      this.paletteIndex = 0;
      this.renderPalette();
    });
    this.paletteInput.addEventListener('keydown', (e) => {
      if (e.key === 'ArrowDown') {
        e.preventDefault();
        if (this.paletteItems.length) {
          this.paletteIndex = (this.paletteIndex + 1) % this.paletteItems.length;
          this.renderPalette();
        }
      } else if (e.key === 'ArrowUp') {
        e.preventDefault();
        if (this.paletteItems.length) {
          this.paletteIndex = (this.paletteIndex - 1 + this.paletteItems.length) % this.paletteItems.length;
          this.renderPalette();
        }
      } else if (e.key === 'Enter') {
        e.preventDefault();
        this.executePaletteItem(e.shiftKey);
      } else if (e.key === 'Escape') {
        e.preventDefault();
        e.stopPropagation();
        modal.hidden = true;
      }
    });
  }

  openPalette() {
    const wasOpen = !this.paletteModal.hidden;
    this.closeAll();
    if (wasOpen) return;
    this.paletteInput.value = '';
    this.paletteIndex = 0;
    this.renderPalette();
    this.paletteModal.hidden = false;
    requestAnimationFrame(() => this.paletteInput.focus());
  }

  buildPaletteEntries(q) {
    const { libraryPanel, robotPanel } = this.ctx;
    const cmds = this.ctx.actions().map((a) => ({
      kind: 'cmd',
      badge: t('명령'),
      title: a.label,
      hint: a.hint || '',
      hay: `${a.label} ${a.keywords || ''}`.toLowerCase(),
      run: a.run,
    }));
    if (robotPanel.robots.length) {
      cmds.splice(1, 0, {
        kind: 'cmd',
        badge: t('로봇'),
        title: t('로봇 Pick & Place / 머신 텐딩 자동 티칭 마법사'),
        hint: 'OLP',
        hay: '로봇 자동 티칭 auto teach pick place machine tending cnc molder'.toLowerCase(),
        run: () => this.openAutoTeach(),
      });
    }

    const placed = (libraryPanel.library.items ?? []).map((item) => ({
      kind: 'placed',
      badge: t('이동'),
      title: tr(item.name),
      hint: t('선택 및 화면 맞춤'),
      hay: `${item.name} ${tr(item.name)} ${item.template}`.toLowerCase(),
      run: () => {
        this.ctx.select(item.root, { frame: true });
      },
    }));

    const templates = (libraryPanel.library.templates ?? []).map((tpl) => ({
      kind: 'tpl',
      badge: tr(tpl.group || t('배치')),
      title: tr(tpl.name),
      hint: t('Enter: 배치 준비 · Shift+Enter: 화면 중앙에 즉시 놓기'),
      hay: `${tpl.key} ${tpl.name} ${tr(tpl.name)} ${tpl.group} ${tr(tpl.group)}`.toLowerCase(),
      run: (shift) => {
        if (this.ctx.refuseWhileRunning()) return;
        if (shift) {
          libraryPanel.placeAtWorld(tpl.key, this.ctx.cameraTarget());
        } else {
          libraryPanel.arm(tpl.key);
        }
      },
    }));

    const all = [...cmds, ...placed, ...templates];
    if (!q) return [...cmds, ...placed.slice(0, 8), ...templates.slice(0, 12)];
    const terms = q.split(/\s+/).filter(Boolean);
    return all.filter((item) => terms.every((term) => item.hay.includes(term))).slice(0, 40);
  }

  renderPalette() {
    const { escapeHtml } = this.ctx;
    const q = this.paletteInput.value.trim().toLowerCase();
    this.paletteItems = this.buildPaletteEntries(q);
    if (this.paletteIndex >= this.paletteItems.length) this.paletteIndex = 0;
    if (!this.paletteItems.length) {
      this.paletteList.innerHTML = `<li class="palette-empty muted">${escapeHtml(t('일치하는 명령이나 장비가 없습니다'))}</li>`;
      return;
    }
    this.paletteList.innerHTML = this.paletteItems
      .map(
        (item, idx) => `
      <li class="palette-item${idx === this.paletteIndex ? ' on' : ''}" data-pidx="${idx}">
        <span class="palette-badge ${item.kind}">${escapeHtml(item.badge)}</span>
        <span class="palette-title">${escapeHtml(item.title)}</span>
        ${item.hint ? `<span class="palette-hint">${escapeHtml(item.hint)}</span>` : ''}
      </li>`,
      )
      .join('');
    this.paletteList.querySelector('.palette-item.on')?.scrollIntoView({ block: 'nearest' });
  }

  executePaletteItem(shift = false) {
    const item = this.paletteItems[this.paletteIndex];
    if (!item) return;
    this.paletteModal.hidden = true;
    item.run(shift);
  }
}
