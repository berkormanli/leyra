# Technical Source of Truth

Canonical decisions and code/test locations. Every path below exists; the requirement → code → test map is `docs/rtm.md`
and the HTTP/WS reference is `docs/api.md`.

## 1. High-Level Architecture
- System overview: Workspace-based collaborative editor with Notion-like pages + lightweight database engine; offline-first with CRDT sync; search and file storage via external services.
- Tech stack: Frontend React + TypeScript (in the pulsar-hub repository, `products/leyra`; originally SvelteKit); Backend Bun + Elysia; Sync via Yjs + WebSocket; DB PostgreSQL via Drizzle; Search Meilisearch; Storage MinIO (S3-compatible); Mail via SMTP (MailHog in dev).
- Module breakdown: Editor core, DB engine (properties, views), Auth (email/password + magic link), Permissions (workspace/member/role + resource grants), Sync server, File storage, Search indexer, Audit trail, Templates, Automations, Plugins (WebAssembly sandbox).
- Shared code: `packages/shared` holds everything both sides must agree on — block model + validation (`blocks.ts`), Yjs document layout and helpers (`ydoc.ts`), Markdown import/export (`markdown.ts`), WS protocol + base64 (`protocol.ts`), database engine (types, value coercion, filter/sort/group: `database.ts`), roles (`roles.ts`), built-in templates (`templates.ts`), automation model (`automations.ts`) and the plugin manifest/ABI, static module inspection and an example-module encoder (`plugins.ts`).
- Interaction diagram (conceptual): Client UI ↔ Yjs doc (+ IndexedDB) ↔ Sync WS server ↔ Delta store ↔ Postgres snapshots ↔ Meilisearch indexer; REST API ↔ Postgres; API → sync via Postgres `NOTIFY leyra_rooms`; file uploads via signed URLs to MinIO.
- Data flow: Page edit → Yjs local update → WS → delta persisted (`page_updates`) + relayed → snapshot (every 50 updates, 30 s, or 3 s after edits pause) → `pages.snapshot` + `blocks` projection + version → `page.changed` event → indexer (2 s debounce) → Meilisearch.
- Deployment topology: api (Elysia REST, :3000, also serves the static web app via `LEYRA_WEB_DIR` and the sync socket at `/sync` with `SYNC_ON_API`), sync (Bun WS, :3001), migrate (one-shot), postgres, meilisearch, minio (+ bucket init), mailhog — `infra/docker-compose.yml`. API and sync can also run in one process for development (`apps/backend/src/main.ts`).
- Implementation targets: Frontend entry `pulsar-hub/products/leyra/src/main.tsx` (standalone SPA) and `pulsar-hub/products/leyra/src/module.tsx` (Hub module); API bootstrap `apps/backend/src/app.ts` (`createApp`, `createApiHandler`, `startApi`); Sync server `apps/backend/src/sync/ws.ts` (`createSyncServer`) with entry `apps/backend/src/sync/server.ts`. Tests: `apps/e2e/tests/app.e2e.ts`, `apps/backend/tests/app.test.ts`.

## 2. Frontend Specification
- Location: the web app lives in the pulsar-hub repository (`pulsar-hub/products/leyra`, React, package `@pulsar/leyra`), built into `apps/backend/web` by `bun run build-web-hub` and served by the API (`LEYRA_WEB_DIR`). It keeps the `src/lib/*` module layout below; the Svelte-specific notes describe the original SvelteKit app it was ported from. Playwright e2e specs stay here in `apps/e2e`.
- Project structure: `src/routes` pages, `src/lib/editor` block/editor core, `src/lib/database` views/fields, `src/lib/api` client SDK, `src/lib/components` shell components, `src/lib/stores` session, `src/lib/offline` IndexedDB. Unit tests `pulsar-hub/products/leyra/tests/*.test.ts` (Vitest), e2e `apps/e2e/tests/*.e2e.ts` (Playwright).
- Rendering: SPA (`ssr = false` in the root layout) — the Yjs doc, IndexedDB and session live in the browser; adapter-node serves the shell. Runtime config via `$env/dynamic/public` (`PUBLIC_API_BASE`, `PUBLIC_SYNC_URL`, defaulting to the current host on :3000/:3001).
- Routing conventions: App routes under `(app)` (auth guard in `(app)/+layout.ts`); workspace scoped under `/w/[workspaceId]` (sidebar layout); pages `/w/[workspaceId]/p/[pageId]`; databases `/w/[workspaceId]/db/[dbId]`; `/w/[workspaceId]/settings`, `/trash`; `/login`, `/login/magic`.
- State management: Svelte stores with derived selectors; collaboration handles per page from `lib/editor/collab.ts`; session in `lib/stores/session.ts` (access token in memory only); workspace sidebar state in `lib/components/workspace.ts`.
- Block editor architecture: Schema re-exported in `lib/editor/schema.ts`; non-text renderers in `lib/editor/blocks/*` (Divider, Embed, DatabaseView) registered in `lib/editor/renderers.ts`; text blocks render through `BlockText.svelte`; editing model helpers in `lib/editor/model.ts`; Yjs binding in `lib/editor/y-bindings.ts` + `collab.ts`; command palette in `lib/editor/commands.ts`.
- Text editing decision: each text block is a `contenteditable="plaintext-only"` surface whose DOM text equals the Y.Text content. Inline marks are stored as markdown markers (`**`, `_`, `` ` ``, `~~`, `[label](url)`) and syntax-highlighted by `lib/editor/inline.ts#highlightInline`; markers are hidden (CSS) when the block is not focused. Caret offsets therefore map 1:1 to CRDT offsets; local edits are applied to Y.Text via a prefix/suffix diff.
- Database views UI: Table/board/gallery in `lib/database/views/*`; cell editors in `lib/database/fields/CellEditor.svelte`; orchestration (view tabs, filter/sort/group settings, entry drawer, live updates, view-switch awareness) in `lib/database/DatabaseSurface.svelte`; automations panel in `lib/database/AutomationsPanel.svelte`. View state is stored per DB in IndexedDB and synced via REST (editors persist configs; viewers keep local tweaks).
- Editor toolbar: Floating selection toolbar + slash menu; definitions in `lib/editor/toolbar.ts`; keymap in `lib/editor/keymap.ts` (Mod = ⌘/Ctrl).
- Offline-first: IndexedDB via `idb` in `lib/offline/db.ts` (stores: `docs` Yjs state, `cache` API responses, `views` view state); `withOfflineCache` serves cached data when the network fails; on reconnect the client sends `Y.encodeStateAsUpdate(doc, serverStateVector)` so offline edits merge; the session survives offline starts using the cached user.
- Implementation targets: `pulsar-hub/products/leyra/src/pages/PageRoute.tsx`, `pulsar-hub/products/leyra/src/editor/Editor.tsx`. Tests: `pulsar-hub/products/leyra/tests/editor-ops.test.ts`, `editor-inline.test.ts`, `editor-clipboard.test.ts`, `database-views.test.ts`, `api-client.test.ts`, `sync-client.test.ts`.

## 3. Backend Specification (Bun + Elysia)
- API surface: REST JSON; versioned under `/api/v1` (full list in `docs/api.md`). Modules: auth (`/auth/register|login|magic|magic/verify|refresh|logout|me`), workspaces (`/workspaces`, `/workspaces/:id/members|tree|audit|templates|trash`), pages (`/pages`, `/pages/:id`, `/blocks`, `/export`, `/versions`, `/permissions`, `/restore`), databases (`/databases`, `/databases/:id/properties|entries|views|automations`), automations (`/automations/:id`, `/runs`), files (`/files/sign`, `/files/metadata`, `/files/:id/download|content`), search (`/search`), health (`/health`).
- Errors: `HttpError` (`src/http.ts`) mapped to `{error, message, details?}`; resources the caller cannot see return 404 (no existence leak), insufficient roles 403.
- Authentication model: Short-lived access JWT (15 min, HS256 via `jose`) + opaque refresh token (7 d) stored hashed in `refresh_tokens`, rotated on every use with family-wide revocation on reuse; httpOnly cookies `leyra_access` (path `/`) and `leyra_refresh` (path `/api/v1/auth`); Bearer header also accepted. Passwords hashed with `Bun.password` (argon2id). Magic links: hashed single-use tokens in `magic_links`, emailed via SMTP. Cookie-authenticated writes require `x-leyra-client` (CSRF guard); auth endpoints rate limited. Code in `apps/backend/src/modules/auth`.
- Workspace provisioning: POST `/workspaces` creates workspace, owner membership, default page (`modules/workspaces/workspaces.ts`). A taken slug returns 409.
- Permissions model: Role-based (owner, admin, editor, commenter, viewer) per workspace; row-level checks for pages/databases (`modules/permissions/service.ts`); resource grants in `permissions` give guests access to a page (inherited by subpages) or database. Commenters are read-only until comments exist. Public share links remain out of scope.
- Database engine model: Tables, properties (types: text, number, select, multi-select, relation, date, checkbox, url, user, file) with per-type validation/coercion (`packages/shared/src/database.ts`); entries CRUD with values keyed by property id; relations mirrored in `relations`; views (table/board/gallery) persisted server-side with filters/sorts/grouping applied by the shared `applyView`.
- Sync server architecture: Dedicated Bun WS server `apps/backend/src/sync/ws.ts`; authenticates the token on upgrade and checks access per doc; persists Yjs updates as binary deltas in `page_updates`/`database_updates`; relays updates and awareness to the room.
- Event system: In-process `EventBus` (`modules/events`) for search indexing, automations and file lifecycle; cross-process notifications to the sync server via Postgres `NOTIFY leyra_rooms` (`notifyRoom`) — `{room, seq}` for API-written deltas, `{room, event: "changed"}` for REST changes.
- File upload flow: Client requests signed PUT URL from `/files/sign` (a `pending` row is recorded); uploads directly to MinIO; `/files/metadata` verifies the object and marks it `ready`; hourly cleanup removes pending uploads older than 24 h (`modules/jobs/scheduler.ts`).
- Search indexing rules: see §7.
- Audit: `modules/audit/service.ts` records auth, membership, page, database, entry, view, file, template, permission and automation operations in `audit_logs`; admins read them via `/workspaces/:id/audit`.
- Automations (Phase 7): `modules/automations/service.ts` — triggers `entry.created` / `entry.updated` (optional watched properties), conditions with view-filter semantics, actions `set_property`, `create_page` (title templates `{{title}}`/`{{Property}}`), `send_email` (workspace members only). Automation writes carry `origin: "automation"` and never re-trigger automations; runs are logged in `automation_runs`.
- Plugins (Phase 8): `modules/plugins/*` — see "Plugin sandbox" below.
- Plugin sandbox decision: plugins are WebAssembly modules (any language targeting wasm32) + a manifest (`packages/shared/src/plugins.ts`). WebAssembly is the isolation boundary and needs no extra dependency: the module may import **only** the `leyra` ABI (`memory`, `input_len`, `read_input`, `emit`, `log`) — no WASI, network, filesystem or clock — which `inspectPluginModule` checks statically (imports, no own memory, no start function, ≤ 1 MiB) at install and before every run. Memory is host-owned (≤ 64 pages = 4 MiB); each run executes in a fresh Bun Worker (`sandbox-worker.ts`) that the host terminates after 1 s, so infinite loops cannot stall the API; output is capped (20 actions, 50 log lines). Emitted JSON actions (`set_property`, `create_page`, `send_email`) run in the host only when the manifest grants the permission (`entries:write`, `pages:write`, `notify`) and the target is inside the plugin's workspace/databases; entry contents reach the plugin only with `entries:read`. Triggers: `entry.created`, `entry.updated`, `manual` (`POST /plugins/:id/run`, optional dry run). Plugin writes carry `origin: "plugin"` and re-trigger neither plugins nor automations. Admins install/manage plugins; installs, updates and removals are audited; runs are logged in `plugin_runs`.
- Implementation targets: API bootstrap `apps/backend/src/app.ts`; routes `apps/backend/src/routes/*.ts`; sync `apps/backend/src/sync/ws.ts`. Tests: `apps/backend/tests/{app,auth,workspaces,pages,databases,files,search,sync,automations,plugins}.test.ts` (Postgres-backed, `bun run test:db`).

## 4. Database & Schema (Drizzle + PostgreSQL)
- Tables: `workspaces`, `users`, `memberships`, `pages`, `blocks`, `databases`, `db_properties`, `db_entries`, `db_entry_properties`, `relations`, `db_views`, `db_view_preferences`, `files`, `permissions`, `page_updates`, `database_updates`, `versions`, `refresh_tokens`, `magic_links`, `audit_logs`, `page_templates`, `automations`, `automation_runs`, `plugins`, `plugin_runs`.
- Constraints: FKs on workspace/user/page/db with cascades; pages self-reference `parent_id`; block parent-child ON DELETE CASCADE; unique workspace slug; unique (workspace, user) memberships, (db, name) views, (user, db) view preferences, (entry, property) values; optimistic `version` column on pages/databases; update tables keyed by doc id + `seq` (bigint, unique).
- Migrations: hand-reviewed SQL in `packages/db/migrations/NNN_*.sql`, applied in order by `packages/db/src/migrate.ts` (tracked in `_leyra_migrations`, each in a transaction). `bun run db:generate` drafts SQL from schema changes into `packages/db/drizzle/` for review. Schema in `packages/db/src/schema/*.ts`. Seeds in `packages/db/seeds/seed.ts` (idempotent demo workspace).
- Implementation targets: `packages/db/src/schema/{pages,databases,files,auth,audit,templates,automations,plugins,sync}.ts`. Tests: `packages/db/tests/schema.test.ts`.

## 5. Sync Layer (Yjs)
- Document structure: each page doc holds `doc.getArray("blocks")` of `Y.Map { id, type, text: Y.Text, props }` (`packages/shared/src/ydoc.ts`); database rooms (`db:<id>`) carry presence, view-selection awareness and change notifications (entries are REST-managed and pushed as `doc_changed`); `workspace:<id>` rooms push sidebar changes; awareness holds cursors/user presence.
- Awareness usage: Broadcast presence (block + caret offset), active tool and selected database view; client-throttled to 500 ms, server-enforced minimum 100 ms; identity stamped by the server from the token.
- Update propagation: Client sends Yjs updates over WS; server applies to the room doc, relays, and persists deltas sequentially; snapshot every 50 updates, every 30 s while dirty, 3 s after edits pause, and when the last client leaves.
- Delta store: Binary updates in `page_updates`/`database_updates` with seq and client id; snapshots in `pages.snapshot`/`databases.snapshot` as `{state (base64), seq, plaintext, updatedAt}`; before snapshotting the room folds in any deltas written by other processes.
- Recovery: On connect, server sends the full state (snapshot + deltas since `snapshot.seq`) plus its state vector; the client answers with only what the server lacks (offline edits); conflicts resolved by Yjs merge.
- Message format (WS): JSON envelope `{type: "sync"|"awareness"|"ping"|"view_select"|…}`; sync payloads are base64-encoded Yjs updates; awareness JSON (see `docs/api.md`).
- Persistence strategy: deltas folded into snapshots are kept for a 7-day retention window, then compacted (on snapshot and by a 6-hourly job); versions recorded at most every 10 minutes (plus manual save points).
- Implementation targets: Server `apps/backend/src/sync/ws.ts`, store `apps/backend/src/modules/docs/store.ts`; client bridge `pulsar-hub/products/leyra/src/lib/editor/y-transport.ts` + `collab.ts`. Tests: `apps/backend/tests/sync.test.ts`, `pulsar-hub/products/leyra/tests/sync-client.test.ts`.

## 6. Editor Core
- Block model: Base block {id, type, props, children}; types: paragraph, heading, bulleted_list, numbered_list, todo, quote, code, divider, database_view, embed. Text lives in `props.text`.
- Operations/transforms: insert, split, merge, move, change type, toggle mark, link — pure functions in `pulsar-hub/products/leyra/src/lib/editor/ops.ts`, reconciled into Yjs by block id (`reconcileBlocks`); unit tests `pulsar-hub/products/leyra/tests/editor-ops.test.ts`.
- Command system: Slash commands in `lib/editor/commands.ts` (fuzzy filter); markdown shortcuts in `lib/editor/parser.ts`; keyboard bindings in `lib/editor/keymap.ts`.
- Parsing/serialization: Markdown import/export in `packages/shared/src/markdown.ts` (re-exported by `lib/editor/serialize.ts`); clipboard plain text + HTML handling in `lib/editor/clipboard.ts`.
- Clipboard model: Pasted HTML is tokenised, unsupported tags/attributes/scripts stripped, structure mapped to blocks and inline marks; only http(s)/mailto links survive.
- Undo/redo: `Y.UndoManager` over the block array, tracking only local-origin transactions (600 ms capture window); ⌘/Ctrl+Z, ⇧⌘Z / Ctrl+Y.
- Custom properties: Block props validated per type (`validateBlock` / `normalizeBlock` in `packages/shared/src/blocks.ts`, re-exported by `lib/editor/schema.ts`); the API normalises incoming blocks.
- Rendering abstraction: Renderer registry in `lib/editor/renderers.ts` mapping non-text block types to Svelte components.
- Implementation targets: `pulsar-hub/products/leyra/src/lib/editor/*`. Tests: `pulsar-hub/products/leyra/tests/editor-serialization.test.ts`, `editor-clipboard.test.ts`, `editor-inline.test.ts`, `renderers.test.ts`.

## 7. Search (Meilisearch)
- Indexes: `pages` (id, workspaceId, parentId, title, plaintext, icon, updatedAt) and `db_entries` (id, workspaceId, dbId, dbName, title, properties, text, updatedAt); filterable `workspaceId`, `id`, `dbId`.
- Refresh triggers: page snapshot commits and page metadata changes; entry CRUD; deletes/archives remove documents; debounce 2 s per doc (`modules/search/indexer.ts`).
- Query rules: Filter by the caller's workspaces (or one requested workspace they belong to) plus directly granted pages/databases; limit/offset pagination; typo tolerance default; highlighted snippets.
- Permissions filtering: Server-side filter built from uuids only (`buildAccessFilter`); no client-side filtering of raw results.
- Implementation targets: Indexer `apps/backend/src/modules/search/indexer.ts`, client abstraction `modules/search/client.ts` (Meilisearch or in-memory when `SEARCH_ENABLED=false`), API route `apps/backend/src/routes/search.ts`. Tests: `apps/backend/tests/search.test.ts`.

## 8. Storage (MinIO / S3)
- Signed URL: Backend presigns PUT for uploads and GET for downloads with Bun's `S3Client` (no extra dependency); expiry 10 minutes; content-type bound into the upload signature; HTML/SVG/JS uploads are stored as `application/octet-stream`. `MINIO_PUBLIC_ENDPOINT` is the host browsers sign against.
- File metadata: `files` table (id, workspaceId, name, mime, size, storageKey, status, thumbnailKey placeholder, uploadedBy, createdAt).
- Upload process: Client requests sign → PUT to MinIO → posts finalize to `/files/metadata`.
- Permissions: Editors upload/delete; workspace members read; per-object ACLs out of scope.
- Cleanup: Hourly job removes uploads still `pending` after 24 h (object + row).
- Thumbnails/previews: images render inline via `/files/:id/content` (302 to a signed URL); generated thumbnails remain deferred (`thumbnail_key` placeholder).
- Implementation targets: `apps/backend/src/modules/files/{storage,service}.ts`. Tests: `apps/backend/tests/files.test.ts`.

## 9. Environment & Infrastructure
- Docker Compose: api, sync, migrate, postgres, meilisearch, minio, mailhog — `infra/docker-compose.yml`, image from `infra/Dockerfile.backend` (it builds the web app from pulsar-hub, passed as the `hub` build context, and the API serves it). MinIO runs from `bitnamilegacy/minio` (MinIO no longer publishes community images to Docker Hub/quay); the bucket is created via `MINIO_DEFAULT_BUCKETS`. Host ports are overridable (`POSTGRES_HOST_PORT`, `MEILI_HOST_PORT`, `MINIO_HOST_PORT`, `MINIO_CONSOLE_HOST_PORT`).
- Ports: api 3000 (also the web app and `/sync`), sync 3001 (ws), postgres 5432, meilisearch 7700, minio 9000/9001, mailhog 1025 (SMTP) / 8025 (UI).
- .env templates: `infra/.env.example` (database, JWT/cookies, Meilisearch, MinIO, SMTP, ports, public URLs). The API reads `API_PORT` only (never `PORT`, which adapter-node uses).
- Health checks: HTTP `/health` on api (db/search/storage status; 503 without DB) and sync; DB readiness via `pg_isready`; Meili/MinIO via their health endpoints; compose waits on them.
- Logs/metrics: Structured JSON logs (`apps/backend/src/logger.ts`) incl. per-request method/path/status/latency; Prometheus endpoint still future work.
- Rebuild rules: `bun install`; `bun run db:migrate` (`db:generate` to draft SQL); `bun run dev` for the full dev stack; `bun run test`, `bun run test:db`, `bun run test:e2e`; `bun run lint`.
- Implementation targets: scripts `package.json`, `scripts/{dev,smoke,test-db,test-preload}.ts`, compose `infra/docker-compose.yml`. Tests: `bun run stack:smoke`.

## 10. AI Agent Development Playbook
- Naming: lower-kebab for files, lowerCamel for vars, UpperCamel for components/types; avoid default export unless necessary.
- Folders: `apps/backend`, `apps/e2e`, `packages/db`, `packages/shared`, `packages/config`, `infra`, `docs`, `scripts`.
- Components: colocate with feature; shared components under `lib/components`; no unused props; keep props typed. Svelte 4 markup must not contain TypeScript syntax (casts go in `<script>` helpers).
- Testing: bun test (backend, shared, db), Playwright e2e (`apps/e2e`); the web app's unit tests run in pulsar-hub; Postgres integration tests via `TEST_DATABASE_URL` (database name must contain "test"); new features require unit + integration/e2e where applicable.
- Code style: ESLint (`packages/config/eslint`, `bun run lint:eslint`) + Prettier config (`.prettierrc`); strict TypeScript; no implicit `any`; avoid magic numbers.
- Documentation updates: Any new module requires an entry here and, if API, a row in `docs/api.md` and `docs/rtm.md`.
- Ask/refuse: Ask before adding third-party deps beyond stack; refuse patterns that bypass CRDT or permissions.
- Request format for new modules: specify purpose, input/output types, user flows, success criteria.
- Agent response schema: lead with change summary, list touched files, tests run, follow-up steps.
- Implementation targets: Lint config `packages/config/eslint`; Tests: `bun run lint`.

## 11. Milestone Roadmap
- Phase 1 ✅ Editor-core + basic sync (page doc, block model, Yjs ws). Demo: `docs/demos/phase1-editor-sync.md`.
- Phase 2 ✅ Workspace/page system (CRUD pages, membership, auth). Demo: `docs/demos/phase2-workspaces.md`.
- Phase 3 ✅ Database engine MVP (properties, entries, table/board/gallery). Demo: `docs/demos/phase3-database.md`.
- Phase 4 ✅ Permissions & Auth hardening (roles, refresh rotation, audit logs). Demo: `docs/demos/phase4-auth.md`.
- Phase 5 ✅ Search + File storage. Demo: `docs/demos/phase5-search-files.md`.
- Phase 6 ✅ Templates + views (template gallery, view persistence). Demo: `docs/demos/phase6-templates-views.md`.
- Phase 7 ✅ Automations (triggers/actions scoped to a database). Demo: `docs/demos/phase7-automations.md`.
- Phase 8 ✅ Plugin API (safe plugin sandbox, WebAssembly). Demo: `docs/demos/phase8-plugins.md`.

## 12. Requirements Traceability Matrix (RTM)
- Format: Requirement → Spec Section → Implementation File → Test File.
- Tracking file: `docs/rtm.md` — keep it updated whenever code/tests are added or changed.
