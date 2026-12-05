# Leyra

Collaborative, offline-first workspace for **pages** (block editor with real-time CRDT sync) and
**databases** (typed properties with table / board / gallery views). Bun/Elysia + Yjs + PostgreSQL (Drizzle) +
Meilisearch + MinIO; the React web app lives in `pulsar-hub/products/leyra`.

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
bun run build-web-hub                   # build the web app from ../pulsar-hub into apps/backend/web
bun run dev --seed                      # migrate, seed demo data, start api+sync (3000/3001) serving the web app
```

Open http://localhost:3000 and sign in as `demo@leyra.dev` / `leyra-demo` (development seed only).

### Full stack with Docker

```bash
cp infra/.env.example infra/.env
bun run stack:up                        # postgres, meilisearch, minio, mailhog, migrate, api, sync
bun run stack:smoke                     # health + end-to-end smoke checks
```

The backend image builds the web app from `../pulsar-hub` and the API serves it at http://localhost:3000.

MailHog (magic-link emails) is at http://localhost:8025, the MinIO console at http://localhost:9001.
If a local Postgres already uses port 5432, set `POSTGRES_HOST_PORT=55432` in `infra/.env`.

## Scripts

| Command | What it does |
| --- | --- |
| `bun run dev [--seed]` | Migrate (and seed), run API + sync server (serving `apps/backend/web` when built) |
| `bun run test` | Unit tests for every package (Postgres suites skip without `TEST_DATABASE_URL`) |
| `bun run test:db` | Full suite incl. Postgres integration tests against `leyra_test` (created if missing) |
| `bun run test:e2e` | Playwright end-to-end tests (`apps/e2e`) against a running stack (`PLAYWRIGHT_BASE_URL`, default http://localhost:3000) |
| `bun run lint` | TypeScript (all packages) + ESLint |
| `bun run db:migrate` / `db:seed` / `db:generate` | Apply SQL migrations / load demo data / draft SQL from schema changes |
| `bun run build` | Same as `build-web-hub` |
| `bun run build-web-hub` | Build the React web app from `../pulsar-hub` (`HUB_REPO=…`) into `apps/backend/web` |
| `bun run stack:up` / `stack:down` / `stack:smoke` | Docker compose stack lifecycle and smoke test |

## Repository layout

```
apps/backend      Bun + Elysia REST API (src/app.ts) and Yjs sync server (src/sync/ws.ts)
apps/e2e          Playwright end-to-end specs, run against the API serving the web app
packages/shared   Block model, Yjs helpers, markdown, sync protocol, database engine, roles, templates, automations, plugin ABI
packages/db       Drizzle schema, SQL migrations + runner, seeds
packages/config   Shared ESLint presets
infra             Dockerfile.backend, docker-compose, .env template
docs              API reference, RTM, demos per milestone, manual verification
scripts           dev orchestrator, test preload, test-db runner, smoke test
```

## Pulsar Hub

The UI lives in `pulsar-hub/products/leyra` (a React app, package `@pulsar/leyra`): a Hub module that
opens Leyra in a Pulsar Hub window, and a standalone static SPA that the API serves.

- `bun run build-web-hub` builds `@pulsar/leyra` from `../pulsar-hub` (or `HUB_REPO=…`) and copies
  `products/leyra/dist` to `apps/backend/web` (git-ignored).
- `LEYRA_WEB_DIR=apps/backend/web` (any path to that build) makes the API serve the SPA itself:
  GET/HEAD outside `/api/`, `/health` and `/sync` get the file, or `index.html` for client routes
  (hashed `/assets/*` are cached for a year, `index.html` is `no-cache`). No Node server is needed.
- The API port also serves the sync WebSocket at `/sync` (`src/main.ts` always; `src/app.ts` with
  `SYNC_ON_API=1`, then don't also run the separate `sync` service, or route every client to one of
  them, since rooms live in one process). So one upstream carries the SPA, the API and sync, which
  is what the Hub's gateway needs: `HUB_LEYRA_URL=http://leyra-api:3000`. The React app connects to
  `/sync` on its own origin (`/p/leyra/sync` inside the Hub) with the access token in the query.
- Hub sign-in: with `LEYRA_HUB_SSO_SECRET` set (the Hub's `HUB_SSO_SECRET`), `POST /api/v1/auth/hub`
  verifies the gateway's `X-Pulsar-Hub-Assertion` (`src/modules/auth/hubsso.ts`, a port of the Hub's
  `hubsso` package) and answers like `/api/v1/auth/login` (same cookies and token body). A new person
  gets an account without a password and joins `LEYRA_HUB_WORKSPACE_SLUG` (created when missing), or
  the only workspace; when there is none yet, a "Pulsar" workspace is created and they own it. With
  several workspaces and no slug configured nobody is added; invite them as usual. Existing members
  keep their role; new ones are admins when they are Hub admins, editors otherwise. Without the
  secret the route answers 404.
- Behind the gateway Leyra's cookies live under `/p/leyra` as `pp_leyra_leyra_access` /
  `pp_leyra_leyra_refresh`; nothing in the app reads them from `document.cookie` (CSRF is the
  `x-leyra-client` header), so no change was needed there. For plain-HTTP local testing keep
  `SECURE_COOKIES=false` (the default outside production).
