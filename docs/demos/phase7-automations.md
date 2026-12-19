# Phase 7 — Automations

1. Open a database → *⚡ Automations* → *New automation*.
2. Example: *When an entry is created* → *Set a property* `Status` = `Todo`.
3. Example: *When an entry is updated*, only when `Priority` changes, *if* `Priority equals High` → *Create a page* `Incident: {{title}}`, or *Email a member*.
4. *Recent runs* shows successes and errors; toggles enable/disable. Automation writes never trigger other automations.

Tests: `crates/leyra-server/parity/automations.test.ts`, `crates/leyra-shared/src/automations.rs`, `crates/leyra-app/src/selftest.rs`.
