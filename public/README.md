# Vendored static files

Served from this folder, which ships next to the binary; nothing here is fetched at runtime.

| File | Source |
|------|--------|
| `js/htmx-2.0.11.min.js` | <https://unpkg.com/htmx.org@2.0.11/dist/htmx.min.js> (htmx 2.0.11, BSD-2-Clause) |
| `css/style.css`, the other scripts in `js/` | ours |

To update htmx, download the new version under its versioned name and change the `<script>`
in `resources/views/layouts/app.html`.
