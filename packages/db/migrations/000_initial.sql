CREATE TABLE IF NOT EXISTS "workspaces" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "name" text NOT NULL,
  "slug" text NOT NULL UNIQUE,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "users" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "email" text NOT NULL UNIQUE,
  "name" text,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "memberships" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "workspace_id" uuid NOT NULL REFERENCES "workspaces"("id") ON DELETE CASCADE,
  "user_id" uuid NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "role" text NOT NULL DEFAULT 'editor',
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "pages" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "workspace_id" uuid NOT NULL REFERENCES "workspaces"("id") ON DELETE CASCADE,
  "title" text NOT NULL DEFAULT 'Untitled',
  "snapshot" jsonb DEFAULT null,
  "created_by" uuid REFERENCES "users"("id"),
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "blocks" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "page_id" uuid NOT NULL REFERENCES "pages"("id") ON DELETE CASCADE,
  "parent_id" uuid REFERENCES "blocks"("id") ON DELETE CASCADE,
  "type" text NOT NULL,
  "props" jsonb NOT NULL DEFAULT '{}',
  "position" text NOT NULL DEFAULT '0',
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "databases" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "workspace_id" uuid NOT NULL REFERENCES "workspaces"("id") ON DELETE CASCADE,
  "name" text NOT NULL DEFAULT 'Untitled',
  "snapshot" jsonb DEFAULT null,
  "updated_at" timestamptz NOT NULL DEFAULT now(),
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "db_properties" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "db_id" uuid NOT NULL REFERENCES "databases"("id") ON DELETE CASCADE,
  "name" text NOT NULL,
  "type" text NOT NULL,
  "config" jsonb NOT NULL DEFAULT '{}',
  "position" text NOT NULL DEFAULT '0'
);

CREATE TABLE IF NOT EXISTS "db_entries" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "db_id" uuid NOT NULL REFERENCES "databases"("id") ON DELETE CASCADE,
  "title" text NOT NULL DEFAULT 'Untitled',
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "db_entry_properties" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "entry_id" uuid NOT NULL REFERENCES "db_entries"("id") ON DELETE CASCADE,
  "property_id" uuid NOT NULL REFERENCES "db_properties"("id") ON DELETE CASCADE,
  "value" jsonb DEFAULT null
);

CREATE TABLE IF NOT EXISTS "relations" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "from_entry_id" uuid NOT NULL REFERENCES "db_entries"("id") ON DELETE CASCADE,
  "to_entry_id" uuid NOT NULL REFERENCES "db_entries"("id") ON DELETE CASCADE,
  "property_id" uuid NOT NULL REFERENCES "db_properties"("id") ON DELETE CASCADE
);

CREATE TABLE IF NOT EXISTS "files" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "workspace_id" uuid NOT NULL REFERENCES "workspaces"("id") ON DELETE CASCADE,
  "name" text NOT NULL,
  "mime" text NOT NULL,
  "size" integer NOT NULL,
  "storage_key" text NOT NULL,
  "uploaded_by" uuid REFERENCES "users"("id"),
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "permissions" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "workspace_id" uuid NOT NULL REFERENCES "workspaces"("id") ON DELETE CASCADE,
  "user_id" uuid NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "resource_type" text NOT NULL,
  "resource_id" uuid,
  "role" text NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "versions" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "resource_type" text NOT NULL,
  "resource_id" uuid NOT NULL,
  "revision" text NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "page_updates" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "page_id" uuid NOT NULL REFERENCES "pages"("id") ON DELETE CASCADE,
  "client_id" text NOT NULL,
  "seq" text NOT NULL,
  "update" bytea NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "database_updates" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "db_id" uuid NOT NULL REFERENCES "databases"("id") ON DELETE CASCADE,
  "client_id" text NOT NULL,
  "seq" text NOT NULL,
  "update" bytea NOT NULL,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
