# TODO (per Technical Source of Truth)

Legend: [x] done, [ ] pending.

## Monorepo & Tooling
- [x] Bun workspaces (`apps/frontend`, `apps/backend`, `packages/db`, `packages/shared`, `packages/config/eslint`)
- [x] SvelteKit + Vite config (vitePreprocess, adapter-node, SPA mode), TS setup
- [x] Elysia backend bootstrap with route registration + typecheck script
- [x] Lint config (ESLint presets in `packages/config/eslint`, `.prettierrc`); `bun run lint` = typecheck all packages + svelte-check + ESLint
- [x] Shared package for block model, Yjs layout, protocol, database engine, roles, templates, automations

## Database & Schema (Drizzle + Postgres)
- [x] Drizzle schema for all spec tables + auth, audit, templates, automations
- [x] SQL migrations `000`–`003` with ordered, transactional, tracked runner (`bun run db:migrate`)
- [x] Unique constraints required by upserts; numeric delta seqs; optimistic version columns
- [x] Seed data script (`bun run db:seed`, demo@leyra.dev / leyra-demo)

## Backend (Bun + Elysia)
- [x] Auth: register/login (argon2id), magic links via SMTP, JWT access tokens, rotating refresh tokens with reuse detection, httpOnly cookies, logout, profile/password change, CSRF guard, rate limiting
- [x] Pages: CRUD, hierarchy, trash/restore/permanent delete, optimistic versions, blocks REST, Markdown export, history + restore, sharing grants
- [x] Permissions middleware enforcing workspace roles + page/database row-level checks
- [x] Workspace create/list/get/update/delete, sidebar tree, members (invite by email, roles, leave, owner protection)
- [x] Database properties/entries/views/preferences with typed validation, relations, server-side view application
- [x] File signing/finalize/download/delete via S3 presigning (Bun S3Client) + orphan cleanup job
- [x] Search: Meilisearch indexes with debounced indexing hooks and permission-filtered queries
- [x] Sync WS server: auth, delta persistence, snapshots, recovery, compaction, awareness, view selection, API→sync notifications
- [x] Audit log, templates, health checks, structured logging, CORS
- [x] Automations engine (Phase 7)
- [x] Plugin API + WebAssembly sandbox (Phase 8)

## Frontend (SvelteKit)
- [x] Login / sign-up / magic link, session restore via refresh cookie, offline session
- [x] Workspace shell: sidebar page tree, databases, switcher, live updates, Cmd/Ctrl+K search, templates gallery
- [x] Block editor: all block types, slash menu, markdown shortcuts, inline marks + floating toolbar, drag & drop, block menu, paste/clipboard, undo/redo
- [x] Yjs-backed sync with IndexedDB offline persistence, reconnect/backoff, presence avatars + block cursors
- [x] Database views (table/board/gallery), cell editors for all property types, filters/sorts/grouping, persisted view configs (IndexedDB + REST), entry drawer
- [x] Awareness UI for view selection (actor/time surfaced in UI) and per-view viewers
- [x] Page history, export, share dialog, settings (members, files, audit log, account), trash
- [x] Automations panel
- [x] Plugins settings tab (install module/manifest or example, enable, dry run/run, run log, uninstall)

## Tests
- [x] Shared package unit tests (blocks, Yjs reconcile/diff, markdown, protocol, database engine, roles)
- [x] Backend integration tests against Postgres (`bun run test:db`): auth, workspaces, pages, databases, files, search, sync (real WebSockets), automations
- [x] Frontend unit tests (ops, inline rendering/XSS, shortcuts, clipboard, views, API client refresh, transport, collab)
- [x] Playwright e2e (`bun run test:e2e`): sign-up/workspace/editor persistence, two-session live sync, databases, search

## Infrastructure
- [x] Compose services built from `infra/Dockerfile.*` with volumes, healthchecks, migrate job and MinIO bucket init
- [x] Dev orchestration (`bun run dev [--seed]`), test DB runner (`bun run test:db`), smoke script (`bun run stack:smoke`)
- [x] Meili/MinIO/API/sync health checks

## Docs & RTM
- [x] Technical Source of Truth updated with real paths and decisions
- [x] RTM complete (`docs/rtm.md`), API reference (`docs/api.md`), manual verification
- [x] Demo docs per milestone in `docs/demos/`

## Milestones (per roadmap)
- [x] Phase 1: Editor core + basic sync
- [x] Phase 2: Workspace/page system
- [x] Phase 3: Database engine MVP
- [x] Phase 4: Permissions & Auth hardening
- [x] Phase 5: Search + File storage
- [x] Phase 6: Templates + views persistence
- [x] Phase 7: Automations (optional)
- [x] Phase 8: Plugin API (optional) — WebAssembly sandbox (Worker + time budget + memory cap + ABI-only imports), permission-gated actions, admin UI

## Follow-ups (not in the original scope)
- [ ] Comments (would give the `commenter` role write access to threads)
- [ ] Generated thumbnails for uploaded images (`files.thumbnail_key` placeholder)
- [ ] Prometheus metrics endpoint
