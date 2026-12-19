# Phase 4 — Permissions & auth hardening

- Access tokens expire after 15 minutes; the app refreshes silently with the refresh token kept in its session file (cookie clients use the httpOnly `leyra_refresh` cookie), which rotates on every use. Replaying an old refresh token revokes the whole session family.
- Changing your password (Settings → My account) signs out every other session.
- Cookie-authenticated writes require the `x-leyra-client` header (CSRF guard); login/magic-link endpoints are rate limited.
- Roles: viewer < commenter < editor < admin < owner. Only owners grant ownership; the last owner can't leave.
- Settings → *Audit log* (admins) lists logins, membership changes, page/database/file/automation operations.

Tests: `crates/leyra-server/parity/{auth,workspaces}.test.ts`.
