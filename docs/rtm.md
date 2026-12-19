# Requirements Traceability Matrix

Requirement → Spec section → Implementation → Tests. Paths are under `crates/`: `server/…` = `crates/leyra-server/src/…`,
`app/…` = `crates/leyra-app/src/…`, `shared/…` = `crates/leyra-shared/src/…`, `parity/…` = `crates/leyra-server/parity/…`.
Unit tests sit in the named Rust files (`cargo test --workspace`); the server's HTTP suite (`parity/*.test.ts`, the Bun
version's backend tests run against the Rust server) runs with `bun crates/leyra-server/parity/run.ts`; the app self-test
(`app/selftest.rs`) drives the real screens against the embedded server on CI (macOS, Linux, Windows).

| Requirement | Spec | Implementation | Tests |
| --- | --- | --- | --- |
| Auth: password login, registration, JWT access tokens | §3 Authentication | `server/auth/{service,tokens,middleware}.rs`, `server/routes/auth.rs` | `parity/auth.test.ts`, `server/auth/tokens.rs` |
| Auth: rotating refresh tokens (httpOnly cookie or body, reuse detection), logout | §3, Phase 4 | `server/auth/service.rs#refresh`, `refresh_tokens` in `server/db.rs` | `parity/auth.test.ts` |
| Auth: magic links (MailHog via SMTP) | §3 | `server/auth/service.rs#request_magic_link`, `server/mail.rs` | `parity/auth.test.ts`, `server/mail.rs` |
| Auth: CSRF guard for cookie auth, rate limiting | Phase 4 | `server/auth/middleware.rs`, `server/auth/rate_limit.rs` | `parity/auth.test.ts` |
| Desktop: this computer (embedded server, SQLite) or a remote server | §1, §2 | `app/connection.rs`, `app/screens/connect.rs`, `server/lib.rs#start` | `app/api/contract.rs`, `app/selftest.rs` |
| App session handling (in-memory access token, refresh token in the session file, offline session) | §2 | `app/app.rs`, `app/api/client.rs`, `app/store.rs` | `app/api/contract.rs`, `app/selftest.rs` |
| Workspace provisioning (owner membership + default page) | §3 | `server/workspaces/workspaces.rs`, `server/routes/workspaces.rs` | `parity/workspaces.test.ts` |
| Membership management & RBAC (owner/admin/editor/commenter/viewer) | §3 Permissions | `server/workspaces/memberships.rs`, `server/permissions.rs`, `shared/roles.rs` | `parity/workspaces.test.ts`, `pages.test.ts`, `databases.test.ts`, `shared/roles.rs` |
| Row-level page/database checks + page sharing (grants inherit to subpages) | §3 Permissions | `server/permissions.rs`, `server/routes/pages.rs` | `parity/pages.test.ts` |
| Audit trail | Phase 4 | `server/audit.rs`, `audit_logs` in `server/db.rs`, `app/screens/settings.rs` | `parity/workspaces.test.ts`, `app/screens/settings.rs` |
| Page CRUD, hierarchy, trash/restore, optimistic versions | §3 / §2 | `server/workspaces/pages.rs`, `server/routes/pages.rs`, `app/screens/{page,workspace,trash}.rs` | `parity/pages.test.ts`, `server/workspaces/pages.rs`, `app/screens/workspace.rs`, `app/selftest.rs` |
| Blocks API (REST view of the CRDT), Markdown import/export | §3, §6 | `server/docs/store.rs`, `shared/{ydoc,markdown}.rs` | `parity/pages.test.ts`, `shared/ydoc.rs`, `shared/markdown.rs` |
| Page history (versions, restore) | §4 versions | `server/docs/store.rs#maybe_record_version/create_version/restore_version` | `parity/pages.test.ts` |
| Block model + props validation | §6 | `shared/blocks.rs` | `shared/blocks.rs` |
| Editor ops (insert, split, merge, move, toggle mark) | §6 | `app/editor/ops.rs` | `app/editor/ops.rs` |
| Editor UI: slash commands, keymap, toolbar, shortcuts, drag & drop, undo/redo | §2, §6 | `app/editor/mod.rs`, `app/editor/commands.rs`, `app/editor/ops.rs#detect_shortcut` | `app/editor/commands.rs`, `app/selftest.rs` |
| Inline marks rendering (markers hidden, 1:1 caret mapping) | §6 | `app/editor/inline.rs` | `app/editor/inline.rs`, `app/editor/html.rs` |
| Clipboard normalisation (HTML → blocks, HTML on copy) | §6 | `app/editor/{clipboard,html}.rs`, `app/os_clipboard.rs` | `app/editor/clipboard.rs`, `app/editor/html.rs`, `app/os_clipboard.rs`, `app/selftest.rs` |
| Non-text block rendering (divider, embed, video player, database view) | §6 | `app/editor/{mod,embed,player,database_view}.rs` | `app/editor/embed.rs`, `app/editor/player.rs`, `app/selftest.rs` |
| Sync server: auth, delta persistence, snapshots (N updates / T ms / idle), recovery, compaction | §5 | `server/sync/mod.rs`, `server/docs/store.rs`, `server/jobs.rs` | `parity/sync.test.ts`, `server/docs/store.rs` |
| Sync client transport (envelope, reconnect/backoff) + Yjs binding + undo | §5, §2 | `app/sync/{mod,transport,collab}.rs` | `app/sync/collab.rs`, `app/sync/transport.rs`, `app/selftest.rs` |
| Awareness: presence, block cursors, view selection with actor/time | §5, §2 | `server/sync/mod.rs#handle_awareness`, `app/screens/presence.rs`, `app/database/mod.rs` | `parity/sync.test.ts`, `app/screens/presence.rs`, `app/selftest.rs` |
| Change propagation (API → sync rooms) | §3 Event system | `server/events.rs` (EventBus + room notices), `server/state.rs#notify_room`, `server/sync/mod.rs#handle_notice` | `parity/sync.test.ts`, `app/selftest.rs` |
| Offline-first (offline document copies, cached API responses, offline session) | §2 | `app/store.rs`, `app/sync/collab.rs`, `app/app.rs` | `app/sync/collab.rs`, `app/selftest.rs`, `parity/sync.test.ts` (offline merge) |
| Database engine: typed properties, validation, entries CRUD, relations | §3 Database engine | `server/workspaces/databases.rs`, `shared/database.rs` | `parity/databases.test.ts`, `shared/database.rs` |
| Database views (table/board/gallery), filters/sorts/grouping, persisted configs, preferred view | §2, Phase 3/6 | `app/database/**`, `server/routes/databases.rs` | `app/database/model.rs`, `parity/databases.test.ts`, `app/selftest.rs` |
| Search indexing (debounced 2 s) + permission-filtered queries (FTS5 or Meilisearch) | §7 | `server/search/{mod,indexer,service,meili}.rs`, `app/screens/search.rs` | `parity/search.test.ts`, `server/search/service.rs`, `app/screens/search.rs`, `app/selftest.rs` |
| File storage: signed upload/download (disk or S3), metadata, cleanup | §8 | `server/files/{storage,service}.rs`, `server/routes/files.rs`, `server/jobs.rs` | `parity/files.test.ts`, `server/files/storage.rs`, `server/files/service.rs` |
| Templates (built-in + workspace) | Phase 6 | `shared/templates.rs`, `server/templates.rs`, `app/screens/templates.rs` | `parity/pages.test.ts`, `shared/templates.rs`, `app/selftest.rs` |
| Automations (triggers → conditions → actions, run log) | Phase 7 | `server/automations.rs`, `server/routes/automations.rs`, `shared/automations.rs`, `app/database/automations.rs` | `parity/automations.test.ts`, `shared/automations.rs`, `app/selftest.rs` |
| Schema, migrations (SQLite schema, Postgres migrations) | §4 | `server/db.rs`, `server/db/{conn,pg}.rs`, `crates/leyra-server/migrations/*.sql` | `server/db.rs`, `server/db/conn.rs`, `server/db/pg.rs` (Postgres) |
| Health checks, structured logs, CORS | §9 | `server/routes/health.rs`, `server/logger.rs`, `server/lib.rs` | `parity/app.test.ts` |
| Infrastructure (compose, Dockerfile, env template, CI) | §9 | `infra/*`, `.github/workflows/rust.yml` | CI jobs `services` and `docker` (`.github/workflows/rust.yml`) |
| Plugin API + safe sandbox (WebAssembly on wasmtime, ABI-only imports, per-run thread and time budget, memory cap, permission-gated actions) | Phase 8 | `shared/plugins.rs`, `server/plugins/{sandbox,service}.rs`, `server/routes/plugins.rs`, `app/screens/plugins.rs` | `parity/plugins.test.ts`, `server/plugins/sandbox.rs`, `shared/plugins.rs` |
