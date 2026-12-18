const toggle = document.querySelector('[aria-controls="docs-menu"]');
const menu = document.getElementById('docs-menu');
const expanded = () => toggle.getAttribute('aria-expanded') === 'true';
const expand = open => toggle.setAttribute('aria-expanded', String(open));

toggle.hidden = false;
toggle.addEventListener('click', () => expand(!expanded()));
document.addEventListener('click', event => {
  if (!toggle.contains(event.target) && (!menu.contains(event.target) || event.target.closest('a'))) {
    expand(false);
  }
});
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && expanded()) {
    expand(false);
    toggle.focus();
  }
});
