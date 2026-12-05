# Phase 1 — Editor core + basic sync

1. `bun run dev --seed`, sign in as `demo@leyra.dev` / `leyra-demo`, open **Welcome**.
2. Type `/` in an empty block → pick *To-do*; type `## ` at the start of a paragraph → heading; `- `, `1. `, `[] `, `> `, ```` ``` ````, `---` also work.
3. Select text → floating toolbar (bold, italic, strike, code, link) or `⌘/Ctrl+B/I/E`, `⌘⇧X`, `⌘K`.
4. Enter splits blocks (lists continue, empty items exit), Backspace at the start merges, ⋮⋮ drags or opens *Turn into / Duplicate / Delete*.
5. Open the same page in a second window: edits, presence avatars and the block-level name tag appear live.
6. Stop the API (`Ctrl+C`), keep typing (status turns *Offline*), restart — edits merge automatically.
7. `⌘Z / ⌘⇧Z` undo/redo only your own changes.

Tests: `pulsar-hub/products/leyra/tests/editor-*.test.ts` (pulsar-hub), `sync-client.test.ts`, `apps/backend/tests/sync.test.ts`.
