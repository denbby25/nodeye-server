# Nodeye Server Web Dashboard

Standalone web app served by `nodeye-server`. The hosted marketing site lives separately in `nodeye-ui`.

The interface uses the shadcn-admin components and theme from [satnaing/shadcn-admin](https://github.com/satnaing/shadcn-admin/tree/e16c87f213a5ba5e45964e9b67c792105ec74d26). Inter is bundled locally.

Run `npm ci && npm run build`. The server serves `web/dist` by default when launched from the server directory. To use Vite for local changes, start it with `npm run dev` and set the backend's `NODEYE_SERVER_ORIGIN` to `http://127.0.0.1:5174` for same-origin testing. Build settings are listed in `.env.example`.

Run `npm run lint`, `npm run format:check`, and `npm run test:layout` before delivering UI changes. The layout suite requires a local server and a valid test operator password in `NODEYE_LAYOUT_PASSWORD`.

Tables are always responsive. Use the shared `Table` component with an accessible `scrollLabel` and a readable minimum width. On small screens, the table scrolls horizontally inside its own panel instead of widening the page or collapsing its columns.
