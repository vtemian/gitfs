const examples = {
  'notes.md': ['Watch for deer', 'Stop at the falls', 'Pack a picnic', 'Photograph the mist', 'Take the ridge trail', 'Swim in the lake'],
  'gear.md': ['Folding map', 'Binoculars', 'Trail mix', 'Camera', 'Water bottle', 'Spare socks'],
};

// Each snapshot captures the saved Markdown of both files.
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
      return log.find(entry => entry.tree[file] !== log[0].tree[file]);
    },
    restore(file, snapshot) {
      return this.save(file, snapshot.tree[file]);
    },
    roll(file) {
      const current = log[0].tree[file];
      const choices = examples[file].filter(item => !current.endsWith('- ' + item));
      const item = choices[Math.floor(Math.random() * choices.length)];
      // Only replace the last line of a known example. Keep every manual edit.
      let base = current;
      if (generated.has(file)) base = current.slice(0, current.lastIndexOf('\n') + 1);
      if (base && !base.endsWith('\n')) base += '\n';
      const head = this.save(file, base + '- ' + item);
      generated.add(file);
      return { head, face: examples[file].indexOf(item) + 1 };
    },
    save(file, text) {
      if (text === log[0].tree[file]) return;
      generated.delete(file);
      const id = Array.from(crypto.getRandomValues(new Uint8Array(5)), b => b.toString(16).padStart(2, '0')).join('');
      const entry = { id, time: new Date(), tree: { ...log[0].tree, [file]: text } };
      log.unshift(entry);
      return entry;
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
      if (text === book.log[0].tree[file]) return;
      pending = { file, text };
      resume();
    },
    pause: () => clearTimeout(timer),
    resume,
    flush,
    cancel,
  };
}
