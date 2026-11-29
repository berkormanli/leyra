import { pingDb } from "../db";
import { json } from "../http";
import { searchClient } from "../modules/search/client";
import { storage } from "../modules/files/storage";
import type { App } from "./context";

export const registerHealthRoutes = (app: App, service = "api") => {
  /** Liveness + dependency status. 200 when the database is reachable (search/storage are soft dependencies). */
  app.get("/health", async () => {
    const [dbOk, searchOk, storageOk] = await Promise.all([pingDb(), searchClient().healthy(), storage().healthy()]);
    return json(
      { status: dbOk ? "ok" : "degraded", service, checks: { db: dbOk, search: searchOk, storage: storageOk }, time: new Date().toISOString() },
      dbOk ? 200 : 503
    );
  });
  return app;
};
