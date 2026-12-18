import { notebook } from './notebook.mjs';

const demo = document.querySelector('#demo');
const find = selector => demo.querySelector(selector);
const files = demo.querySelectorAll('.file');
const form = find('#add');
const input = find('#add input');
const snapshots = find('#snapshots');
const status = find('[role=status]');
let book, file, drafts;

function show(snapshot) {
  const view = snapshot ?? book.log[0];
  for (const button of files) {
    button.setAttribute('aria-pressed', !snapshot && button.textContent === file);
  }
  for (const button of snapshots.children) {
    button.setAttribute('aria-pressed', snapshot?.id === button.dataset.id);
  }
  const path = find('#path');
  path.textContent = snapshot ? 'history/…/' + file : 'current/' + file;
  path.title = snapshot ? snapshots.querySelector('[aria-pressed=true]').title + file : path.textContent;
  find('h2').textContent = file === 'notes.md' ? 'Sunrise hike' : 'Packing list';
  const tasks = find('#tasks');
  tasks.replaceChildren();
  view.tree[file].forEach(({ text, done }, index) => {
    const label = document.createElement('label');
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.checked = done;
    box.disabled = !!snapshot;
    box.onchange = () => {
      book.toggle(file, index);
      pushed();
    };
    label.append(box, text);
    tasks.append(label);
  });
  input.value = drafts[file] ?? '';
  form.hidden = !!snapshot;
  find('#back').hidden = !snapshot;
  tasks.scrollTop = 0;
  status.textContent = snapshot ? 'Read-only snapshot · ' + view.id.slice(0, 7) : 'Check a task to create a commit';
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

function pushed() {
  const head = book.log[0];
  addSnapshot(head);
  snapshots.scrollTop = 0;
  snapshots.firstChild.className = 'fresh';
  status.textContent = 'Simulated commit and push · ' + head.id.slice(0, 7);
}

input.oninput = () => { drafts[file] = input.value; };
form.onsubmit = event => {
  event.preventDefault();
  if (!book.add(file, input.value)) {
    input.focus();
    status.textContent = 'Type a task, then press Enter';
    return;
  }
  drafts[file] = '';
  show();
  pushed();
  input.focus();
  find('#tasks').scrollTop = find('#tasks').scrollHeight;
};
for (const button of files) {
  button.onclick = () => {
    file = button.textContent;
    show();
  };
}
find('#current').onclick = () => show();
find('#back').onclick = () => { show(); find('.file[aria-pressed=true]').focus(); };
find('#history').onclick = () => {
  show(book.previous(file));
  snapshots.querySelector('[aria-pressed=true]').scrollIntoView({ block: 'nearest' });
};
function reset() {
  book = notebook();
  file = 'notes.md';
  drafts = {};
  snapshots.replaceChildren();
  book.log.slice().reverse().forEach(addSnapshot);
  show();
}
find('#reset').onclick = reset;
reset();
document.querySelector('.example').hidden = true;
demo.hidden = false;
