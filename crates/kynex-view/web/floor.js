// The site's drawing (the `floor` event): a plan of the factory floor laid
// under the scene at its true size, and the panel that loads it, sizes it,
// places it and takes it away.
import * as THREE from 'three';
import { tFor, tr } from './i18n.js';
import { post } from './ui.js';

const t = tFor('page');


const FIELDS = ['width', 'x', 'y', 'yaw', 'opacity'];

export class FloorPanel {
  // ctx: { scene, toast, redraw(), frame(box), refuseWhileRunning?(), onModeStart?(mode), onCalibrateChange?(on) }
  constructor(ctx) {
    this.ctx = ctx;
    this.panel = document.getElementById('floor-panel');
    this.state = {};
    this.mesh = null;
    this.image = null;
    this.file = document.getElementById('floor-file');
    document.getElementById('floor-load').addEventListener('click', () => {
      if (this.ctx.refuseWhileRunning?.()) return;
      this.file.click();
    });
    this.file.addEventListener('change', () => this.load());
    document.getElementById('floor-clear').addEventListener('click', async () => {
      if (this.ctx.refuseWhileRunning?.()) return;
      if (!confirm(t('부지 도면을 지웁니다.'))) return;
      await this.send({ op: 'floor', action: 'clear' });
    });
    this.calPoints = null;
    this.calGroup = new THREE.Group();
    this.calGroup.renderOrder = 12;
    ctx.scene.add(this.calGroup);
    this.calBtn = document.getElementById('floor-calibrate');
    this.calBtn?.addEventListener('click', () => {
      if (this.calibrating()) this.stopCalibrate();
      else this.startCalibrate();
    });
    for (const k of FIELDS) {
      document.getElementById(`floor-${k}`).addEventListener('change', () => this.place());
    }
  }

  calibrating() {
    return this.calPoints != null;
  }

  startCalibrate() {
    if (this.ctx.refuseWhileRunning?.()) return;
    if (!this.state.image) return this.ctx.toast(t('먼저 도면 이미지를 불러오세요'));
    this.ctx.onModeStart?.('calibrate');
    this.calPoints = [];
    this.clearCalMarks();
    this.calBtn?.classList.add('on');
    this.panel.hidden = true;
    this.ctx.onCalibrateChange?.(true);
    this.ctx.toast(t('2점 거리 맞춤: 도면 위의 첫 번째 기준점을 누르세요 (Esc: 취소)'));
  }

  stopCalibrate() {
    if (!this.calibrating()) return;
    this.calPoints = null;
    this.clearCalMarks();
    this.calBtn?.classList.remove('on');
    this.ctx.onCalibrateChange?.(false);
    this.ctx.redraw();
  }

  clearCalMarks() {
    for (const ch of [...this.calGroup.children]) {
      ch.removeFromParent();
      ch.geometry?.dispose();
      ch.material?.dispose();
    }
  }

  pickPoint(worldPt) {
    if (!this.calibrating() || !worldPt) return false;
    if (this.ctx.refuseWhileRunning?.()) {
      this.stopCalibrate();
      return true;
    }
    const pt = new THREE.Vector3(worldPt.x, worldPt.y, 0.02);
    this.calPoints.push(pt);
    const dot = new THREE.Mesh(
      new THREE.SphereGeometry(0.12, 16, 12),
      new THREE.MeshBasicMaterial({ color: 0xff8a3d, depthTest: false }),
    );
    dot.position.copy(pt);
    this.calGroup.add(dot);
    if (this.calPoints.length === 1) {
      this.ctx.redraw();
      this.ctx.toast(t('첫 번째 점을 찍었습니다 · 두 번째 기준점을 누르세요'));
      return true;
    }
    const [a, b] = this.calPoints;
    const measured = Math.hypot(b.x - a.x, b.y - a.y);
    const line = new THREE.Line(
      new THREE.BufferGeometry().setFromPoints([a, b]),
      new THREE.LineBasicMaterial({ color: 0xff8a3d, depthTest: false }),
    );
    this.calGroup.add(line);
    this.ctx.redraw();
    if (measured < 1e-3) {
      this.stopCalibrate();
      this.ctx.toast(t('두 점이 너무 가깝습니다. 다시 시도하세요'));
      return true;
    }
    const raw = prompt(
      t('두 점 사이의 실제 거리(m)를 입력하세요 (현재 도면상 {d} m):', { d: measured.toFixed(2) }),
      measured.toFixed(2),
    );
    this.stopCalibrate();
    if (raw == null || this.ctx.refuseWhileRunning?.()) return true;
    const real = Number(raw.trim());
    if (!Number.isFinite(real) || real <= 0) {
      this.ctx.toast(t('0보다 큰 거리(m)를 입력하세요'));
      return true;
    }
    const curW = Number(this.state.width) || Number(document.getElementById('floor-width').value) || 20;
    const nextW = Math.max(1, Math.round(curW * (real / measured) * 100) / 100);
    document.getElementById('floor-width').value = nextW;
    this.place();
    this.ctx.toast(t('도면 실제 가로 크기를 {w} m로 맞췄습니다', { w: nextW }));
    return true;
  }

  toggle() {
    this.panel.hidden = !this.panel.hidden;
  }

  async send(request) {
    try {
      const a = await post(request);
      if (!a.ok) this.ctx.toast(tr(a.error) || t('도면을 바꾸지 못했습니다'));
      return a.ok;
    } catch (err) {
      this.ctx.toast(t('KYNEX에 요청하지 못했습니다: {error}', { error: err.message }));
      return false;
    }
  }

  // An image file to the drawing: through the import route, it may be
  // megabytes.
  async load() {
    const file = this.file.files?.[0];
    this.file.value = '';
    if (!file || this.ctx.refuseWhileRunning?.()) return;
    if (file.size > 8 * 1024 * 1024) return this.ctx.toast(t('도면 이미지는 8 MB까지입니다'));
    try {
      const response = await fetch(`/import?as=floor&name=${encodeURIComponent(file.name)}`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/octet-stream' },
        body: await file.arrayBuffer(),
      });
      const a = await response.json();
      if (!a.ok) return this.ctx.toast(tr(a.error) || t('도면을 불러오지 못했습니다'));
      this.framePending = true;
      this.ctx.toast(t('도면을 깔았습니다. 실제 가로 길이(m)나 2점 거리 맞춤으로 크기를 맞추세요'));
    } catch (err) {
      this.ctx.toast(t('도면을 보내지 못했습니다: {error}', { error: err.message }));
    }
  }

  place() {
    if (this.ctx.refuseWhileRunning?.()) {
      this.setState(this.state);
      return;
    }
    const v = (k) => Number(document.getElementById(`floor-${k}`).value);
    const req = { op: 'floor', action: 'set' };
    for (const k of FIELDS) {
      const x = v(k);
      if (Number.isFinite(x)) req[k] = k === 'opacity' ? x / 100 : x;
    }
    this.send(req);
  }

  // The `floor` event.
  setState(state) {
    const prevImage = this.state?.image;
    this.state = state;
    const has = !!state.image;
    if ((!has || (prevImage && prevImage !== state.image)) && this.calibrating()) this.stopCalibrate();
    document.getElementById('floor-fields').hidden = !has;
    document.getElementById('floor-clear').hidden = !has;
    document.getElementById('floor-load').textContent = has ? t('다른 도면 불러오기') : t('도면 이미지 불러오기');
    document.querySelector('[data-action="floor"]')?.classList.toggle('on', has);
    if (has) {
      const set = (k, x) => {
        const el = document.getElementById(`floor-${k}`);
        if (document.activeElement !== el) el.value = Math.round(x * 100) / 100;
      };
      set('width', state.width);
      set('x', state.x);
      set('y', state.y);
      set('yaw', state.yaw);
      set('opacity', state.opacity * 100);
    }
    this.draw();
  }

  // The plane under the scene: the image at its width, its height as the
  // image is, beneath the grid.
  draw() {
    const s = this.state;
    if (!s.image) {
      this.image = null;
      if (this.mesh) {
        this.ctx.scene.remove(this.mesh);
        this.mesh.geometry.dispose();
        this.mesh.material.map?.dispose();
        this.mesh.material.dispose();
        this.mesh = null;
      }
      this.ctx.redraw();
      return;
    }
    const lay = (texture) => {
      const cur = this.state;
      if (!cur?.image) return;
      const img = texture.image;
      const h = (cur.width * img.height) / Math.max(1, img.width);
      if (!this.mesh) {
        const material = new THREE.MeshBasicMaterial({ map: texture, transparent: true, depthWrite: false });
        this.mesh = new THREE.Mesh(new THREE.PlaneGeometry(1, 1), material);
        this.mesh.renderOrder = -2;
        this.mesh.name = 'floor-drawing';
        this.ctx.scene.add(this.mesh);
      } else if (this.mesh.material.map !== texture) {
        this.mesh.material.map?.dispose();
        this.mesh.material.map = texture;
        this.mesh.material.needsUpdate = true;
      }
      this.mesh.scale.set(cur.width, h, 1);
      this.mesh.position.set(cur.x, cur.y, -0.002);
      this.mesh.rotation.set(0, 0, (cur.yaw * Math.PI) / 180);
      this.mesh.material.opacity = cur.opacity;
      this.ctx.redraw();
      if (this.framePending) {
        this.framePending = false;
        this.ctx.frame(new THREE.Box3().setFromObject(this.mesh));
      }
    };
    if (this.image === s.image && this.mesh) {
      lay(this.mesh.material.map);
      return;
    }
    const wanted = s.image;
    this.image = wanted;
    new THREE.TextureLoader().load(wanted, (texture) => {
      if (this.state?.image !== wanted) {
        texture.dispose();
        return;
      }
      texture.colorSpace = THREE.SRGBColorSpace;
      texture.anisotropy = 8;
      lay(texture);
    });
  }
}
