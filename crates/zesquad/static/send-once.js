// A second click on a plain form's button, while the answer to the first is on its way, would
// send the form again: "Create squad" clicked twice made two squads. The page is left once the
// answer is there; coming back to it, or ten seconds without one (the reader may have pressed
// Stop), lets the form be sent again. htmx looks after its own forms.
(() => {
  let sent = null;
  let timer;
  const forget = () => {
    clearTimeout(timer);
    sent = null;
  };
  document.addEventListener("submit", (event) => {
    if (event.defaultPrevented || event.target.method !== "post") return;
    if (event.target === sent) {
      event.preventDefault();
      return;
    }
    forget();
    sent = event.target;
    timer = setTimeout(forget, 10000);
  });
  addEventListener("pageshow", forget);
})();
