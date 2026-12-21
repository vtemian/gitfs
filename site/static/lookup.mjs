const panel = document.querySelector('.lookup');
const field = panel.querySelector('input');
const output = panel.querySelector('output');
const notes = Array.from(panel.querySelectorAll('dd'), body => ({
  body, name: body.previousElementSibling, text: body.textContent,
}));

function search() {
  const phrase = field.value;
  const tooLong = new TextEncoder().encode(phrase).length > 237;
  const matches = [];
  for (const { body, name, text } of notes) {
    body.textContent = text;
    const start = phrase && !tooLong ? text.indexOf(phrase) : -1;
    name.classList.toggle('found', start >= 0);
    if (start < 0) continue;
    const mark = document.createElement('mark');
    mark.textContent = phrase;
    body.replaceChildren(text.slice(0, start), mark, text.slice(start + phrase.length));
    matches.push(name.textContent);
  }
  if (tooLong) output.textContent = 'Use at most 237 UTF-8 bytes.';
  else if (!phrase) output.textContent = 'Enter a phrase to search.';
  else output.textContent = matches.length ? matches.join(', ') : 'No matching files';
}

field.addEventListener('input', search);
for (const button of panel.querySelectorAll('button')) {
  button.addEventListener('click', () => {
    field.value = button.textContent;
    search();
  });
}
search();
panel.firstElementChild.hidden = false;
