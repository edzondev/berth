// Four small three.js views. Each one starts near the screen and draws only while something moves.
{
const THREE_URL = 'https://cdn.jsdelivr.net/npm/three@0.159.0/build/three.min.js';
const root = document.documentElement, darkQuery = matchMedia('(prefers-color-scheme: dark)');
const isDark = () => root.dataset.theme ? root.dataset.theme === 'dark' : darkQuery.matches;
const clamp = (v, lo, hi) => Math.min(hi, Math.max(lo, v));
const mix = (a, b, t) => a + (b - a) * t;
const smooth = t => t * t * t * (t * (6 * t - 15) + 10);

// response: seconds to get there. damping: 1 has no bounce.
class Spring {
  constructor(value, response = 0.5, damping = 1) {
    Object.assign(this, { value, target: value, v: 0, k: (2 * Math.PI / response) ** 2, c: 4 * Math.PI * damping / response });
  }
  step(dt) {
    for (let i = 0; i < 4; i++) {
      this.v += (this.k * (this.target - this.value) - this.c * this.v) * dt / 4;
      this.value += this.v * dt / 4;
    }
    if (Math.abs(this.v) < 0.002 && Math.abs(this.target - this.value) < 0.001) { this.value = this.target; this.v = 0; return false }
    return true;
  }
  jump(value) { this.value = this.target = value; this.v = 0 }
}

const themed = new Set;
const retheme = () => themed.forEach(fn => fn());
darkQuery.addEventListener('change', retheme);
new MutationObserver(retheme).observe(root, { attributes: true, attributeFilter: ['data-theme'] });

// build(renderer, wake) returns { scene, camera, resize(w, h), step(dt, time) }. step says whether to draw again.
function view(canvas, build) {
  let world, renderer, visible = false, raf = 0, last = 0;
  const wake = () => { if (!raf && visible && world) { last = performance.now(); raf = requestAnimationFrame(draw) } };
  function draw(now) {
    const more = world.step(clamp((now - last) / 1000, 0.001, 0.034), now / 1000);
    last = now;
    renderer.render(world.scene, world.camera);
    raf = more && visible ? requestAnimationFrame(draw) : 0;
  }
  function start() {
    try { renderer = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true }) } catch { return canvas.remove() }
    renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    world = build(wake);
    themed.add(() => { world.theme?.(isDark()); wake() });
    world.theme?.(isDark());
    const sized = new ResizeObserver(() => {
      const { clientWidth: w, clientHeight: h } = canvas;
      if (!w || !h) return;
      renderer.setSize(w, h, false);
      world.resize(w, h);
      wake();
    });
    sized.observe(canvas);
  }
  const near = new IntersectionObserver(([e]) => {
    visible = e.isIntersecting;
    if (visible && !world) start();
    wake();
  }, { rootMargin: '160px' });
  near.observe(canvas);
}

/* Shared pieces */
function join(parts) {
  const flat = parts.map(g => { const f = g.index ? g.toNonIndexed() : g; f.computeVertexNormals(); return f });
  const out = new THREE.BufferGeometry;
  for (const name of ['position', 'normal']) {
    const all = new Float32Array(flat.reduce((n, g) => n + g.attributes[name].array.length, 0));
    let at = 0;
    for (const g of flat) { all.set(g.attributes[name].array, at); at += g.attributes[name].array.length }
    out.setAttribute(name, new THREE.BufferAttribute(all, 3));
  }
  return out;
}
const L = 2.4, W = 1.04, H = 1.06;
let boxGeometry;
// A shipping container: frame, corrugated sides, doors with lock rods. It stands on y = 0.
function containerGeometry() {
  if (boxGeometry) return boxGeometry;
  const parts = [], p = 0.075;
  const add = (w, h, d, x, y, z) => parts.push(new THREE.BoxGeometry(w, h, d).translate(x, y, z));
  for (const x of [-1, 1]) for (const z of [-1, 1]) add(p, H, p, x * (L - p) / 2, H / 2, z * (W - p) / 2);
  for (const y of [p / 2, H - p / 2]) {
    for (const z of [-1, 1]) add(L - 2 * p, p, p, 0, y, z * (W - p) / 2);
    for (const x of [-1, 1]) add(p, p, W - 2 * p, x * (L - p) / 2, y, 0);
  }
  add(L - p, 0.02, W - p, 0, H - 0.035, 0);
  add(L - p, 0.02, W - p, 0, 0.03, 0);
  for (let i = 0; i < 9; i++) add(0.07, 0.022, W - 2 * p, -L / 2 + 0.24 + i * 0.24, H - 0.02, 0);
  const panel = (length, ribs, turn, away) => {
    const at = [], step = (length - 2 * p) / ribs, low = p, high = H - p, out = 0.045;
    for (let i = 0; i < ribs; i++) {
      const u = -length / 2 + p + i * step;
      const line = [[u, 0], [u + step * 0.22, out], [u + step * 0.5, out], [u + step * 0.72, 0], [u + step, 0]];
      for (let j = 0; j < 4; j++) {
        const [[a, za], [b, zb]] = [line[j], line[j + 1]];
        at.push(a, low, za, b, low, zb, b, high, zb, a, low, za, b, high, zb, a, high, za);
      }
    }
    const g = new THREE.BufferGeometry;
    g.setAttribute('position', new THREE.BufferAttribute(new Float32Array(at), 3));
    parts.push(g.translate(0, 0, away - 0.062).rotateY(turn));
  };
  panel(L, 13, 0, W / 2);
  panel(L, 13, Math.PI, W / 2);
  panel(W, 5, Math.PI / 2, L / 2);
  for (const z of [-1, 1]) add(0.03, H - 2 * p, W / 2 - p - 0.01, -L / 2 + 0.04, H / 2, z * (W / 4 - p / 2 + 0.005));
  for (const z of [-0.33, -0.12, 0.12, 0.33]) { add(0.03, H - p, 0.028, -L / 2 + 0.005, H / 2, z); add(0.035, 0.03, 0.12, -L / 2, H * 0.42, z + 0.04) }
  return boxGeometry = join(parts);
}
const paint = (color, more) => new THREE.MeshStandardMaterial({ color, roughness: 0.62, metalness: 0.04, side: THREE.DoubleSide, ...more });
function lights(scene, { from = [-5, 9, 6], reach = 7, sky = 1.9, sun = 2.5, map = 1024 } = {}) {
  const hemi = new THREE.HemisphereLight(0xffffff, 0xa9c4e8, sky), key = new THREE.DirectionalLight(0xffffff, sun);
  key.position.set(...from);
  key.castShadow = true;
  Object.assign(key.shadow.camera, { left: -reach, right: reach, top: reach, bottom: -reach, near: 0.5, far: 40 });
  key.shadow.mapSize.set(map, map);
  key.shadow.bias = -0.0006;
  key.shadow.normalBias = 0.02;
  key.shadow.radius = 5;
  scene.add(hemi, key, key.target);
  return { hemi, key };
}
function floor(scene, opacity, y = 0) {
  const mesh = new THREE.Mesh(new THREE.PlaneGeometry(60, 60), new THREE.ShadowMaterial({ opacity, color: 0x031226 }));
  mesh.rotation.x = -Math.PI / 2;
  mesh.position.y = y;
  mesh.receiveShadow = true;
  scene.add(mesh);
  return mesh;
}
const solid = (geometry, material) => Object.assign(new THREE.Mesh(geometry, material), { castShadow: true, receiveShadow: true });

/* The dock: the Berth logo, built as a place where containers land */
function dock(canvas) {
  const COLORS = { db: [0x7a5cf0, 0x9b82ff], cache: [0xe4ec4f, 0xdfe95a], api: [0x1fbf92, 0x4fd6ae], worker: [0xf768ac, 0xff86bf], web: [0xffffff, 0xffffff] };
  const PLACE = { db: [0, 0, 0.56], cache: [0, 0, -0.56], api: [0, 1, 0.56], worker: [0, 1, -0.56], web: [0, 2, 0] };
  const REST = { turn: 0.68, tilt: 1.0 }, SKY = 11;

  view(canvas, wake => {
    const scene = new THREE.Scene, camera = new THREE.PerspectiveCamera(20, 1, 1, 120);
    const { hemi, key } = lights(scene, { from: [-4.5, 10, 6.5], reach: 8, map: 2048 });
    floor(scene, 0.34);

    // Brackets
    const bracket = paint(0x0a0d13, { roughness: 0.5 });
    for (const side of [-1, 1]) {
      const shape = new THREE.Shape([[-2.8, -2.8], [-0.75, -2.8], [-0.75, -2.2], [-2.2, -2.2], [-2.2, 2.2], [-0.75, 2.2], [-0.75, 2.8], [-2.8, 2.8]].map(([x, y]) => new THREE.Vector2(x * -side, y)));
      const g = new THREE.ExtrudeGeometry(shape, { depth: 0.46, bevelSize: 0.03, bevelThickness: 0.03, bevelSegments: 2 }).rotateX(-Math.PI / 2);
      scene.add(solid(g, bracket));
      // Bollards, to tie something up
      for (const z of [-1.5, 0, 1.5]) {
        const post = solid(new THREE.CylinderGeometry(0.085, 0.11, 0.2, 20), paint(0xffffff));
        const cap = solid(new THREE.CylinderGeometry(0.15, 0.15, 0.07, 20), post.material);
        post.position.set(side * 2.5, 0.58, z);
        cap.position.set(side * 2.5, 0.7, z);
        scene.add(post, cap);
      }
    }
    // The pixel prompt
    const pixels = [0, 1, 2, 3, 3, 2, 1, 0].map((col, row) => {
      const cube = solid(new THREE.BoxGeometry(0.5, 0.42, 0.385), paint(0xffffff));
      cube.position.set(-4.9 + col * 0.28, 0.21, (row - 3.5) * 0.385);
      cube.userData.spring = new Spring(0, 0.35, 0.6);
      scene.add(cube);
      return cube;
    });
    // Painted spots, seen when nothing is docked
    const paintLine = new THREE.MeshBasicMaterial({ color: 0xffffff, transparent: true, opacity: 0.75 });
    for (const z of [0.56, -0.56]) for (const [w, d, x, dz] of [[L, 0.035, 0, W / 2], [L, 0.035, 0, -W / 2], [0.035, W, L / 2, 0], [0.035, W, -L / 2, 0]]) {
      const line = new THREE.Mesh(new THREE.PlaneGeometry(w, d), paintLine);
      line.rotation.x = -Math.PI / 2;
      line.position.set(x, 0.006, z + dz);
      scene.add(line);
    }

    const label = (text, width) => {
      const c = document.createElement('canvas'), g = c.getContext('2d');
      c.width = 512; c.height = 160;
      g.font = '600 118px "IBM Plex Sans", "Segoe UI", sans-serif';
      g.fillStyle = 'rgba(6, 12, 24, .92)';
      g.textBaseline = 'middle';
      g.textAlign = 'center';
      g.fillText(text, 256, 86, 500);
      const map = new THREE.CanvasTexture(c);
      map.colorSpace = THREE.SRGBColorSpace;
      map.anisotropy = 8;
      return new THREE.Mesh(new THREE.PlaneGeometry(width, width * 160 / 512), new THREE.MeshBasicMaterial({ map, transparent: true, depthWrite: false, polygonOffset: true, polygonOffsetFactor: -4 }));
    };
    const edges = new THREE.EdgesGeometry(new THREE.BoxGeometry(L, H, W).translate(0, H / 2, 0));
    const units = berth.services.map(({ id }) => {
      const group = new THREE.Group, [x, level, z] = PLACE[id];
      const box = solid(containerGeometry(), paint(COLORS[id][0]));
      const front = label(id, 1.65), end = label(id, 0.92);
      front.position.set(0, H / 2, W / 2 + 0.006);
      end.position.set(L / 2 + 0.006, H / 2, 0);
      end.rotation.y = Math.PI / 2;
      const body = new THREE.Group().add(box, front, end);
      const outline = new THREE.LineSegments(edges, new THREE.LineBasicMaterial({ color: 0x061425 }));
      group.add(body, outline);
      group.position.set(x, SKY, z);
      box.userData.id = id;
      scene.add(group);
      return { id, group, body, box, outline, rest: level * (H + 0.012), y: new Spring(SKY, 0.62, 0.86), fill: new Spring(1, 0.42, 1), lift: new Spring(0, 0.28, 1), away: true };
    });
    const unit = id => units.find(u => u.id === id);

    // Camera
    const turn = new Spring(0, 0.45, 0.9), tilt = new Spring(0, 0.45, 0.9);
    const spin = { offset: 0, v: 0, dragging: false, lean: 0 };
    let intro = calm ? 1 : 0, size = [1, 1], landed = false;
    const target = new THREE.Vector3;

    function frame() {
      const [w, h] = size, wide = w > 900;
      // Keep in step with --u in styles.css
      const unit = wide ? Math.min(0.54 * w / 9.8, h / 9.2) : Math.min(0.94 * w / 9.8, h / 9.2);
      const t = smooth(intro);
      const far = h / unit / (2 * Math.tan(camera.fov * Math.PI / 360));
      const a = mix(0, REST.turn, t) + spin.offset + turn.value, b = mix(0.0001, REST.tilt, t) + spin.lean + tilt.value * t;
      target.set(mix(-1.18, -0.5, t), mix(0, 0.85, t), 0);
      camera.position.set(Math.sin(a) * Math.sin(b), Math.cos(b), Math.cos(a) * Math.sin(b)).multiplyScalar(far * mix(1, 0.93, t)).add(target);
      camera.up.set(-Math.sin(a) * Math.cos(b), Math.sin(b), -Math.cos(a) * Math.cos(b));
      camera.lookAt(target);
      // On wide screens, right of the text and below the floating bar
      camera.setViewOffset(w, h, wide ? -0.205 * w : 0, 0.012 * h * t - (wide ? 28 : 0), w, h);
    }

    const follow = (id, status) => {
      const u = unit(id);
      if (status === 'absent') { u.y.target = SKY; u.lift.target = 0 }
      else {
        if (u.away) { u.y.jump(SKY); u.fill.jump(1); u.away = false }
        u.y.target = u.rest;
        u.fill.target = status === 'stopping' || status === 'stopped' ? 0 : 1;
      }
      if (calm) { u.y.jump(u.y.target); u.fill.jump(u.fill.target) }
      wake();
    };
    berth.listeners.push(follow);
    // The terminal may have started them before three.js arrived
    for (const { id } of berth.services) if (berth.status[id] !== 'absent') follow(id, berth.status[id]);

    // Pointer: hover raises, click stops or starts, drag turns
    const ray = new THREE.Raycaster, point = new THREE.Vector2;
    const hit = e => {
      const r = canvas.getBoundingClientRect();
      point.set((e.clientX - r.left) / r.width * 2 - 1, 1 - (e.clientY - r.top) / r.height * 2);
      ray.setFromCamera(point, camera);
      const zone = ray.intersectObjects(units.filter(u => !u.away).map(u => u.zone), false)[0];
      return zone && unit(zone.object.userData.id);
    };
    for (const u of units) {
      u.zone = new THREE.Mesh(new THREE.BoxGeometry(L, H, W).translate(0, H / 2, 0), new THREE.MeshBasicMaterial({ colorWrite: false, depthWrite: false }));
      u.zone.userData.id = u.id;
      u.group.add(u.zone);
    }
    let grab = null;
    canvas.addEventListener('pointerdown', e => {
      if (grab) return;
      grab = { id: e.pointerId, x: e.clientX, y: e.clientY, t: e.timeStamp, moved: false };
      spin.v = 0;
    });
    canvas.addEventListener('pointermove', e => {
      if (grab?.id === e.pointerId) {
        const dx = e.clientX - grab.x, dy = e.clientY - grab.y;
        if (!grab.moved && Math.hypot(dx, dy) < 6) return;
        if (!grab.moved) { grab.moved = true; canvas.setPointerCapture(e.pointerId); canvas.style.cursor = 'grabbing' }
        const dt = Math.max(1, e.timeStamp - grab.t) / 1000, by = -dx * 0.0065;
        spin.offset += by;
        spin.v = mix(spin.v, by / dt, 0.5);
        if (e.pointerType === 'mouse') spin.lean = clamp(spin.lean - dy * 0.004, -0.55, 0.38);
        Object.assign(grab, { x: e.clientX, y: e.clientY, t: e.timeStamp });
        wake();
      } else if (e.pointerType === 'mouse') {
        const over = hit(e);
        for (const u of units) u.lift.target = u === over && !calm ? 0.07 : 0;
        canvas.style.cursor = over ? 'pointer' : 'grab';
        if (!calm) { turn.target = (e.clientX / innerWidth - 0.5) * -0.16; tilt.target = (e.clientY / innerHeight - 0.5) * -0.1 }
        wake();
      }
    });
    const drop = e => {
      if (grab?.id !== e.pointerId) return;
      if (!grab.moved && e.type === 'pointerup') { const u = hit(e); if (u) berth.toggle(u.id) }
      if (e.timeStamp - grab.t > 80 || calm) spin.v = 0;
      canvas.style.cursor = 'grab';
      grab = null;
      wake();
    };
    canvas.addEventListener('pointerup', drop);
    canvas.addEventListener('pointercancel', drop);
    canvas.addEventListener('pointerleave', () => { units.forEach(u => u.lift.target = 0); wake() });

    let begun = 0;
    return {
      scene, camera,
      resize(w, h) { size = [w, h]; camera.aspect = w / h; frame() },
      theme(dark) {
        for (const u of units) { u.box.material.color.set(COLORS[u.id][+dark]); u.outline.material.color.set(dark ? 0xffffff : 0x061425) }
        hemi.intensity = dark ? 1.7 : 2.0;
        key.intensity = dark ? 2.3 : 2.6;
      },
      step(dt) {
        if (!begun) { begun = 1; canvas.parentElement.classList.add('live'); setTimeout(() => dispatchEvent(new Event('dock-ready')), calm ? 0 : 900) }
        let busy = false;
        if (intro < 1) { begun += dt; if (begun > 1.35) intro = Math.min(1, intro + dt / 1.5); busy = true }
        for (const s of [turn, tilt]) busy = s.step(dt) || busy;
        if (!grab && Math.abs(spin.v) > 0.01) { spin.offset += spin.v * dt; spin.v *= Math.exp(-dt * 3.2); busy = true }
        for (const u of units) {
          if (u.away) { u.group.visible = false; continue }
          for (const s of [u.y, u.fill, u.lift]) busy = s.step(dt) || busy;
          const before = u.group.position.y;
          u.group.visible = true;
          u.group.position.y = u.y.value + u.lift.value;
          u.body.scale.y = Math.max(0.001, u.fill.value);
          u.body.visible = u.fill.value > 0.01;
          u.outline.visible = u.fill.value < 0.985;
          if (u.y.target === SKY && u.y.value > SKY - 0.2) u.away = true;
          // The prompt answers when a container touches down
          if (before > u.rest + 0.25 && u.group.position.y <= u.rest + 0.25 && u.y.target !== SKY && !calm)
            pixels.forEach((cube, i) => cube.userData.spring.v += 2.2 - Math.abs(i - 3.5) * 0.35);
        }
        for (const cube of pixels) { busy = cube.userData.spring.step(dt) || busy; cube.position.y = 0.21 + Math.max(0, cube.userData.spring.value) }
        frame();
        return busy || !!grab;
      },
    };
  });
}

/* The yard: one container per 100 MB, 0.1 % or 0.2 s */
function yard(canvas) {
  const COLORS = [0x58a6ff, 0x606b7b, 0x606b7b], MAX = 48, PER_LEVEL = 6;
  view(canvas, wake => {
    const scene = new THREE.Scene, camera = new THREE.OrthographicCamera(-1, 1, 1, -1, 0.1, 100);
    camera.position.set(0, 15, 26);
    lights(scene, { from: [-7, 13, 9], reach: 17, sky: 1.5, sun: 2.6, map: 2048 });
    const ground = new THREE.Mesh(new THREE.PlaneGeometry(6.4, 4.4), paint(0x171b22, { roughness: 1 }));
    const stacks = COLORS.map(color => {
      const group = new THREE.Group, pad = ground.clone();
      pad.rotation.x = -Math.PI / 2;
      pad.receiveShadow = true;
      const mesh = new THREE.InstancedMesh(containerGeometry(), paint(color), MAX);
      mesh.castShadow = mesh.receiveShadow = true;
      mesh.frustumCulled = false;
      group.add(pad, mesh);
      scene.add(group);
      return { group, mesh, items: Array.from({ length: MAX }, () => ({ y: new Spring(16, 0.55, 0.95), part: new Spring(1, 0.4, 1), wait: 0, shown: false })) };
    });
    const swing = new Spring(0, 0.6, 1), m = new THREE.Matrix4, q = new THREE.Quaternion, at = new THREE.Vector3, scale = new THREE.Vector3;
    const level = i => Math.floor(i / PER_LEVEL) * (H + 0.015);
    let size = [1, 1];
    const tallest = () => 4.2 + 0.94 * Math.ceil(Math.max(...berth.loads) / PER_LEVEL), zoom = new Spring(tallest(), 0.8, 1);
    function load() {
      zoom.target = tallest();
      stacks.forEach((stack, n) => {
        const amount = berth.loads[n];
        stack.items.forEach((item, i) => {
          const part = clamp(amount - i, 0, 1), want = part > 0.02;
          if (want) { item.part.target = part; if (!item.shown) item.part.jump(part) }
          item.wait = calm ? 0 : want ? i * 0.016 : (MAX - i) * 0.004;
          item.next = want ? level(i) : 16;
          item.want = want;
        });
      });
      wake();
    }
    addEventListener('yard-change', load);
    canvas.addEventListener('pointermove', e => { if (!calm && e.pointerType === 'mouse') { swing.target = (e.offsetX / canvas.clientWidth - 0.5) * 0.7; wake() } });
    canvas.addEventListener('pointerleave', () => { swing.target = 0; wake() });
    load();
    return {
      scene, camera,
      resize(w, h) { size = [w, h] },
      step(dt) {
        let busy = swing.step(dt);
        if (calm) zoom.jump(zoom.target);
        busy = zoom.step(dt) || busy;
        // Three equal columns, so each stack stands over its number
        // The top 90 px of the canvas are only for containers on their way down
        const width = Math.max(zoom.value * size[0] / (size[1] - 90), 23.5), height = width * size[1] / size[0];
        Object.assign(camera, { left: -width / 2, right: width / 2, top: height - 2.2, bottom: -2.2 });
        camera.lookAt(0, 0, 0);
        camera.updateProjectionMatrix();
        stacks.forEach((s, i) => s.group.position.x = (i - 1) * width / 3);
        for (const { group, mesh, items } of stacks) {
          group.rotation.y = -0.62 + swing.value;
          let shown = 0;
          items.forEach((item, i) => {
            if (item.wait > 0) { item.wait -= dt; busy = true }
            else item.y.target = item.next;
            if (calm) item.y.jump(item.next);
            busy = item.y.step(dt) || busy;
            busy = item.part.step(dt) || busy;
            item.shown = item.y.value < 15.8;
            if (!item.shown) return;
            const k = i % PER_LEVEL, x = k % 2 ? 1 : -1, z = (Math.floor(k / 2) - 1) * -(W + 0.06);
            const p = item.part.value;
            // The last container is as long as what is left over
            m.compose(at.set(x * (L / 2 + 0.03) - (1 - p) * L / 2, item.y.value, z), q, scale.set(p, 1, 1));
            mesh.setMatrixAt(shown++, m);
          });
          mesh.count = shown;
          mesh.instanceMatrix.needsUpdate = true;
        }
        return busy;
      },
    };
  });
}

/* The pipe: requests slide from your terminal to the engine */
function pipe(canvas) {
  view(canvas, () => {
    const scene = new THREE.Scene, camera = new THREE.PerspectiveCamera(24, 1, 1, 80);
    lights(scene, { from: [-3, 9, 7], reach: 11, sky: 2.1 });
    floor(scene, 0.3, -1.35);
    const dark = paint(0x0a0d13, { roughness: 0.45 }), R = 1.12;
    const rings = 22, span = 34;
    for (let i = 0; i <= rings; i++) {
      const ring = solid(new THREE.TorusGeometry(R, 0.065, 14, 56), dark);
      ring.rotation.y = Math.PI / 2;
      ring.position.x = -span / 2 + i * span / rings;
      scene.add(ring);
    }
    const glass = new THREE.Mesh(new THREE.CylinderGeometry(R, R, span, 56, 1, true).rotateZ(Math.PI / 2), new THREE.MeshStandardMaterial({ color: 0xffffff, transparent: true, opacity: 0.16, roughness: 0.15, side: THREE.DoubleSide, depthWrite: false }));
    scene.add(glass);
    const rail = solid(new THREE.BoxGeometry(span, 0.06, 0.5), dark);
    rail.position.y = 0.13 - R;
    scene.add(rail);
    const COLORS = [0xffffff, 0x1fbf92, 0xe4ec4f, 0xf768ac, 0x7a5cf0], pitch = 3.6, count = 10, run = pitch * count;
    const cars = Array.from({ length: count }, (_, i) => {
      const car = solid(containerGeometry(), paint(COLORS[i % COLORS.length]));
      car.scale.setScalar(0.98);
      scene.add(car);
      return { car, at: i * pitch };
    });
    const place = () => cars.forEach(c => c.car.position.set(((c.at % run) + run) % run - run / 2, -0.95, 0));
    place();
    return {
      scene, camera,
      resize(w, h) {
        camera.aspect = w / h;
        const far = Math.max(17, 23 / Math.max(0.9, w / h));
        camera.position.set(-0.4 * far, 0.34 * far, 0.85 * far);
        // The pipe crosses the top of the tile and leaves the bottom to the text
        camera.lookAt(0, -1.5, 0);
        camera.updateProjectionMatrix();
      },
      step(dt) {
        if (calm) return false;
        cars.forEach(c => c.at += dt * 1.15);
        place();
        return true;
      },
    };
  });
}

/* The disk: deleted data keeps its place until the disk shrinks */
function disk(canvas, button) {
  view(canvas, wake => {
    const scene = new THREE.Scene, camera = new THREE.PerspectiveCamera(22, 1, 1, 60);
    lights(scene, { from: [-4, 9, 5], reach: 5, sky: 2 });
    const shade = floor(scene, 0.2, 0);
    const N = 3, used = [0, 2, 4, 7, 9, 13, 16, 18], cell = 1.02; // Every block rests on another one or on the floor
    const spot = (i, n) => [i % n, Math.floor(i / (n * n)), Math.floor(i / n) % n].map((v, axis) => axis === 1 ? v * cell : (v - (n - 1) / 2) * cell);
    const cubes = used.map((slot, i) => {
      const from = spot(slot, N), to = spot(i, 2);
      const mesh = solid(new THREE.BoxGeometry(0.96, 0.96, 0.96), paint(0x2f8cff));
      scene.add(mesh);
      return { mesh, from, to, wait: 0, s: from.map(v => new Spring(v, 0.55, 0.9)) };
    });
    const frameMat = new THREE.LineBasicMaterial({ color: 0x0c1118 });
    const outline = new THREE.LineSegments(new THREE.EdgesGeometry(new THREE.BoxGeometry(1, 1, 1).translate(0, 0.5, 0)), frameMat);
    const wall = new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1).translate(0, 0.5, 0), new THREE.MeshBasicMaterial({ color: 0x2f8cff, transparent: true, opacity: 0.1, depthWrite: false }));
    scene.add(outline, wall);
    const full = N * cell + 0.12, tight = 2 * cell + 0.12, room = new Spring(full, 0.7, 1), swing = new Spring(0.62, 0.7, 1);
    let shrunk = false, delay = 0;
    button.addEventListener('click', () => {
      shrunk = !shrunk;
      button.textContent = shrunk ? 'Start over' : 'Shrink the disk';
      cubes.forEach((c, i) => c.wait = shrunk && !calm ? i * 0.035 : 0);
      delay = shrunk && !calm ? 0.45 : 0;
      wake();
    });
    return {
      scene, camera,
      theme(dark) { frameMat.color.set(dark ? 0xe8ebf0 : 0x0c1118); shade.material.opacity = dark ? 0.6 : 0.2 },
      resize(w, h) {
        camera.aspect = w / h;
        const far = 13.5 * Math.max(1, 1.15 / (w / h));
        camera.position.set(0, far * 0.5, far * 0.92);
        camera.lookAt(0, 1.32, 0);
        camera.updateProjectionMatrix();
      },
      step(dt) {
        let busy = false;
        for (const c of cubes) {
          if (c.wait > 0) { c.wait -= dt; busy = true }
          else c.s.forEach((s, i) => s.target = (shrunk ? c.to : c.from)[i]);
          c.s.forEach(s => { if (calm) s.jump(s.target); busy = s.step(dt) || busy });
          c.mesh.position.set(c.s[0].value, c.s[1].value + 0.54, c.s[2].value);
        }
        if (delay > 0) { delay -= dt; busy = true } else { room.target = shrunk ? tight : full; swing.target = shrunk ? 0.62 + Math.PI / 2 : 0.62 }
        if (calm) { room.jump(room.target); swing.jump(swing.target) }
        busy = room.step(dt) || busy;
        busy = swing.step(dt) || busy;
        for (const box of [outline, wall]) box.scale.setScalar(room.value);
        scene.rotation.y = swing.value;
        return busy;
      },
    };
  });
}

const script = Object.assign(document.createElement('script'), { src: THREE_URL, async: true });
script.onload = async () => {
  try { await Promise.race([document.fonts.load('600 40px "IBM Plex Sans"'), new Promise(done => setTimeout(done, 1200))]) } catch {}
  dock(document.getElementById('harbor'));
  yard(document.getElementById('yard'));
  pipe(document.getElementById('pipe'));
  disk(document.getElementById('disk'), document.getElementById('disk-btn'));
};
// Without three.js the page keeps the flat logo and all of its text
script.onerror = () => ['harbor', 'yard', 'pipe', 'disk'].forEach(id => document.getElementById(id).remove());
document.body.append(script);
}
