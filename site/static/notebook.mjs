const examples = {
  'notes.md': ['Watch for deer', 'Stop at the falls', 'Pack a picnic', 'Photograph the mist', 'Take the ridge trail', 'Swim in the lake'],
  'gear.md': ['Folding map', 'Binoculars', 'Trail mix', 'Camera', 'Water bottle', 'Spare socks'],
};

// Paths are relative to current/. A string is a file, null is a directory.
export function entry(tree, path) {
  return Object.hasOwn(tree, path) ? tree[path] : undefined;
}

export function children(tree, parent = '') {
  const prefix = parent ? parent + '/' : '';
  return Object.keys(tree).filter(path => path.startsWith(prefix) && !path.includes('/', prefix.length));
}

export function parentOf(path) {
  return path.slice(0, Math.max(0, path.lastIndexOf('/')));
}

// Keep missing paths distinct from empty files and empty directory listings.
export function readPath(tree, path) {
  const value = path === '' ? null : entry(tree, path);
  if (value !== null) return value;
  return children(tree, path).map(child => child.split('/').at(-1) + (tree[child] === null ? '/' : '')).join('\n');
}

export function notebook() {
  const first = {
    'notes.md': '# Sunrise hike\n\nMeet at **6:00 AM** by the lake.',
    'gear.md': '# Packing list\n\n- Headlamp\n- Rain jacket',
  };
  const second = { ...first, 'gear.md': first['gear.md'] + '\n- Water bottle' };
  const latest = { ...second, 'notes.md': `# Sunrise hike

Meet at **5:30 AM** by the lake.

- Bring coffee
- Take the ridge trail` };
  const generated = new Set(Object.keys(latest));
  const ago = minutes => new Date(Date.now() - minutes * 60000);
  const log = [
    { id: '9c2f78b731', time: ago(12), tree: latest },
    { id: 'a6e2fc7db1', time: ago(42), tree: second },
    { id: 'b6758e0c38', time: ago(95), tree: first },
  ];

  function commit(tree) {
    const id = Array.from(crypto.getRandomValues(new Uint8Array(5)), b => b.toString(16).padStart(2, '0')).join('');
    const snapshot = { id, time: new Date(), tree };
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
    previous(file) {
      return log.find(snapshot => entry(snapshot.tree, file) !== entry(log[0].tree, file)) ?? log[1];
    },
    create(path, folder = false) {
      const { tree } = log[0];
      if (path.split('/').some(part => !part.trim() || part === '.' || part === '..' || /[\\\x00-\x1f]/.test(part))) {
        throw new Error('Choose a valid name.');
      }
      const parent = parentOf(path);
      if (parent && entry(tree, parent) !== null) throw new Error('Choose an existing folder.');
      if (Object.hasOwn(tree, path)) throw new Error('This name is already in use.');
      return commit({ ...tree, [path]: folder ? null : '' });
    },
    remove(path) {
      const tree = { ...log[0].tree };
      if (!Object.hasOwn(tree, path)) throw new Error('Choose an existing file or folder.');
      for (const key of Object.keys(tree)) {
        if (key !== path && !key.startsWith(path + '/')) continue;
        delete tree[key];
        generated.delete(key);
      }
      return commit(tree);
    },
    roll(file) {
      const current = entry(log[0].tree, file);
      if (typeof current !== 'string') throw new Error('Choose a file.');
      const items = entry(examples, file) ?? examples['notes.md'];
      const choices = items.filter(item => !current.endsWith('- ' + item));
      const item = choices[Math.floor(Math.random() * choices.length)];
      // Only replace the last line of a known example. Keep every manual edit.
      let base = current;
      if (generated.has(file)) base = current.slice(0, current.lastIndexOf('\n') + 1);
      if (base && !base.endsWith('\n')) base += '\n';
      const head = this.save(file, base + '- ' + item);
      generated.add(file);
      return { head, face: items.indexOf(item) + 1 };
    },
    save(file, text) {
      const current = entry(log[0].tree, file);
      if (typeof current !== 'string' || typeof text !== 'string') throw new Error('Choose a text file.');
      if (text === current) return;
      generated.delete(file);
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
