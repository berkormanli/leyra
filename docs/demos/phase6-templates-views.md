# Phase 6 — Templates + saved views

1. Sidebar *☰* opens the template gallery (meeting notes, project brief, to-do, technical doc) plus your workspace templates.
2. Page menu → *Save as template* adds the current page to the gallery for everyone in the workspace.
3. In a database, add views (`+ table / board / gallery`), configure *Filter / Sort*, grouping and visible properties — editors persist configs for everyone; viewers' tweaks stay local (IndexedDB).
4. Your last selected view is remembered per database; other members see “Alex switched to Board · 10:32”.

Tests: `apps/backend/tests/{pages,databases}.test.ts`, `pulsar-hub/products/leyra/tests/database-views.test.ts` (pulsar-hub).
