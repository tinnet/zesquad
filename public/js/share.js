// Copy buttons. `data-copy` copies the field with that id (the invite link in settings);
// `data-copy-text` copies the text it carries (a squad's or character's own link, which is
// the page's address). Without script the buttons stay hidden: the field can still be
// copied by hand, and the address bar has the page's link.
document.querySelectorAll("[data-copy], [data-copy-text]").forEach((button) => {
  const field = button.dataset.copy ? document.getElementById(button.dataset.copy) : null;
  const text = () => (field ? field.value : button.dataset.copyText);
  if ((button.dataset.copy && !field) || !navigator.clipboard) return;
  const label = button.textContent;
  button.hidden = false;
  button.addEventListener("click", async () => {
    try {
      await navigator.clipboard.writeText(text());
      button.textContent = "Copied";
    } catch {
      if (field) field.select();
      button.textContent = field ? "Press Ctrl+C" : "Copy it from the address bar";
    }
    setTimeout(() => (button.textContent = label), 2000);
  });
});
