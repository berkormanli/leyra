import postgres from "postgres";
import { drizzle } from "drizzle-orm/postgres-js";
import * as schema from "@leyra/db/src/schema";
import { config } from "./config";

/** Shared postgres.js client (also used for LISTEN/NOTIFY). */
export const sql = postgres(config.databaseUrl, { prepare: true, max: 10, onnotice: () => {} });

export const db = drizzle(sql, { schema });
export type DB = typeof db;
export type Tx = Parameters<Parameters<DB["transaction"]>[0]>[0];

export const pingDb = async () => {
  try {
    await sql`select 1`;
    return true;
  } catch {
    return false;
  }
};

export const closeDb = () => sql.end({ timeout: 5 });
