import assert from 'node:assert/strict';
import test from 'node:test';
import { notebook } from './static/notebook.mjs';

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
