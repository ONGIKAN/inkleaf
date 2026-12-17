import init, { App } from './pkg/ink_wasm.js';

const canvas = document.getElementById('board');
const ctx = canvas.getContext('2d', { alpha: false, desynchronized: true });
const $ = (id) => document.getElementById(id);

let engine = null;
let dpr = Math.min(window.devicePixelRatio || 1, 2.5);
let cssW = 1, cssH = 1;
const SELFTEST = new URLSearchParams(location.search).has('selftest');
let needs = true;
let fingerDraw = true;
let drawing = false;
let panning = null;
let gesture = null;
let lastPenAt = -1e9;
let penMode = false;
let lastFrame = null;
let xformDrag = null;
let handles = [];

const pointers = new Map();
const pathCache = new Map();

let additiveMode = false;
let spaceDown = false;
let lastPenTap = { x: 0, y: 0 };
let lastPenTapAt = 0;

function mark() { needs = true; }

function toast(msg) {
  const t = $('toast');
  t.textContent = msg;
  t.classList.add('show');
  clearTimeout(toast._t);
  toast._t = setTimeout(() => t.classList.remove('show'), 1600);
}

function fmtBytes(n) {
  return n > 1024 * 1024 ? (n / 1048576).toFixed(1) + ' MB' : Math.round(n / 1024) + ' KB';
}

function resize() {
  dpr = Math.min(window.devicePixelRatio || 1, 2.5);
  // 平板模式下画布被左右栏夹在中间，尺寸以布局盒为准
  const r = canvas.getBoundingClientRect();
  cssW = Math.max(1, Math.round(r.width || window.innerWidth));
  cssH = Math.max(1, Math.round(r.height || window.innerHeight));
  canvas.width = Math.round(cssW * dpr);
  canvas.height = Math.round(cssH * dpr);
  if (engine) engine.set_canvas(cssW, cssH);
  mark();
}

function isWide() {
  return window.innerWidth >= 1024;
}

function pos(e) {
  const r = canvas.getBoundingClientRect();
  return { x: e.clientX - r.left, y: e.clientY - r.top };
}

function press(e) {
  if (e.pointerType === 'mouse') return 0.5;
  return e.pressure > 0 ? e.pressure : 0.5;
}

function getPath(it) {
  const hit = pathCache.get(it.id);
  if (hit && hit.d === it.d) return hit.p;
  let p;
  try { p = new Path2D(it.d); } catch (_) { p = new Path2D(); }
  pathCache.set(it.id, { d: it.d, p });
  return p;
}


function invAffine(t) {
  const [a, b, c, d, e, f] = t;
  const det = a * d - b * c || 1e-9;
  return [d / det, -b / det, -c / det, a / det, (c * f - d * e) / det, (b * e - a * f) / det];
}

/// 把文档坐标包围盒映射回对象本地坐标（渐变要在本地空间里创建）
function localBox(bb, t) {
  if (!t) return bb;
  const m = invAffine(t);
  const pts = [
    [bb[0], bb[1]], [bb[2], bb[1]], [bb[2], bb[3]], [bb[0], bb[3]],
  ].map(([x, y]) => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]);
  const xs = pts.map((p) => p[0]);
  const ys = pts.map((p) => p[1]);
  return [Math.min(...xs), Math.min(...ys), Math.max(...xs), Math.max(...ys)];
}

// 渐变在对象本地坐标里创建：此时 CTM 就是 doc→device，b 是文档坐标包围盒
function paintStyle(p, b) {
  if (!p) return null;
  if (typeof p === 'string') return p;
  const [x0, y0, x1, y1] = b;
  const bw = Math.max(x1 - x0, 1e-6);
  const bh = Math.max(y1 - y0, 1e-6);
  let g;
  if (p.k === 'l') {
    g = ctx.createLinearGradient(
      x0 + p.x1 * bw, y0 + p.y1 * bh,
      x0 + p.x2 * bw, y0 + p.y2 * bh,
    );
  } else {
    const r = Math.max(p.r * Math.max(bw, bh), 0.01);
    g = ctx.createRadialGradient(
      x0 + p.cx * bw, y0 + p.cy * bh, 0,
      x0 + p.cx * bw, y0 + p.cy * bh, r,
    );
  }
  for (const [o, c, a] of p.s) {
    g.addColorStop(Math.max(0, Math.min(1, o)), a >= 1 ? c : hexA(c, a));
  }
  return g;
}

function hexA(hex, a) {
  const n = parseInt(hex.slice(1), 16);
  return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},${a})`;
}


// ---------- 变换手柄 ----------
const HANDLE_POS = [
  ['nw', 0, 0], ['n', 0.5, 0], ['ne', 1, 0],
  ['e', 1, 0.5], ['se', 1, 1], ['s', 0.5, 1],
  ['sw', 0, 1], ['w', 0, 0.5],
];

function selItem(frame) {
  if (!frame.sel) return null;
  return frame.items.find((it) => it.id === frame.sel) || null;
}

function computeHandles(frame, s) {
  handles = [];
  if (frame.tool !== 'select') return;
  const it = selItem(frame);
  if (!it || !it.bb) return;
  const [x0, y0, x1, y1] = it.bb;
  const { tx, ty } = frame.view;
  const toS = (x, y) => [x * s + tx, y * s + ty];
  for (const [mode, fx, fy] of HANDLE_POS) {
    const [hx, hy] = toS(x0 + (x1 - x0) * fx, y0 + (y1 - y0) * fy);
    handles.push({
      mode, hx, hy,
      ax: x0 + (x1 - x0) * (1 - fx),
      ay: y0 + (y1 - y0) * (1 - fy),
      mx: x0 + (x1 - x0) * 0.5,
      my: y0 + (y1 - y0) * 0.5,
    });
  }
  const [rx, ry] = toS((x0 + x1) / 2, y0);
  handles.push({ mode: 'rot', hx: rx, hy: ry - (isWide() ? 44 : 34), ax: (x0 + x1) / 2, ay: (y0 + y1) / 2, mx: (x0 + x1) / 2, my: (y0 + y1) / 2 });
}

function drawHandles(frame, s) {
  computeHandles(frame, s);
  if (!handles.length) return;
  ctx.save();
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const r = isWide() ? 9 : 7;
  for (const h of handles) {
    if (h.mode === 'rot') {
      ctx.beginPath();
      ctx.arc(h.hx, h.hy, r, 0, Math.PI * 2);
      ctx.fillStyle = '#fff';
      ctx.strokeStyle = '#6c8cff';
      ctx.lineWidth = 1.6;
      ctx.fill();
      ctx.stroke();
      // 从顶边到旋转柄的连线
      const top = handles.find((k) => k.mode === 'n');
      if (top) {
        ctx.beginPath();
        ctx.moveTo(top.hx, top.hy);
        ctx.lineTo(h.hx, h.hy);
        ctx.strokeStyle = 'rgba(108,140,255,.55)';
        ctx.lineWidth = 1.2;
        ctx.stroke();
      }
    } else {
      ctx.beginPath();
      ctx.rect(h.hx - r * 0.72, h.hy - r * 0.72, r * 1.44, r * 1.44);
      ctx.fillStyle = '#fff';
      ctx.strokeStyle = '#6c8cff';
      ctx.lineWidth = 1.6;
      ctx.fill();
      ctx.stroke();
    }
  }
  ctx.restore();
}

function hitHandle(sx, sy) {
  let best = null;
  const reach = isWide() ? 24 : 16;
  let bestD = reach * reach;
  for (const h of handles) {
    const d = (h.hx - sx) ** 2 + (h.hy - sy) ** 2;
    if (d < bestD) { bestD = d; best = h; }
  }
  return best;
}

function screenToDoc(frame, sx, sy) {
  const { s, tx, ty } = frame.view;
  return { x: (sx - tx) / s, y: (sy - ty) / s };
}

function render() {
  const frame = JSON.parse(engine.frame());
  const { s, tx, ty } = frame.view;
  lastFrame = frame;

  ctx.setTransform(0, 0, 0, 0, 0, 0);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.fillStyle = '#f7f7f8';
  ctx.fillRect(0, 0, cssW, cssH);

  // 视口变换：文档坐标 → CSS 像素 → 设备像素
  ctx.setTransform(dpr * s, 0, 0, dpr * s, dpr * tx, dpr * ty);

  for (const it of frame.items) {
    const path = getPath(it);
    ctx.save();
    // Canvas 的渐变坐标按「绘制时的 CTM」解释，所以必须先应用对象 transform，
    // 再把包围盒换算回本地坐标，否则会被平移/缩放叠加一次。
    const t = it.t;
    if (t) ctx.transform(t[0], t[1], t[2], t[3], t[4], t[5]);
    const lb = localBox(it.bb, t);
    const fill = paintStyle(it.fill, lb);
    const strokePaint = it.stroke ? (paintStyle(it.stroke, lb) || it.stroke) : null;
    if (fill) { ctx.fillStyle = fill; ctx.fill(path); }
    if (strokePaint) {
      ctx.strokeStyle = strokePaint;
      ctx.lineWidth = Math.max(it.w, 0.4);
      ctx.lineJoin = it.join || 'round';
      ctx.lineCap = it.cap || 'round';
      if (it.dash && it.dash.length) ctx.setLineDash(it.dash); else ctx.setLineDash([]);
      ctx.stroke(path);
      ctx.setLineDash([]);
    }
    const chosen = (frame.sels || []).includes(it.id) && it.id !== 0;
    if (chosen) {
      const primary = it.id === frame.sel;
      ctx.strokeStyle = primary ? '#6c8cff' : '#6c8cff99';
      ctx.lineWidth = (primary ? 1.8 : 1.2) / s;
      ctx.setLineDash([6 / s, 5 / s]);
      ctx.stroke(path);
      ctx.setLineDash([]);
    }
    ctx.restore();
  }

  // 框选矩形
  if (frame.mq) {
    const [x0, y0, x1, y1] = frame.mq;
    ctx.save();
    ctx.fillStyle = 'rgba(108,140,255,0.12)';
    ctx.strokeStyle = '#6c8cff';
    ctx.lineWidth = 1.4 / s;
    ctx.setLineDash([5 / s, 4 / s]);
    ctx.fillRect(x0, y0, x1 - x0, y1 - y0);
    ctx.strokeRect(x0, y0, x1 - x0, y1 - y0);
    ctx.setLineDash([]);
    ctx.restore();
  }

  // 钢笔锚点
  if (frame.pa && frame.pa.length) {
    ctx.save();
    for (let i = 0; i < frame.pa.length; i++) {
      const [x, y] = frame.pa[i];
      const r = (i === 0 ? 6 : 4.5) / s;
      ctx.beginPath();
      ctx.rect(x - r, y - r, r * 2, r * 2);
      ctx.fillStyle = i === 0 ? '#6c8cff' : '#fff';
      ctx.fill();
      ctx.strokeStyle = '#6c8cff';
      ctx.lineWidth = 1.6 / s;
      ctx.stroke();
    }
    ctx.restore();
  }

  // 变换手柄（单选、非节点工具时）
  drawHandles(frame, s);

  // 节点手柄
  if (frame.nodes && frame.nodes.length) {
    const r = 5 / s;
    ctx.fillStyle = '#fff';
    ctx.strokeStyle = '#6c8cff';
    ctx.lineWidth = 1.6 / s;
    for (const [x, y] of frame.nodes) {
      ctx.beginPath();
      ctx.rect(x - r, y - r, r * 2, r * 2);
      ctx.fill();
      ctx.stroke();
    }
  }

  const st = JSON.parse(engine.stats());
  const nsel = (lastFrame?.sels || []).length;
  $('stat').textContent = st.shapes + ' 个对象' + (nsel > 1 ? ` · 已选 ${nsel}` : '');
  const sc = $('selCount');
  if (sc) sc.textContent = `已选 ${nsel}`;
  $('zoom').textContent = Math.round(s * 100) + '%';
  $('btnUndo').disabled = !st.undo;
  $('btnRedo').disabled = !st.redo;
  refreshLayers();
}

function loop() {
  if (needs) { needs = false; render(); }
  requestAnimationFrame(loop);
}

// ---------- 输入 ----------

canvas.addEventListener('pointerdown', (e) => {
  try { canvas.setPointerCapture(e.pointerId); } catch (_) { /* 合成事件或已释放 */ }
  if (e.pointerType === 'pen') {
    lastPenAt = performance.now();
    // 大屏平板上手掌很容易蹭到：一旦用过笔，手指自动降级为「只导航」
    if (!penMode) {
      penMode = true;
      if (fingerDraw) {
        fingerDraw = false;
        const cb = $('fingerDraw');
        if (cb) cb.checked = false;
        toast('检测到手写笔，手指已改为只导航');
      }
    }
  }
  pointers.set(e.pointerId, { x: e.clientX, y: e.clientY });

  if (pointers.size === 2) { startGesture(); return; }
  if (pointers.size > 2) return;

  const p = pos(e);
  const kind = e.pointerType || 'mouse';
  // 抓手：空格 / 中键 / 抓手工具直接把画布拖走
  const handMode = (lastFrame && lastFrame.tool === 'hand') || spaceDown || e.button === 1;
  if (handMode) {
    drawing = false;
    panning = { x: e.clientX, y: e.clientY };
    canvas.style.cursor = 'grabbing';
    return;
  }
  // 手掌误触：笔落下后 1.2 秒内，手指只做导航
  const palmGuard = kind === 'touch' && performance.now() - lastPenAt < 1200;
  if (kind === 'touch' && (!fingerDraw || palmGuard)) { panning = { x: e.clientX, y: e.clientY }; return; }

  // 双击（同一位置两次）结束钢笔路径
  if (lastFrame && lastFrame.tool === 'pen') {
    const now = performance.now();
    if (now - lastPenTapAt < 320 && Math.hypot(p.x - lastPenTap.x, p.y - lastPenTap.y) < 14) {
      engine.finish_pen(false);
      lastPenTapAt = 0;
      mark();
      pointers.delete(e.pointerId);
      return;
    }
    lastPenTap = p;
    lastPenTapAt = now;
  }

  // 选择工具下先判手柄
  if (lastFrame && lastFrame.tool === 'select') {
    const h = hitHandle(p.x, p.y);
    if (h && lastFrame?.sel) {
      const d = screenToDoc(lastFrame, p.x, p.y);
      if (engine.xform_begin()) {
        xformDrag = {
          mode: h.mode,
          ax: h.ax, ay: h.ay, mx: h.mx, my: h.my,
          last: d,
          angle: Math.atan2(d.y - h.my, d.x - h.mx),
        };
        pointers.delete(e.pointerId);
        mark();
        return;
      }
    }
  }

  drawing = true;
  const add = !!(e.shiftKey || e.ctrlKey || e.metaKey || additiveMode);
  engine.pointer_down(p.x, p.y, press(e), kind, add);
  mark();
});

canvas.addEventListener('pointermove', (e) => {
  const rec = pointers.get(e.pointerId);
  if (rec) { rec.x = e.clientX; rec.y = e.clientY; }

  if (xformDrag) { updateXform(e); return; }
  if (pointers.size >= 2) { updateGesture(); return; }

  if (panning) {
    const dx = e.clientX - panning.x;
    const dy = e.clientY - panning.y;
    panning = { x: e.clientX, y: e.clientY };
    engine.pan(dx, dy);
    mark();
    return;
  }
  if (!drawing) return;
  if (e.pointerType === 'pen') lastPenAt = performance.now();

  let evs = e.getCoalescedEvents ? e.getCoalescedEvents() : [];
  if (!evs || !evs.length) evs = [e];
  for (const ev of evs) {
    const q = pos(ev);
    engine.pointer_move(q.x, q.y, press(ev), ev.pointerType || 'mouse');
  }
  mark();
});

function endPointer(e) {
  pointers.delete(e.pointerId);
  if (canvas.style.cursor === 'grabbing') canvas.style.cursor = 'grab';
  if (xformDrag) {
    engine.xform_end();
    xformDrag = null;
    mark();
  }
  if (drawing) {
    const p = pos(e);
    engine.pointer_up(p.x, p.y);
    drawing = false;
    mark();
  }
  panning = null;
  if (pointers.size < 2) gesture = null;
}

canvas.addEventListener('pointerup', endPointer);
canvas.addEventListener('pointercancel', (e) => {
  pointers.delete(e.pointerId);
  if (drawing) { engine.pointer_cancel(); drawing = false; }
  if (xformDrag) { engine.xform_end(); xformDrag = null; }
  panning = null;
  gesture = null;
  mark();
});


function updateXform(e) {
  const f = lastFrame;
  if (!f || !xformDrag) return;
  const p = pos(e);
  const cur = screenToDoc(f, p.x, p.y);
  const d = xformDrag;
  if (d.mode === 'rot') {
    const ang = Math.atan2(cur.y - d.my, cur.x - d.mx);
    let deg = (ang - d.angle) * 180 / Math.PI;
    if (e.shiftKey) deg = Math.round(deg / 15) * 15;
    if (Math.abs(deg) > 0.01) {
      engine.xform_rotate(d.mx, d.my, deg);
      d.angle = ang;
      mark();
    }
    return;
  }
  const spanX = Math.abs(d.last.x - d.ax) > 1e-6 ? (cur.x - d.ax) / (d.last.x - d.ax) : 1;
  const spanY = Math.abs(d.last.y - d.ay) > 1e-6 ? (cur.y - d.ay) / (d.last.y - d.ay) : 1;
  const lockX = d.mode === 'n' || d.mode === 's';
  const lockY = d.mode === 'e' || d.mode === 'w';
  let fx = lockX ? 1 : spanX;
  let fy = lockY ? 1 : spanY;
  if (e.shiftKey && !lockX && !lockY) {
    const k = Math.max(Math.abs(fx), Math.abs(fy));
    fx = Math.sign(fx) * k;
    fy = Math.sign(fy) * k;
  }
  if (Math.abs(fx) < 0.02) fx = Math.sign(fx) * 0.02;
  if (Math.abs(fy) < 0.02) fy = Math.sign(fy) * 0.02;
  if (Math.abs(fx - 1) > 1e-4 || Math.abs(fy - 1) > 1e-4) {
    engine.xform_scale(d.ax, d.ay, fx, fy);
    d.last = cur;
    mark();
  }
}

function pair() {
  const v = [...pointers.values()];
  return [v[0], v[1]];
}

function startGesture() {
  if (drawing) { engine.pointer_cancel(); drawing = false; }
  if (xformDrag) { engine.xform_end(); xformDrag = null; }
  panning = null;
  const [a, b] = pair();
  gesture = {
    d: Math.hypot(a.x - b.x, a.y - b.y) || 1,
    cx: (a.x + b.x) / 2,
    cy: (a.y + b.y) / 2,
  };
  mark();
}

function updateGesture() {
  if (!gesture) return;
  const [a, b] = pair();
  if (!a || !b) return;
  const d = Math.hypot(a.x - b.x, a.y - b.y) || 1;
  const cx = (a.x + b.x) / 2;
  const cy = (a.y + b.y) / 2;
  const k = d / gesture.d;
  if (Math.abs(k - 1) > 0.0005) engine.zoom_at(k, cx, cy);
  engine.pan(cx - gesture.cx, cy - gesture.cy);
  gesture = { d, cx, cy };
  mark();
}

canvas.addEventListener('wheel', (e) => {
  e.preventDefault();
  const p = pos(e);
  engine.zoom_at(e.deltaY < 0 ? 1.12 : 1 / 1.12, p.x, p.y);
  mark();
}, { passive: false });

// ---------- UI ----------

const COLORS = ['#1c1e24', '#e5484d', '#f5a524', '#30a46c', '#0091ff', '#8e4ec6', '#ffffff'];
const toggles = ['pencil', 'pen', 'hand', 'node', 'select', 'rect', 'ellipse', 'eraser'];

function buildColors() {
  const box = $('colors');
  COLORS.forEach((c, i) => {
    const b = document.createElement('button');
    b.className = 'swatch' + (i === 0 ? ' on' : '');
    b.style.background = c;
    b.dataset.color = c;
    b.addEventListener('click', () => {
      engine.set_color(c);
      [...box.children].forEach((x) => x.classList.remove('on'));
      b.classList.add('on');
      mark();
    });
    box.appendChild(b);
  });
}

function setTool(t) {
  engine.set_tool(t);
  toggles.forEach((name) => {
    document.querySelector(`.tool[data-tool="${name}"]`)?.classList.toggle('active', name === t);
  });
  const wantPanel = ['pencil', 'pen', 'rect', 'ellipse', 'eraser'].includes(t);
  canvas.style.cursor = t === 'hand' ? 'grab' : 'default';
  $('panel').classList.toggle('show', wantPanel);
  if (isWide()) $('panel').classList.add('show');
  mark();
}


// ---------- 图层 ----------
let layerSig = '';

function layerState() {
  return JSON.parse(engine.layers_json());
}

function refreshLayers(force) {
  const box = $('layerList');
  const sheet = $('layers');
  if (!sheet.classList.contains('show')) return;
  const st = layerState();
  const sig = JSON.stringify(st);
  if (!force && sig === layerSig) return;
  layerSig = sig;
  box.innerHTML = '';
  // 顶层画在最上面：反序显示
  st.layers.slice().reverse().forEach((l) => {
    const li = document.createElement('li');
    if (l.i === st.active) li.classList.add('on');
    if (!l.visible) li.classList.add('off');

    const eye = document.createElement('button');
    eye.className = 'eye';
    eye.textContent = l.visible ? '◉' : '○';
    eye.title = l.visible ? '隐藏' : '显示';
    eye.addEventListener('click', (ev) => {
      ev.stopPropagation();
      engine.toggle_layer(l.i);
      refreshLayers(true);
      mark();
    });

    const nm = document.createElement('span');
    nm.className = 'nm';
    nm.textContent = l.name;

    const ct = document.createElement('span');
    ct.className = 'ct';
    ct.textContent = l.count ? l.count + ' 个' : '空';

    const del = document.createElement('button');
    del.className = 'del';
    del.textContent = '✕';
    del.addEventListener('click', (ev) => {
      ev.stopPropagation();
      if (engine.delete_layer(l.i)) {
        toast('已删除该图层');
        refreshLayers(true);
        mark();
      } else {
        toast('至少要保留一个图层');
      }
    });

    li.append(eye, nm, ct, del);
    li.addEventListener('click', () => {
      engine.set_active_layer(l.i);
      refreshLayers(true);
      mark();
    });
    box.appendChild(li);
  });
}

function toggleLayers(open) {
  $('layers').classList.toggle('show', open);
  $('btnLayers').classList.toggle('active', open);
  if (open) refreshLayers(true);
}

function bindUi() {
  buildColors();
  document.querySelectorAll('.tool').forEach((b) => {
    b.addEventListener('click', () => setTool(b.dataset.tool));
  });
  $('width').addEventListener('input', (e) => {
    engine.set_width(parseFloat(e.target.value));
    $('widthOut').textContent = e.target.value;
  });
  $('fingerDraw').addEventListener('change', (e) => { fingerDraw = e.target.checked; });
  $('btnUndo').addEventListener('click', () => { engine.undo(); mark(); });
  $('btnRedo').addEventListener('click', () => { engine.redo(); mark(); });
  $('btnDelete').addEventListener('click', () => {
    const n = (lastFrame?.sels || []).length;
    if (engine.delete_selected()) toast(n > 1 ? `已删除 ${n} 个` : '已删除');
    else toast('先选中对象');
    mark();
  });
  $('strokeOn').addEventListener('change', (e) => {
    const n = engine.set_stroke_on(e.target.checked);
    toast(e.target.checked ? (n ? `描边已开 · ${n} 个对象` : '描边已开') : (n ? `描边已关 · ${n} 个对象` : '描边已关'));
    mark();
  });
  $('dashSeg').addEventListener('click', (e) => {
    const b = e.target.closest('.segbtn');
    if (!b) return;
    const k = parseInt(b.dataset.dash, 10) || 0;
    engine.set_dash(k);
    [...$('dashSeg').children].forEach((x) => x.classList.toggle('on', x === b));
    const names = ['实线', '虚线', '点线', '点划线'];
    toast(names[k] + (engine.stroke_on ? '' : '·先开描边'));
    mark();
  });
  let capMode = 1, joinMode = 1;
  const capNames = ['平头', '圆头', '方头'], joinNames = ['尖角', '圆角', '斜角'];
  $('btnCap').addEventListener('click', () => {
    capMode = (capMode + 1) % 3;
    engine.set_cap(capMode);
    $('btnCap').textContent = '端点 ' + capNames[capMode].slice(0, 1);
    toast('端点：' + capNames[capMode]);
    mark();
  });
  $('btnJoin').addEventListener('click', () => {
    joinMode = (joinMode + 1) % 3;
    engine.set_join(joinMode);
    $('btnJoin').textContent = '拐角 ' + joinNames[joinMode].slice(0, 1);
    toast('拐角：' + joinNames[joinMode]);
    mark();
  });
  $('btnStroke2Path').addEventListener('click', () => {
    const n = engine.stroke_to_path();
    toast(n ? `已把 ${n} 个描边转成路径` : '选中的对象没有描边');
    mark();
  });
  $('additive').addEventListener('change', (e) => {
    additiveMode = e.target.checked;
    toast(additiveMode ? '加选：点选追加，再点取消' : '加选已关');
  });
  $('btnSelAll').addEventListener('click', () => {
    engine.select_all();
    setTool('select');
    mark();
    toast(`已全选 ${(lastFrame?.sels || []).length} 个`);
  });
  $('btnLayers').addEventListener('click', () => toggleLayers(!$('layers').classList.contains('show')));
  $('btnCloseLayers').addEventListener('click', () => toggleLayers(false));
  $('btnAddLayer').addEventListener('click', () => {
    const i = engine.add_layer();
    toast('已新建图层 ' + (i + 1));
    refreshLayers(true);
    mark();
  });
  $('btnFit').addEventListener('click', () => { engine.fit_view(); mark(); });
  let fillMode = 0;
  $('fillSeg').addEventListener('click', (e) => {
    const b = e.target.closest('.segbtn');
    if (!b) return;
    fillMode = parseInt(b.dataset.fill, 10) || 0;
    engine.set_fill_mode(fillMode);
    [...$('fillSeg').children].forEach((x) => x.classList.toggle('on', x === b));
    toast(fillMode === 0 ? '纯色填充' : fillMode === 1 ? '线性渐变' : '径向渐变');
    mark();
  });
  $('gradRev').addEventListener('change', (e) => {
    engine.set_gradient_reverse(e.target.checked);
    mark();
  });
  $('btnDup').addEventListener('click', () => {
    const id = engine.duplicate_selected(12, 12);
    toast(id ? '已再制一份' : '先选中一个对象');
    mark();
  });
  $('btnRaise').addEventListener('click', () => {
    toast(engine.raise_selected() ? '上移一层' : '已经在最上面了');
    mark();
  });
  $('btnLower').addEventListener('click', () => {
    toast(engine.lower_selected() ? '下移一层' : '已经在最下面了');
    mark();
  });
  $('btnSave').addEventListener('click', saveSvg);
  $('btnPng').addEventListener('click', exportPng);
  $('btnOpen').addEventListener('click', () => $('fileInput').click());
  $('fileInput').addEventListener('change', async (e) => {
    const f = e.target.files?.[0];
    if (!f) return;
    const text = await f.text();
    if (engine.load_svg(text)) { toast('已打开 ' + f.name); panToContent(); }
    else toast('这个 SVG 解析不了');
    e.target.value = '';
    mark();
  });

  window.addEventListener('resize', resize);
  window.addEventListener('orientationchange', () => setTimeout(resize, 120));
  window.addEventListener('keydown', onKey);
  window.addEventListener('keyup', (e) => {
    if (e.key === ' ') {
      spaceDown = false;
      if (canvas.style.cursor === 'grab') canvas.style.cursor = 'default';
    }
  });
  setTool('pencil');
}

function panToContent() {
  // 打开后把视口挪到内容左上，避免空白屏
  engine.pan(24, 24);
  mark();
}

function onKey(e) {
  const k = e.key.toLowerCase();
  if ((e.metaKey || e.ctrlKey) && k === 'z') {
    e.preventDefault();
    if (e.shiftKey) engine.redo(); else engine.undo();
    mark();
    return;
  }
  if ((e.metaKey || e.ctrlKey) && k === 'd') {
    e.preventDefault();
    if (engine.duplicate_selected(12, 12)) mark();
    return;
  }
  if (e.key === 'Delete' || e.key === 'Backspace') {
    if (engine.delete_selected()) mark();
    return;
  }
  if ((e.ctrlKey || e.metaKey) && (e.key === 'a' || e.key === 'A')) {
    e.preventDefault();
    engine.select_all();
    setTool('select');
    mark();
    toast(`已全选 ${(lastFrame?.sels || []).length} 个`);
    return;
  }
  if (e.key === 'Escape' && engine.pen_active()) {
    engine.cancel_pen();
    mark();
    toast('已放弃这条曲线');
    return;
  }
  if (e.key === 'Enter' && engine.pen_active()) {
    engine.finish_pen(false);
    mark();
    toast('曲线已落笔');
    return;
  }
  if (e.key === ' ') {
    spaceDown = true;
    canvas.style.cursor = 'grab';
    return;
  }
  const map = { v: 'select', p: 'pencil', c: 'pen', h: 'hand', e: 'eraser', r: 'rect', o: 'ellipse', n: 'node' };
  if (map[k]) setTool(map[k]);
}

// ---------- 文件 ----------

function download(blob, name) {
  const a = document.createElement('a');
  a.href = URL.createObjectURL(blob);
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 3000);
}

async function saveSvg() {
  const svg = engine.save_svg();
  if (window.__TAURI__?.core?.invoke) {
    try {
      await window.__TAURI__.core.invoke('save_file', { name: 'inkleaf.svg', contents: svg });
      toast('已保存到应用目录');
      return;
    } catch (_) { /* 回落到下载 */ }
  }
  download(new Blob([svg], { type: 'image/svg+xml' }), 'inkleaf.svg');
  toast('已导出 inkleaf.svg（' + fmtBytes(svg.length) + '）');
}

function exportPng() {
  canvas.toBlob((b) => {
    if (!b) return toast('导出失败');
    download(b, 'inkleaf.png');
    toast('已导出 inkleaf.png');
  }, 'image/png');
}

// ---------- 自检与演示 ----------

function demoStroke(e, w, h) {
  // 用合成的压感采样画一条 S 形，验证 平滑→轮廓→渲染 全链路
  const pts = [];
  const x0 = w * 0.08, x1 = w * 0.92, y0 = h * 0.26;
  for (let i = 0; i <= 90; i++) {
    const t = i / 90;
    const x = x0 + (x1 - x0) * t;
    const y = y0 + Math.sin(t * Math.PI * 2.2) * h * 0.09;
    const p = 0.25 + 0.75 * Math.abs(Math.sin(t * Math.PI * 1.3));
    pts.push([x, y, p]);
  }
  e.set_tool('pencil');
  e.set_width(Math.max(6, Math.round(w * 0.022)));
  e.set_color('#1c1e24');
  e.pointer_down(pts[0][0], pts[0][1], pts[0][2], 'pen', false);
  for (let i = 1; i < pts.length; i++) e.pointer_move(pts[i][0], pts[i][1], pts[i][2], 'pen');
  e.pointer_up(pts[pts.length - 1][0], pts[pts.length - 1][1]);
}

function dragShape(e, tool, x, y, w, h, color) {
  e.set_tool(tool);
  if (color) e.set_color(color);
  e.pointer_down(x, y, 0.5, 'pen', false);
  e.pointer_move(x + w * 0.5, y + h * 0.5, 0.5, 'pen');
  e.pointer_move(x + w, y + h, 0.5, 'pen');
  e.pointer_up(x + w, y + h);
}

function runDemo() {
  const w = window.innerWidth, h = window.innerHeight;
  demoStroke(engine, w, h);
  dragShape(engine, 'rect', w * 0.08, h * 0.46, w * 0.34, h * 0.14, '#0091ff');
  dragShape(engine, 'ellipse', w * 0.54, h * 0.46, w * 0.3, h * 0.14, '#30a46c');
  engine.set_tool('node');
  mark();
}

async function boot() {
  await init();
  engine = new App();
  resize();
  bindUi();
  const q = new URLSearchParams(location.search);
  if (q.has('demo')) runDemo();
  if (q.has('grad')) {
    const w = window.innerWidth, h = window.innerHeight;
    engine.set_tool('rect');
    engine.set_fill_mode(1);
    dragShape(engine, 'rect', w * 0.08, h * 0.22, w * 0.6, h * 0.16, '#0091ff');
    engine.set_fill_mode(2);
    dragShape(engine, 'ellipse', w * 0.3, h * 0.44, w * 0.42, h * 0.15, '#8e4ec6');
    engine.set_fill_mode(0);
    const gi = JSON.parse(engine.frame()).items.find((x) => x.fill && x.fill.k === 'l');
    setTool('select');
    if (gi) engine.select_id(gi.id);
  }
  if (q.has('multi')) {
    const br = $('board').getBoundingClientRect();
    const w = br.width, h = br.height;
    engine.set_stroke_on(true);
    const mk = (tool, color, dash, x, y, ww, hh) => {
      engine.clear_selection();
      engine.set_dash(dash);
      dragShape(engine, tool, x, y, ww, hh, color);
    };
    mk('rect', '#0091ff', 0, w * 0.04, h * 0.14, w * 0.26, h * 0.11);
    mk('rect', '#30a46c', 1, w * 0.35, h * 0.14, w * 0.26, h * 0.11);
    mk('ellipse', '#8e4ec6', 2, w * 0.66, h * 0.14, w * 0.26, h * 0.11);
    mk('rect', '#e5484d', 3, w * 0.04, h * 0.48, w * 0.3, h * 0.15);
    engine.clear_selection();
    engine.set_dash(0);
    engine.set_tool('select');
    // 停在框选过程中，好看到虚线选框
    const cv = $('board');
    const r = br;
    const sx = r.left + 30, sy = r.top + 110;
    cv.dispatchEvent(new PointerEvent('pointerdown', { pointerId: 91, clientX: sx, clientY: sy, pointerType: 'pen', bubbles: true, isPrimary: true }));
    cv.dispatchEvent(new PointerEvent('pointermove', { pointerId: 91, clientX: sx + r.width * 0.92, clientY: sy + r.height * 0.30, pointerType: 'pen', bubbles: true }));
  }
  if (q.has('pen')) {
    const br = $('board').getBoundingClientRect();
    const w = br.width, h = br.height;
    setTool('pen');
    engine.set_color('#0091ff');
    engine.set_width(5);
    // 一条闭合的贝壳状曲线
    // 沿圆周取点，手柄沿切线拖出 → 闭合后平滑无尖角
    const cx = w * 0.30, cy = h * 0.40, R = Math.min(w, h) * 0.17;
    for (let i = 0; i < 6; i++) {
      const a = (i / 6) * Math.PI * 2 - Math.PI / 2;
      const x = cx + Math.cos(a) * R, y = cy + Math.sin(a) * R;
      const tx = -Math.sin(a) * R * 0.55, ty = Math.cos(a) * R * 0.55;
      engine.pointer_down(x, y, 0.5, 'pen', false);
      engine.pointer_move(x + tx, y + ty, 0.5, 'pen');
      engine.pointer_up(x + tx, y + ty);
    }
    engine.finish_pen(true);
    setTool('pen');
    // 再起一条正在画的曲线，展示锚点与预览段
    engine.set_color('#e5484d');
    engine.set_width(4);
    engine.pointer_down(w * 0.56, h * 0.60, 0.5, 'pen', false);
    engine.pointer_move(w * 0.62, h * 0.52, 0.5, 'pen');
    engine.pointer_up(w * 0.62, h * 0.52);
    engine.pointer_down(w * 0.74, h * 0.64, 0.5, 'pen', false);
    engine.pointer_move(w * 0.80, h * 0.72, 0.5, 'pen');
    engine.pointer_up(w * 0.80, h * 0.72);
    engine.pointer_down(w * 0.62, h * 0.80, 0.5, 'pen', false);
    engine.pointer_up(w * 0.62, h * 0.80);
    mark();
  }
  if (q.has('layers')) {
    runDemo();
    engine.add_layer();
    dragShape(engine, 'ellipse', window.innerWidth * 0.58, window.innerHeight * 0.64, 110, 70, '#8e4ec6');
    toggleLayers(true);
  }
  requestAnimationFrame(loop);
  $('ver').textContent = engine.version();

  // 自检钩子：headless 里读这个判断链路是否通
  window.__smoke = () => JSON.parse(engine.stats());
  if (SELFTEST) runSelftest();
  window.__engine = engine;
  if (new URLSearchParams(location.search).has('dump')) {
    const pre = document.createElement('pre');
    pre.id = 'dump';
    pre.textContent = engine.frame();
    document.body.appendChild(pre);
  }
  window.__renderOnce = () => { render(); return true; };
}

async function runSelftest() {
  const out = [];
  try {
    selftestBody(out);
  } catch (err) {
    out.push('FAIL 抛出异常 :: ' + (err && err.stack ? err.stack.split('\n')[0] : err));
  }
  const pre = document.createElement('pre');
  pre.id = 'test';
  pre.textContent = out.join('\n');
  document.body.appendChild(pre);
}

function selftestBody(out) {
  const ok = (name, cond, extra) => out.push((cond ? 'PASS ' : 'FAIL ') + name + (extra ? ' :: ' + extra : ''));
  ok('wasm 初始化', !!engine, engine && engine.version());
  const before = JSON.parse(engine.stats()).shapes;
  demoStroke(engine, window.innerWidth, window.innerHeight);
  const after = JSON.parse(engine.stats()).shapes;
  ok('手绘产生对象', after === before + 1, `${before} → ${after}`);
  const svg = engine.save_svg();
  ok('导出 SVG', svg.startsWith('<?xml') && svg.includes('<path'), svg.length + ' 字节');
  const e2 = new App();
  const loaded = e2.load_svg(svg);
  ok('SVG 回读', loaded && JSON.parse(e2.stats()).shapes === after, JSON.stringify(JSON.parse(e2.stats())));
  const undoOk = engine.undo() && JSON.parse(engine.stats()).shapes === after - 1;
  ok('撤销', undoOk);
  ok('重做', engine.redo() && JSON.parse(engine.stats()).shapes === after);
  engine.seed_demo();
  engine.set_tool('node');
  engine.select_id(JSON.parse(engine.frame()).items[0].id);
  ok('节点锚点', engine.anchor_count() >= 2, engine.anchor_count() + ' 个');
  render();
  const nonBlank = (() => {
    const d = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    let dark = 0;
    for (let i = 0; i < d.length; i += 4 * 97) if (d[i] < 120) dark++;
    return dark;
  })();
  ok('画布有像素', nonBlank > 50, nonBlank + ' 个采样点');
  // ---- 图层与层级 ----
  const ls0 = layerState();
  ok('图层接口可用', ls0.layers.length >= 1 && typeof ls0.active === 'number', ls0.layers.length + ' 层');
  const li = engine.add_layer();
  const ls1 = layerState();
  ok('新建图层', ls1.layers.length === ls0.layers.length + 1, `${ls0.layers.length} → ${ls1.layers.length}`);
  const bottomBefore = ls1.layers[0].count;
  dragShape(engine, 'rect', 60, 60, 70, 50, '#e5484d');
  const ls2 = layerState();
  ok('新对象进当前图层',
    ls2.layers[li].count === 1 && ls2.layers[0].count === bottomBefore,
    `当前层 ${ls2.layers[li].count} 个 / 底层 ${bottomBefore}→${ls2.layers[0].count} 个`);
  const items0 = JSON.parse(engine.frame()).items.filter((x) => x.id !== 0);
  const n1 = items0.length;
  engine.toggle_layer(li);
  const n2 = JSON.parse(engine.frame()).items.filter((x) => x.id !== 0).length;
  ok('隐藏图层不参与绘制', n2 === n1 - 1, `${n1} → ${n2}`);
  engine.toggle_layer(li);
  engine.set_active_layer(0);
  engine.select_id(items0[0].id);
  const beforeOrder = JSON.parse(engine.frame()).items.filter((x) => x.id !== 0).map((x) => x.id);
  const raised = engine.raise_selected();
  const afterOrder = JSON.parse(engine.frame()).items.filter((x) => x.id !== 0).map((x) => x.id);
  ok('层级上移', !raised || beforeOrder[0] !== afterOrder[0], raised ? `${beforeOrder[0]} → 第2位` : '已在顶层');
  engine.fit_view();
  const z = JSON.parse(engine.stats());
  ok('适配画面不改对象数', z.shapes > 0, z.shapes + ' 个对象');

  // ---- 渐变与变换 ----
  engine.set_tool('rect');
  engine.set_fill_mode(1);
  dragShape(engine, 'rect', 120, 120, 120, 80, '#0091ff');
  const gFrame = JSON.parse(engine.frame());
  const gItem = gFrame.items.find((it) => it.fill && it.fill.k === 'l') || null;
  ok('渐变写入显示列表', gItem && gItem.fill && gItem.fill.k === 'l',
    gItem && gItem.fill ? JSON.stringify(gItem.fill).slice(0, 60) : 'no fill');
  const svg2 = engine.save_svg();
  ok('渐变写入 SVG', svg2.includes('<linearGradient') && svg2.includes('url(#pk'),
    svg2.length + ' 字节');
  const e3 = new App();
  ok('渐变可回读', e3.load_svg(svg2) && e3.save_svg().includes('<linearGradient'));
  engine.set_fill_mode(0);

  // 变换：把选中对象放大再撤销
  const tid = gItem.id;
  engine.select_id(tid);
  const bb0 = gItem.bb;
  const w0 = bb0[2] - bb0[0];
  engine.xform_begin();
  engine.xform_scale(bb0[0], bb0[1], 1.5, 1.5);
  engine.xform_end();
  const bb1 = JSON.parse(engine.frame()).items.find((x) => x.id === tid).bb;
  ok('手柄缩放生效', Math.abs((bb1[2] - bb1[0]) - w0 * 1.5) < 1.0,
    `${w0.toFixed(1)} → ${(bb1[2] - bb1[0]).toFixed(1)}`);
  engine.undo();
  const bb2 = JSON.parse(engine.frame()).items.find((x) => x.id === tid).bb;
  ok('缩放可一次撤销', Math.abs((bb2[2] - bb2[0]) - w0) < 1.0, `${(bb2[2] - bb2[0]).toFixed(1)}`);

  const nBefore = JSON.parse(engine.stats()).shapes;
  engine.select_id(tid);
  engine.duplicate_selected(16, 16);
  ok('再制一份', JSON.parse(engine.stats()).shapes === nBefore + 1, `${nBefore} → ${JSON.parse(engine.stats()).shapes}`);
  engine.undo();

  try {
    const gr = paintStyle({ k: 'r', cx: 0.5, cy: 0.5, r: 0.5, s: [[0, '#8e4ec6', 1], [1, '#8e4ec6', 0]] }, [150, 401, 360, 538]);
    ok('径向渐变可构造', !!gr, gr && gr.constructor && gr.constructor.name);
  } catch (err) {
    ok('径向渐变可构造', false, String(err));
  }
  // 多选：框选 + 加选 + 整批移动 + 批量删除
  {
    const e4 = new App();
    e4.set_tool('rect');
    e4.pointer_down(0, 0, 0.5, 'pen', false);
    e4.pointer_move(60, 60, 0.5, 'pen');
    e4.pointer_up(60, 60);
    e4.pointer_down(120, 0, 0.5, 'pen', false);
    e4.pointer_move(180, 60, 0.5, 'pen');
    e4.pointer_up(180, 60);
    const two = JSON.parse(e4.stats()).shapes;
    e4.set_tool('select');
    e4.pointer_down(-30, -30, 0.5, 'pen', false);
    e4.pointer_move(220, 100, 0.5, 'pen');
    const mqFrame = JSON.parse(e4.frame());
    ok('框选时输出框选矩形', Array.isArray(mqFrame.mq), JSON.stringify(mqFrame.mq));
    e4.pointer_up(220, 100);
    const sel4 = JSON.parse(e4.frame()).sels;
    ok('框选命中多个', two === 2 && sel4.length === 2, `${sel4.length} 个`);

    const ids = JSON.parse(e4.frame()).items.map((x) => x.id);
    const xs0 = ids.map((i) => e4.frame() && JSON.parse(e4.frame()).items.find((x) => x.id === i).bb[0]);
    e4.pointer_down(30, 30, 0.5, 'pen', false);
    e4.pointer_move(50, 40, 0.5, 'pen');
    e4.pointer_up(50, 40);
    const xs1 = ids.map((i) => JSON.parse(e4.frame()).items.find((x) => x.id === i).bb[0]);
    const allMoved = xs1.every((v, k) => Math.abs(v - xs0[k] - 20) < 0.6);
    ok('多选整体拖动', allMoved, `${xs0.map((v) => v.toFixed(0))} → ${xs1.map((v) => v.toFixed(0))}`);
    e4.undo();
    const xs2 = ids.map((i) => JSON.parse(e4.frame()).items.find((x) => x.id === i).bb[0]);
    ok('整批拖动一次撤销', xs2.every((v, k) => Math.abs(v - xs0[k]) < 0.6), `${xs2.map((v) => v.toFixed(0))}`);

    e4.select_all();
    ok('全选', JSON.parse(e4.frame()).sels.length === two, `${JSON.parse(e4.frame()).sels.length}`);
    e4.delete_selected();
    ok('批量删除', JSON.parse(e4.stats()).shapes === 0, `${JSON.parse(e4.stats()).shapes}`);
    e4.undo();
    ok('批量删除一次撤销', JSON.parse(e4.stats()).shapes === two, `${JSON.parse(e4.stats()).shapes}`);
  }

  // 描边样式：虚线 / 端点 / 描边转路径
  {
    const e5 = new App();
    e5.set_tool('rect');
    e5.pointer_down(0, 0, 0.5, 'pen', false);
    e5.pointer_move(80, 50, 0.5, 'pen');
    e5.pointer_up(80, 50);
    const sid = JSON.parse(e5.frame()).items[0].id;
    e5.set_stroke_on(true);
    let it5 = JSON.parse(e5.frame()).items.find((x) => x.id === sid);
    ok('描边可开启', !!it5.stroke, it5.stroke ? JSON.stringify(it5.stroke) : 'null');
    ok('端点/拐角默认圆', it5.cap === 'round' && it5.join === 'round', it5.cap + '/' + it5.join);
    e5.set_dash(1);
    it5 = JSON.parse(e5.frame()).items.find((x) => x.id === sid);
    ok('虚线写入显示列表', Array.isArray(it5.dash) && it5.dash.length === 2, JSON.stringify(it5.dash));
    const svg5 = e5.save_svg();
    ok('虚线写入 SVG', svg5.includes('stroke-dasharray='), svg5.match(/stroke-dasharray="[^"]*"/)?.[0] || 'none');
    const e6 = new App();
    ok('虚线可回读', e6.load_svg(svg5) && e6.save_svg().includes('stroke-dasharray='));
    e5.set_cap(0);
    it5 = JSON.parse(e5.frame()).items.find((x) => x.id === sid);
    ok('端点可改平头', it5.cap === 'butt', it5.cap);
    const n5 = JSON.parse(e5.stats()).shapes;
    const conv = e5.stroke_to_path();
    const after5 = JSON.parse(e5.frame()).items.find((x) => x.id === sid);
    ok('描边转路径', conv === 1 && after5.d.startsWith('M') && !after5.stroke,
      `conv=${conv} stroke=${after5.stroke ? 'yes' : 'no'} fill=${after5.fill ? 'yes' : 'no'}`);
    ok('转路径不增删对象', JSON.parse(e5.stats()).shapes === n5);
    e5.undo();
    ok('转路径可一次撤销', !!JSON.parse(e5.frame()).items.find((x) => x.id === sid).stroke);
  }

  // 钢笔（贝塞尔）与抓手
  {
    const e7 = new App();
    e7.set_tool('pen');
    e7.pointer_down(0, 0, 0.5, 'pen', false);
    e7.pointer_move(24, 0, 0.5, 'pen');
    e7.pointer_up(24, 0);
    e7.pointer_down(120, 70, 0.5, 'pen', false);
    e7.pointer_up(120, 70);
    e7.pointer_down(40, 140, 0.5, 'pen', false);
    e7.pointer_up(40, 140);
    const pf = JSON.parse(e7.frame());
    ok('钢笔锚点可见', pf.pa.length === 3, `${pf.pa.length} 个`);
    ok('钢笔落笔成路径', e7.finish_pen(false) && JSON.parse(e7.stats()).shapes === 1,
      `${JSON.parse(e7.stats()).shapes} 个对象`);
    const pit = JSON.parse(e7.frame()).items[0];
    ok('开放曲线有描边', !!pit.stroke && !pit.fill, `stroke=${!!pit.stroke} fill=${!!pit.fill}`);
    ok('曲线是三次贝塞尔', /C/.test(pit.d), pit.d.slice(0, 40));

    const e8 = new App();
    e8.set_tool('hand');
    const v0 = JSON.parse(e8.frame()).view;
    e8.pointer_down(100, 100, 0.5, 'pen', false);
    e8.pointer_move(160, 140, 0.5, 'pen');
    e8.pointer_up(160, 140);
    const v1 = JSON.parse(e8.frame()).view;
    ok('抓手平移画布', Math.abs(v1.tx - v0.tx - 60) < 1 && Math.abs(v1.ty - v0.ty - 40) < 1,
      `${v0.tx} → ${v1.tx}`);
    ok('抓手不改文档', JSON.parse(e8.stats()).shapes === 0);
    ok('抓手不改缩放', Math.abs(v1.s - v0.s) < 1e-9, `${v0.s}`);
  }

  out.push(`INFO viewport=${window.innerWidth}x${window.innerHeight} dpr=${dpr}`);
}

boot().catch((e) => {
  document.body.innerHTML = '<pre style="color:#fff;padding:20px;font-size:12px">' + String(e) + '</pre>';
});