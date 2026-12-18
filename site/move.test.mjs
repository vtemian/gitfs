import assert from 'node:assert/strict';
import test from 'node:test';
import { autosave, entry, notebook } from './static/notebook.mjs';

test('renaming a nested folder moves its subtree in one immutable snapshot', () => {
  const book = notebook();
  book.create('trip', true);
  book.create('trip/day', true);
  book.create('trip/day/maps', true);
  book.create('trip/day/maps/lake.md');
  book.save('trip/day/maps/lake.md', 'Meet at dawn.');
  book.create('trip/day/empty', true);
  book.create('trip/daylight', true);
  book.create('trip/daylight/sun.md');
  const before = structuredClone(book.log);
  const head = book.move('trip/day', 'trip/morning');
  assert.equal(head, book.log[0]);
  assert.deepEqual(book.log.slice(1), before);
  assert.equal(entry(head.tree, 'trip/morning'), null);
  assert.equal(entry(head.tree, 'trip/morning/maps'), null);
  assert.equal(entry(head.tree, 'trip/morning/maps/lake.md'), 'Meet at dawn.');
  assert.equal(entry(head.tree, 'trip/morning/empty'), null);
  assert.equal(entry(head.tree, 'trip/daylight/sun.md'), '');
  assert.equal(entry(head.tree, 'trip/day'), undefined);
  assert.ok(!Object.keys(head.tree).some(path => path.startsWith('trip/day/')));
});

test('a file can move into an empty folder and back to the root', () => {
  const book = notebook();
  const initial = structuredClone(book.log[0].tree);
  book.create('drafts', true);
  const inside = book.move('notes.md', 'drafts/plan.md');
  assert.equal(entry(inside.tree, 'notes.md'), undefined);
  assert.equal(entry(inside.tree, 'drafts/plan.md'), initial['notes.md']);
  const outside = book.move('drafts/plan.md', 'notes.md');
  assert.deepEqual(outside.tree, { ...initial, drafts: null });
  assert.equal(entry(inside.tree, 'drafts/plan.md'), initial['notes.md']);
});

test('history follows both renamed parents and files back to their original paths', () => {
  const book = notebook();
  const first = book.create('trip', true);
  const inside = book.move('notes.md', 'trip/plan.md');
  book.move('trip', 'weekend');
  book.move('weekend/plan.md', 'weekend/todo.md');
  assert.equal(book.pathAt(first, 'weekend/todo.md'), 'notes.md');
  assert.equal(book.pathAt(inside, 'weekend/todo.md'), 'trip/plan.md');
  assert.equal(book.pathAt(first, 'gear.md'), 'gear.md');
  book.remove('weekend/todo.md');
  book.create('weekend/todo.md');
  assert.equal(book.pathAt(first, 'weekend/todo.md'), 'weekend/todo.md');
});

test('unchanged paths and rejected moves leave the log intact', () => {
  const book = notebook();
  book.create('trip', true);
  book.create('trip/maps', true);
  book.create('trip/list.md');
  const before = structuredClone(book.log);
  for (const path of ['trip', 'notes.md']) assert.equal(book.move(path, path), undefined);
  for (const source of ['', '.', '..', 'missing']) assert.throws(() => book.move(source, 'new'));
  assert.throws(() => book.move('missing', 'missing'));
  for (const target of ['', '.', '..', 'trip/', 'trip/.', 'trip/..', 'missing/a', 'gear.md/a',
    'gear.md', 'trip/maps', 'trip/list.md']) {
    assert.throws(() => book.move('notes.md', target));
  }
  for (const target of ['trip/copy', 'trip/maps/copy', 'gear.md']) {
    assert.throws(() => book.move('trip', target));
  }
  assert.deepEqual(book.log, before);
});

test('special property names remain ordinary move destinations and sources', () => {
  const book = notebook();
  const text = entry(book.log[0].tree, 'notes.md');
  for (const name of ['__proto__', 'constructor']) {
    const moved = book.move('notes.md', name);
    assert.equal(entry(moved.tree, name), text);
    assert.throws(() => book.move('gear.md', name));
    assert.equal(entry(book.move(name, 'notes.md').tree, 'notes.md'), text);
  }
});

test('flushing autosave before moving keeps the edit at both points in history', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const book = notebook();
  const saver = autosave(book, () => {});
  saver.edit('notes.md', 'Last edit');
  saver.flush();
  const moved = book.move('notes.md', 'plan.md');
  t.mock.timers.tick(2000);
  assert.equal(book.log[0], moved);
  assert.equal(entry(moved.tree, 'plan.md'), 'Last edit');
  assert.equal(entry(moved.tree, 'notes.md'), undefined);
  assert.equal(entry(book.log[1].tree, 'notes.md'), 'Last edit');
});
