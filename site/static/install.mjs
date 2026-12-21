// The same guide is readable as plain Markdown on GitHub and without JavaScript.
const install = document.getElementById('installation');
const methods = document.createElement('div');
methods.className = 'install-methods';
methods.setAttribute('role', 'group');
methods.setAttribute('aria-label', 'Installation method');
install.after(methods);

const panels = new Map();
let heading = methods.nextElementSibling;
while (heading?.matches('h3')) {
  const panel = document.createElement('div');
  panel.className = 'install-panel';
  panel.id = heading.id;
  const button = document.createElement('button');
  button.textContent = heading.textContent;
  button.setAttribute('aria-controls', panel.id);
  button.onclick = () => {
    show(panel.id);
    history.replaceState(history.state, '', '#' + panel.id);
  };
  methods.append(button);
  heading.replaceWith(panel);
  while (panel.nextElementSibling && !panel.nextElementSibling.matches('h2, h3')) {
    panel.append(panel.nextElementSibling);
  }
  panels.set(panel.id, { panel, button });
  heading = panel.nextElementSibling;
}

function show(id) {
  if (!panels.has(id)) return;
  for (const { panel, button } of panels.values()) {
    panel.hidden = panel.id !== id;
    button.setAttribute('aria-pressed', String(!panel.hidden));
  }
}

const selected = () => location.hash.slice(1);
const defaultMethod = navigator.platform.startsWith('Mac') ? 'macos' : 'ubuntu';
show(panels.has(selected()) ? selected() : defaultMethod);
window.addEventListener('hashchange', () => show(selected()));
