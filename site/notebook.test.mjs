import assert from 'node:assert/strict';
import test from 'node:test';
import { autosave, notebook } from './static/notebook.mjs';

test('saving preserves raw Markdown and clearing a file leaves earlier snapshots intact', () => {
  const book = notebook();
  const before = structuredClone(book.log);
  const markdown = '  # Răsărit 🏔️\n\n- **Start** at 5 AM  \n';
  const saved = book.save('next.md', markdown);
  assert.equal(saved, book.log[0]);
  assert.match(saved.id, /^[0-9a-f]{10}$/);
  assert.equal(book.save('next.md', ''), book.log[0]);
  assert.equal(book.log[0].tree['next.md'], '');
  assert.equal(book.log[1].tree['next.md'], markdown);
  assert.deepEqual(book.log.slice(2), before);
});

test('each snapshot preserves the other file and previous skips unrelated edits', () => {
  const book = notebook();
  const original = book.log[0];
  const prefs = book.save('prefs.md', 'Keep it short.');
  book.save('next.md', 'Reproduce the error.');
  assert.equal(prefs.tree['next.md'], original.tree['next.md']);
  assert.equal(book.log[0].tree['prefs.md'], 'Keep it short.');
  assert.equal(book.previous('prefs.md'), original);
  assert.equal(book.previous('next.md'), prefs);
});

test('the history shortcut finds a change, then cycles through every version', () => {
  const book = notebook();
  const [head, middle, oldest] = book.log;
  assert.equal(book.previous('prefs.md'), oldest);
  assert.equal(book.previous('prefs.md', 1), head);
  assert.equal(book.previous('prefs.md', 3), middle);
  assert.equal(book.previous('prefs.md', 2), oldest);
  const saved = book.save('prefs.md', 'Show the test.');
  assert.equal(book.previous('prefs.md'), head);
  assert.equal(book.previous('prefs.md', 1), saved);
});

test('unchanged saves create no commit and a fresh notebook resets the demo', () => {
  const book = notebook();
  const initial = structuredClone(book.log[0].tree);
  const count = book.log.length;
  assert.equal(book.save('prefs.md', initial['prefs.md']), undefined);
  book.save('prefs.md', '');
  assert.equal(book.save('prefs.md', ''), undefined);
  assert.equal(book.log.length, count + 1);
  const reset = notebook();
  assert.equal(reset.log.length, count);
  assert.deepEqual(reset.log[0].tree, initial);
});

test('the timeline runs oldest to newest without renumbering earlier snapshots', () => {
  const book = notebook();
  const [latest, middle, oldest] = book.log;
  assert.equal(book.positionOf(latest), 3);
  assert.equal(book.version(1), oldest);
  const saved = book.save('next.md', 'Updated plan');
  assert.equal(book.positionOf(middle), 2);
  assert.equal(book.version(3), latest);
  assert.equal(book.version(4), saved);
  assert.equal(book.version(5), undefined);
  assert.equal(book.version(0), undefined);
  assert.equal(book.positionOf({}), undefined);
});

test('autosave waits for a second of inactivity and groups consecutive edits', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const book = notebook();
  const saved = [];
  const saver = autosave(book, entry => saved.push(entry));
  saver.edit('next.md', 'a');
  t.mock.timers.tick(850);
  saver.edit('next.md', 'ab');
  t.mock.timers.tick(999);
  assert.equal(saver.dirty, true);
  assert.equal(saved.length, 0);
  t.mock.timers.tick(1);
  assert.deepEqual(saved, [book.log[0]]);
  assert.equal(saved[0].tree['next.md'], 'ab');
  assert.equal(saver.dirty, false);
});

test('manual save and navigation flush once, reset and undo cancel pending work', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const book = notebook();
  const saved = [];
  const saver = autosave(book, entry => saved.push(entry));
  saver.edit('next.md', 'new');
  saver.pause();
  t.mock.timers.tick(1200);
  assert.equal(saved.length, 0);
  saver.resume();
  saver.flush();
  saver.flush();
  saver.edit('prefs.md', '');
  saver.cancel();
  saver.edit('next.md', 'undo me');
  saver.edit('next.md', 'new');
  t.mock.timers.tick(2000);
  assert.equal(saved.length, 1);
  assert.equal(saved[0].tree['next.md'], 'new');
  assert.equal(saver.dirty, false);
});

test('a session started during autosave reads the exact new note and existing preferences once', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const book = notebook();
  const before = book.log[0];
  const saved = [];
  const saver = autosave(book, head => saved.push(head));
  const text = '  # În lucru\n\n- [ ] <test> 🐞  \n';
  saver.edit('next.md', text);
  const session = saver.checkout('next.md');
  assert.equal(session.id, book.log[0].id);
  assert.deepEqual(session.files[0], ['next.md', text]);
  assert.equal(Object.fromEntries(session.files)['prefs.md'], before.tree['prefs.md']);
  assert.deepEqual(saver.checkout('next.md'), session);
  t.mock.timers.tick(1500);
  assert.deepEqual(saved, [book.log[0]]);
  assert.equal(book.log[1], before);
  book.save('next.md', 'Another edit');
  assert.equal(session.files[0][1], text);
});

test('a fresh session follows moved and empty files and never revives deleted notes', () => {
  const book = notebook();
  const saver = autosave(book, () => {});
  book.move('prefs.md', 'project/style.md');
  book.remove('next.md');
  book.create('empty.md');
  const session = saver.checkout('project/style.md');
  assert.deepEqual(session.files.map(([path]) => path), ['project/style.md', 'project/tests.md', 'empty.md']);
  assert.equal(session.files.at(-1)[1], '');
  book.remove('project');
  book.remove('empty.md');
  assert.deepEqual(saver.checkout('next.md').files, []);
});
