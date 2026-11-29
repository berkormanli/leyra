# Phase 5 — Search + file storage

1. Run the stack with Meilisearch and MinIO (`bun run stack:up`), or locally with `SEARCH_ENABLED=false` for in-memory search.
2. Press `⌘/Ctrl+K`: titles match instantly; full-text results (page bodies and database entries) arrive ~2–5 s after edits stop (snapshot + 2 s index debounce). Results are limited to workspaces you belong to and pages shared with you.
3. `/embed` → *Upload file*, or Settings → *Files* → *Upload*: the browser PUTs directly to MinIO with a signed URL; images render inline.
4. Abandoned uploads (signed but never finalised) are removed after 24 h by the cleanup job.

Tests: `apps/backend/tests/{search,files}.test.ts`, `scripts/smoke.ts`.
