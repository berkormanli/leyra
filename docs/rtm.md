# Requirements Traceability Matrix

Requirement → Spec section → Implementation → Tests. Backend integration tests run with `bun run test:db`;
e2e specs (`apps/e2e`) with `bun run test:e2e` against a running stack. Web-app paths (`src/...` outside
`apps/backend`) and their unit tests are in the pulsar-hub repository, `products/leyra`.

| Requirement | Spec | Implementation | Tests |
| --- | --- | --- | --- |
| Auth: password login, registration, JWT access tokens | §3 Authentication | `apps/backend/src/modules/auth/{service,tokens,middleware}.ts`, `apps/backend/src/routes/auth.ts` | `apps/backend/tests/auth.test.ts` |
| Auth: rotating refresh tokens (httpOnly cookie, reuse detection), logout | §3, Phase 4 | `modules/auth/service.ts#refresh`, `packages/db/src/schema/auth.ts` | `apps/backend/tests/auth.test.ts` |
| Auth: magic links (MailHog via SMTP) | §3 | `modules/auth/service.ts#requestMagicLink`, `modules/mail/{smtp,mailer}.ts` | `apps/backend/tests/auth.test.ts` |
| Auth: CSRF guard for cookie auth, rate limiting | Phase 4 | `modules/auth/middleware.ts`, `modules/auth/rate-limit.ts` | `apps/backend/tests/auth.test.ts` |
| Frontend session handling (in-memory token, cookie refresh, offline session) | §2 | `pulsar-hub/products/leyra/src/lib/stores/session.ts`, `src/lib/api/client.ts` | `pulsar-hub/products/leyra/tests/api-client.test.ts`, `apps/e2e/tests/app.e2e.ts` |
| Workspace provisioning (owner membership + default page) | §3 | `modules/workspaces/workspaces.ts`, `routes/workspaces.ts` | `apps/backend/tests/workspaces.test.ts` |
| Membership management & RBAC (owner/admin/editor/commenter/viewer) | §3 Permissions | `modules/workspaces/memberships.ts`, `modules/permissions/service.ts`, `packages/shared/src/roles.ts` | `apps/backend/tests/workspaces.test.ts`, `pages.test.ts`, `databases.test.ts` |
| Row-level page/database checks + page sharing (grants inherit to subpages) | §3 Permissions | `modules/permissions/service.ts`, `routes/pages.ts` | `apps/backend/tests/pages.test.ts` |
| Audit trail | Phase 4 | `modules/audit/service.ts`, `packages/db/src/schema/audit.ts` | `apps/backend/tests/workspaces.test.ts` |
| Page CRUD, hierarchy, trash/restore, optimistic versions | §3 / §2 | `modules/workspaces/pages.ts`, `routes/pages.ts`, `pulsar-hub/products/leyra/src/pages/PageRoute.tsx` | `apps/backend/tests/pages.test.ts`, `apps/e2e/tests/app.e2e.ts` |
| Blocks API (REST view of the CRDT), Markdown import/export | §3, §6 | `modules/docs/store.ts`, `packages/shared/src/{ydoc,markdown}.ts` | `apps/backend/tests/pages.test.ts`, `packages/shared/tests/shared.test.ts` |
| Page history (versions, restore) | §4 versions | `modules/docs/store.ts#maybeRecordVersion/createVersion/restoreVersion` | `apps/backend/tests/pages.test.ts` |
| Block model + props validation | §6 | `packages/shared/src/blocks.ts`, `pulsar-hub/products/leyra/src/lib/editor/schema.ts` | `packages/shared/tests/shared.test.ts` |
| Editor ops (insert, split, merge, move, toggle mark) | §6 | `pulsar-hub/products/leyra/src/lib/editor/ops.ts` | `pulsar-hub/products/leyra/tests/editor-ops.test.ts` |
| Editor UI: slash commands, keymap, toolbar, shortcuts, drag & drop, undo/redo | §2, §6 | `src/editor/{Editor,BlockText,SlashMenu,FloatingToolbar}.tsx`, `commands.ts`, `keymap.ts`, `toolbar.ts`, `parser.ts` | `pulsar-hub/products/leyra/tests/editor-inline.test.ts`, `apps/e2e/tests/app.e2e.ts` |
| Inline marks rendering (safe HTML, 1:1 caret mapping) | §6 | `src/lib/editor/inline.ts` | `pulsar-hub/products/leyra/tests/editor-inline.test.ts` |
| Clipboard normalisation (HTML → blocks) | §6 | `src/lib/editor/clipboard.ts` | `pulsar-hub/products/leyra/tests/editor-clipboard.test.ts` |
| Renderer registry | §6 | `src/lib/editor/renderers.ts`, `src/lib/editor/blocks/*` | `pulsar-hub/products/leyra/tests/renderers.test.ts` |
| Sync server: auth, delta persistence, snapshots (N updates / T ms / idle), recovery, compaction | §5 | `apps/backend/src/sync/ws.ts`, `modules/docs/store.ts`, `modules/jobs/scheduler.ts` | `apps/backend/tests/sync.test.ts` |
| Sync client transport (envelope, reconnect/backoff) + Yjs binding + undo | §5, §2 | `src/lib/editor/{y-transport,collab,y-bindings}.ts` | `pulsar-hub/products/leyra/tests/sync-client.test.ts`, `apps/e2e/tests/app.e2e.ts` |
| Awareness: presence, block cursors, view selection with actor/time | §5, §2 | `sync/ws.ts#handleAwareness`, `src/components/Presence.tsx`, `src/database/DatabaseSurface.tsx` | `apps/backend/tests/sync.test.ts` |
| Cross-process change propagation (API → sync) | §3 Event system | `modules/events/index.ts` (EventBus + Postgres NOTIFY), `sync/ws.ts#handleNotice` | `apps/backend/tests/sync.test.ts` |
| Offline-first (IndexedDB docs, cached API responses, offline session) | §2 | `src/lib/offline/db.ts`, `src/lib/editor/collab.ts`, `src/lib/stores/session.ts` | `pulsar-hub/products/leyra/tests/sync-client.test.ts`, `apps/backend/tests/sync.test.ts` (offline merge) |
| Database engine: typed properties, validation, entries CRUD, relations | §3 Database engine | `modules/workspaces/databases.ts`, `packages/shared/src/database.ts` | `apps/backend/tests/databases.test.ts`, `packages/shared/tests/shared.test.ts` |
| Database views (table/board/gallery), filters/sorts/grouping, persisted configs, preferred view | §2, Phase 3/6 | `src/lib/database/**`, `routes/databases.ts` | `pulsar-hub/products/leyra/tests/database-views.test.ts`, `apps/backend/tests/databases.test.ts`, `apps/e2e/tests/app.e2e.ts` |
| Search indexing (debounced 2 s) + permission-filtered queries | §7 | `modules/search/{client,indexer,service}.ts`, `src/components/SearchModal.tsx` | `apps/backend/tests/search.test.ts`, `apps/e2e/tests/app.e2e.ts` |
| File storage: signed upload/download, metadata, cleanup | §8 | `modules/files/{storage,service}.ts`, `routes/files.ts` | `apps/backend/tests/files.test.ts` |
| Templates (built-in + workspace) | Phase 6 | `packages/shared/src/templates.ts`, `modules/templates/service.ts`, `src/components/TemplatePicker.tsx` | `apps/backend/tests/pages.test.ts` |
| Automations (triggers → conditions → actions, run log) | Phase 7 | `modules/automations/service.ts`, `routes/automations.ts`, `packages/shared/src/automations.ts`, `src/database/AutomationsPanel.tsx` | `apps/backend/tests/automations.test.ts` |
| Schema, migrations, seeds | §4 | `packages/db/src/schema/*`, `packages/db/migrations/*.sql`, `packages/db/src/migrate.ts`, `packages/db/seeds/seed.ts` | `packages/db/tests/schema.test.ts` |
| Health checks, structured logs, CORS | §9 | `routes/health.ts`, `logger.ts`, `app.ts` | `apps/backend/tests/app.test.ts`, `scripts/smoke.ts` |
| Infrastructure (compose, Dockerfiles, env template, smoke) | §9 | `infra/*`, `scripts/{dev,smoke,test-db}.ts` | `bun run stack:smoke` |
| Plugin API + safe sandbox (WebAssembly, ABI-only imports, Worker time budget, memory cap, permission-gated actions) | Phase 8 | `packages/shared/src/plugins.ts`, `apps/backend/src/modules/plugins/{sandbox,sandbox-worker,service}.ts`, `routes/plugins.ts`, `pulsar-hub/products/leyra/src/components/PluginsPanel.tsx` | `apps/backend/tests/plugins.test.ts`, `apps/e2e/tests/app.e2e.ts` |
