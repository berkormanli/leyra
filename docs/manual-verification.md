# Manual Verification Steps

Run the server — `cargo run --release -p leyra-server` (SQLite, FTS5 search and files on disk under `leyra-data/`), or the
full stack on Postgres, Meilisearch, MinIO and MailHog (`docker compose -f infra/docker-compose.yml --env-file infra/.env up -d --build`)
— and set `API=http://localhost:3000`. `bun crates/leyra-server/parity/run.ts` automates all of this and more (see `docs/rtm.md`).

1) Schema: applied at startup — the SQLite schema (`PRAGMA user_version`), or on Postgres the migrations in
   `crates/leyra-server/migrations` (tracked in `_leyra_migrations`; restarting applies nothing twice). There is no demo seed.
2) Auth:
   - `curl -s -X POST $API/api/v1/auth/register -H 'content-type: application/json' -d '{"email":"tester@example.com","password":"tester-password"}'`
   - `curl -s -X POST $API/api/v1/auth/login -H 'content-type: application/json' -d '{"email":"tester@example.com","password":"tester-password"}'` → `TOKEN=<token>`, `REFRESH=<refresh>`
   - Refresh: `curl -s -X POST $API/api/v1/auth/refresh -H 'content-type: application/json' -d "{\"refresh\":\"$REFRESH\"}"` (repeat with the old token → 401 `refresh_reused`)
   - Magic link: `curl -s -X POST $API/api/v1/auth/magic -H 'content-type: application/json' -d '{"email":"tester@example.com"}'` → `devLink` in the reply outside production; with the compose stack also in MailHog at http://localhost:8025
3) Workspace: `curl -s -X POST $API/api/v1/workspaces -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"name":"Demo"}'` → `WS=<id>`
4) Page: `curl -s -X POST $API/api/v1/pages -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d "{\"workspaceId\":\"$WS\",\"title\":\"Demo Page\",\"markdown\":\"# Hello\\n- item\"}"` → `PAGE=<id>`
   - Blocks: `curl -s $API/api/v1/pages/$PAGE/blocks -H "authorization: Bearer $TOKEN"`; export: `curl -s $API/api/v1/pages/$PAGE/export -H "authorization: Bearer $TOKEN"`
5) Database:
   - `curl -s -X POST $API/api/v1/databases -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d "{\"workspaceId\":\"$WS\",\"name\":\"Demo DB\"}"` → `DB=<id>`
   - Property: `curl -s -X POST $API/api/v1/databases/$DB/properties -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"name":"Status","type":"select","config":{"options":["Todo","Done"]}}'`
   - Entry: `curl -s -X POST $API/api/v1/databases/$DB/entries -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"title":"Row 1","values":{"Status":"Todo"}}'`
   - View: `curl -s -X POST $API/api/v1/databases/$DB/views -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"name":"Board","type":"board","config":{}}'` then `…/views/<viewId>/select`
6) Files: sign → `curl -X PUT "<url>" -H 'content-type: text/plain' --data-binary 'hello'` (the URL points at MinIO with the compose stack, at the server's own `/api/v1/files/blob` with disk storage) → finalize with `POST /api/v1/files/metadata {"workspaceId","key"}` → `GET /api/v1/files/<id>/download`
7) Search: `curl -s "$API/api/v1/search?q=hello&workspaceId=$WS" -H "authorization: Bearer $TOKEN"` (results appear a few seconds after edits)
8) Sync WS: connect two clients to `ws://localhost:3000/sync?docId=page:$PAGE&token=$TOKEN` (or the separate sync port, `:3001`, when running `leyra-server` directly); both receive `ready` + an initial `sync`; updates from one are relayed to the other and persisted (`page_updates`), and `pages.snapshot` is refreshed after edits pause.
9) Desktop app: `cargo run --release -p leyra-app -- --server http://localhost:3000` signs in to the same server; `--local` runs it on this computer instead (embedded server, its own SQLite).
