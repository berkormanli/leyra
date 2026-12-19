# Leyra

Collaborative, offline-first workspace for **pages** (block editor with real-time CRDT sync) and
**databases** (typed properties with table / board / gallery views), written in Rust: a desktop app
in [GPUI](https://www.gpui.rs) and a server it can run in-process (fully offline, on SQLite) or reach
over the network. The web app lives in `pulsar-hub/products/leyra` and talks to the same server.

Architecture, decisions and file targets live in [`TECHNICAL_SOURCE_OF_TRUTH.md`](TECHNICAL_SOURCE_OF_TRUTH.md);
the HTTP/WebSocket reference is [`docs/api.md`](docs/api.md); requirement → code → test mapping is [`docs/rtm.md`](docs/rtm.md).

Leyra was first written in Bun/TypeScript; the Rust code is a 1:1 port of it, and the comments
saying "port of apps/…" or "packages/…" point into that version, kept at the git tag
[`bun-final`](../../tree/bun-final).

## Features

- **Block editor**: paragraphs, headings, lists, to-dos, quotes, code, dividers, embeds/file uploads and inline databases;
  slash menu, markdown shortcuts, inline marks (bold/italic/code/strike/links) with a floating toolbar, drag & drop,
  undo/redo, smart paste (HTML → blocks), Markdown export.
- **Real-time collaboration**: Yjs documents (yrs) synced over WebSocket, persisted as deltas + snapshots,
  presence (who's here / which block), offline editing that merges on reconnect.
- **Workspaces**: nested pages, trash & restore, page history with restore, templates (built-in + saved from pages),
  members with roles (owner/admin/editor/commenter/viewer), per-page sharing with guests, audit log.
- **Databases**: text, number, select, multi-select, relation, date, checkbox, URL, person and file properties;
  filters, sorts, grouping, saved views per database, per-user preferred view, live updates and view-switch awareness.
- **Automations**: when entries are created/updated and match conditions → set a property, create a page or email a member.
- **Plugins**: sandboxed WebAssembly plugins (no network/files/clock, memory + time limits, compiled by wasmtime) that react to entry events and act through permission-gated host actions.
- **Search**: full-text over pages and database entries, filtered by permissions (SQLite FTS5, or Meilisearch).
- **Files**: uploads/downloads on disk, or signed URLs to MinIO/S3, with orphan cleanup.
- **Auth**: email + password, magic links, short-lived JWT access tokens and rotating httpOnly refresh cookies with reuse detection.

## Crates

| Crate | What it is |
|---|---|
| `crates/leyra-shared` | blocks, Yjs documents (yrs), markdown, templates, sync protocol, database model, automations, plugin manifest |
| `crates/leyra-server` | REST API `/api/v1`, sync WebSocket `/sync`, SQLite + FTS5 (or Postgres + Meilisearch), disk/memory/S3 storage, SMTP, wasm plugins, the web app's static files |
| `crates/leyra-app` | GPUI desktop app; runs the server in-process (this computer) or talks to a remote server |

## Run

Requirements: Rust (stable). On Linux, the X11/Wayland and fontconfig development packages GPUI needs.

    cargo run --release -p leyra-app                       # desktop app (asks: this computer or a server URL)
    cargo run --release -p leyra-app -- --local            # this computer only, data in %APPDATA%\Leyra
    cargo run --release -p leyra-app -- --server https://leyra.example.com
    cargo run --release -p leyra-server                    # standalone server on http://localhost:3000

The desktop app starts on a screen that chooses between this computer (its own embedded server on
SQLite, fully offline) and a remote server. No native title bar. HTML paste/copy goes through the
system clipboard (CF_HTML on Windows, the X11 `text/html` target, the pasteboard's `public.html` on
macOS). Video embeds play inline in a web view created on play (WebView2, WebKitGTK, WKWebView). On
Linux the app runs on X11; under Wayland it uses XWayland unless `LEYRA_WAYLAND=1` (videos then open
in the browser).

### Server configuration

The server reads its settings from the environment; [`infra/.env.example`](infra/.env.example)
lists them (`API_PORT`, `JWT_SECRET`, `APP_URL`, `CORS_ORIGINS`, `SMTP_*`, `STORAGE_DRIVER`,
`MINIO_*`, `LEYRA_WEB_DIR`, ...). Data goes to `LEYRA_DATA_DIR` (default `leyra-data/`: `leyra.db` +
`files/`). Set a long random `JWT_SECRET` in production, and `DISABLE_SIGNUP=true` once the first
account exists.

By default the server keeps everything in SQLite with FTS5 search and files on disk, so nothing else
has to run. Built with `--features services` it runs on the deployment stack instead:
`DRIZZLE_DATABASE_URL` (or `POSTGRES_URL`) for Postgres, with the schema in
[`crates/leyra-server/migrations`](crates/leyra-server/migrations) applied at startup;
`MEILI_HOST` / `MEILI_MASTER_KEY` for Meilisearch; and S3/MinIO storage by default
(`STORAGE_DRIVER` chooses either way). The desktop app's own server always uses SQLite.

### Full stack with Docker

```bash
cp infra/.env.example infra/.env
docker compose -f infra/docker-compose.yml --env-file infra/.env up -d --build
```

This runs the server (built with `services`) on Postgres, Meilisearch, MinIO and MailHog. The image
builds the web app from `../pulsar-hub` and the server serves it at http://localhost:3000.
MailHog (magic-link emails) is at http://localhost:8025, the MinIO console at http://localhost:9001.
If a local Postgres already uses port 5432, set `POSTGRES_HOST_PORT=55432` in `infra/.env`.

Pushes to `main` publish the image as `ghcr.io/<owner>/leyra-server` (`.github/workflows/image.yml`).

## Test

    cargo test --workspace
    bun install --cwd crates/leyra-server/parity           # once
    bun crates/leyra-server/parity/run.ts                  # the server's HTTP test suite
    # ... on Postgres + Meilisearch (infra/docker-compose.yml's services running):
    LEYRA_PARITY_FEATURES=services DRIZZLE_DATABASE_URL=postgres://postgres:postgres@localhost:5432/leyra \
      MEILI_HOST=http://localhost:7700 bun crates/leyra-server/parity/run.ts
    pwsh crates/leyra-app/shot.ps1 -Exe target/release/leyra.exe -OutDir <dir> [-MeasureSeconds 30]   # app self-test + screenshots
    pwsh crates/leyra-app/linux/run.ps1 -OutDir <dir> [-Release]   # the same on Linux, in Docker (Xvfb, software rendering)

The HTTP suite (`crates/leyra-server/parity`) is the Bun version's backend test suite, run against
the Rust server over HTTP; it needs [Bun](https://bun.sh). `LEYRA_SELFTEST_EMBED=play` (the offline
test video) or `=real` (the provider) leaves a video playing at the end of the self-test; `=skip`
plays none. `LEYRA_LOG=<level>` logs to stderr. CI (`.github/workflows/rust.yml`) runs all of this
on macOS, Linux and Windows, and the server suites on Postgres, Meilisearch and MinIO.

## Repository layout

```
crates/leyra-shared   Shared domain model
crates/leyra-server   Server (src/), Postgres migrations (migrations/), HTTP test suite (parity/)
crates/leyra-app      Desktop app (src/), self-test scripts (shot.ps1, linux/, macos/)
infra                 Dockerfile, docker-compose, .env template
docs                  API reference, RTM, demos per milestone, manual verification
site                  Product website (bun site/_src/build.ts)
spike                 The phase-0 footprint spike that chose Rust + GPUI (RESULTS.md)
```

See [`crates/PORTING.md`](crates/PORTING.md) for the conventions used in the port.

## Pulsar Hub

The web UI lives in `pulsar-hub/products/leyra` (a React app, package `@pulsar/leyra`): a Hub
module that opens Leyra in a Pulsar Hub window, and a standalone static SPA that the server serves.

- `LEYRA_WEB_DIR=<path to products/leyra/dist>` makes the server serve the SPA itself: GET/HEAD
  outside `/api/`, `/health` and `/sync` get the file, or `index.html` for client routes (hashed
  `/assets/*` are cached for a year, `index.html` is `no-cache`). The Docker image does this.
- The API port also serves the sync WebSocket at `/sync` (`SYNC_PORT=0` turns off the separate sync
  listener, as in the image). So one upstream carries the SPA, the API and sync, which is what the
  Hub's gateway needs: `HUB_LEYRA_URL=http://leyra-server:3000`. The React app connects to `/sync` on
  its own origin (`/p/leyra/sync` inside the Hub) with the access token in the query.
- Hub sign-in: with `LEYRA_HUB_SSO_SECRET` set (the Hub's `HUB_SSO_SECRET`), `POST /api/v1/auth/hub`
  verifies the gateway's `X-Pulsar-Hub-Assertion` (`crates/leyra-server/src/auth/hubsso.rs`, a port
  of the Hub's `hubsso` package) and answers like `/api/v1/auth/login` (same cookies and token body).
  A new person gets an account without a password and joins `LEYRA_HUB_WORKSPACE_SLUG` (created when
  missing), or the only workspace; when there is none yet, a "Pulsar" workspace is created and they
  own it. With several workspaces and no slug configured nobody is added; invite them as usual.
  Existing members keep their role; new ones are admins when they are Hub admins, editors otherwise.
  Without the secret the route answers 404.
- Behind the gateway Leyra's cookies live under `/p/leyra` as `pp_leyra_leyra_access` /
  `pp_leyra_leyra_refresh`; nothing in the app reads them from `document.cookie` (CSRF is the
  `x-leyra-client` header). For plain-HTTP local testing keep `SECURE_COOKIES=false` (the default
  outside production).
