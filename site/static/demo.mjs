import { notebook } from './notebook.mjs';

const demo = document.querySelector('#demo');
const find = selector => demo.querySelector(selector);
const files = demo.querySelectorAll('.file');
const editor = find('#editor');
const save = find('#save');
const snapshots = find('#snapshots');
const status = find('[role=status]');
let book, file;
const drafts = new Map();

function updateEditorState() {
  for (const button of files) {
    button.toggleAttribute('data-dirty', drafts.has(button.textContent));
  }
  save.disabled = !drafts.has(file) || editor.readOnly;
  status.textContent = drafts.has(file) ? 'Unsaved changes' : 'Edit the Markdown, then save';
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
  editor.value = snapshot ? view.tree[file] : drafts.get(file) ?? view.tree[file];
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
  button.onclick = () => show(snapshot);
  snapshots.prepend(button);
}

editor.oninput = () => {
  if (editor.value === book.log[0].tree[file]) drafts.delete(file);
  else drafts.set(file, editor.value);
  updateEditorState();
};

function saveFile() {
  if (editor.readOnly) return;
  const head = book.save(file, editor.value);
  if (!head) return;
  drafts.delete(file);
  updateEditorState();
  addSnapshot(head);
  snapshots.scrollTop = 0;
  snapshots.firstChild.className = 'fresh';
  status.textContent = 'Saved to history/ · ' + head.id.slice(0, 7);
  editor.focus({ preventScroll: true });
}

save.onclick = saveFile;
demo.onkeydown = event => {
  if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's' && !event.altKey && !event.shiftKey) {
    event.preventDefault();
    saveFile();
  }
};
for (const button of files) {
  button.onclick = () => {
    file = button.textContent;
    show();
  };
}
find('#current').onclick = () => show();
find('#back').onclick = () => { show(); editor.focus(); };
find('#history').onclick = () => {
  show(book.previous(file));
  snapshots.querySelector('[aria-pressed=true]').scrollIntoView({ block: 'nearest' });
};
function reset() {
  book = notebook();
  file = 'notes.md';
  drafts.clear();
  snapshots.replaceChildren();
  book.log.slice().reverse().forEach(addSnapshot);
  show();
}
find('#reset').onclick = reset;
reset();
document.querySelector('.example').hidden = true;
demo.hidden = false;
