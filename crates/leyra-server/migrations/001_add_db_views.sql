DO $$ BEGIN
  CREATE TYPE "db_view_type" AS ENUM ('table','board','gallery');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

CREATE TABLE IF NOT EXISTS "db_views" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "db_id" uuid NOT NULL REFERENCES "databases"("id") ON DELETE CASCADE,
  "name" text NOT NULL DEFAULT 'Default',
  "type" "db_view_type" NOT NULL DEFAULT 'table',
  "config" jsonb NOT NULL DEFAULT '{}',
  "position" text NOT NULL DEFAULT '0',
  "created_at" timestamptz NOT NULL DEFAULT now()
);

CREATE TABLE IF NOT EXISTS "db_view_preferences" (
  "id" uuid PRIMARY KEY DEFAULT gen_random_uuid(),
  "user_id" uuid NOT NULL REFERENCES "users"("id") ON DELETE CASCADE,
  "db_id" uuid NOT NULL REFERENCES "databases"("id") ON DELETE CASCADE,
  "view_id" uuid NOT NULL REFERENCES "db_views"("id") ON DELETE CASCADE,
  "updated_at" timestamptz NOT NULL DEFAULT now()
);
