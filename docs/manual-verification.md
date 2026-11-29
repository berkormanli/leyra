# Manual Verification Steps

Run the stack (`bun run stack:up`, or `bun run dev` with Postgres plus optional Meilisearch/MinIO) and set `API=http://localhost:3000`.
`bun run stack:smoke` automates most of this.

1) Migrations: `bun run db:migrate` (idempotent; tracked in `_leyra_migrations`). Optional demo data: `bun run db:seed`.
2) Auth:
   - `curl -s -X POST $API/api/v1/auth/register -H 'content-type: application/json' -d '{"email":"tester@example.com","password":"tester-password"}'`
   - `curl -s -X POST $API/api/v1/auth/login -H 'content-type: application/json' -d '{"email":"tester@example.com","password":"tester-password"}'` → `TOKEN=<token>`, `REFRESH=<refresh>`
   - Refresh: `curl -s -X POST $API/api/v1/auth/refresh -H 'content-type: application/json' -d "{\"refresh\":\"$REFRESH\"}"` (repeat with the old token → 401 `refresh_reused`)
   - Magic link: `curl -s -X POST $API/api/v1/auth/magic -H 'content-type: application/json' -d '{"email":"tester@example.com"}'` → check MailHog at http://localhost:8025
3) Workspace: `curl -s -X POST $API/api/v1/workspaces -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"name":"Demo"}'` → `WS=<id>`
4) Page: `curl -s -X POST $API/api/v1/pages -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d "{\"workspaceId\":\"$WS\",\"title\":\"Demo Page\",\"markdown\":\"# Hello\\n- item\"}"` → `PAGE=<id>`
   - Blocks: `curl -s $API/api/v1/pages/$PAGE/blocks -H "authorization: Bearer $TOKEN"`; export: `curl -s $API/api/v1/pages/$PAGE/export -H "authorization: Bearer $TOKEN"`
5) Database:
   - `curl -s -X POST $API/api/v1/databases -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d "{\"workspaceId\":\"$WS\",\"name\":\"Demo DB\"}"` → `DB=<id>`
   - Property: `curl -s -X POST $API/api/v1/databases/$DB/properties -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"name":"Status","type":"select","config":{"options":["Todo","Done"]}}'`
   - Entry: `curl -s -X POST $API/api/v1/databases/$DB/entries -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"title":"Row 1","values":{"Status":"Todo"}}'`
   - View: `curl -s -X POST $API/api/v1/databases/$DB/views -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"name":"Board","type":"board","config":{}}'` then `…/views/<viewId>/select`
6) Files (MinIO): sign → `curl -X PUT "<url>" -H 'content-type: text/plain' --data-binary 'hello'` → finalize with `POST /api/v1/files/metadata {"workspaceId","key"}` → `GET /api/v1/files/<id>/download`
7) Search: `curl -s "$API/api/v1/search?q=hello&workspaceId=$WS" -H "authorization: Bearer $TOKEN"` (results appear a few seconds after edits)
8) Sync WS: connect two clients to `ws://localhost:3001/sync?docId=page:$PAGE&token=$TOKEN`; both receive `ready` + an initial `sync`; updates from one are relayed to the other and persisted (`page_updates`), and `pages.snapshot` is refreshed after edits pause.
