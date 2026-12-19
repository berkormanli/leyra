# Phase 2 — Workspace & page system

1. On the sign-in screen → *Sign up*; create a workspace — it comes with a *Getting started* page.
2. Sidebar: `+` creates a page, hovering a page offers *add a page inside* and *move to trash*, dragging a page onto another makes it a subpage; breadcrumbs follow the hierarchy.
3. *Settings & members*: invite `teammate@example.com` as *viewer* — they sign in with an email link (MailHog :8025 with the compose stack; paste the link on the sign-in screen, or use the development link it shows) and can read but not edit.
4. Page menu (•••): page history, export as Markdown, save as template, move to trash; *Trash* restores or deletes forever.
5. *Share* (admins): give a guest access to a single page and its subpages.

Tests: `crates/leyra-server/parity/{workspaces,pages}.test.ts`, `crates/leyra-app/src/selftest.rs`.
