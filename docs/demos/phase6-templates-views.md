# Phase 6 — Templates + saved views

1. The template button next to *New page* in the sidebar opens the template gallery (meeting notes, project brief, to-do, technical doc) plus your workspace templates.
2. Page menu → *Save as template* adds the current page to the gallery for everyone in the workspace.
3. In a database, add views (table / board / gallery), configure *Filter / Sort*, grouping and visible properties — editors persist configs for everyone; viewers' tweaks stay local.
4. Your last selected view is remembered per database; other members see “Alex switched to Board · 10:32”.

Tests: `crates/leyra-server/parity/{pages,databases}.test.ts`, `crates/leyra-app/src/database/model.rs`, `crates/leyra-app/src/selftest.rs`.
