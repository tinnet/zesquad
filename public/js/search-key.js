// The auction pages' search box from the keyboard: "/" jumps to it from anywhere on the page
// that isn't taking text, and Escape in it empties it, which brings the overview or the item
// back (htmx searches as it changes). Without script the box is still a plain form.
(() => {
  const box = () => document.querySelector('form[role="search"] input[name="q"]');
  const typing = (el) =>
    el instanceof HTMLElement &&
    (el.isContentEditable || el.matches("input, textarea, select"));
  document.addEventListener("keydown", (event) => {
    if (event.defaultPrevented || event.ctrlKey || event.metaKey || event.altKey) return;
    const input = box();
    if (!input) return;
    if (event.key === "/" && !typing(event.target)) {
      event.preventDefault();
      input.focus();
      input.select();
    } else if (event.key === "Escape" && event.target === input && input.value !== "") {
      event.preventDefault();
      input.value = "";
      input.dispatchEvent(new Event("input", { bubbles: true }));
    }
  });
})();
