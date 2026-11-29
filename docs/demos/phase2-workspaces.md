# Phase 2 — Workspace & page system

1. Sign up at `/login` → *Sign up*; create a workspace — it comes with a *Getting started* page.
2. Sidebar: `+` creates a page, hovering a page offers *add subpage* and *move to trash*; breadcrumbs follow the hierarchy.
3. *Settings & members*: invite `teammate@example.com` as *viewer* — they sign in with an email link (MailHog :8025, or the dev link shown on the login page) and can read but not edit.
4. Page menu (•••): export Markdown, page history, save as template, move to trash; *Trash* restores or deletes forever.
5. *Share* (admins): give a guest access to a single page and its subpages.

Tests: `apps/backend/tests/{workspaces,pages}.test.ts`, `tests/e2e/app.e2e.ts`.
