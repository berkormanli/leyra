-- Phase 2-6 schema completion: auth hardening, uniqueness needed by upserts, page hierarchy,
-- optimistic versions, numeric delta sequences, audit trail, templates, file lifecycle.

-- users: email/password auth
ALTER TABLE "users" ADD COLUMN IF NOT EXISTS "password_hash" text;

-- memberships: one membership per user per workspace
DELETE FROM "memberships" a USING "memberships" b
  WHERE a.ctid < b.ctid AND a.workspace_id = b.workspace_id AND a.user_id = b.user_id;
CREATE UNIQUE INDEX IF NOT EXISTS "memberships_workspace_user_idx" ON "memberships" ("workspace_id", "user_id");

-- pages: hierarchy, icon, trash, optimistic version column
ALTER TABLE "pages" ADD COLUMN IF NOT EXISTS "parent_id" uuid REFERENCES "pages"("id") ON DELETE CASCADE;
ALTER TABLE "pages" ADD COLUMN IF NOT EXISTS "icon" text;
ALTER TABLE "pages" ADD COLUMN IF NOT EXISTS "position" text NOT NULL DEFAULT '0';
ALTER TABLE "pages" ADD COLUMN IF NOT EXISTS "version" integer NOT NULL DEFAULT 1;
ALTER TABLE "pages" ADD COLUMN IF NOT EXISTS "archived_at" timestamptz;
CREATE INDEX IF NOT EXISTS "pages_workspace_idx" ON "pages" ("workspace_id");
CREATE INDEX IF NOT EXISTS "pages_parent_idx" ON "pages" ("parent_id");

-- databases
ALTER TABLE "databases" ADD COLUMN IF NOT EXISTS "icon" text;
ALTER TABLE "databases" ADD COLUMN IF NOT EXISTS "version" integer NOT NULL DEFAULT 1;
ALTER TABLE "databases" ADD COLUMN IF NOT EXISTS "archived_at" timestamptz;
CREATE INDEX IF NOT EXISTS "databases_workspace_idx" ON "databases" ("workspace_id");

-- entries
ALTER TABLE "db_entries" ADD COLUMN IF NOT EXISTS "position" text NOT NULL DEFAULT '0';
ALTER TABLE "db_entries" ADD COLUMN IF NOT EXISTS "created_by" uuid REFERENCES "users"("id") ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS "db_entries_db_idx" ON "db_entries" ("db_id");
CREATE INDEX IF NOT EXISTS "db_properties_db_idx" ON "db_properties" ("db_id");
DELETE FROM "db_entry_properties" a USING "db_entry_properties" b
  WHERE a.ctid < b.ctid AND a.entry_id = b.entry_id AND a.property_id = b.property_id;
CREATE UNIQUE INDEX IF NOT EXISTS "db_entry_properties_entry_property_idx" ON "db_entry_properties" ("entry_id", "property_id");
CREATE UNIQUE INDEX IF NOT EXISTS "relations_from_to_property_idx" ON "relations" ("from_entry_id", "to_entry_id", "property_id");

-- views: upsert targets
DELETE FROM "db_views" a USING "db_views" b
  WHERE a.ctid < b.ctid AND a.db_id = b.db_id AND a.name = b.name;
CREATE UNIQUE INDEX IF NOT EXISTS "db_views_db_name_idx" ON "db_views" ("db_id", "name");
DELETE FROM "db_view_preferences" a USING "db_view_preferences" b
  WHERE a.ctid < b.ctid AND a.user_id = b.user_id AND a.db_id = b.db_id;
CREATE UNIQUE INDEX IF NOT EXISTS "db_view_preferences_user_db_idx" ON "db_view_preferences" ("user_id", "db_id");

-- files: lifecycle + thumbnail placeholder
ALTER TABLE "files" ADD COLUMN IF NOT EXISTS "status" text NOT NULL DEFAULT 'ready';
ALTER TABLE "files" ADD COLUMN IF NOT EXISTS "thumbnail_key" text;
CREATE UNIQUE INDEX IF NOT EXISTS "files_storage_key_idx" ON "files" ("storage_key");
CREATE INDEX IF NOT EXISTS "files_workspace_idx" ON "files" ("workspace_id");

-- resource-level permissions
CREATE UNIQUE INDEX IF NOT EXISTS "permissions_user_resource_idx" ON "permissions" ("user_id", "resource_type", "resource_id");

-- versions: generic resource (page|database) + payload
ALTER TABLE "versions" DROP CONSTRAINT IF EXISTS "versions_resource_id_fkey";
ALTER TABLE "versions" ADD COLUMN IF NOT EXISTS "data" jsonb DEFAULT null;
ALTER TABLE "versions" ADD COLUMN IF NOT EXISTS "created_by" uuid REFERENCES "users"("id") ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS "versions_resource_idx" ON "versions" ("resource_type", "resource_id", "created_at");

-- delta store keyed by doc id + numeric seq
ALTER TABLE "page_updates" ALTER COLUMN "seq" TYPE bigint USING "seq"::bigint;
ALTER TABLE "database_updates" ALTER COLUMN "seq" TYPE bigint USING "seq"::bigint;
CREATE UNIQUE INDEX IF NOT EXISTS "page_updates_page_seq_idx" ON "page_updates" ("page_id", "seq");
CREATE UNIQUE INDEX IF NOT EXISTS "database_updates_db_seq_idx" ON "database_updates" ("db_id", "seq");

CREATE INDEX IF NOT EXISTS "blocks_page_idx" ON "blocks" ("page_id");

-- auth hardening
CREATE TABLE IF NOT EXISTS "refresh_tokens" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "user_id" uuid NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "token_hash" text NOT NULL UNIQUE,
  "family_id" uuid NOT NULL,
  "expires_at" timestamptz NOT NULL,
  "revoked_at" timestamptz,
  "replaced_by" uuid,
  "user_agent" text,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS "refresh_tokens_family_idx" ON "refresh_tokens" ("family_id");

CREATE TABLE IF NOT EXISTS "magic_links" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "user_id" uuid NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "token_hash" text NOT NULL UNIQUE,
  "expires_at" timestamptz NOT NULL,
  "used_at" timestamptz,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

-- audit trail
CREATE TABLE IF NOT EXISTS "audit_logs" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "workspace_id" uuid REFERENCES "workspaces"("id") ON DELETE CASCADE,
  "actor_id" uuid REFERENCES "users"("id") ON DELETE SET NULL,
  "action" text NOT NULL,
  "resource_type" text NOT NULL,
  "resource_id" text,
  "metadata" jsonb NOT NULL DEFAULT '{}',
  "ip" text,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS "audit_logs_workspace_created_idx" ON "audit_logs" ("workspace_id", "created_at");

-- templates
CREATE TABLE IF NOT EXISTS "page_templates" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "workspace_id" uuid NOT NULL REFERENCES "workspaces"("id") ON DELETE CASCADE,
  "name" text NOT NULL,
  "description" text NOT NULL DEFAULT '',
  "icon" text,
  "title" text NOT NULL DEFAULT 'Untitled',
  "blocks" jsonb NOT NULL DEFAULT '[]',
  "created_by" uuid REFERENCES "users"("id") ON DELETE SET NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
