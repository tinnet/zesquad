// htmx swaps in a whole part of the page after a change, and the keyboard would start again at
// the top of the page. This puts it back on the same field, link or button. Where that's gone
// (a removed tag's ×), it goes to the Details of its row, or of the row now in its place, not
// to the next ×: holding Enter would remove one tag after the other.
(() => {
  const PARTS = "#roster, #roster-list, #tag-colours";
  const places = new WeakMap(); // request: where the keyboard was when it was sent

  const rows = (part) => [...part.querySelectorAll("li[id]")];
  const stops = (within) =>
    [...within.querySelectorAll("a, button, summary, input:not([type=hidden])")].filter((el) => el.checkVisibility());
  const says = (el) =>
    [el.tagName, el.name, el.getAttribute("href"), el.getAttribute("aria-label"), el.textContent].join("|");

  const placeIn = (part) => {
    const el = document.activeElement;
    if (!part.contains(el)) return null;
    const row = el.closest("li[id]");
    return {
      el,
      says: says(el),
      row: row && { id: row.id, index: rows(part).indexOf(row) },
      caret: el.selectionStart == null ? null : [el.selectionStart, el.selectionEnd],
    };
  };

  const find = (part, { says: said, row: was }) => {
    const all = rows(part);
    const own = was && document.getElementById(was.id);
    const row = was && (own ?? all[Math.min(was.index, all.length - 1)]);
    const here = stops(row ?? part);
    const same = was && !own ? null : here.find((el) => says(el) === said);
    return same ?? row?.querySelector("summary") ?? here.at(row ? -1 : 0);
  };

  document.addEventListener("htmx:beforeRequest", ({ detail }) => {
    if (detail.target.matches(PARTS)) places.set(detail.xhr, placeIn(detail.target));
  });

  let place = null;
  document.addEventListener("htmx:beforeSwap", ({ detail }) => {
    if (!detail.shouldSwap || !detail.target.matches(PARTS)) return;
    // The button that sent a form is off by now, which drops the keyboard: then where it was.
    const lost = document.activeElement === document.body;
    place = lost ? places.get(detail.xhr) : placeIn(detail.target);
  });
  document.addEventListener("htmx:afterSwap", ({ detail }) => {
    const part = place && document.getElementById(detail.target.id);
    const el = part && find(part, place);
    el?.focus({ preventScroll: true });
    if (el?.matches("input") && place.caret) el.setSelectionRange(...place.caret);
    place = null;
  });
  // Nothing swapped in, as the change failed: the button is still there, and on again.
  document.addEventListener("htmx:afterRequest", ({ detail }) => {
    const el = places.get(detail.xhr)?.el;
    if (el?.isConnected && document.activeElement === document.body) el.focus({ preventScroll: true });
  });
})();
