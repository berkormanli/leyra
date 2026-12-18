# Porting the Bun app to Rust: conventions

Goal: a 1:1 functional copy. `apps/backend` + `packages/shared` + `packages/db` become
`crates/leyra-server` + `crates/leyra-shared`; `apps/frontend` (SvelteKit) becomes `crates/leyra-app` (GPUI).
Same routes, payloads, status codes, error messages, sync protocol and behaviour. Deliberate
substitutions only: Postgres → SQLite (rusqlite, `db.rs`), Meilisearch → SQLite FTS5, LISTEN/NOTIFY →
in-process broadcast, MinIO default → disk storage (s3 driver kept), Bun Workers → wasmi.

## Server patterns (read these files first)

- `http.rs`: `ApiError`/`ApiResult`, `bad_request`/`unauthorized`/`forbidden`/`not_found("page")` (→
  "page not found")/`conflict`, responses `ok(json)`, `created(json)`, `json_status(json, code)`, the
  `Body` extractor (lenient JSON; `require_string`, `optional_string`, `optional_uuid`, `optional_int`;
  same messages as the TS helpers), cookies, `slugify`.
- `db.rs`: `state.db.call(|c| ...)` and `state.db.tx(|tx| ...)` run a closure on the single SQLite
  connection. **Never nest them** (not re-entrant: deadlock), never hold one across `.await`, and
  never emit events inside one: collect, return, then emit. Service functions take `&Connection`
  (a `&Transaction` derefs to it). Helpers: `db::now()` (ISO with ms + Z, like `JSON.stringify(Date)`),
  `db::new_id()` (uuid v4), `db::from_now(s)`, `db::parse_time`, `json_col`/`to_json_text`,
  `optional(query_row(..))`, `placeholders(n)`. `SCHEMA` holds every table (jsonb → TEXT, bool →
  INTEGER, bytea → BLOB, timestamps → TEXT ISO). Change a table you own only if you must, keep the
  column names, and say so in your report.
- JSON is camelCase with the same keys drizzle returned for the row (see `PageRow::json` in
  `permissions.rs`). Timestamps are strings, as the TS JSON had them.
- `permissions.rs`: `require_workspace_role`, `require_page`, `require_database`, grants, `PageRow`,
  `DatabaseRow`. `audit.rs`: `audit::record(&state, AuditEntry::new("page.create", "page").workspace(..)
  .actor(..).resource(..).metadata(json!(..)).ip(auth.ip.clone()))` (takes the lock itself: call it
  outside `db.call`).
- `events.rs` + `state.rs`: `state.emit(DomainEvent::...)` runs listeners synchronously; a listener
  that needs the db or I/O must `tokio::spawn` its work. `state.notify_room(RoomNotice::changed(..))`
  is the old `notifyRoom`/`pg_notify`.
- `auth::Auth` extractor = `authed` (401/403 csrf). Route modules expose `pub fn router() ->
  Router<AppState>` with full paths (`/api/v1/...`, axum 0.8 `{param}` syntax); see
  `routes/workspaces.rs` for the handler shape (`routes::param(&params, "id")` = 400 "id must be a uuid").
- argon2/CPU-heavy work: `tokio::task::spawn_blocking`.
- Config: `config.rs`, same env var names as `apps/backend/src/config.ts`.

## Parity tests

`crates/leyra-server/parity/` holds the Bun backend tests (`apps/backend/tests/*.test.ts`) ported to
run against the Rust server over HTTP. Run:

    bun crates/leyra-server/parity/run.ts crates/leyra-server/parity/<name>.test.ts

(builds the server, starts it with `NODE_ENV=test`, `LEYRA_DB=:memory:`, `LEYRA_TEST_HOOKS=1`,
`STORAGE_DRIVER=memory`, `SEARCH_DEBOUNCE_MS=50` on a random port). Copy a test file over, keep every
assertion, and replace imports of server internals with HTTP: `helpers.ts` has `call`, `registerUser`,
`createWorkspace`, `addMember`, `outbox()`, `resetLimits()`, `eventually(fn)`. Where a test needs
internals, add a test-only endpoint under `/__test/<area>/...` in **your own** route module, only
mounted when `crate::routes::test_hooks::enabled()`, plus a helper in your test file. If an assertion
truly cannot hold (e.g. it checks a Postgres detail), change it minimally with a `// parity:` comment
saying why. Pure logic also gets Rust unit tests (`cargo test -p <crate>`).

## Environment

Windows 11, Git Bash. `export PATH="$HOME/.cargo/bin:$HOME/.bun/bin:$PATH"`. Python wants `C:/...`
paths, not `/c/...`. Don't push; commit on your branch. Keep footprint small: no heavy deps when a
few lines do (the point of the port is a small, fast binary).
