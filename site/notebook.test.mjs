import assert from 'node:assert/strict';
import test from 'node:test';
import { autosave, notebook } from './static/notebook.mjs';

test('the demo starts with a single editable memory file and three distinct versions', () => {
  const { log } = notebook();
  for (const { tree } of log) assert.deepEqual(Object.keys(tree), ['memory.md']);
  assert.equal(new Set(log.map(({ tree }) => tree['memory.md'])).size, 3);
});

test('saving preserves raw Markdown and clearing a file leaves earlier snapshots intact', () => {
  const book = notebook();
  const before = structuredClone(book.log);
  const markdown = '  # Răsărit 🏔️\n\n- **Start** at 5 AM  \n';
  const saved = book.save('memory.md', markdown);
  assert.equal(saved, book.log[0]);
  assert.match(saved.id, /^[0-9a-f]{10}$/);
  assert.equal(book.save('memory.md', ''), book.log[0]);
  assert.equal(book.log[0].tree['memory.md'], '');
  assert.equal(book.log[1].tree['memory.md'], markdown);
  assert.deepEqual(book.log.slice(2), before);
});

test('each snapshot preserves the other file and previous skips unrelated edits', () => {
  const book = notebook();
  const original = book.create('prefs.md');
  const prefs = book.save('prefs.md', 'Keep it short.');
  book.save('memory.md', 'Reproduce the error.');
  assert.equal(prefs.tree['memory.md'], original.tree['memory.md']);
  assert.equal(book.log[0].tree['prefs.md'], 'Keep it short.');
  assert.equal(book.previous('prefs.md'), original);
  assert.equal(book.previous('memory.md'), prefs);
});

test('the history shortcut finds a change, then cycles through every version', () => {
  const book = notebook();
  const [head, middle, oldest] = book.log;
  assert.equal(book.previous('memory.md'), middle);
  assert.equal(book.previous('memory.md', 1), head);
  assert.equal(book.previous('memory.md', 3), middle);
  assert.equal(book.previous('memory.md', 2), oldest);
  const saved = book.save('memory.md', 'Show the test.');
  assert.equal(book.previous('memory.md'), head);
  assert.equal(book.previous('memory.md', 1), saved);
});

test('unchanged saves create no commit and a fresh notebook resets the demo', () => {
  const book = notebook();
  const initial = structuredClone(book.log[0].tree);
  const count = book.log.length;
  assert.equal(book.save('memory.md', initial['memory.md']), undefined);
  book.save('memory.md', '');
  assert.equal(book.save('memory.md', ''), undefined);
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
  const saved = book.save('memory.md', 'Updated plan');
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
  saver.edit('memory.md', 'a');
  t.mock.timers.tick(850);
  saver.edit('memory.md', 'ab');
  t.mock.timers.tick(999);
  assert.equal(saver.dirty, true);
  assert.equal(saved.length, 0);
  t.mock.timers.tick(1);
  assert.deepEqual(saved, [book.log[0]]);
  assert.equal(saved[0].tree['memory.md'], 'ab');
  assert.equal(saver.dirty, false);
});

test('manual save and navigation flush once, reset and undo cancel pending work', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const book = notebook();
  const saved = [];
  const saver = autosave(book, entry => saved.push(entry));
  saver.edit('memory.md', 'new');
  saver.pause();
  t.mock.timers.tick(1200);
  assert.equal(saved.length, 0);
  saver.resume();
  saver.flush();
  saver.flush();
  saver.edit('memory.md', '');
  saver.cancel();
  saver.edit('memory.md', 'undo me');
  saver.edit('memory.md', 'new');
  t.mock.timers.tick(2000);
  assert.equal(saved.length, 1);
  assert.equal(saved[0].tree['memory.md'], 'new');
  assert.equal(saver.dirty, false);
});
