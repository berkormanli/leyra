import { optionalInt, optionalUuid } from "../http";
import { searchService } from "../modules/search/service";
import { authed, type App } from "./context";

export const registerSearchRoutes = (app: App) => {
  app.get(
    "/api/v1/search",
    authed(async ({ auth, query }) => {
      const q = String(query.q ?? "").slice(0, 200);
      return searchService.query(auth.userId, q, {
        workspaceId: optionalUuid(query.workspaceId, "workspaceId"),
        limit: optionalInt(query.limit, "limit", { min: 1, max: 50 }),
        offset: optionalInt(query.offset, "offset", { min: 0, max: 10_000 })
      });
    })
  );
  return app;
};
