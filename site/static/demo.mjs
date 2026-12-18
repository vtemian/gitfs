import { autosave, notebook } from './notebook.mjs';
import { lineDiff } from './diff.mjs';

const demo = document.querySelector('#demo');
const find = selector => demo.querySelector(selector);
const files = demo.querySelectorAll('.file');
const editor = find('#editor');
const save = find('#save');
const roll = find('#roll');
const restore = find('#restore');
const undo = find('#undo');
const snapshots = find('#snapshots');
const timeline = find('#timeline');
const slider = find('#version');
const older = find('#older');
const newer = find('#newer');
const status = find('[role=status]');
const diff = find('#diff');
let book, file, saver;

function updateEditorState() {
  undo.hidden = true;
  for (const button of files) {
    button.toggleAttribute('data-dirty', saver.dirty && button.textContent === file);
  }
  save.disabled = !saver.dirty;
  status.textContent = saver.dirty ? 'Saving…' : 'Edit or roll the dice · Autosave on';
}

function show(snapshot, compare = true) {
  const view = snapshot ?? book.log[0];
  for (const button of files) {
    button.setAttribute('aria-pressed', !snapshot && button.textContent === file);
  }
  for (const button of snapshots.children) {
    button.setAttribute('aria-pressed', snapshot?.id === button.dataset.id);
  }
  const path = find('#path');
  find('#path span').textContent = snapshot ? 'history/…/' : 'current/';
  find('#path b').textContent = file;
  const selected = snapshots.querySelector('[aria-pressed=true]');
  path.title = snapshot ? selected.title + file : path.textContent;
  editor.setAttribute('aria-label', path.textContent);
  editor.readOnly = !!snapshot;
  editor.value = view.tree[file];
  editor.scrollTop = 0;
  save.hidden = !!snapshot;
  roll.hidden = !!snapshot;
  restore.hidden = !snapshot;
  timeline.hidden = !snapshot;
  find('#caption').hidden = !!snapshot;
  find('#views').hidden = !snapshot;
  find('#back').hidden = !snapshot;
  diff.hidden = true;
  editor.hidden = false;
  updateEditorState();
  if (snapshot) {
    const position = book.positionOf(snapshot);
    slider.max = book.log.length;
    slider.value = position;
    slider.setAttribute('aria-valuetext', position + ' of ' + slider.max + ', ' + snapshot.id.slice(0, 7));
    find('#position').textContent = String(position).padStart(slider.max.length) + ' / ' + slider.max;
    older.disabled = position === 1;
    newer.disabled = position === book.log.length;
    restore.disabled = snapshot.tree[file] === book.log[0].tree[file];
    restore.title = restore.disabled ? file + ' already matches current/' : 'Restore current/' + file + ' as a new version';
    restore.onclick = () => restoreFile(snapshot);
    find('#original').onclick = () => snapshotView(snapshot, false);
    find('#compare').onclick = () => snapshotView(snapshot, true);
    snapshotView(snapshot, compare);
    selected.scrollIntoView({ block: 'nearest' });
  }
}

function seek(position) {
  const snapshot = book.version(position);
  if (snapshot) show(snapshot, !diff.hidden);
}
slider.oninput = () => seek(slider.valueAsNumber);
older.onclick = () => seek(slider.valueAsNumber - 1);
newer.onclick = () => seek(slider.valueAsNumber + 1);

function snapshotView(snapshot, compare) {
  find('#compare').setAttribute('aria-pressed', compare);
  find('#original').setAttribute('aria-pressed', !compare);
  editor.hidden = compare;
  diff.hidden = !compare;
  if (!compare) {
    status.textContent = file + ' · Read-only · ' + snapshot.id.slice(0, 7);
    return;
  }

  const rows = lineDiff(snapshot.tree[file], book.log[0].tree[file]);
  const fragment = document.createDocumentFragment();
  const signs = { same: ' ', remove: '-', add: '+' };
  let added = 0, removed = 0;
  for (const { type, text } of rows) {
    const row = document.createElement('div');
    row.className = type;
    row.textContent = signs[type] + ' ' + text;
    fragment.append(row);
    if (type === 'add') added++;
    if (type === 'remove') removed++;
  }
  diff.replaceChildren(fragment);
  const first = diff.querySelector('.add, .remove');
  diff.scrollTop = first ? first.offsetTop - parseFloat(getComputedStyle(diff).lineHeight) : 0;
  if (!first) {
    status.textContent = file + ' matches current/';
    return;
  }
  const count = (type, text) => {
    const label = document.createElement('b');
    label.className = type;
    label.textContent = text;
    return label;
  };
  status.replaceChildren(file + ' vs current/ ', count('add', '+' + added), ' ', count('remove', '−' + removed));
}

function addSnapshot(snapshot) {
  const { time, id } = snapshot;
  const day = [time.getFullYear(), time.getMonth() + 1, time.getDate()].map(n => String(n).padStart(2, '0')).join('-');
  const clock = time.toTimeString().slice(0, 8);
  const button = document.createElement('button');
  button.dataset.id = id;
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
  snapshots.prepend(button);
}

function queueEdit(event) {
  if (event.isComposing || editor.readOnly) return;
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
  snapshots.firstChild?.classList.remove('fresh');
  addSnapshot(head);
  snapshots.scrollTop = 0;
  snapshots.firstChild.className = 'fresh';
  status.textContent = message + ' · ' + head.id.slice(0, 7);
}

function drawDie(face) {
  const dots = [];
  if (face % 2) dots.push('12 12');
  if (face > 1) dots.push('7 17', '17 7');
  if (face > 3) dots.push('7 7', '17 17');
  if (face === 6) dots.push('7 12', '17 12');
  find('#roll path').setAttribute('d', dots.map(point => 'M' + point + 'h0').join(''));
}

roll.onclick = () => {
  saver.flush();
  const { head, face } = book.roll(file);
  editor.value = head.tree[file];
  editor.scrollTop = editor.scrollHeight;
  saved(head);
  drawDie(face);
  if (matchMedia('(prefers-reduced-motion: no-preference)').matches) {
    find('#roll svg').animate([
      { transform: 'rotate(-180deg) scale(.8)' },
      { transform: 'rotate(8deg) scale(1.15)', offset: .78 },
      { transform: 'rotate(-10deg)' },
    ], { duration: 320, easing: 'ease-out' });
  }
};

function restoreFile(snapshot, isUndo = false) {
  const previous = book.log[0];
  const head = book.restore(file, snapshot);
  if (!head) return;
  show();
  saved(head, isUndo ? 'Undid restore' : 'Restored ' + file);
  if (!isUndo) {
    undo.hidden = false;
    undo.onclick = () => restoreFile(previous, true);
  }
  editor.focus({ preventScroll: true });
}

save.onclick = () => {
  saver.flush();
  editor.focus({ preventScroll: true });
};
demo.onkeydown = event => {
  if (event.isComposing || event.altKey || event.shiftKey) return;
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
    event.preventDefault();
    saver.flush();
  }
  if (timeline.hidden || event.ctrlKey || event.metaKey) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    find('#back').click();
  } else if (snapshots.contains(event.target) || event.target === find('#history')) {
    if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return;
    event.preventDefault();
    seek(slider.valueAsNumber + (event.key === 'ArrowUp' ? 1 : -1));
    snapshots.querySelector('[aria-pressed=true]').focus({ preventScroll: true });
  }
};
for (const button of files) {
  button.onclick = () => {
    saver.flush();
    file = button.textContent;
    show();
  };
}
find('#current').onclick = () => { saver.flush(); show(); };
find('#back').onclick = () => { show(); editor.focus(); };
find('#history').onclick = () => {
  saver.flush();
  show(book.previous(file));
};
function reset() {
  saver?.cancel();
  drawDie(5);
  book = notebook();
  saver = autosave(book, saved);
  file = 'notes.md';
  snapshots.replaceChildren();
  book.log.slice().reverse().forEach(addSnapshot);
  show();
}
find('#reset').onclick = reset;
reset();
document.querySelector('.example').hidden = true;
demo.hidden = false;
