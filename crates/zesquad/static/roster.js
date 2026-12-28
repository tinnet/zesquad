// What may replace what on a squad page. While a character is being looked up, the list of
// characters asks for itself every 3 seconds (a poll). Adding, tagging and the like send a
// form, whose answer is the whole roster, the box for adding included.
//
//                       a poll's answer   a poll is due   a form is sent
//   nothing under way   -                 sent            sent
//   a poll under way    swapped in        -               sent; the poll's answer is dropped
//   a form under way    dropped           skipped         sent once the first is answered
//   Details open        dropped           skipped         sent
//
// A form's answer is always swapped in: it's what the reader asked for. Whatever comes in, the
// Armory filters stay as open as they were and what's typed for the next character stays in
// its box; after a poll the keyboard is still on the same link or button.
(() => {
  let form = null; // the request of the form under way
  const waiting = []; // forms sent meanwhile: { path, values }

  const isPoll = (detail) => detail.target.id === "roster-list";
  const busy = () => form || document.querySelector("#roster-list details.more[open]");
  const boxes = () => [...document.querySelectorAll("#roster .add input:not([type=hidden])")];
  // The same for a link or button before and after a swap: its row, what it is and says.
  const key = (el) =>
    [el.closest("[id]").id, el.tagName, el.getAttribute("href"), el.getAttribute("aria-label"), el.textContent].join("|");

  document.addEventListener("htmx:confirm", (event) => {
    const { elt, question, path } = event.detail;
    if (!form || !elt.matches("#roster form")) return;
    event.preventDefault();
    if (question && !confirm(question)) return;
    elt.classList.add("htmx-request"); // dims it
    waiting.push({ path, values: new FormData(elt) });
  });
  // The page is left before their turn came: sent all the same, with nobody to see the answer.
  let leaving = -Infinity;
  addEventListener("beforeunload", () => (leaving = performance.now()));
  addEventListener("pagehide", () => {
    for (const { path, values } of waiting.splice(0)) navigator.sendBeacon(path, new URLSearchParams(values));
  });

  document.addEventListener("htmx:beforeRequest", (event) => {
    const { xhr, target } = event.detail;
    if (isPoll(event.detail)) {
      if (busy()) event.preventDefault();
    } else if (target.id === "roster") {
      form = xhr;
      // After htmx's own handlers: the answer is in place, or the failure reported.
      xhr.addEventListener("loadend", () => {
        form = null;
        // Safari gives up on the form under way as the page is left, before pagehide.
        if (xhr.status === 0 && performance.now() - leaving < 1000) return;
        const next = waiting.shift();
        if (next) htmx.ajax("POST", next.path, { values: next.values, target: "#roster", swap: "outerHTML" });
      });
    }
  });

  let restore = null;
  document.addEventListener("htmx:beforeSwap", ({ detail }) => {
    const poll = isPoll(detail);
    if (!poll && detail.target.id !== "roster") return;
    if (poll && busy()) detail.shouldSwap = false;
    if (!detail.shouldSwap) return;

    const open = document.querySelector("#roster .more-filters")?.open;
    const at = poll && document.activeElement.closest("#roster-list") ? key(document.activeElement) : null;
    // Typed since the form was sent, or while another one was: not what it sent itself.
    const { path, parameters } = detail.requestConfig;
    const sent = path.endsWith("/characters") ? parameters : {};
    const typed = new Map(boxes().filter((i) => i.value !== (sent[i.name] ?? "")).map((i) => [i.name, i.value]));

    restore = () => {
      const filters = document.querySelector("#roster .more-filters");
      if (filters && open !== undefined) filters.open = open;
      if (!poll) {
        for (const input of boxes()) input.value = typed.get(input.name) ?? input.value;
        return;
      }
      document.querySelector("#roster .adding .notice")?.remove(); // "Looking them up": it has news
      if (at === null) return;
      const same = [...document.querySelectorAll("#roster-list :is(a, button, summary)")].find((el) => key(el) === at);
      same?.focus({ preventScroll: true });
    };
  });
  document.addEventListener("htmx:afterSwap", () => {
    restore?.();
    restore = null;
  });
})();
