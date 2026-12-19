-- Phase 8: sandboxed WebAssembly plugins installed per workspace, and their run log.
CREATE TABLE IF NOT EXISTS "plugins" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "workspace_id" uuid NOT NULL REFERENCES "workspaces"("id") ON DELETE CASCADE,
  "name" text NOT NULL,
  "version" text NOT NULL,
  "manifest" jsonb NOT NULL,
  "wasm" bytea NOT NULL,
  "sha256" text NOT NULL,
  "enabled" boolean NOT NULL DEFAULT true,
  "created_by" uuid REFERENCES "users"("id") ON DELETE SET NULL,
  "created_at" timestamptz NOT NULL DEFAULT now(),
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS "plugins_workspace_name_idx" ON "plugins" ("workspace_id", "name");

CREATE TABLE IF NOT EXISTS "plugin_runs" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "plugin_id" uuid NOT NULL REFERENCES "plugins"("id") ON DELETE CASCADE,
  "event" text NOT NULL,
  "status" text NOT NULL,
  "duration_ms" integer NOT NULL DEFAULT 0,
  "logs" jsonb NOT NULL DEFAULT '[]',
  "actions" jsonb NOT NULL DEFAULT '[]',
  "error" text,
  "created_at" timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS "plugin_runs_plugin_idx" ON "plugin_runs" ("plugin_id", "created_at");
