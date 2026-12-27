// Back after a search: htmx puts the earlier page back from its HTML, which doesn't have what
// was typed, so its results stood under an empty box. The page's address has it: write it into
// the HTML before it's kept.
document.addEventListener("htmx:beforeHistorySave", (event) => {
  const box = document.querySelector('form[role="search"] input[name="q"]');
  box?.setAttribute("value", new URL(event.detail.path, location.href).searchParams.get("q") ?? "");
});
