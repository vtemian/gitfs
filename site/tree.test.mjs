import assert from 'node:assert/strict';
import test from 'node:test';
import { autosave, children, entry, notebook, readPath, treeRows } from './static/notebook.mjs';

test('both current trees use the same visible rows after edits, moves and removals', () => {
  const book = notebook();
  const open = new Set(['routes', 'routes/maps']);
  const rows = () => treeRows(book.log[0].tree, open);
  assert.deepEqual(rows().map(row => row.name), ['notes.md', 'gear.md', 'routes/', 'ridge.md']);
  book.create('routes/maps', true);
  book.move('gear.md', 'routes/maps/gear.md');
  assert.deepEqual(rows().at(-1), {
    path: 'routes/maps/gear.md', name: 'gear.md', depth: 2, folder: false, open: false,
  });
  open.delete('routes');
  assert.equal(rows().at(-1).open, false);
  assert.deepEqual(rows().map(row => row.path), ['notes.md', 'routes']);
  book.remove('routes');
  book.remove('notes.md');
  assert.deepEqual(rows(), []);
});

test('snapshot rows retain their names while paths follow nested moves to current', () => {
  const book = notebook();
  const snapshot = book.log[0];
  book.move('routes', 'trails');
  book.move('trails/ridge.md', 'trails/lake.md');
  book.create('trails/map.md');
  assert.deepEqual(book.pathsAt(snapshot), [
    { original: '', current: '' },
    { original: 'notes.md', current: 'notes.md' },
    { original: 'gear.md', current: 'gear.md' },
    { original: 'routes', current: 'trails' },
    { original: 'routes/ridge.md', current: 'trails/lake.md' },
    { original: undefined, current: 'trails/map.md' },
  ]);
  const rows = treeRows(snapshot.tree, new Set(['routes']));
  assert.deepEqual(rows.map(row => row.name), ['notes.md', 'gear.md', 'routes/', 'ridge.md']);
});

test('deleted paths stay separate from moved or created items reusing their names', () => {
  const book = notebook();
  const snapshot = book.log[0];
  book.remove('gear.md');
  book.move('notes.md', 'gear.md');
  book.remove('routes');
  book.create('routes', true);
  book.create('routes/ridge.md');
  assert.deepEqual(book.pathsAt(snapshot).slice(1), [
    { original: 'notes.md', current: 'gear.md' },
    { original: 'gear.md', current: undefined },
    { original: 'routes', current: undefined },
    { original: 'routes/ridge.md', current: undefined },
    { original: undefined, current: 'routes' },
    { original: undefined, current: 'routes/ridge.md' },
  ]);
});

test('history can read a removed folder and compare paths that changed type', () => {
  const book = notebook();
  const empty = book.create('trip', true);
  book.create('trip/day', true);
  const before = book.create('trip/list.md');
  const after = book.remove('trip');
  assert.equal(book.previous('trip'), before);
  assert.equal(readPath(empty.tree, 'trip'), '');
  assert.equal(readPath(before.tree, 'trip'), 'day/\nlist.md');
  assert.equal(readPath(before.tree, 'trip/list.md'), '');
  assert.equal(readPath(after.tree, 'trip/list.md'), undefined);
  assert.equal(readPath(after.tree, 'trip'), undefined);
  assert.equal(readPath(after.tree, ''), 'notes.md\ngear.md\nroutes/');
  assert.equal(readPath(after.tree, 'routes'), 'ridge.md');
  book.create('trip');
  assert.equal(readPath(book.save('trip', 'Plans').tree, 'trip'), 'Plans');
});

test('children lists only direct paths and distinguishes folders from empty files', () => {
  const book = notebook();
  const original = book.log[0];
  const folder = book.create('trip', true);
  book.create('trip/maps', true);
  book.create('trip/maps/lake.md');
  const file = book.create('trip/notes.md');
  assert.equal(entry(original.tree, 'trip'), undefined);
  assert.equal(entry(folder.tree, 'trip'), null);
  assert.deepEqual(children(folder.tree, 'trip'), []);
  assert.equal(entry(file.tree, 'trip/notes.md'), '');
  assert.deepEqual(children(file.tree).sort(), [...children(original.tree), 'trip'].sort());
  assert.deepEqual(children(file.tree, 'trip').sort(), ['trip/maps', 'trip/notes.md']);
  assert.deepEqual(children(file.tree, 'trip/maps'), ['trip/maps/lake.md']);
  const head = book.save('trip/notes.md', 'Lake');
  assert.equal(entry(head.tree, 'trip/notes.md'), 'Lake');
  assert.equal(entry(file.tree, 'trip/notes.md'), '');
});

test('removing a directory commits once, keeping siblings and earlier snapshots intact', () => {
  const book = notebook();
  book.create('trip', true);
  book.create('trip/day', true);
  book.create('trip/day/map.md');
  book.save('trip/day/map.md', 'Lake');
  book.create('trip/daylight', true);
  book.create('trip/daylight/sun.md');
  const before = structuredClone(book.log);
  const removed = book.remove('trip/day');
  assert.equal(book.log[0], removed);
  assert.deepEqual(book.log.slice(1), before);
  assert.equal(entry(removed.tree, 'trip/day'), undefined);
  assert.equal(entry(removed.tree, 'trip/day/map.md'), undefined);
  assert.deepEqual(children(removed.tree, 'trip'), ['trip/daylight']);
  assert.equal(entry(removed.tree, 'trip/daylight/sun.md'), '');
  assert.equal(entry(book.create('trip/day').tree, 'trip/day'), '');
});

test('invalid operations leave the log unchanged', () => {
  const book = notebook();
  book.create('trip', true);
  const before = structuredClone(book.log);
  for (const path of ['', '.', '..', 'trip/.', 'trip/..', 'trip', 'notes.md', 'missing/a', 'notes.md/a']) {
    assert.throws(() => book.create(path));
  }
  assert.throws(() => book.create('notes.md', true));
  for (const path of ['', 'missing']) assert.throws(() => book.remove(path));
  for (const path of ['trip', 'missing']) assert.throws(() => book.save(path, 'text'));
  assert.deepEqual(book.log, before);
});

test('prototype property names work as ordinary files', () => {
  const book = notebook();
  for (const name of ['__proto__', 'constructor']) {
    assert.equal(entry(book.log[0].tree, name), undefined);
    assert.equal(entry(book.create(name).tree, name), '');
    assert.equal(entry(book.save(name, 'Hike').tree, name), 'Hike');
    assert.equal(entry(book.remove(name).tree, name), undefined);
  }
});

test('flushing an edit before deletion preserves it without recreating the file later', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const book = notebook();
  const saver = autosave(book, () => {});
  saver.edit('notes.md', 'Last edit');
  saver.flush();
  const removed = book.remove('notes.md');
  t.mock.timers.tick(2000);
  assert.equal(book.log[0], removed);
  assert.equal(entry(removed.tree, 'notes.md'), undefined);
  assert.equal(entry(book.log[1].tree, 'notes.md'), 'Last edit');
});
