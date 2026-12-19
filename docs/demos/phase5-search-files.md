# Phase 5 — Search + file storage

1. The default server needs nothing else: search on SQLite FTS5, files on disk. The compose stack (`docker compose -f infra/docker-compose.yml --env-file infra/.env up -d --build`) runs it on Meilisearch and MinIO instead.
2. Press `⌘/Ctrl+K`: titles match instantly; full-text results (page bodies and database entries) arrive ~2–5 s after edits stop (snapshot + 2 s index debounce). Results are limited to workspaces you belong to and pages shared with you.
3. `/embed` → *Upload file*, or Settings → *Files* → *Upload file*: the app PUTs the file to a signed URL (the server's own storage, or MinIO); images render inline.
4. Abandoned uploads (signed but never finalised) are removed after 24 h by the cleanup job.

Tests: `crates/leyra-server/parity/{search,files}.test.ts`, `crates/leyra-server/src/search/service.rs`, `crates/leyra-server/src/files/storage.rs`.
