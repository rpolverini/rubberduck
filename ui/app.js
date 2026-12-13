'use strict';
const { invoke } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const $ = (id) => document.getElementById(id);

const state = { conns: [], activeId: null, dir: '', editingId: null };

function say(msg, isError = false) {
  const el = $('status');
  el.textContent = msg;
  el.classList.toggle('error', isError);
}

function el(tag, props = {}, ...kids) {
  const node = document.createElement(tag);
  Object.assign(node, props);
  node.append(...kids);
  return node;
}

function fmtSize(n) {
  if (n < 1024) return `${n} B`;
  const u = ['KiB', 'MiB', 'GiB', 'TiB'];
  let i = -1;
  do { n /= 1024; i++; } while (n >= 1024 && i < u.length - 1);
  return `${n.toFixed(1)} ${u[i]}`;
}

// Every backend call goes through here: disables the buttons while it runs and reports errors.
async function run(label, fn) {
  const buttons = document.querySelectorAll('button');
  buttons.forEach((b) => (b.disabled = true));
  say(label);
  try {
    const out = await fn();
    return out;
  } catch (e) {
    say(String(e), true);
    return undefined;
  } finally {
    buttons.forEach((b) => (b.disabled = false));
  }
}

function renderConnections() {
  const ul = $('connections');
  ul.replaceChildren(
    ...state.conns.map((c) => {
      const open = el('button', { type: 'button', className: 'name', textContent: c.name, title: `${c.endpoint}/${c.bucket}` });
      open.addEventListener('click', () => openConnection(c.id));
      const edit = el('button', { type: 'button', textContent: '✎', title: 'Edit connection' });
      edit.addEventListener('click', () => openForm(c));
      const del = el('button', { type: 'button', className: 'danger', textContent: '×', title: 'Remove connection' });
      del.addEventListener('click', () => removeConnection(c));
      return el('li', { className: c.id === state.activeId ? 'active' : '' }, open, edit, del);
    }),
  );
}

function renderCrumbs() {
  const parts = state.dir.split('/').filter(Boolean);
  const nav = $('crumbs');
  nav.replaceChildren();
  const add = (label, path) => {
    const b = el('button', { type: 'button', textContent: label });
    b.addEventListener('click', () => go(path));
    nav.append(b);
  };
  add('/', '');
  parts.forEach((p, i) => {
    nav.append(el('span', { textContent: '›' }));
    add(p, parts.slice(0, i + 1).join('/') + '/');
  });
}

function renderRows(entries) {
  $('empty').hidden = entries.length > 0;
  $('rows').replaceChildren(
    ...entries.map((e) => {
      const label = el('button', { type: 'button', textContent: (e.is_dir ? '📁 ' : '') + e.name, title: e.path });
      label.addEventListener('click', () => (e.is_dir ? go(e.path) : download(e)));
      const actions = el('td', { className: 'row-actions' });
      if (!e.is_dir) {
        const dl = el('button', { type: 'button', textContent: 'Download' });
        dl.addEventListener('click', () => download(e));
        actions.append(dl, ' ');
      }
      const rm = el('button', { type: 'button', className: 'danger', textContent: 'Delete' });
      rm.addEventListener('click', () => remove(e));
      actions.append(rm);
      return el(
        'tr', {},
        el('td', { className: 'name' }, label),
        el('td', { className: 'num', textContent: e.is_dir ? '' : fmtSize(e.size) }),
        el('td', { textContent: e.modified ? new Date(e.modified).toLocaleString() : '' }),
        actions,
      );
    }),
  );
}

async function go(dir) {
  const entries = await run('Loading…', () => invoke('list', { dir }));
  if (!entries) return;
  state.dir = dir;
  renderCrumbs();
  renderRows(entries);
  say('');
}

async function openConnection(id) {
  const entries = await run('Connecting…', () => invoke('connect', { id }));
  if (!entries) return;
  state.activeId = id;
  state.dir = '';
  $('welcome').hidden = true;
  $('browser').hidden = false;
  renderConnections();
  renderCrumbs();
  renderRows(entries);
  say('');
}

async function removeConnection(c) {
  if (!window.confirm(`Remove connection "${c.name}"? The bucket and its files are not touched.`)) return;
  if ((await run('Removing…', () => invoke('delete_connection', { id: c.id }))) === undefined) return;
  if (c.id === state.activeId) await disconnect();
  await loadConnections();
}

async function disconnect() {
  await invoke('disconnect');
  state.activeId = null;
  $('browser').hidden = true;
  $('welcome').hidden = false;
  renderConnections();
  say('');
}

async function download(e) {
  const done = await run('Downloading…', () => invoke('download', { path: e.path }));
  if (done !== undefined) say(done ? `Saved ${e.name}` : '');
}

async function remove(e) {
  const done = await run('Deleting…', () => invoke('remove', { path: e.path }));
  if (done) await go(state.dir);
}

async function loadConnections() {
  state.conns = (await run('', () => invoke('list_connections'))) ?? [];
  renderConnections();
}

// One dialog for both creating and editing. When editing, a blank secret keeps the stored one.
function openForm(conn) {
  const form = $('conn-form');
  form.reset();
  state.editingId = conn ? conn.id : null;
  $('conn-title').textContent = conn ? 'Edit connection' : 'New S3 connection';
  $('conn-secret').required = !conn;
  $('conn-secret').placeholder = conn ? 'Leave blank to keep the current one' : '';
  if (conn) {
    for (const k of ['name', 'endpoint', 'region', 'bucket', 'access_key_id']) form.elements[k].value = conn[k];
  }
  $('conn-dialog').showModal();
}

$('new-conn').addEventListener('click', () => openForm(null));
$('conn-cancel').addEventListener('click', () => $('conn-dialog').close());
$('conn-form').addEventListener('submit', async (ev) => {
  ev.preventDefault();
  const input = Object.fromEntries(new FormData(ev.target));
  const id = state.editingId;
  const saved = await run('Saving…', () => (id ? invoke('update_connection', { id, input }) : invoke('save_connection', { input })));
  if (!saved) return;
  $('conn-dialog').close();
  // The open session still uses the old settings: close it so the next click reconnects with the new ones.
  if (id && id === state.activeId) await disconnect();
  await loadConnections();
  say(id ? 'Connection updated' : '');
});

$('up').addEventListener('click', async () => {
  const n = await run('Uploading…', () => invoke('upload_files'));
  if (n !== undefined) { say(n ? `Uploaded ${n} file(s)` : ''); await go(state.dir); }
});
$('refresh').addEventListener('click', () => go(state.dir));
$('disconnect').addEventListener('click', disconnect);
$('mkdir').addEventListener('click', () => { $('mkdir-form').hidden = false; $('mkdir-name').focus(); });
$('mkdir-cancel').addEventListener('click', () => { $('mkdir-form').hidden = true; });
$('mkdir-form').addEventListener('submit', async (ev) => {
  ev.preventDefault();
  const name = $('mkdir-name').value;
  if ((await run('Creating…', () => invoke('make_dir', { name }))) === undefined) return;
  $('mkdir-name').value = '';
  $('mkdir-form').hidden = true;
  await go(state.dir);
});

listen('tauri://drag-enter', () => document.body.classList.add('dragging'));
listen('tauri://drag-leave', () => document.body.classList.remove('dragging'));
listen('tauri://drag-drop', () => document.body.classList.remove('dragging'));
listen('drop-finished', async ({ payload }) => {
  if (payload.error) return say(payload.error, true);
  const skipped = payload.skipped ? ` (${payload.skipped} folder(s) skipped: not supported yet)` : '';
  say(`Uploaded ${payload.uploaded} file(s)${skipped}`);
  if (state.activeId) await go(state.dir);
});

loadConnections();
