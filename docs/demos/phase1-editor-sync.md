# Phase 1 — Editor core + basic sync

1. `cargo run --release -p leyra-app -- --local`, *Sign up*, create a workspace and open its **Getting started** page.
2. Type `/` in an empty block → pick *To-do*; type `## ` at the start of a paragraph → heading; `- `, `1. `, `[] `, `> `, ```` ``` ````, `---` also work.
3. Select text → floating toolbar (bold, italic, strike, code, link) or `⌘/Ctrl+B/I/E`, `⌘⇧X`, `⌘K`.
4. Enter splits blocks (lists continue, empty items exit), Backspace at the start merges, ⋮⋮ drags or opens *Turn into / Duplicate / Delete*.
5. Two clients: run `cargo run --release -p leyra-server`, then two apps with `-- --server http://localhost:3000`, the second with its own `--data-dir`; open the same page in both: edits, presence avatars and the block-level name tag appear live.
6. Stop the server (`Ctrl+C`), keep typing (status turns *Offline*), restart it — edits merge automatically.
7. `⌘Z / ⌘⇧Z` (Ctrl+Z / Ctrl+Y) undo/redo only your own changes.

Tests: `crates/leyra-app/src/editor/{ops,inline,html,clipboard,commands}.rs`, `crates/leyra-app/src/sync/collab.rs`, `crates/leyra-server/parity/sync.test.ts`, the app self-test (`crates/leyra-app/src/selftest.rs`).
