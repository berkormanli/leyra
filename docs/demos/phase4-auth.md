# Phase 4 — Permissions & auth hardening

- Access tokens expire after 15 minutes; the browser refreshes silently via the httpOnly `leyra_refresh` cookie, which rotates on every use. Replaying an old refresh token revokes the whole session family.
- Changing your password (Settings → My account) signs out every other session.
- Cookie-authenticated writes require the `x-leyra-client` header (CSRF guard); login/magic-link endpoints are rate limited.
- Roles: viewer < commenter < editor < admin < owner. Only owners grant ownership; the last owner can't leave.
- Settings → *Audit log* (admins) lists logins, membership changes, page/database/file/automation operations.

Tests: `apps/backend/tests/{auth,workspaces}.test.ts`.
