// A character's looks, bigger: a click opens one in a dialog, and the arrow keys or buttons
// step through the others. Without script each look is a link to its picture, which still
// works the same way with a modifier key (new tab).
(() => {
  if (typeof HTMLDialogElement !== "function") return;
  const icon = (path) =>
    `<svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="${path}"/></svg>`;
  const dialog = document.createElement("dialog");
  dialog.className = "lightbox";
  dialog.innerHTML = `
    <button type="button" class="close" aria-label="Close">${icon("M6 6l12 12M18 6L6 18")}</button>
    <figure><img alt=""><figcaption></figcaption></figure>
    <div class="steps">
      <button type="button" class="newer" aria-label="Newer look">${icon("M15 6l-6 6 6 6")}</button>
      <span class="count" aria-live="polite"></span>
      <button type="button" class="older" aria-label="Older look">${icon("M9 6l6 6-6 6")}</button>
    </div>`;
  const img = dialog.querySelector("img");
  const caption = dialog.querySelector("figcaption");
  const count = dialog.querySelector(".count");
  const newer = dialog.querySelector(".newer");
  const older = dialog.querySelector(".older");
  let index = 0;

  // Read fresh each time, so it holds if the strip is ever swapped in by htmx.
  const looks = () => [...document.querySelectorAll("a[data-look]")];

  const show = (i) => {
    const all = looks();
    if (!all.length) return;
    index = Math.max(0, Math.min(i, all.length - 1));
    const link = all[index];
    const thumb = link.querySelector("img");
    img.src = link.href;
    img.alt = thumb ? thumb.alt : "";
    caption.textContent = link.dataset.caption || "";
    count.textContent = `${index + 1} of ${all.length}`;
    // The strip runs newest first, so "newer" goes back towards its start.
    newer.disabled = index === 0;
    older.disabled = index === all.length - 1;
    if (!dialog.open) dialog.showModal();
  };

  document.addEventListener("click", (event) => {
    const link = event.target.closest("a[data-look]");
    if (!link || event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
    event.preventDefault();
    if (!dialog.isConnected) document.body.append(dialog);
    show(looks().indexOf(link));
  });
  newer.addEventListener("click", () => show(index - 1));
  older.addEventListener("click", () => show(index + 1));
  dialog.querySelector(".close").addEventListener("click", () => dialog.close());
  // A click on the backdrop, outside the box, closes it; Escape does by itself.
  dialog.addEventListener("click", (event) => {
    if (event.target === dialog) dialog.close();
  });
  dialog.addEventListener("keydown", (event) => {
    if (event.key === "ArrowLeft") show(index - 1);
    else if (event.key === "ArrowRight") show(index + 1);
  });
})();
