# Phase 3 — Database engine MVP

1. Open **Tasks** (seeded) or create a database from the sidebar.
2. Table view: click a cell to edit (select options can be created inline), `+` adds a property (10 types), header menu renames/changes type/sorts/hides/deletes.
3. *New* creates an entry and opens the side drawer with all properties.
4. *Board* groups by a select/checkbox property — drag cards between columns; *Gallery* shows cards with a chosen text field.
5. Embed the database in a page with `/database`.

API walk-through: see `docs/manual-verification.md` §5. Tests: `apps/backend/tests/databases.test.ts`, `pulsar-hub/products/leyra/tests/database-views.test.ts` (pulsar-hub).
