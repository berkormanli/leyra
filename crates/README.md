# Leyra in Rust

A 1:1 port of the Bun/TypeScript app (apps/backend, packages/shared, packages/db, apps/frontend).

| Crate | Replaces | What it is |
|---|---|---|
| `leyra-shared` | packages/shared | blocks, Yjs documents (yrs), markdown, templates, sync protocol, database model, automations, plugin manifest |
| `leyra-server` | apps/backend + packages/db | REST API `/api/v1`, sync WebSocket `/sync`, SQLite (+ FTS5 search), disk/memory/S3 storage, SMTP, wasm plugins |
| `leyra-app` | apps/frontend | GPUI desktop app; runs the server in-process (local) or talks to a remote server |

## Run

    cargo run --release -p leyra-app                       # desktop app (asks: this computer or a server URL)
    cargo run --release -p leyra-app -- --local            # local only, data in %APPDATA%\Leyra
    cargo run --release -p leyra-app -- --server https://leyra.example.com
    cargo run --release -p leyra-server                    # standalone server (same env vars as the Bun backend)

The standalone server reads the Bun backend's environment variables (`API_PORT`, `SYNC_PORT`,
`JWT_SECRET`, `SMTP_*`, `STORAGE_DRIVER`, `MINIO_*`, `LEYRA_WEB_DIR`, ...). Data goes to
`LEYRA_DATA_DIR` (default `leyra-data/`: `leyra.db` + `files/`). Set a real `JWT_SECRET` in production.

Differences from the Bun version: SQLite instead of Postgres, SQLite FTS5 instead of Meilisearch (no
typo tolerance), disk storage by default (S3/MinIO still supported), plugins run in wasmi. Desktop:
no native title bar. On Windows and Linux, HTML paste/copy goes through the system clipboard (CF_HTML;
the X11 `text/html` target). Video embeds play inline in a web view created on play (WebView2;
WebKitGTK). On macOS, paste and copy are plain text and Markdown, and videos open in the browser. On
Linux the app runs on X11; under Wayland it uses XWayland unless `LEYRA_WAYLAND=1` (videos then open in the
browser).

## Test

    cargo test --workspace
    bun crates/leyra-server/parity/run.ts                  # the Bun backend's test suite against the Rust server
    pwsh crates/leyra-app/shot.ps1 -Exe target/release/leyra.exe -OutDir <dir> [-MeasureSeconds 30]   # app self-test + screenshots
    pwsh crates/leyra-app/linux/run.ps1 -OutDir <dir> [-Release]   # the same on Linux, in Docker (Xvfb, software rendering)

`LEYRA_SELFTEST_EMBED=play` (the offline test video) or `=real` (the provider) leaves a video
playing at the end of the self-test; `=skip` plays none. `LEYRA_LOG=<level>` logs to stderr.

See `PORTING.md` for the conventions used in the port.
