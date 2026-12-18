import assert from 'node:assert/strict';
import test from 'node:test';
import { autosave, notebook } from './static/notebook.mjs';

test('saving preserves raw Markdown and clearing a file leaves earlier snapshots intact', () => {
  const book = notebook();
  const before = structuredClone(book.log);
  const markdown = '  # Răsărit 🏔️\n\n- **Start** at 5 AM  \n';
  const saved = book.save('notes.md', markdown);
  assert.equal(saved, book.log[0]);
  assert.match(saved.id, /^[0-9a-f]{10}$/);
  assert.equal(book.save('notes.md', ''), book.log[0]);
  assert.equal(book.log[0].tree['notes.md'], '');
  assert.equal(book.log[1].tree['notes.md'], markdown);
  assert.deepEqual(book.log.slice(2), before);
});

test('each snapshot preserves the other file and previous skips unrelated edits', () => {
  const book = notebook();
  const original = book.log[0];
  const gear = book.save('gear.md', '- Compass');
  book.save('notes.md', 'Meet at dawn.');
  assert.equal(gear.tree['notes.md'], original.tree['notes.md']);
  assert.equal(book.log[0].tree['gear.md'], '- Compass');
  assert.equal(book.previous('gear.md'), original);
  assert.equal(book.previous('notes.md'), gear);
});

test('unchanged saves create no commit and a fresh notebook resets the demo', () => {
  const book = notebook();
  const initial = structuredClone(book.log[0].tree);
  const count = book.log.length;
  assert.equal(book.save('gear.md', initial['gear.md']), undefined);
  book.save('gear.md', '');
  assert.equal(book.save('gear.md', ''), undefined);
  assert.equal(book.log.length, count + 1);
  const reset = notebook();
  assert.equal(reset.log.length, count);
  assert.deepEqual(reset.log[0].tree, initial);
});

test('the timeline runs oldest to newest without renumbering history on restore', () => {
  const book = notebook();
  const [latest, middle, oldest] = book.log;
  assert.equal(book.positionOf(latest), 3);
  assert.equal(book.version(1), oldest);
  const restored = book.restore('notes.md', oldest);
  assert.equal(book.positionOf(middle), 2);
  assert.equal(book.version(3), latest);
  assert.equal(book.version(4), restored);
  assert.equal(book.version(5), undefined);
  assert.equal(book.version(0), undefined);
  assert.equal(book.positionOf({}), undefined);
});

test('restore and undo each save only the selected file as a new snapshot', () => {
  const book = notebook();
  const source = book.log.at(-1);
  const previous = book.save('gear.md', '- Compass');
  const history = structuredClone(book.log);
  const restored = book.restore('notes.md', source);
  assert.equal(restored, book.log[0]);
  assert.notEqual(restored.id, source.id);
  assert.equal(restored.tree['notes.md'], source.tree['notes.md']);
  assert.equal(restored.tree['gear.md'], '- Compass');
  const undo = book.restore('notes.md', previous);
  assert.deepEqual(undo.tree, previous.tree);
  assert.notEqual(undo.id, previous.id);
  assert.deepEqual(book.log, [undo, restored, ...history]);
});

test('restore supports empty files and skips identical content across snapshots', () => {
  const book = notebook();
  const empty = book.save('gear.md', '');
  book.save('notes.md', 'New plan');
  const count = book.log.length;
  assert.equal(book.restore('gear.md', empty), undefined);
  assert.equal(book.log.length, count);
  book.save('gear.md', '- Tent');
  assert.deepEqual(book.restore('gear.md', empty).tree, { 'gear.md': '', 'notes.md': 'New plan' });
});

test('rolling changes one example line and makes a distinct snapshot every time', () => {
  const book = notebook();
  for (const file of ['notes.md', 'gear.md']) {
    const initial = book.log[0].tree[file].split('\n');
    let face = 5;
    for (let i = 0; i < 12; i++) {
      const [previous] = book.log;
      const roll = book.roll(file);
      assert.equal(roll.head, book.log[0]);
      assert.equal(previous, book.log[1]);
      assert.ok(roll.face >= 1 && roll.face <= 6 && roll.face !== face);
      assert.deepEqual(roll.head.tree[file].split('\n').slice(0, -1), initial.slice(0, -1));
      face = roll.face;
    }
  }
});

test('rolling after typing keeps the entire draft, even if it ends in a list item', () => {
  const book = notebook();
  const first = book.log[0].tree['gear.md'];
  book.save('gear.md', 'Rewriting...');
  for (const text of [first, '# Răsărit\n- Compass', '  my note  \n', '']) {
    book.save('gear.md', text);
    for (let i = 0; i < 2; i++) {
      const { head } = book.roll('gear.md');
      const prefix = text && !text.endsWith('\n') ? text + '\n' : text;
      assert.ok(head.tree['gear.md'].startsWith(prefix + '- '));
      assert.ok(!head.tree['gear.md'].slice(prefix.length).includes('\n'));
    }
  }
});

test('autosave waits for a second of inactivity and groups consecutive edits', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const book = notebook();
  const saved = [];
  const saver = autosave(book, entry => saved.push(entry));
  saver.edit('notes.md', 'a');
  t.mock.timers.tick(850);
  saver.edit('notes.md', 'ab');
  t.mock.timers.tick(999);
  assert.equal(saver.dirty, true);
  assert.equal(saved.length, 0);
  t.mock.timers.tick(1);
  assert.deepEqual(saved, [book.log[0]]);
  assert.equal(saved[0].tree['notes.md'], 'ab');
  assert.equal(saver.dirty, false);
});

test('manual save and navigation flush once, reset and undo cancel pending work', t => {
  t.mock.timers.enable({ apis: ['setTimeout'] });
  const book = notebook();
  const saved = [];
  const saver = autosave(book, entry => saved.push(entry));
  saver.edit('notes.md', 'new');
  saver.pause();
  t.mock.timers.tick(1200);
  assert.equal(saved.length, 0);
  saver.resume();
  saver.flush();
  saver.flush();
  saver.edit('gear.md', '');
  saver.cancel();
  saver.edit('notes.md', 'undo me');
  saver.edit('notes.md', 'new');
  t.mock.timers.tick(2000);
  assert.equal(saved.length, 1);
  assert.equal(saved[0].tree['notes.md'], 'new');
  assert.equal(saver.dirty, false);
});
