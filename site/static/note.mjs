const editor = document.querySelector('#note-text');
const save = document.querySelector('#note-save');
const copy = document.querySelector('#note-copy');
const reset = document.querySelector('#note-reset');
const status = document.querySelector('#note-status');
const original = save.href;

function update() {
  const changed = editor.value !== editor.defaultValue;
  if (save.href !== original) URL.revokeObjectURL(save.href);
  save.href = changed
    ? URL.createObjectURL(new Blob([editor.value], { type: 'text/markdown;charset=utf-8' }))
    : original;
  reset.disabled = !changed;
  status.textContent = changed ? 'Edited in this tab' : 'Edit the example above';
}

editor.readOnly = false;
copy.hidden = false;
reset.parentElement.hidden = false;
editor.addEventListener('input', update);
reset.addEventListener('click', () => {
  editor.value = editor.defaultValue;
  update();
  editor.focus();
});
copy.addEventListener('click', async () => {
  try {
    await navigator.clipboard.writeText(editor.value);
    status.textContent = 'Copied to clipboard';
  } catch {
    editor.select();
    status.textContent = 'Text selected. Use your device’s Copy command.';
  }
});
update();
