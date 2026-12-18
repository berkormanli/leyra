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
no native title bar, HTML paste/copy on Windows only (plain text and Markdown elsewhere), video embeds play inline
in a WebView2 child view created on play (Windows; on other platforms they open in the browser).

## Test

    cargo test --workspace
    bun crates/leyra-server/parity/run.ts                  # the Bun backend's test suite against the Rust server
    pwsh crates/leyra-app/shot.ps1 -Exe target/release/leyra.exe -OutDir <dir> [-MeasureSeconds 30]   # app self-test + screenshots

See `PORTING.md` for the conventions used in the port.
