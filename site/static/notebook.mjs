// Each demo snapshot holds both files. Updates replace only the changed list.
export function notebook() {
  const list = (...items) => items.map(text => ({ text, done: false }));
  const notes = list('Check the forecast', 'Download the trail map', 'Set alarm for 5 AM');
  const gear = list('Headlamp', 'Rain jacket', 'Water bottle');
  const log = [];

  function commit(file, tasks, id, minutesAgo = 0) {
    const time = new Date(Date.now() - minutesAgo * 60000);
    id ??= Array.from(crypto.getRandomValues(new Uint8Array(5)), b => b.toString(16).padStart(2, '0')).join('');
    const tree = { ...(log[0]?.tree ?? { 'gear.md': gear }), [file]: tasks };
    log.unshift({ id, time, tree });
  }

  commit('notes.md', notes, 'b6758e0c38', 95);
  commit('gear.md', gear.map((task, i) => ({ ...task, done: i < 2 })), 'a6e2fc7db1', 42);
  commit('notes.md', notes.map((task, i) => ({ ...task, done: i === 0 })), '9c2f78b731', 12);

  return {
    log,
    previous(file) {
      return log.find(entry => entry.tree[file] !== log[0].tree[file]);
    },
    add(file, text) {
      if (!text.trim()) return false;
      commit(file, [...log[0].tree[file], { text: text.trim(), done: false }]);
      return true;
    },
    toggle(file, index) {
      commit(file, log[0].tree[file].map((task, i) => i === index ? { ...task, done: !task.done } : task));
    },
  };
}
