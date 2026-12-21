import assert from 'node:assert/strict';
import test from 'node:test';
import { autosave, children, entry, notebook, readPath, treeRows } from './static/notebook.mjs';

function withProject() {
  const book = notebook();
  book.create('prefs.md');
  book.create('project', true);
  book.create('project/tests.md');
  return book;
}

test('both current trees use the same visible rows after edits, moves and removals', () => {
  const book = withProject();
  const open = new Set(['project', 'project/maps']);
  const rows = () => treeRows(book.log[0].tree, open);
  assert.deepEqual(rows().map(row => row.name), ['memory.md', 'prefs.md', 'project/', 'tests.md']);
  book.create('project/maps', true);
  book.move('prefs.md', 'project/maps/prefs.md');
  assert.deepEqual(rows().at(-1), {
    path: 'project/maps/prefs.md', name: 'prefs.md', depth: 2, folder: false, open: false,
  });
  open.delete('project');
  assert.equal(rows().at(-1).open, false);
  assert.deepEqual(rows().map(row => row.path), ['memory.md', 'project']);
  book.remove('project');
  book.remove('memory.md');
  assert.deepEqual(rows(), []);
});

test('snapshot rows retain their names while paths follow nested moves to current', () => {
  const book = withProject();
  const snapshot = book.log[0];
  book.move('project', 'trails');
  book.move('trails/tests.md', 'trails/lake.md');
  book.create('trails/map.md');
  assert.deepEqual(book.pathsAt(snapshot), [
    { original: '', current: '' },
    { original: 'memory.md', current: 'memory.md' },
    { original: 'prefs.md', current: 'prefs.md' },
    { original: 'project', current: 'trails' },
    { original: 'project/tests.md', current: 'trails/lake.md' },
    { original: undefined, current: 'trails/map.md' },
  ]);
  const rows = treeRows(snapshot.tree, new Set(['project']));
  assert.deepEqual(rows.map(row => row.name), ['memory.md', 'prefs.md', 'project/', 'tests.md']);
});

test('deleted paths stay separate from moved or created items reusing their names', () => {
  const book = withProject();
  const snapshot = book.log[0];
  book.remove('prefs.md');
  book.move('memory.md', 'prefs.md');
  book.remove('project');
  book.create('project', true);
  book.create('project/tests.md');
  assert.deepEqual(book.pathsAt(snapshot).slice(1), [
    { original: 'memory.md', current: 'prefs.md' },
    { original: 'prefs.md', current: undefined },
    { original: 'project', current: undefined },
    { original: 'project/tests.md', current: undefined },
    { original: undefined, current: 'project' },
    { original: undefined, current: 'project/tests.md' },
  ]);
});

test('history can read a removed folder and compare paths that changed type', () => {
  const book = withProject();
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
  assert.equal(readPath(after.tree, ''), 'memory.md\nprefs.md\nproject/');
  assert.equal(readPath(after.tree, 'project'), 'tests.md');
  book.create('trip');
  assert.equal(readPath(book.save('trip', 'Plans').tree, 'trip'), 'Plans');
});

test('children lists only direct paths and distinguishes folders from empty files', () => {
  const book = notebook();
  const original = book.log[0];
  const folder = book.create('trip', true);
  book.create('trip/maps', true);
  book.create('trip/maps/lake.md');
  const file = book.create('trip/memory.md');
  assert.equal(entry(original.tree, 'trip'), undefined);
  assert.equal(entry(folder.tree, 'trip'), null);
  assert.deepEqual(children(folder.tree, 'trip'), []);
  assert.equal(entry(file.tree, 'trip/memory.md'), '');
  assert.deepEqual(children(file.tree).sort(), [...children(original.tree), 'trip'].sort());
  assert.deepEqual(children(file.tree, 'trip').sort(), ['trip/maps', 'trip/memory.md']);
  assert.deepEqual(children(file.tree, 'trip/maps'), ['trip/maps/lake.md']);
  const head = book.save('trip/memory.md', 'Lake');
  assert.equal(entry(head.tree, 'trip/memory.md'), 'Lake');
  assert.equal(entry(file.tree, 'trip/memory.md'), '');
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
  for (const path of ['', '.', '..', 'trip/.', 'trip/..', 'trip', 'memory.md', 'missing/a', 'memory.md/a']) {
    assert.throws(() => book.create(path));
  }
  assert.throws(() => book.create('memory.md', true));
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
  saver.edit('memory.md', 'Last edit');
  saver.flush();
  const removed = book.remove('memory.md');
  t.mock.timers.tick(2000);
  assert.equal(book.log[0], removed);
  assert.equal(entry(removed.tree, 'memory.md'), undefined);
  assert.equal(entry(book.log[1].tree, 'memory.md'), 'Last edit');
});
