import { autosave, children, entry, notebook, parentOf, readPath, remap, treeRows, within } from './notebook.mjs';
import { lineDiff } from './diff.mjs';
import { autoMount, previewMount } from './mount.mjs';
import { nextTask, playSession } from './session.mjs';
import { animateContours } from './contours.mjs';

const demo = document.querySelector('#demo');
const find = selector => demo.querySelector(selector);
const files = find('#files');
const trailFiles = document.querySelector('#trail-files');
const currentRows = () => document.querySelectorAll(':is(#files, #trail-files) [data-path]');
let expanded = new Set();
const folderView = find('#folder-view');
const entryDialog = find('#entry-dialog');
const rename = find('#rename');
const deletion = find('#deletion');
const editor = find('#editor');
const save = find('#save');
const snapshots = find('#snapshots');
const trailSnapshots = document.querySelector('#trail-snapshots');
const historyLists = [snapshots, trailSnapshots];
const timeline = find('#timeline');
const slider = find('#version');
const older = find('#older');
const newer = find('#newer');
const status = find('[role=status]');
const diff = find('#diff');
const archive = find('#archive');
const currentBranch = document.querySelector('.to-current');
const historyBranch = document.querySelector('.to-history');
const versionCount = historyBranch.querySelector('small');
const handoff = find('#handoff');
const summary = find('#read-summary');
const memoryFiles = find('#memory-files');
const session = find('#session');
const changes = find('#changes');
let agent, stopSession;
let requestedBranch;
let book, file, saver, historyPath, confirmation;

function updateEditorState() {
  clearTimeout(confirmation);
  save.classList.remove('confirmed');
  for (const button of currentRows()) {
    button.toggleAttribute('data-dirty', saver.dirty && button.dataset.path === file);
  }
  save.disabled = !saver.dirty;
  status.textContent = saver.dirty ? 'Saving…' : '';
}

function isFolder(path) {
  return path === '' || entry(book.log[0].tree, path) === null;
}

function openPath(path, expand = true) {
  saver.flush();
  file = path;
  for (let parent = parentOf(path); parent; parent = parentOf(parent)) expanded.add(parent);
  if (isFolder(path)) {
    if (expand) expanded.add(path);
    else expanded.delete(path);
  }
  renderFiles();
  show();
  revealSelection(files);
  revealSelection(trailFiles);
}

// Keep the matching row in view without scrolling the whole page to the other tree.
function revealSelection(list, button = list.querySelector('[aria-pressed=true]')) {
  if (!button || !list.clientHeight) return;
  const row = button.getBoundingClientRect();
  const bounds = list.getBoundingClientRect();
  if (row.top < bounds.top) list.scrollTop += row.top - bounds.top;
  else if (row.bottom > bounds.bottom) list.scrollTop += row.bottom - bounds.bottom;
}

function treeButton(item, prefix) {
  const button = document.createElement('button');
  button.dataset.path = item.path;
  button.className = item.folder ? 'directory' : 'file';
  button.style.setProperty('--depth', Math.min(3, item.depth));
  button.title = prefix + item.path;
  const name = document.createElement('span');
  name.textContent = item.name;
  button.append(name);
  if (item.folder) button.setAttribute('aria-expanded', item.open);
  return button;
}

function updateCurrentLabel() {
  currentBranch.querySelector('small').textContent = file ? file.split('/').at(-1) + (isFolder(file) ? '/' : '') : 'All files';
}

function renderFiles() {
  const rows = treeRows(book.log[0].tree, expanded);
  updateCurrentLabel();
  for (const list of [files, trailFiles]) {
    list.replaceChildren();
    for (const item of rows) {
      const row = document.createElement('div');
      row.className = 'node';
      const button = treeButton(item, 'current/');
      button.onclick = () => {
        openPath(item.path, !item.open);
        list.querySelector('[aria-pressed=true]')?.focus({ preventScroll: true });
        if (list === trailFiles && !item.folder) demo.scrollIntoView({ block: 'nearest' });
      };
      row.append(button);
      if (list === files) {
        if (item.folder) row.dataset.folder = item.path;
        else button.draggable = true;
        const remove = find('#trash').content.firstElementChild.cloneNode(true);
        remove.title = 'Delete ' + item.path;
        remove.setAttribute('aria-label', remove.title);
        remove.onclick = () => confirmRemoval(item.path);
        row.append(remove);
      }
      list.append(row);
    }
    if (!rows.length) list.textContent = 'Empty folder';
  }
}

function show(snapshot, compare = true) {
  stopSession?.();
  memoryFiles.replaceChildren();
  handoff.hidden = true;
  find('.panes').hidden = false;
  changes.hidden = true;
  find('#session span').textContent = 'Start a new session';
  session.title = 'Start a new session from the latest files in current/';
  find('#prompt').hidden = !!snapshot;
  if (!demo.hidden) markBranch(snapshot ? historyBranch : currentBranch);
  if (!snapshot) historyPath = file;
  const folder = isFolder(file);
  for (const button of currentRows()) {
    button.setAttribute('aria-pressed', !snapshot && button.dataset.path === file);
  }
  for (const list of historyLists) {
    list.querySelector('.snapshot-files')?.remove();
    for (const button of list.children) {
      const active = snapshot?.id === button.dataset.id;
      button.setAttribute('aria-pressed', active);
      button.setAttribute('aria-expanded', active);
    }
  }
  const path = find('#path');
  path.hidden = !!snapshot;
  find('#history-path').hidden = !snapshot;
  const parent = parentOf(file);
  find('#path span').textContent = file ? 'current/' + (parent ? parent + '/' : '') : '';
  find('#path b').textContent = file ? file.split('/').at(-1) + (folder ? '/' : '') : 'current/';
  path.title = path.textContent;
  editor.setAttribute('aria-label', path.textContent);
  editor.readOnly = !!snapshot || folder;
  editor.placeholder = 'Start typing…';
  editor.value = readPath(book.log[0].tree, file) ?? '';
  editor.scrollTop = 0;
  save.hidden = !!snapshot || folder;
  rename.hidden = !!snapshot || !file;
  timeline.hidden = !snapshot;
  find('#caption').hidden = !!snapshot;
  find('#views').hidden = !snapshot;
  diff.hidden = true;
  editor.hidden = folder;
  folderView.hidden = !!snapshot || !folder;
  updateEditorState();
  if (!folderView.hidden) {
    folderView.dataset.folder = file;
    const listing = find('#listing');
    listing.replaceChildren();
    for (const child of children(book.log[0].tree, file)) {
      const button = document.createElement('button');
      button.textContent = child.split('/').at(-1) + (isFolder(child) ? '/' : '');
      if (isFolder(child)) button.dataset.folder = child;
      else {
        button.dataset.path = child;
        button.draggable = true;
      }
      button.onclick = () => openPath(child);
      listing.append(button);
    }
    if (!listing.childElementCount) listing.textContent = 'Empty folder';
    status.textContent = '';
  }
  if (snapshot) {
    const position = book.positionOf(snapshot);
    versionCount.textContent = 'Version ' + position + ' of ' + book.log.length;
    slider.max = book.log.length;
    slider.value = position;
    slider.setAttribute('aria-valuetext', position + ' of ' + slider.max + ', ' + snapshot.id.slice(0, 7));
    find('#position').textContent = String(position).padStart(slider.max.length) + ' / ' + slider.max;
    older.disabled = position === 1;
    newer.disabled = position === book.log.length;
    openSnapshot(snapshot, compare);
  } else {
    versionCount.textContent = book.log.length + ' versions';
  }
}

function seek(position) {
  const snapshot = book.version(position);
  if (snapshot) show(snapshot, !diff.hidden);
}
slider.oninput = () => seek(slider.valueAsNumber);
older.onclick = () => seek(slider.valueAsNumber - 1);
newer.onclick = () => seek(slider.valueAsNumber + 1);

function openSnapshot(snapshot, compare) {
  const paths = book.pathsAt(snapshot);
  const expanded = new Set(Object.keys(snapshot.tree));
  let index = paths.findIndex(pair => pair.current === historyPath);
  if (index < 0) index = paths.findIndex(pair => pair.original === historyPath);
  if (index < 0) index = 0;

  archive.replaceChildren();
  for (const { original, current } of paths) {
    const name = original ?? current;
    const source = original === undefined ? book.log[0].tree : snapshot.tree;
    const leaf = name ? name.split('/').at(-1) + (source[name] === null ? '/' : '') : './';
    const dir = parentOf(name);
    archive.add(new Option(dir ? leaf + ' (' + dir + '/)' : leaf, current ?? original));
  }

  function setView(showDiff) {
    compare = showDiff;
    snapshotView(snapshot, paths[archive.selectedIndex], compare);
  }

  function select(next) {
    archive.selectedIndex = next;
    const pair = paths[next];
    historyPath = pair.current ?? pair.original;
    // Both current/ buttons return to the live counterpart, or the root after deletion.
    file = pair.current ?? '';
    updateCurrentLabel();
    for (let dir = parentOf(pair.original ?? ''); dir; dir = parentOf(dir)) expanded.add(dir);
    setView(compare);
    const rows = treeRows(snapshot.tree, expanded);
    for (const list of historyLists) {
      const version = list.querySelector('.version[aria-pressed=true]');
      const subtree = document.createElement('div');
      subtree.className = 'snapshot-files';
      for (const item of rows) {
        const button = treeButton(item, version.title);
        button.setAttribute('aria-pressed', item.path === pair.original);
        button.onclick = () => {
          if (item.folder) {
            if (item.open) expanded.delete(item.path);
            else expanded.add(item.path);
          }
          select(paths.findIndex(path => path.original === item.path));
          list.querySelector('.snapshot-files [aria-pressed=true]').focus({ preventScroll: true });
          if (list === trailSnapshots && !item.folder) demo.scrollIntoView({ block: 'nearest' });
        };
        subtree.append(button);
      }
      if (!rows.length) subtree.textContent = 'Empty folder';
      list.querySelector('.snapshot-files')?.remove();
      version.after(subtree);
      if (version.offsetHeight + subtree.offsetHeight <= list.clientHeight) {
        revealSelection(list, version);
        revealSelection(list, subtree);
      } else {
        revealSelection(list, subtree.querySelector('[aria-pressed=true]') ?? version);
      }
    }
  }
  archive.onchange = () => select(archive.selectedIndex);
  find('#original').onclick = () => setView(false);
  find('#compare').onclick = () => setView(true);
  select(index);
}

function snapshotView(snapshot, pair, compare) {
  const original = pair.original ?? pair.current;
  const before = pair.original === undefined ? undefined : readPath(snapshot.tree, original);
  const after = pair.current === undefined ? undefined : readPath(book.log[0].tree, pair.current);
  archive.title = 'history/…/' + original;
  editor.setAttribute('aria-label', archive.title);
  editor.value = before ?? '';
  editor.placeholder = before === undefined ? 'Not in this version' : 'Empty';
  editor.scrollTop = 0;
  find('#compare').setAttribute('aria-pressed', compare);
  find('#original').setAttribute('aria-pressed', !compare);
  editor.hidden = compare;
  diff.hidden = !compare;
  if (!compare) {
    status.textContent = 'Read-only · ' + snapshot.id.slice(0, 7);
    return;
  }

  const rows = lineDiff(before ?? '', after ?? '');
  if (original !== historyPath && before !== undefined) {
    rows.unshift({ type: 'remove', text: original }, { type: 'add', text: historyPath });
  }
  if (!rows.length && before !== after) {
    rows.push(before === undefined ? { type: 'add', text: 'Created' } : { type: 'remove', text: 'Deleted' });
  }
  const fragment = document.createDocumentFragment();
  const signs = { same: ' ', remove: '-', add: '+' };
  for (const { type, text } of rows) {
    const row = document.createElement('div');
    row.className = type;
    row.textContent = signs[type] + ' ' + text;
    fragment.append(row);
  }
  diff.replaceChildren(fragment);
  const first = diff.querySelector('.add, .remove');
  diff.scrollTop = first ? first.offsetTop - parseFloat(getComputedStyle(diff).lineHeight) : 0;
  status.textContent = first ? '' : before === undefined ? 'Not in this version' : 'No changes';
}

function addSnapshot(snapshot) {
  const { time, id } = snapshot;
  const day = [time.getFullYear(), time.getMonth() + 1, time.getDate()].map(n => String(n).padStart(2, '0')).join('-');
  const clock = time.toTimeString().slice(0, 8);
  const button = document.createElement('button');
  button.className = 'version';
  button.dataset.id = id;
  button.setAttribute('aria-expanded', false);
  button.setAttribute('aria-pressed', false);
  button.title = 'history/' + day + '/' + clock.replaceAll(':', '-') + '-' + id + '/';
  const timestamp = document.createElement('span');
  timestamp.textContent = clock.slice(0, 5);
  button.setAttribute('aria-label', 'Snapshot ' + day + ' ' + clock + ' ' + id.slice(0, 7));
  button.append(timestamp, id.slice(0, 7));
  button.onclick = () => {
    saver.flush();
    show(snapshot);
  };
  const copy = button.cloneNode(true);
  copy.onclick = button.onclick;
  trailSnapshots.prepend(copy);
  snapshots.prepend(button);
}

function queueEdit(event) {
  if (event.isComposing || editor.readOnly) return;
  historyPath = file;
  saver.edit(file, editor.value);
  updateEditorState();
}
editor.oninput = queueEdit;
editor.oncompositionstart = () => saver.cancel();
editor.oncompositionend = queueEdit;

// Don't move a snapshot out from under a pointer before its click lands.
snapshots.onpointerdown = () => {
  if (!saver.dirty) return;
  saver.pause();
  function release() {
    window.removeEventListener('pointerup', release);
    window.removeEventListener('pointercancel', release);
    saver.resume();
  }
  window.addEventListener('pointerup', release);
  window.addEventListener('pointercancel', release);
};

function saved(head, message = 'Saved to history/') {
  updateEditorState();
  versionCount.textContent = book.log.length + ' versions';
  snapshots.firstChild?.classList.remove('fresh');
  addSnapshot(head);
  snapshots.scrollTop = 0;
  snapshots.firstChild.classList.add('fresh');
  status.textContent = message + ' · ' + head.id.slice(0, 7);
}

function fileSaved(head) {
  saved(head);
  if (!handoff.hidden) {
    summary.textContent = 'Agent ' + agent + ' checked off a task';
    find('#revision').textContent = head.id.slice(0, 7);
    status.textContent = '✓ Saved to history/';
    changes.hidden = false;
  }
  save.classList.add('confirmed');
  confirmation = setTimeout(() => {
    save.classList.remove('confirmed');
    status.textContent = '';
  }, 1800);
}

save.onclick = () => {
  saver.flush();
  editor.focus({ preventScroll: true });
};
demo.onkeydown = event => {
  if (entryDialog.open || deletion.open || event.isComposing || event.altKey || event.shiftKey) return;
  if (!handoff.hidden) {
    if (event.key === 'Escape') continueSession();
    return;
  }
  if (event.key === 'F2' && timeline.hidden) {
    const path = event.target.dataset.path ?? file;
    if (path) {
      event.preventDefault();
      editEntry(isFolder(path), path);
    }
    return;
  }
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
    event.preventDefault();
    saver.flush();
  }
  if (timeline.hidden || event.ctrlKey || event.metaKey) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    openPath(file);
    (editor.hidden ? find('#current') : editor).focus();
  } else if (snapshots.contains(event.target) || event.target === find('#history')) {
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
    event.preventDefault();
    seek(slider.valueAsNumber + (event.key === 'ArrowUp' ? 1 : -1));
    snapshots.querySelector('[aria-pressed=true]').focus({ preventScroll: true });
  }
};
function movePath(from, to) {
  saver.flush();
  const head = book.move(from, to);
  if (!head) return;
  expanded = new Set([...expanded].map(dir => remap(dir, from, to)));
  openPath(within(file, from) ? remap(file, from, to) : to);
  const verb = parentOf(from) === parentOf(to) ? 'Renamed' : 'Moved';
  saved(head, verb + (isFolder(to) ? ' folder' : ' file'));
}

// Only paths dragged from the demo can change the in-memory tree.
let dragged, target;
function highlight(folder) {
  if (folder === target) return;
  target?.classList.remove('drop-target');
  target = folder;
  target?.classList.add('drop-target');
}
function endDrag() {
  dragged?.classList.remove('dragging');
  dragged = null;
  highlight(null);
}
function dropFolder(element) {
  const folder = element.closest('[data-folder]');
  return folder && folder.dataset.folder !== parentOf(dragged.dataset.path) ? folder : null;
}
demo.ondragstart = event => {
  const button = event.target.closest('[draggable=true][data-path]');
  if (!button) return;
  dragged = button;
  event.dataTransfer.effectAllowed = 'move';
  event.dataTransfer.setData('application/x-gitfs-demo', button.dataset.path);
  button.classList.add('dragging');
};
demo.ondragover = event => {
  if (!dragged) return;
  event.preventDefault();
  if (files.contains(event.target) && files.scrollHeight > files.clientHeight) {
    const bounds = files.getBoundingClientRect();
    if (event.clientY < bounds.top + 10) files.scrollTop -= 8;
    if (event.clientY > bounds.bottom - 10) files.scrollTop += 8;
  }
  highlight(dropFolder(event.target));
  event.dataTransfer.dropEffect = target ? 'move' : 'none';
};
demo.ondragleave = event => {
  if (!demo.contains(event.relatedTarget)) highlight(null);
};
demo.ondragend = endDrag;
demo.ondrop = event => {
  if (!dragged) return;
  event.preventDefault();
  const from = dragged.dataset.path;
  const folder = dropFolder(event.target);
  endDrag();
  if (!folder) return;
  const parent = folder.dataset.folder;
  const to = (parent ? parent + '/' : '') + from.split('/').at(-1);
  if (Object.hasOwn(book.log[0].tree, to)) {
    editEntry(false, from, parent);
    error.textContent = 'This name is already in use. Choose a different name to move the file.';
    return;
  }
  movePath(from, to);
};

const input = find('#entry-name');
const destination = find('#destination');
const folderType = find('#folder-type');
const error = find('#entry-error');
const submit = find('#entry-dialog button[type=submit]');
let source;
function editEntry(folder, from = '', location) {
  saver.flush();
  source = from;
  find('#entry-title').textContent = from ? 'Rename or move' : 'New file or folder';
  find('.kinds').hidden = !!from;
  destination.replaceChildren(new Option('current/', ''));
  for (const path of Object.keys(book.log[0].tree)) {
    if (isFolder(path) && !within(path, from)) destination.add(new Option('current/' + path + '/', path));
  }
  destination.value = location ?? (from ? parentOf(from) : isFolder(file) ? file : parentOf(file));
  updateSubmitLabel();
  find('#file-type').checked = !folder;
  folderType.checked = folder;
  input.value = from.split('/').at(-1);
  error.textContent = '';
  entryDialog.showModal();
  input.focus();
  const dot = input.value.lastIndexOf('.');
  input.setSelectionRange(0, !folder && dot > 0 ? dot : input.value.length);
}
function updateSubmitLabel() {
  submit.textContent = !source ? 'Create' : parentOf(source) === destination.value ? 'Rename' : 'Move';
}
destination.onchange = updateSubmitLabel;
rename.onclick = () => editEntry(isFolder(file), file);
find('#create').onclick = find('#new-file').onclick = () => editEntry(false);
find('#new-folder').onclick = () => editEntry(true);
find('#cancel-entry').onclick = () => entryDialog.close();
find('#entry-dialog form').onsubmit = event => {
  event.preventDefault();
  const name = input.value.trim();
  const path = destination.value ? destination.value + '/' + name : name;
  let head;
  try {
    if (name.includes('/')) throw new Error('Choose a location below and enter a single name.');
    if (source) movePath(source, path);
    else head = book.create(path, folderType.checked);
  } catch (e) {
    error.textContent = e.message;
    input.focus();
    return;
  }
  entryDialog.close();
  if (source) {
    files.querySelector('[aria-pressed=true]')?.focus({ preventScroll: true });
    return;
  }
  openPath(path);
  saved(head, folderType.checked ? 'Created folder' : 'Created file');
  (folderType.checked ? find('#new-file') : editor).focus({ preventScroll: true });
};

function confirmRemoval(path) {
  saver.flush();
  const folder = isFolder(path);
  const contains = candidate => within(candidate, path);
  const count = Object.keys(book.log[0].tree).filter(contains).length - 1;
  find('#delete-title').textContent = folder ? 'Delete folder?' : 'Delete file?';
  find('#delete-path').textContent = 'current/' + path + (folder ? '/' : '');
  find('#delete-info').textContent = (count ? 'This also removes ' + count + (count === 1 ? ' item. ' : ' items. ') : '')
    + 'Earlier versions stay in history/.';
  find('#deletion form').onsubmit = event => {
    event.preventDefault();
    deletion.close();
    const head = book.remove(path);
    for (const dir of expanded) {
      if (contains(dir)) expanded.delete(dir);
    }
    openPath(contains(file) ? parentOf(path) : file);
    historyPath = path;
    saved(head, folder ? 'Deleted folder' : 'Deleted file');
    (files.querySelector('[aria-pressed=true]') ?? find('#current')).focus({ preventScroll: true });
  };
  deletion.showModal();
}
find('#cancel-delete').onclick = () => deletion.close();

function browseHistory() {
  saver.flush();
  show(book.previous(historyPath, timeline.hidden ? undefined : slider.valueAsNumber));
}
find('#current').onclick = () => openPath(timeline.hidden ? '' : file);
find('#history').onclick = browseHistory;

function setAgent(name) {
  agent = name;
  find('#caption use').setAttribute('href', '#agent-' + agent);
  find('#caption b').textContent = 'Agent ' + agent;
  find('#prompt').textContent = 'Edit a note for Agent ' + (agent === 'A' ? 'B' : 'A');
}

function continueSession(path = file) {
  openPath(path);
  const target = editor.hidden ? find('#create') : editor;
  target.focus({ preventScroll: true });
  demo.scrollIntoView({ block: 'nearest' });
}

function startSession() {
  const { id, files: notes } = saver.checkout(file);
  const task = nextTask(notes);
  find('#sender').setAttribute('href', '#agent-' + agent);
  setAgent(agent === 'A' ? 'B' : 'A');
  find('#receiver').setAttribute('href', '#agent-' + agent);

  // Leave any historical view and align both trees with the new session.
  openPath(task ? 'next.md' : notes[0]?.[0] ?? '');
  find('.panes').hidden = true;
  find('#prompt').hidden = true;
  find('#revision').textContent = id.slice(0, 7);
  let taskLine;
  for (const [path, text] of notes) {
    const note = document.createElement('div');
    note.className = 'pending';
    const link = document.createElement('button');
    link.textContent = 'current/' + path;
    link.title = 'Edit as Agent ' + agent;
    link.onclick = () => continueSession(path);
    const body = document.createElement('pre');
    if (task && path === 'next.md') {
      taskLine = document.createElement('span');
      taskLine.textContent = text.slice(task.start, task.end);
      body.append(text.slice(0, task.start), taskLine, text.slice(task.end));
    } else {
      body.textContent = text;
    }
    note.append(link, body);
    memoryFiles.append(note);
  }
  if (!notes.length) {
    const empty = document.createElement('div');
    empty.textContent = 'No files in current/. Create a note to pass it on.';
    memoryFiles.append(empty);
  }
  find('#session span').textContent = 'Edit as Agent ' + agent;
  changes.title = 'Compare ' + file + ' with its previous version';
  session.removeAttribute('title');
  handoff.hidden = false;
  handoff.scrollTop = 0;
  let active;
  stopSession = playSession({
    files: notes,
    reducedMotion: matchMedia('(prefers-reduced-motion: reduce)').matches,
    onRead(index, position) {
      active?.classList.remove('reading');
      active = memoryFiles.children[index];
      active.className = 'reading';
      summary.textContent = 'Agent ' + agent + ' is reading · ' + position + '/' + notes.length;
      revealSelection(handoff, active.firstChild);
    },
    onFinish() {
      active?.classList.remove('reading');
      if (task) {
        summary.textContent = 'Agent ' + agent + ' is updating next.md';
        taskLine.className = 'checking';
        revealSelection(handoff, taskLine);
        return;
      }
      summary.textContent = 'Agent ' + agent + ' read ' + notes.length + (notes.length === 1 ? ' file' : ' files');
      if (notes.some(([path]) => path === 'next.md')) status.textContent = 'No open tasks';
      changes.hidden = !notes.length || entry(book.previous(file).tree, file) === entry(book.log[0].tree, file);
    },
    onCheck: task ? () => {
      taskLine.textContent = task.checked;
      taskLine.className = 'checked';
      summary.textContent = 'Agent ' + agent + ' is saving next.md';
      saver.edit('next.md', task.text);
      updateEditorState();
    } : undefined,
  });
  handoff.focus({ preventScroll: true });
  demo.scrollIntoView({ block: 'nearest' });
}
session.onclick = () => handoff.hidden ? startSession() : continueSession();
changes.onclick = () => {
  browseHistory();
  diff.focus({ preventScroll: true });
  demo.scrollIntoView({ block: 'nearest' });
};

function startNotebook() {
  setAgent('A');
  book = notebook();
  saver = autosave(book, fileSaved);
  file = 'next.md';
  expanded.clear();
  renderFiles();
  for (const list of historyLists) list.replaceChildren();
  book.log.slice().reverse().forEach(addSnapshot);
  show();
}
const mount = document.querySelector('#mount');
const run = mount.querySelector('#run');
const repo = mount.querySelector('#repo');
const folder = mount.querySelector('#mount-folder');
const commands = mount.querySelector('#mount-commands');
const output = mount.querySelector('#mount-output');
for (const part of mount.querySelectorAll('.commands code span')) {
  part.style.setProperty('--chars', part.textContent.length);
}
function stopCountdown() {
  cancelAutoMount();
  mount.classList.remove('countdown');
}

function markBranch(selected) {
  trailFiles.hidden = selected !== currentBranch || demo.hidden;
  trailSnapshots.hidden = selected !== historyBranch || demo.hidden;
  for (const button of [currentBranch, historyBranch]) {
    if (button === selected) button.setAttribute('aria-current', 'location');
    else button.removeAttribute('aria-current');
  }
}

function visitBranch(button) {
  if (button === historyBranch) {
    browseHistory();
    if (matchMedia('(max-width: 62rem)').matches) {
      historyBranch.scrollIntoView({ block: 'start' });
      return;
    }
  } else {
    openPath(file);
  }
  const target = button === historyBranch ? diff : editor.hidden ? find('#current') : editor;
  if (target !== editor || matchMedia('(pointer: fine)').matches) target.focus({ preventScroll: true });
  demo.scrollIntoView({ block: 'nearest' });
}

for (const button of [currentBranch, historyBranch]) {
  button.disabled = false;
  button.onclick = () => {
    if (!demo.hidden) return visitBranch(button);
    // Keep the command sequence intact and use the latest choice when it ends.
    requestedBranch = button;
    markBranch(button);
    mountDemo();
    mount.scrollIntoView({ block: 'nearest' });
  };
}

function mountDemo(event) {
  if (run.disabled || mount.hidden) return;
  stopCountdown();
  const keyboard = event?.type === 'click' && event.detail === 0;
  run.disabled = true;
  run.querySelector('span').textContent = 'Mounting…';
  mount.classList.add('mounting');
  startNotebook();
  function openEditor() {
    mount.hidden = true;
    demo.hidden = false;
    mount.classList.remove('mounting', 'listing', 'opening');
    output.hidden = true;
    run.querySelector('span').textContent = 'Mount & edit';
    run.disabled = false;
    if (requestedBranch) {
      const target = requestedBranch;
      requestedBranch = null;
      return visitBranch(target);
    }
    markBranch(currentBranch);
    // Only explicit mounts should move focus or scroll the page.
    if (!event || (document.activeElement !== document.body && document.activeElement !== run)) return;
    const focus = keyboard || matchMedia('(pointer: fine)').matches ? editor : find('#current');
    focus.focus({ preventScroll: true });
    demo.scrollIntoView({ block: 'nearest' });
  }
  previewMount({
    reducedMotion: matchMedia('(prefers-reduced-motion: reduce)').matches,
    typeCommand: () => mount.classList.add('listing'),
    showFolders: () => { output.hidden = false; },
    typeVim: () => mount.classList.add('opening'),
    openEditor,
  });
}
run.onclick = mountDemo;
run.onfocus = stopCountdown;
commands.onselectstart = stopCountdown;
let draggingRepo = false;
repo.ondragstart = event => {
  stopCountdown();
  draggingRepo = true;
  event.dataTransfer.effectAllowed = 'copy';
  event.dataTransfer.setData('application/x-gitfs-repo', repo.textContent.trim());
};
folder.ondragover = event => {
  if (!draggingRepo) return;
  event.preventDefault();
  event.dataTransfer.dropEffect = 'copy';
  folder.classList.add('drop-target');
};
folder.ondragleave = () => folder.classList.remove('drop-target');
function endRepoDrag() {
  draggingRepo = false;
  folder.classList.remove('drop-target');
}
repo.ondragend = endRepoDrag;
folder.ondrop = event => {
  if (!draggingRepo) return;
  event.preventDefault();
  endRepoDrag();
  mountDemo(event);
};

const camp = find('#camp');
const sunrise = document.querySelector('#sunrise');
sunrise.disabled = false;
for (const button of [sunrise, camp]) {
  button.onclick = () => button.setAttribute('aria-pressed', button.getAttribute('aria-pressed') !== 'true');
}

find('#reset').onclick = () => {
  stopSession?.();
  saver.cancel();
  clearTimeout(confirmation);
  memoryFiles.replaceChildren();
  camp.setAttribute('aria-pressed', 'false');
  markBranch(null);
  currentBranch.querySelector('small').textContent = 'Edit files';
  versionCount.textContent = 'Browse versions';
  demo.hidden = true;
  mount.hidden = false;
  run.focus();
};
document.querySelector('.example').hidden = true;
mount.hidden = false;
// Reset leaves the commands available to read and replay at the visitor's pace.
const cancelAutoMount = autoMount(window, mountDemo);
animateContours(document.querySelector('.contours'));
