# Leyra in Rust

A 1:1 port of the Bun/TypeScript app (apps/backend, packages/shared, packages/db, apps/frontend).

| Crate | Replaces | What it is |
|---|---|---|
| `leyra-shared` | packages/shared | blocks, Yjs documents (yrs), markdown, templates, sync protocol, database model, automations, plugin manifest |
| `leyra-server` | apps/backend + packages/db | REST API `/api/v1`, sync WebSocket `/sync`, SQLite + FTS5 search (or Postgres + Meilisearch), disk/memory/S3 storage, SMTP, wasm plugins |
| `leyra-app` | apps/frontend | GPUI desktop app; runs the server in-process (local) or talks to a remote server |

## Run

    cargo run --release -p leyra-app                       # desktop app (asks: this computer or a server URL)
    cargo run --release -p leyra-app -- --local            # local only, data in %APPDATA%\Leyra
    cargo run --release -p leyra-app -- --server https://leyra.example.com
    cargo run --release -p leyra-server                    # standalone server (same env vars as the Bun backend)

The standalone server reads the Bun backend's environment variables (`API_PORT`, `SYNC_PORT`,
`JWT_SECRET`, `SMTP_*`, `STORAGE_DRIVER`, `MINIO_*`, `LEYRA_WEB_DIR`, ...). Data goes to
`LEYRA_DATA_DIR` (default `leyra-data/`: `leyra.db` + `files/`). Set a real `JWT_SECRET` in production.

Database and search: by default SQLite and its FTS5 search (with Meilisearch's default typo tolerance),
so nothing else has to run. To run on the Bun deployment's services instead, build with
`--features bun-services` and set `DRIZZLE_DATABASE_URL` (or `POSTGRES_URL`) and `MEILI_HOST` /
`MEILI_MASTER_KEY`, as for the Bun backend: the server applies packages/db's migrations the way
`runMigrations` does (same tracking table), so it also runs on a database the Bun server made. The
desktop app's own local server always uses SQLite.

Files go to disk by default; a `bun-services` build defaults to S3/MinIO like the Bun server
(`STORAGE_DRIVER` chooses either way). Plugins
(the same .wasm modules) run like Bun's `runInSandbox`: each run on a new thread of its own (the
Worker) that ends with the run, the same memory cap, and stopped at the time budget; the module
itself runs in wasmi, a WebAssembly interpreter, where Bun used JavaScriptCore's.

The one intended difference from the Bun web app: the desktop app starts on a screen that chooses
between this computer (its own embedded server on SQLite, fully offline) and a remote server.
Desktop: no native title bar. HTML paste/copy goes through the system clipboard (CF_HTML on Windows, the X11
`text/html` target, the pasteboard's `public.html` on macOS). Video embeds play inline in a web view
created on play (WebView2, WebKitGTK, WKWebView). On Linux the app runs on X11; under Wayland it uses XWayland unless `LEYRA_WAYLAND=1` (videos then open in the
browser).

## Test

    cargo test --workspace
    bun crates/leyra-server/parity/run.ts                  # the Bun backend's test suite against the Rust server
    # ... on Postgres + Meilisearch (infra/docker-compose.yml's services running):
    LEYRA_PARITY_FEATURES=bun-services DRIZZLE_DATABASE_URL=postgres://postgres:postgres@localhost:5432/leyra \
      MEILI_HOST=http://localhost:7700 bun crates/leyra-server/parity/run.ts
    pwsh crates/leyra-app/shot.ps1 -Exe target/release/leyra.exe -OutDir <dir> [-MeasureSeconds 30]   # app self-test + screenshots
    pwsh crates/leyra-app/linux/run.ps1 -OutDir <dir> [-Release]   # the same on Linux, in Docker (Xvfb, software rendering)

`LEYRA_SELFTEST_EMBED=play` (the offline test video) or `=real` (the provider) leaves a video
playing at the end of the self-test; `=skip` plays none. `LEYRA_LOG=<level>` logs to stderr.

See `PORTING.md` for the conventions used in the port.
