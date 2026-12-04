// The header's theme switch, without the round trip: sets the cookie the server would and
// swaps the theme in place, so a squad page being watched isn't reloaded. Without script the
// switch is a form that posts to /theme and comes back.
(() => {
  const root = document.documentElement;
  document.addEventListener("submit", (event) => {
    const form = event.target;
    if (!form.matches(".theme-switch")) return;
    const theme = event.submitter?.value;
    if (!["auto", "light", "dark"].includes(theme)) return;
    event.preventDefault();
    const secure = location.protocol === "https:" ? "; Secure" : "";
    document.cookie =
      theme === "auto"
        ? `zesquad_theme=; Path=/; Max-Age=0; SameSite=Lax${secure}`
        : `zesquad_theme=${theme}; Path=/; Max-Age=31536000; SameSite=Lax${secure}`;
    if (theme === "auto") delete root.dataset.theme;
    else root.dataset.theme = theme;
    for (const button of form.querySelectorAll("button")) {
      const on = button.value === theme;
      button.classList.toggle("on", on);
      button.setAttribute("aria-pressed", String(on));
    }
    for (const meta of document.querySelectorAll('meta[name="theme-color"][data-for]')) {
      const scheme = meta.dataset.for;
      meta.media =
        theme === "auto" ? `(prefers-color-scheme: ${scheme})` : theme === scheme ? "all" : "not all";
    }
  });
})();
