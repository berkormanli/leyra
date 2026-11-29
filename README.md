# Leyra

Collaborative, offline-first workspace for **pages** (block editor with real-time CRDT sync) and
**databases** (typed properties with table / board / gallery views). SvelteKit + Bun/Elysia + Yjs +
PostgreSQL (Drizzle) + Meilisearch + MinIO.

Architecture, decisions and file targets live in [`TECHNICAL_SOURCE_OF_TRUTH.md`](TECHNICAL_SOURCE_OF_TRUTH.md);
the HTTP/WebSocket reference is [`docs/api.md`](docs/api.md); requirement → code → test mapping is [`docs/rtm.md`](docs/rtm.md).

## Features

- **Block editor**: paragraphs, headings, lists, to-dos, quotes, code, dividers, embeds/file uploads and inline databases;
  slash menu, markdown shortcuts, inline marks (bold/italic/code/strike/links) with a floating toolbar, drag & drop,
  undo/redo, smart paste (HTML → blocks), Markdown export.
- **Real-time collaboration**: Yjs documents synced over WebSocket, persisted as deltas + snapshots in Postgres,
  presence (who's here / which block), offline editing via IndexedDB that merges on reconnect.
- **Workspaces**: nested pages, trash & restore, page history with restore, templates (built-in + saved from pages),
  members with roles (owner/admin/editor/commenter/viewer), per-page sharing with guests, audit log.
- **Databases**: text, number, select, multi-select, relation, date, checkbox, URL, person and file properties;
  filters, sorts, grouping, saved views per database, per-user preferred view, live updates and view-switch awareness.
- **Automations** (Phase 7): when entries are created/updated and match conditions → set a property, create a page or email a member.
- **Plugins** (Phase 8): sandboxed WebAssembly plugins (no network/files/clock, memory + time limits) that react to entry events and act through permission-gated host actions.
- **Search**: Meilisearch full-text over pages and database entries, filtered server-side by permissions (Cmd/Ctrl+K).
- **Files**: signed-URL uploads/downloads to MinIO/S3 with orphan cleanup.
- **Auth**: email + password, magic links, short-lived JWT access tokens and rotating httpOnly refresh cookies with reuse detection.

## Quick start (local development)

Requirements: [Bun](https://bun.sh) ≥ 1.3 and PostgreSQL. Meilisearch/MinIO/MailHog are optional locally
(search falls back to an in-memory index with `SEARCH_ENABLED=false`; uploads need MinIO).

```bash
bun install
cp infra/.env.example .env              # adjust DRIZZLE_DATABASE_URL etc.
bun run dev --seed                      # migrate, seed demo data, start api+sync (3000/3001) and web (5173)
```

Open http://localhost:5173 and sign in as `demo@leyra.dev` / `leyra-demo` (development seed only).

### Full stack with Docker

```bash
cp infra/.env.example infra/.env
bun run stack:up                        # postgres, meilisearch, minio, mailhog, migrate, api, sync, frontend
bun run stack:smoke                     # health + end-to-end smoke checks
```

MailHog (magic-link emails) is at http://localhost:8025, the MinIO console at http://localhost:9001.
If a local Postgres already uses port 5432, set `POSTGRES_HOST_PORT=55432` in `infra/.env`.

## Scripts

| Command | What it does |
| --- | --- |
| `bun run dev [--seed]` | Migrate (and seed), run API + sync server and the SvelteKit dev server |
| `bun run test` | Unit tests for every package (Postgres suites skip without `TEST_DATABASE_URL`) |
| `bun run test:db` | Full suite incl. Postgres integration tests against `leyra_test` (created if missing) |
| `bun run test:e2e` | Playwright end-to-end tests against a running stack |
| `bun run lint` | TypeScript (all packages) + svelte-check + ESLint |
| `bun run db:migrate` / `db:seed` / `db:generate` | Apply SQL migrations / load demo data / draft SQL from schema changes |
| `bun run build` | Production build of the frontend (adapter-node) |
| `bun run stack:up` / `stack:down` / `stack:smoke` | Docker compose stack lifecycle and smoke test |

## Repository layout

```
apps/backend      Bun + Elysia REST API (src/app.ts) and Yjs sync server (src/sync/ws.ts)
apps/frontend     SvelteKit SPA: editor (src/lib/editor), databases (src/lib/database), routes
packages/shared   Block model, Yjs helpers, markdown, sync protocol, database engine, roles, templates, automations, plugin ABI
packages/db       Drizzle schema, SQL migrations + runner, seeds
packages/config   Shared ESLint presets
infra             Dockerfiles, docker-compose, .env template
docs              API reference, RTM, demos per milestone, manual verification
scripts           dev orchestrator, test preload, test-db runner, smoke test
```
