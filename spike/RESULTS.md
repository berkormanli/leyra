# Phase 0 spike: results

Branch `spike/phase-0`, measured 2026-12-18 on Windows 11 (RTX 2060, 16 GB RAM, Rust 1.100.1,
Bun 1.4.5, yrs 0.28.2, gpui-kit 1.0.0, Tauri 2). Other apps (games, Docker Desktop) were running,
so CPU figures carry some noise; memory is per process tree and is not affected by them.

**Memory columns.** *Private* is the memory the app owns (summed over all its processes) and is the
number to compare. *Working set* includes shared pages (DLLs, the shared WebView2 runtime) and
moves with Windows trimming. CPU is % of one core.

## Verdict

| Question | Answer |
|---|---|
| A. Does yrs read and write what Yjs does? | **Yes.** 34/34 checks, both directions, plus the GPUI editor's final document read back by Yjs |
| B. Is the Rust core small? | **Yes.** 6 MB idle, 19 MB peak under load, vs 269 / 362 MB for today's Bun backend (Postgres not included) |
| C/D. GPUI under half of Tauri's memory? | **Yes.** Page view: 92 vs 207–246 MB private (0.37–0.44×), 70 vs 380–407 MB working set (0.18×) |
| GPUI editor checks | **10/10 scripted checks pass.** Real keyboard routing and a real OS IME still need a short manual check (see below) |

By the rule set before the spike (A passes, GPUI under half of Tauri and passes the editor checks),
the outcome is **desktop app in GPUI**, pending the manual keyboard/IME check.

## A. yrs ↔ Yjs compatibility (`yrs-compat/`)

`js/gen.ts` builds fixtures with the current TypeScript page code (`packages/shared/src/ydoc.ts`):
every block type and prop kind, editor-style edits (reconcile: text edits, insert/remove/move,
type change), two replicas editing the same block concurrently, emoji/Turkish/Japanese text,
a 200-block page typed keystroke by keystroke (301 updates), and the stored snapshot format.

- **Yjs → yrs** (`cargo run -p yrs-compat`): 21/21. Same blocks, plaintext and state vector
  for every fixture; the concurrent fixture converges in either apply order; the 301-update page
  applies in ~14 ms.
- **yrs → Yjs** (`bun spike/yrs-compat/js/verify.ts`): 14/14. Yjs reads yrs's re-encoded
  state, yrs edits sent as a diff against a Yjs state vector, a page built from scratch in yrs,
  and the GPUI editor's final document after its self-test.
- yrs's full-state encoding is the same size or smaller than the Yjs updates it replaces.

**Gotcha found:** yrs defaults to UTF-8 byte offsets for text; Yjs uses UTF-16. Every document
must be created with `OffsetKind::Utf16` (done in `yrs-compat/src/lib.rs::new_doc`), otherwise
offsets after an emoji or a non-ASCII character land in the wrong place.

## B. Rust core vs the current backend (`core-footprint/`)

A minimal leyra node: axum on a single-threaded tokio runtime, SQLite (WAL), yrs rooms, the
existing `/sync` JSON protocol, delta rows + snapshots, rooms unloaded when the last client
leaves. The load client (`core-footprint/load.ts`) uses real Yjs clients and drives both servers
identically: 10 pages × 2 clients, 10 keystrokes/s per page (≈100 updates/s), 60 s.

| | Rust core | Bun backend (API + sync, one process) |
|---|---|---|
| Private memory, idle | **6.0 MB** | 269 MB |
| Private memory, under load (avg / peak) | **17.3 / 18.8 MB** | 347 / 362 MB |
| Private memory, idle after | **7.8 MB** | 327 MB |
| Working set, idle / peak | 8.7 / 21.7 MB | 58 / 112 MB |
| CPU under load / idle | 0.21% / 0% | 0.75% / 0–0.05% |
| Relay latency p50 / p95 / p99 | 0.82 / 4.96 / 15.5 ms | 0.94 / 2.82 / 8.1 ms |
| Converged pages | 10/10, and 10/10 read back from SQLite after unload | 10/10 |
| Also needed | nothing (SQLite is in the 2.85 MB binary) | Postgres: 30 → 72 MB during the run |

The Rust p95/p99 latency is higher because every update is written to SQLite synchronously on the
single runtime thread. Batching writes or moving them to a blocking thread is the obvious fix;
it was out of scope here.

## C/D. GPUI prototype vs the restored SvelteKit app in Tauri

- **GPUI** (`gpui-editor/`): the 200-block fixture page in a yrs document plus a 5,000-entry
  sortable DataTable. 20.2 MB exe. Screenshots: `results/gpui-page.png`, `results/gpui-table.png`.
- **Tauri** (`tauri-baseline/`): the SvelteKit app restored from history into `apps/frontend`
  (production build via `vite preview`), talking to the Bun backend, showing the same page
  (seeded with the same 200 blocks) and a database with the same 5,000 entries. 4.5 MB exe plus
  the system WebView2. Screenshot: `results/tauri-svelte-page.png`.
- Same run for both (`run-ui.ps1`): 10 s settle, 60 s idle, 60 s typing ~8 chars/s into block 2,
  30 s idle. Typing goes through each app's own text-input path (GPUI: the input's
  `replace_text_in_range`, the path OS typing and IME use; Tauri: `execCommand('insertText')`),
  so no keystrokes were sent to the desktop. In both apps the typed text landed in the document
  (Tauri: ~490 chars synced to the backend).

| Private memory (MB) | GPUI | Tauri + SvelteKit | Ratio |
|---|---|---|---|
| Empty window | — | 158 | |
| Page, idle | **91.4** | 206.7 (peak 245.7) | 0.44× |
| Page, typing | **91.5** | 227.5 (peak 240.9) | 0.40× |
| Page, idle after | **91.6** | 224.8 | 0.41× |
| Table (5,000 rows), idle | **79.9** | 755.1 (peak 855.1) | 0.11× |

| Working set (MB) | GPUI | Tauri + SvelteKit |
|---|---|---|
| Empty window | — | 301 |
| Page, idle / typing | **69.5 / 69.8** | 380 / 395 (peak 407) |
| Table, idle | **67.7** | 900 (peak 1,004) |

| CPU (% of one core) | GPUI | Tauri + SvelteKit |
|---|---|---|
| Page, idle | 0.08 (caret blink) | 0.10 |
| Page, typing | 1.21 | 1.06 |
| Table, idle | 0.00 | 0.15 |

Processes: GPUI 1, Tauri 7 (app + WebView2 browser, GPU, network, utility and renderer).

Read these with care:
- **The table gap is mostly the web app's own fault.** The restored `TableView.svelte` renders
  every row (`{#each rows}`, no virtualization); GPUI's DataTable only draws visible rows. A
  virtualized web table would be far smaller (not measured). Even so, an *empty* Tauri window
  (158 MB private) costs more than GPUI with a full page open.
- **The Tauri side is the full app** (sidebar, workspace tree, presence, search); the GPUI side is
  a prototype with only the page and the table. A complete GPUI app will grow, though its
  memory stayed flat while typing and switching views.
- GPUI's private memory is mostly GPU/DirectX allocations and stays flat; its working set is the
  smaller number. The 20 MB exe is larger than Tauri's, which leans on the preinstalled WebView2.
- CPU while typing is similar (~1% of one core) for both. Both apps may throttle painting when
  covered by other windows, which was the case for parts of these runs.

## GPUI editor checks (`gpui-editor --selftest`, `results/gpui-selftest.json`)

10/10 passed:

1. typing reaches the yrs document
2. Enter at the end splits the block and moves the caret into the new one
3. Backspace at the start merges into the previous block, caret at the join
4. undo restores the merged block (yrs UndoManager over the page, so splits/merges undo too)
5. redo merges again
6. a remote peer typing at the *start* of the focused block 10 times while the user types at the
   end: caret kept 10/10 (yrs StickyIndex), text contiguous
7. IME composition (marked text) is not written to the document
8. committed IME text is written
9. emoji + a remote edit keeps the caret (UTF-16 sticky index vs byte cursor)
10. local document and remote replica converge

**Not verified by the spike, needs a two-minute manual check:** real key routing (Enter,
Backspace, arrows, Ctrl+Z/Y go through a capture-phase key handler that the scripted test calls
directly) and the actual Windows IME (Japanese/Chinese input method) on top of the input path that
check 7–8 exercise. Windows would not give the test window the foreground while other apps were in
use, so OS-level keystrokes were not sent. To check by hand:

```powershell
spike\gpui-editor\target\release\gpui-editor.exe
```

Click a block, type, press Enter, Backspace at the start of a block, Up/Down at the edges, Ctrl+Z /
Ctrl+Y, Ctrl+R (remote peer types into your block), then switch to a Japanese IME and type.

Not covered by the prototype at all: slash menu, drag to reorder, selection across blocks, paste
from HTML, board and gallery views, clicking at a position inside an unfocused block (the caret
goes to the end).

## Styling (follow-up)

The prototype was restyled to check how far GPUI's look can be taken. Screenshots:
`results/style-page-light.png`, `results/style-page-dark-remote.png`,
`results/style-table-clay.png`, `results/style-table-dark.png`.

- `gpui-editor/src/style.rs` holds Leyra's own palette (light/dark, 4 accents, fonts) and maps it
  onto gpui-kit's theme, so kit components (DataTable, text input, buttons, scrollbars) follow it.
  Switching mode or accent repaints live, no restart.
- Everything else is drawn by our own code with Tailwind-style methods on `div()`: sidebar, title
  bar contents, page header, block gutter with hover handle, todo checkboxes (they toggle
  `props.done` in yrs), status pills, owner avatars, priority bars, the appearance switcher.
- One kit `Button` keeps its behaviour but has its shape overridden on that instance.
- Cost: 88 MB private on both views (was 80–92 MB), exe 20.4 MB, idle CPU unchanged. The editor
  self-test still passes 10/10.
- One workaround: the kit's multi-line input keeps a 10px inner padding even with its frame off,
  so the focused block is shifted back by 10px.

## Reproduce

```powershell
# A
bun spike/yrs-compat/js/gen.ts
cargo run --manifest-path spike/Cargo.toml -p yrs-compat
bun spike/yrs-compat/js/verify.ts
# B (Rust; the Bun run needs the backend + Postgres, see run-b.ps1)
cargo build --release --manifest-path spike/Cargo.toml -p core-footprint
pwsh spike/core-footprint/run-b.ps1 -Target rust
# C/D
cargo build --release --manifest-path spike/gpui-editor/Cargo.toml
cargo build --release --manifest-path spike/tauri-baseline/Cargo.toml
pwsh spike/run-ui.ps1 -App gpui -View page
spike\gpui-editor\target\release\gpui-editor.exe --selftest spike\.data\selftest.json
```

The Tauri runs need Postgres (Docker `leyra-spike-pg` on port 55432), the Bun backend
(`bun apps/backend/src/main.ts` with the root `.env`), `bunx vite preview --port 4173` in
`apps/frontend`, and `bun spike/tauri-baseline/seed.ts` once.
