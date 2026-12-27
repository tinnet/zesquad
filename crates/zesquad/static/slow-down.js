// htmx doesn't swap error responses, so a change that failed would look like nothing happened.
// Say so instead. Only for changes: a poll that fails is simply tried again.
(() => {
  const why = (status) => {
    if (status === 0) return "Couldn't reach zesquad. Check your connection, then try again.";
    if (status === 404) return "That's gone: someone else may have removed it. Reload the page to see how it is now.";
    if (status === 429) return "That was a lot in a short time. Wait a minute, then try again.";
    return "That didn't work. Try again in a moment.";
  };
  const say = (event) => {
    if (event.detail.requestConfig.verb !== "get") alert(why(event.detail.xhr.status));
  };
  document.addEventListener("htmx:responseError", say);
  // No answer at all. Safari also gives up on a change this way when the page is left, just
  // after beforeunload; that's nothing to report.
  let leaving = -Infinity;
  addEventListener("beforeunload", () => (leaving = performance.now()));
  document.addEventListener("htmx:sendError", (event) => {
    if (performance.now() - leaving > 1000) say(event);
  });
})();
