// State of the sample project. The terminal, the app window and the 3D dock all read it.
const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
const icon = id => `<svg aria-hidden="true"><use href="#i-${id}"/></svg>`;
const $ = id => document.getElementById(id);

const berth = {
  // In the order Compose starts them. s is the color of its log, as in the app.
  services: [
    { id: 'db', image: 'postgres:17', port: 5432, cpu: 0.3, ram: 48, s: 2 },
    { id: 'cache', image: 'redis:8-alpine', port: 6379, cpu: 0.1, ram: 9, s: 4 },
    { id: 'api', image: 'shop-api', port: 3000, cpu: 1.2, ram: 86, s: 1 },
    { id: 'worker', image: 'shop-worker', cpu: 0.6, ram: 64, s: 3 },
    { id: 'web', image: 'nginx:alpine', port: 8080, cpu: 0.2, ram: 11, s: 0 },
  ],
  status: {}, // absent | starting | running | stopping | stopped
  listeners: [],
  set(id, status) {
    this.status[id] = status;
    this.listeners.forEach(fn => fn(id, status));
  },
  start(id) { this.move(id, 'starting', 'running', 650) },
  stop(id) { this.move(id, 'stopping', 'stopped', 450) },
  toggle(id) { this.status[id] === 'running' ? this.stop(id) : this.status[id] === 'stopped' && this.start(id) },
  move(id, via, to, ms) {
    this.set(id, via);
    setTimeout(() => this.status[id] === via && this.set(id, to), calm ? 0 : ms);
  },
};
berth.services.forEach(s => berth.status[s.id] = 'absent');

{ // Terminal
  const cmd = $('term-cmd'), run = $('term-run'), out = $('term-out');
  const PROMPT = 'PS C:\\code\\shop>';
  // print([tag, text], ...) adds one line
  const print = (...pieces) => {
    const line = document.createElement('div');
    for (const [tag, text] of pieces) line.append(Object.assign(document.createElement(tag), { textContent: text }));
    out.append(line);
    return line;
  };
  let job = 0;
  const wait = ms => new Promise(done => setTimeout(done, calm ? 0 : ms));

  async function execute() {
    const mine = ++job, up = cmd.textContent.includes('up');
    const next = up ? 'docker compose down' : 'docker compose up -d';
    out.textContent = '';
    print(['span', PROMPT], ['code', cmd.textContent]).className = 'echo';
    cmd.textContent = next;
    run.ariaLabel = `Run ${next}`;
    for (const { id } of up ? berth.services : [...berth.services].reverse()) {
      if (mine !== job) return;
      if (up) {
        if (berth.status[id] === 'running') continue;
        berth.start(id);
        await wait(300);
      } else {
        berth.set(id, 'absent');
        await wait(120);
      }
      if (mine === job) print(['i', '✔'], ['b', `Container shop-${id}-1`], ['em', up ? 'Started' : 'Removed']);
    }
  }
  run.addEventListener('click', execute);

  // The first run waits for the 3D dock, but not for long.
  let begun = false;
  const begin = () => { if (!begun) { begun = true; execute() } };
  addEventListener('dock-ready', begin, { once: true });
  setTimeout(begin, calm ? 0 : 4000);
}

{ // App window
  const app = $('app'), list = $('app-list'), acts = $('app-acts'), chips = $('app-chips'), logs = $('logs');
  const byName = [...berth.services].sort((a, b) => a.id.localeCompare(b.id));
  const slot = s => ({ running: 'running', starting: 'busy', stopping: 'busy' })[s] ?? '';
  const words = { starting: 'Starting…', stopping: 'Stopping…' };
  const usage = Object.fromEntries(byName.map(s => [s.id, s.cpu]));

  function render() {
    const here = byName.filter(s => berth.status[s.id] !== 'absent');
    const on = here.filter(s => berth.status[s.id] === 'running').length;
    $('app-count').textContent = `${on} running`;
    $('app-status').textContent = here.length ? `${on} of ${here.length} running` : 'Not running';
    const focus = document.activeElement?.dataset?.key;
    list.innerHTML = here.length
      ? `<div class="proj">shop<span class="tally">${here.map(s => `<i class="slot ${slot(berth.status[s.id])}"></i>`).join('')}</span></div>` +
        here.map(s => {
          const status = berth.status[s.id], live = status === 'running', word = words[status];
          return `<div class="row ${live ? '' : 'off'}"><i class="slot ${slot(status)}"></i>
            <span class="name"><b>${s.id}</b><small class="${word ? 'busy' : ''}">${word ?? s.image}</small></span>
            <span class="port">${s.port ? ':' + s.port : ''}</span>
            <span data-cpu="${s.id}">${live ? usage[s.id].toFixed(1) + '%' : ''}</span><span>${live ? s.ram + ' MB' : ''}</span>
            ${word ? '<span></span>' : `<button type="button" data-key="row-${s.id}" data-id="${s.id}" aria-label="${live ? 'Stop' : 'Start'} ${s.id}">${icon(live ? 'stop' : 'play')}</button>`}</div>`;
        }).join('')
      : '<p class="empty">No containers yet. Start one with "docker run" or "docker compose up".</p>';
    const off = here.length - on;
    acts.innerHTML = [
      off && ['start', 'play', off === here.length ? 'Start' : `Start ${off} stopped`],
      on && ['restart', 'restart', 'Restart'],
      on && ['stop', 'stop', 'Stop'],
    ].filter(Boolean).map(([act, i, label]) => `<button type="button" data-key="${act}" data-act="${act}">${icon(i)}${label}</button>`).join('');
    if (focus) app.querySelector(`[data-key="${focus}"]`)?.focus({ preventScroll: true });
  }
  list.addEventListener('click', e => { const id = e.target.closest('[data-id]')?.dataset.id; if (id) berth.toggle(id) });
  acts.addEventListener('click', e => {
    const act = e.target.closest('[data-act]')?.dataset.act;
    for (const { id } of act ? berth.services : []) {
      const status = berth.status[id];
      if (act === 'start' && status === 'stopped') berth.start(id);
      if (act !== 'start' && status === 'running') berth.stop(id);
      if (act === 'restart' && status === 'running') setTimeout(() => berth.status[id] === 'stopped' && berth.start(id), 900);
    }
  });
  berth.listeners.push(render);

  $('app-theme').addEventListener('click', e => {
    const mode = e.target.dataset.mode;
    if (!mode) return;
    app.dataset.mode = mode;
    for (const b of e.currentTarget.children) b.ariaPressed = b === e.target;
  });

  // Logs
  const LINES = {
    web: ['GET / 200 3 ms', 'GET /products 200 12 ms', 'GET /assets/app.css 304 1 ms', 'POST /cart 201 21 ms'],
    api: ['GET /v1/products 200 9 ms', 'POST /v1/orders 201 48 ms', 'GET /healthz 200 1 ms', ['warn', 'Slow query: 412 ms in orders_by_customer'], ['error', 'Payment provider timed out after 5000 ms, order 1042']],
    worker: ['email:receipt done in 128 ms', 'image:resize done in 341 ms', ['warn', 'email:receipt failed, retry 1 of 3'], 'report:daily queued'],
    db: ['checkpoint complete: wrote 42 buffers', 'connection authorized: user=shop', 'automatic vacuum of table "orders"'],
    cache: ['DB saved on disk', 'Background saving terminated with success', '100 changes in 300 seconds. Saving...'],
  };
  const view = { lines: [], hidden: new Set, level: '', query: '', paused: false, waiting: 0 };
  const LIMIT = 80, turn = {};
  const clock = d => [d.getHours(), d.getMinutes(), d.getSeconds()].map(n => String(n).padStart(2, '0')).join(':') + '.' + String(d.getMilliseconds()).padStart(3, '0');

  function write(id, at = new Date) {
    const pick = LINES[id][turn[id] = ((turn[id] ?? -1) + 1) % LINES[id].length];
    const [level, text] = Array.isArray(pick) ? pick : ['', pick];
    view.lines.push({ id, level, text, time: clock(at) });
    if (view.lines.length > LIMIT) view.lines.shift();
  }
  function renderLogs() {
    const s = Object.fromEntries(byName.map(x => [x.id, x.s]));
    const pool = view.lines.filter(l => !view.hidden.has(l.id) && l.text.toLowerCase().includes(view.query));
    const count = level => pool.filter(l => l.level === level).length;
    $('log-level').innerHTML = [['', 'All'], ['warn', `Warnings ${count('warn')}`], ['error', `Errors ${count('error')}`]]
      .map(([v, label]) => `<button type="button" data-key="lv-${v}" data-level="${v}" aria-pressed="${view.level === v}">${label}</button>`).join('');
    const shown = pool.filter(l => !view.level || l.level === view.level);
    const stick = logs.scrollTop + logs.clientHeight > logs.scrollHeight - 30;
    logs.innerHTML = shown.length
      ? shown.map(l => `<div class="${l.level}"><time>${l.time}</time><span class="who" style="color:var(--s${s[l.id]})">${l.id}</span>${l.level ? `<span class="lv">${l.level === 'warn' ? 'WARN' : 'ERROR'}</span>` : ''}<span>${l.text}</span></div>`).join('')
      : `<p class="empty">${view.lines.length ? 'Nothing matches.' : 'No log lines yet. New ones appear here.'}</p>`;
    if (stick) logs.scrollTop = logs.scrollHeight;
  }
  const refresh = () => { const key = document.activeElement?.dataset?.key; renderLogs(); if (key?.startsWith('lv-')) app.querySelector(`[data-key="${key}"]`)?.focus({ preventScroll: true }) };
  function renderPause() {
    $('log-pause').innerHTML = view.paused ? icon('play') + 'Resume' : icon('pause') + 'Pause';
    $('log-paused').hidden = !view.paused;
    $('log-paused').textContent = `Paused. New lines waiting: ${view.waiting}`;
  }
  chips.innerHTML = byName.map(s => `<button type="button" data-id="${s.id}" aria-pressed="true" style="--c:var(--s${s.s})">${s.id}</button>`).join('');
  chips.addEventListener('click', e => {
    const id = e.target.dataset.id;
    if (!id) return;
    const show = view.hidden.delete(id);
    if (!show) view.hidden.add(id);
    e.target.ariaPressed = show;
    refresh();
  });
  $('log-level').addEventListener('click', e => { if (e.target.dataset.level !== undefined) { view.level = e.target.dataset.level; refresh() } });
  $('log-q').addEventListener('input', e => { view.query = e.target.value.toLowerCase(); refresh() });
  $('log-pause').addEventListener('click', () => {
    view.paused = !view.paused;
    view.waiting = 0;
    renderPause();
  });

  const order = ['web', 'api', 'db', 'web', 'worker', 'api', 'cache', 'api', 'web', 'worker', 'api', 'db', 'web', 'api', 'worker', 'web'];
  order.forEach((id, i) => write(id, new Date(Date.now() - (order.length - i) * 730)));
  render(); renderLogs(); renderPause();
  logs.scrollTop = logs.scrollHeight;

  let tick = 0, watched = false;
  const watch = new IntersectionObserver(([e]) => watched = e.isIntersecting);
  watch.observe(app);
  setInterval(() => {
    if (!watched || document.hidden) return;
    const live = byName.filter(s => berth.status[s.id] === 'running');
    if (!live.length) return;
    const id = order[tick++ % order.length];
    if (berth.status[id] === 'running') {
      if (view.paused) { view.waiting++; renderPause() }
      else { write(id); refresh() }
    }
    if (tick % 3 === 0) for (const s of live) {
      usage[s.id] = Math.max(0, s.cpu * (0.7 + Math.random() * 0.6));
      const cell = list.querySelector(`[data-cpu="${s.id}"]`);
      if (cell) cell.textContent = usage[s.id].toFixed(1) + '%';
    }
  }, 900);
}

{ // Speed: numbers from the README. per is what one container in the yard stands for.
  const METRICS = [
    { tab: 'RAM at rest', values: [1481, 2057, 2779], per: 100, unit: 'MB', note: 'Each container in the yard is 100 MB of RAM, counting the app and its WSL2 virtual machine.' },
    { tab: 'RAM with 3 containers', values: [1781, 2248, 3075], per: 100, unit: 'MB', note: 'Each container in the yard is 100 MB of RAM, counting the app and its WSL2 virtual machine.' },
    { tab: 'CPU at rest', values: [0.10, 4.44, 1.22], per: 0.1, unit: '%', digits: 2, note: 'Each container in the yard is 0.1% of one CPU core, with nothing running.' },
    { tab: 'Engine start', values: [2.3, 8.2, 3.9], per: 0.2, unit: 's', digits: 1, note: 'Each container in the yard is 0.2 seconds until the engine is ready.' },
    { tab: 'App on disk', values: [64, 632, 3299], per: 100, unit: 'MB', note: 'Each container in the yard is 100 MB of disk for the app, without the engine.' },
  ];
  const NAMES = ['Berth', 'Podman Desktop', 'Docker Desktop'];
  const tabs = $('speed-tabs'), labels = $('yard-labels');
  berth.compare = i => {
    const m = METRICS[i];
    [...tabs.children].forEach((b, n) => b.ariaPressed = n === i);
    $('speed-unit').textContent = m.note;
    labels.innerHTML = m.values.map((v, n) => `<div><dt>${NAMES[n]}</dt><dd>${v.toLocaleString('en-US', { minimumFractionDigits: m.digits ?? 0 })}${m.unit === '%' ? '' : ' '}${m.unit}</dd></div>`).join('');
    berth.loads = m.values.map(v => v / m.per);
    dispatchEvent(new Event('yard-change'));
  };
  tabs.innerHTML = METRICS.map((m, i) => `<button type="button" data-i="${i}">${m.tab}</button>`).join('');
  tabs.addEventListener('click', e => e.target.dataset.i && berth.compare(+e.target.dataset.i));
  berth.compare(0);
}

{ // The floating bar widens and turns see-through once the page moves
  const bar = document.querySelector('.bar');
  const check = () => bar.classList.toggle('over', scrollY > 8);
  addEventListener('scroll', check, { passive: true });
  check();
}

{ // Copy buttons
  document.addEventListener('click', async e => {
    const button = e.target.closest('[data-copy]');
    if (!button) return;
    let done = 'Copied';
    try { await navigator.clipboard.writeText(button.dataset.copy) } catch {
      getSelection().selectAllChildren(button.previousElementSibling);
      done = 'Press Ctrl+C';
    }
    button.textContent = done;
    setTimeout(() => button.textContent = 'Copy', 1600);
  });
}

{ // Loops only run while their tile is on screen
  const seen = new IntersectionObserver(es => es.forEach(e => e.target.classList.toggle('seen', e.isIntersecting)));
  document.querySelectorAll('.t-agents, .t-build').forEach(el => seen.observe(el));
}
