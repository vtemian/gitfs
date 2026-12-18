// Paths are relative to current/. A string is a file, null is a directory.
export function entry(tree, path) {
  return Object.hasOwn(tree, path) ? tree[path] : undefined;
}

export function children(tree, parent = '') {
  const prefix = parent ? parent + '/' : '';
  return Object.keys(tree).filter(path => path.startsWith(prefix) && !path.includes('/', prefix.length));
}

// Use the same row order and expansion state for both views of a tree.
export function treeRows(tree, expanded, parent = '', depth = 0) {
  const rows = [];
  for (const path of children(tree, parent)) {
    const folder = entry(tree, path) === null;
    const open = folder && expanded.has(path);
    const name = path.split('/').at(-1) + (folder ? '/' : '');
    rows.push({ path, name, depth, folder, open });
    if (open) rows.push(...treeRows(tree, expanded, path, depth + 1));
  }
  return rows;
}

export function parentOf(path) {
  return path.slice(0, Math.max(0, path.lastIndexOf('/')));
}

export function within(path, root) {
  return path === root || path.startsWith(root + '/');
}

export function remap(path, from, to) {
  return within(path, from) ? to + path.slice(from.length) : path;
}

function checkDestination(tree, path) {
  if (path.split('/').some(part => !part.trim() || part === '.' || part === '..' || /[\\\x00-\x1f]/.test(part))) {
    throw new Error('Choose a valid name.');
  }
  const parent = parentOf(path);
  if (parent && entry(tree, parent) !== null) throw new Error('Choose an existing folder.');
  if (Object.hasOwn(tree, path)) throw new Error('This name is already in use.');
}

// Keep missing paths distinct from empty files and empty directory listings.
export function readPath(tree, path) {
  const value = path === '' ? null : entry(tree, path);
  if (value !== null) return value;
  return children(tree, path).map(child => child.split('/').at(-1) + (tree[child] === null ? '/' : '')).join('\n');
}

export function notebook() {
  const first = {
    'next.md': '# Checkout bug\n\nFind out why payments fail.',
    'prefs.md': 'Use bullet points.',
    'project': null,
    'project/tests.md': 'Run the checkout suite with `npm test -- checkout`.',
  };
  const second = { ...first, 'prefs.md': first['prefs.md'] + ' Include the failing test.' };
  const latest = { ...second, 'next.md': `# Checkout bug

Expired cards trigger a 500.

- [ ] Write a failing test
- [ ] Return 402 instead` };
  const ago = minutes => new Date(Date.now() - minutes * 60000);
  const log = [
    { id: '9c2f78b731', time: ago(12), tree: latest },
    { id: 'a6e2fc7db1', time: ago(42), tree: second },
    { id: 'b6758e0c38', time: ago(95), tree: first },
  ];

  function commit(tree, move) {
    const id = Array.from(crypto.getRandomValues(new Uint8Array(5)), b => b.toString(16).padStart(2, '0')).join('');
    const snapshot = { id, time: new Date(), tree };
    if (move) snapshot.move = move;
    log.unshift(snapshot);
    return snapshot;
  }

  return {
    log,
    // Keep version numbers stable when a new entry goes to the front of the log.
    positionOf(snapshot) {
      const index = log.indexOf(snapshot);
      return index < 0 ? undefined : log.length - index;
    },
    version(position) {
      if (Number.isInteger(position) && position > 0) return log.at(-position);
    },
    previous(file, position) {
      // Enter at the last change for this file, then step through the entire tree.
      if (position !== undefined) return this.version(position - 1) ?? log[0];
      return log.find(snapshot => entry(snapshot.tree, file) !== entry(log[0].tree, file)) ?? log[1];
    },
    create(path, folder = false) {
      const { tree } = log[0];
      checkDestination(tree, path);
      return commit({ ...tree, [path]: folder ? null : '' });
    },
    move(from, to) {
      const { tree } = log[0];
      if (!Object.hasOwn(tree, from)) throw new Error('Choose an existing file or folder.');
      if (from === to) return;
      if (within(to, from)) throw new Error('A folder cannot contain itself.');
      checkDestination(tree, to);
      const moved = Object.entries(tree).map(([path, value]) => [remap(path, from, to), value]);
      return commit(Object.fromEntries(moved), { from, to });
    },
    pathAt(snapshot, path) {
      // Walk back through renames only while this item exists.
      for (const version of log) {
        if (version === snapshot || !Object.hasOwn(version.tree, path)) break;
        const move = version.move;
        if (move) path = remap(path, move.to, move.from);
      }
      return path;
    },
    pathsAt(snapshot) {
      const pairs = [{ original: '', current: '' }];
      const added = new Set(Object.keys(log[0].tree));
      const index = log.indexOf(snapshot);
      for (const original of Object.keys(snapshot.tree)) {
        let current = original;
        // Follow each rename forward. Once deleted, a reused name is a new item.
        for (let i = index - 1; i >= 0; i--) {
          const { tree, move } = log[i];
          if (move) current = remap(current, move.from, move.to);
          if (!Object.hasOwn(tree, current)) {
            current = undefined;
            break;
          }
        }
        pairs.push({ original, current });
        added.delete(current);
      }
      for (const current of added) pairs.push({ original: undefined, current });
      return pairs;
    },
    remove(path) {
      const tree = { ...log[0].tree };
      if (!Object.hasOwn(tree, path)) throw new Error('Choose an existing file or folder.');
      for (const key of Object.keys(tree)) {
        if (!within(key, path)) continue;
        delete tree[key];
      }
      return commit(tree);
    },
    save(file, text) {
      const current = entry(log[0].tree, file);
      if (typeof current !== 'string' || typeof text !== 'string') throw new Error('Choose a text file.');
      if (text === current) return;
      return commit({ ...log[0].tree, [file]: text });
    },
  };
}

// Keep a single pending edit. Navigation flushes it before switching files.
export function autosave(book, onSaved) {
  let pending, timer;
  function cancel() {
    clearTimeout(timer);
    pending = undefined;
  }
  function flush() {
    if (!pending) return;
    const { file, text } = pending;
    cancel();
    const entry = book.save(file, text);
    if (entry) onSaved(entry);
  }
  function resume() {
    clearTimeout(timer);
    if (pending) timer = setTimeout(flush, 1000);
  }
  return {
    get dirty() { return !!pending; },
    // A fresh session reads only committed files, with the selected note first.
    checkout(selected) {
      flush();
      const { id, tree } = book.log[0];
      const files = Object.entries(tree).filter(([, text]) => text !== null);
      const index = files.findIndex(([path]) => path === selected);
      if (index > 0) files.unshift(...files.splice(index, 1));
      return { id, files };
    },
    edit(file, text) {
      cancel();
      if (text === entry(book.log[0].tree, file)) return;
      pending = { file, text };
      resume();
    },
    pause: () => clearTimeout(timer),
    resume,
    flush,
    cancel,
  };
}
