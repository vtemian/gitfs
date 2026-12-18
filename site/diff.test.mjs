import assert from 'node:assert/strict';
import test from 'node:test';
import { lineDiff } from './static/diff.mjs';

const same = text => ({ type: 'same', text });
const remove = text => ({ type: 'remove', text });
const add = text => ({ type: 'add', text });

test('a replacement shows snapshot lines before current lines', () => {
  assert.deepEqual(lineDiff('# Hike\n5 AM\nLake\nCoffee', '# Hike\n6 AM\nRidge\nCoffee'), [
    same('# Hike'), remove('5 AM'), remove('Lake'), add('6 AM'), add('Ridge'), same('Coffee'),
  ]);
});

test('insertions and deletions keep later lines aligned', () => {
  assert.deepEqual(lineDiff('Map\nBoots\nTent\nLamp', 'Map\nWater\nBoots\nLamp'), [
    same('Map'), add('Water'), same('Boots'), remove('Tent'), same('Lamp'),
  ]);
});

test('repeated lines match the occurrence that preserves the surrounding text', () => {
  assert.deepEqual(lineDiff('Camp\nTrail\nCamp\nLake', 'Trail\nCamp\nLake\nSummit'), [
    remove('Camp'), same('Trail'), same('Camp'), same('Lake'), add('Summit'),
  ]);
});

test('unchanged Markdown retains Unicode, blank lines, indentation and trailing spaces', () => {
  const text = '# Răsărit 🏔️\n\n\t- Cafea  ';
  assert.deepEqual(lineDiff(text, text), [same('# Răsărit 🏔️'), same(''), same('\t- Cafea  ')]);
  assert.deepEqual(lineDiff('Cafea', 'Cafea  '), [remove('Cafea'), add('Cafea  ')]);
});

test('empty documents contribute no lines', () => {
  assert.deepEqual(lineDiff('', ''), []);
  assert.deepEqual(lineDiff('', 'A\nB'), [add('A'), add('B')]);
  assert.deepEqual(lineDiff('A\nB', ''), [remove('A'), remove('B')]);
});

test('large replacements keep the surrounding context and all changed lines', () => {
  const before = Array.from({ length: 1100 }, (_, i) => 'Old ' + i);
  const after = Array.from({ length: 1100 }, (_, i) => 'New ' + i);
  const document = lines => ['Title', ...lines, 'End'].join('\n');
  assert.deepEqual(lineDiff(document(before), document(after)), [
    same('Title'), ...before.map(remove), ...after.map(add), same('End'),
  ]);
});
