import { autosave, notebook } from './notebook.mjs';

const demo = document.querySelector('#demo');
const find = selector => demo.querySelector(selector);
const files = demo.querySelectorAll('.file');
const editor = find('#editor');
const save = find('#save');
const snapshots = find('#snapshots');
const status = find('[role=status]');
let book, file, saver;

function updateEditorState() {
  for (const button of files) {
    button.toggleAttribute('data-dirty', saver.dirty && button.textContent === file);
  }
  save.disabled = !saver.dirty;
  status.textContent = saver.dirty ? 'Saving…' : 'Edit the Markdown · Autosave on';
}

function show(snapshot) {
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
  path.title = snapshot ? snapshots.querySelector('[aria-pressed=true]').title + file : path.textContent;
  editor.readOnly = !!snapshot;
  editor.value = view.tree[file];
  editor.scrollTop = 0;
  save.hidden = !!snapshot;
  find('#back').hidden = !snapshot;
  updateEditorState();
  if (snapshot) status.textContent = 'Read-only snapshot · ' + view.id.slice(0, 7);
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
    button.scrollIntoView({ block: 'nearest' });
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
  addSnapshot(head);
  snapshots.scrollTop = 0;
  snapshots.firstChild.className = 'fresh';
  status.textContent = 'Saved to history/ · ' + head.id.slice(0, 7);
}

save.onclick = () => {
  saver.flush();
  editor.focus({ preventScroll: true });
};
demo.onkeydown = event => {
  if (!event.isComposing && (event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's' && !event.altKey && !event.shiftKey) {
    event.preventDefault();
    saver.flush();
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
  snapshots.querySelector('[aria-pressed=true]').scrollIntoView({ block: 'nearest' });
};
function reset() {
  saver?.cancel();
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
