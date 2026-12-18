import { autosave, notebook, readPath } from './notebook.mjs';
import { lineDiff } from './diff.mjs';

const demo = document.querySelector('#demo');
const find = selector => demo.querySelector(selector);
const files = demo.querySelectorAll('.file');
const editor = find('#editor');
const save = find('#save');
const roll = find('#roll');
const snapshots = find('#snapshots');
const timeline = find('#timeline');
const slider = find('#version');
const older = find('#older');
const newer = find('#newer');
const status = find('[role=status]');
const diff = find('#diff');
const archive = find('#archive');
let book, file, saver, historyPath;

function updateEditorState() {
  for (const button of files) {
    button.toggleAttribute('data-dirty', saver.dirty && button.textContent === file);
  }
  save.disabled = !saver.dirty;
  status.textContent = saver.dirty ? 'Saving…' : 'Edit or roll the dice · Autosave on';
}

function show(snapshot, compare = true) {
  if (!snapshot) historyPath = file;
  for (const button of files) {
    button.setAttribute('aria-pressed', !snapshot && button.textContent === file);
  }
  for (const button of snapshots.children) {
    button.setAttribute('aria-pressed', snapshot?.id === button.dataset.id);
  }
  const path = find('#path');
  path.hidden = !!snapshot;
  find('#history-path').hidden = !snapshot;
  find('#path b').textContent = file;
  const selected = snapshots.querySelector('[aria-pressed=true]');
  path.title = path.textContent;
  editor.setAttribute('aria-label', path.textContent);
  editor.readOnly = !!snapshot;
  editor.placeholder = '';
  editor.value = readPath(book.log[0].tree, file) ?? '';
  editor.scrollTop = 0;
  save.hidden = !!snapshot;
  roll.hidden = !!snapshot;
  timeline.hidden = !snapshot;
  find('#caption').hidden = !!snapshot;
  find('#views').hidden = !snapshot;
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
    const now = book.log[0].tree;
    const paths = new Set(['', ...Object.keys(snapshot.tree), ...Object.keys(now), historyPath]);
    archive.replaceChildren();
    for (const name of paths) {
      const source = Object.hasOwn(snapshot.tree, name) ? snapshot.tree : now;
      const label = name ? name + (source[name] === null ? '/' : '') : './';
      archive.add(new Option(label, name));
    }
    archive.value = historyPath;
    archive.onchange = () => {
      historyPath = archive.value;
      snapshotView(snapshot, !diff.hidden);
    };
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
  const before = readPath(snapshot.tree, historyPath);
  const after = readPath(book.log[0].tree, historyPath);
  archive.title = 'history/…/' + historyPath;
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

function saved(head) {
  updateEditorState();
  snapshots.firstChild?.classList.remove('fresh');
  addSnapshot(head);
  snapshots.scrollTop = 0;
  snapshots.firstChild.className = 'fresh';
  status.textContent = 'Saved to history/ · ' + head.id.slice(0, 7);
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
    show();
    editor.focus();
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
find('#history').onclick = () => {
  saver.flush();
  show(book.previous(historyPath));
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
