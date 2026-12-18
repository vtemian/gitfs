import assert from 'node:assert/strict';
import test from 'node:test';
import { notebook } from './static/notebook.mjs';

test('checking a task creates a snapshot without changing earlier versions', () => {
  const book = notebook();
  const before = structuredClone(book.log);
  book.toggle('notes.md', 1);
  book.toggle('notes.md', 1);
  assert.deepEqual(book.log.slice(2), before);
  assert.deepEqual(book.log[0].tree, before[0].tree);
  assert.equal(book.previous('notes.md').tree['notes.md'][1].done, true);
  assert.match(book.log[0].id, /^[0-9a-f]{10}$/);
});

test('history skips commits to the other file and preserves both lists', () => {
  const book = notebook();
  const original = book.log[0].tree;
  assert.equal(book.add('gear.md', '  Compass  '), true);
  book.toggle('notes.md', 0);
  assert.equal(book.log[0].tree['gear.md'].at(-1).text, 'Compass');
  assert.deepEqual(book.previous('gear.md').tree, original);
  assert.deepEqual(book.previous('notes.md').tree['notes.md'], original['notes.md']);
});

test('empty tasks create no commit and resetting starts a fresh demo', () => {
  const book = notebook();
  const initial = structuredClone(book.log[0].tree);
  const count = book.log.length;
  assert.equal(book.add('gear.md', '   '), false);
  assert.equal(book.log.length, count);
  book.toggle('gear.md', 0);
  assert.deepEqual(notebook().log[0].tree, initial);
});
