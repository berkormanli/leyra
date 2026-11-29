import { badRequest, json, optionalString, requireString, requireUuid } from "../http";
import { databasesService } from "../modules/workspaces/databases";
import { permissionsService } from "../modules/permissions/service";
import { audit } from "../modules/audit/service";
import type { ViewConfig } from "@leyra/shared";
import { authed, type App } from "./context";

const optionalObject = (value: unknown, name: string) => {
  if (value === undefined) return undefined;
  if (value === null || typeof value !== "object" || Array.isArray(value)) throw badRequest(`${name} must be an object`);
  return value as Record<string, unknown>;
};

export const registerDatabaseRoutes = (app: App) => {
  app.get(
    "/api/v1/databases",
    authed(async ({ auth, query }) => {
      const workspaceId = requireUuid(query.workspaceId, "workspaceId");
      await permissionsService.requireWorkspaceRole(workspaceId, auth.userId, "viewer");
      return databasesService.list(workspaceId);
    })
  );

  app.post(
    "/api/v1/databases",
    authed(async ({ auth, body, ip }) => {
      const workspaceId = requireUuid(body.workspaceId, "workspaceId");
      await permissionsService.requireWorkspaceRole(workspaceId, auth.userId, "editor");
      const database = await databasesService.create(workspaceId, { name: optionalString(body, "name", 200), icon: optionalString(body, "icon", 16) ?? null });
      await audit.record({ workspaceId, actorId: auth.userId, action: "database.create", resourceType: "database", resourceId: database.id, metadata: { name: database.name }, ip });
      return json(database, 201);
    })
  );

  /** Everything the database page needs in one round trip. */
  app.get(
    "/api/v1/databases/:id",
    authed(async ({ auth, params }) => {
      const { database, role } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "viewer");
      const [properties, views] = await Promise.all([
        databasesService.listProperties(database.id),
        databasesService.listViewsWithPreference(auth.userId, database.id)
      ]);
      const { snapshot: _s, ...meta } = database;
      void _s;
      return { ...meta, role, properties, views: views.views, preferredViewId: views.preferredViewId };
    })
  );

  app.patch(
    "/api/v1/databases/:id",
    authed(async ({ auth, params, body, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const updated = await databasesService.update(database, {
        name: optionalString(body, "name", 200),
        icon: body.icon === null ? null : optionalString(body, "icon", 16),
        version: typeof body.version === "number" ? body.version : undefined
      });
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "database.update", resourceType: "database", resourceId: database.id, ip });
      return updated;
    })
  );

  app.delete(
    "/api/v1/databases/:id",
    authed(async ({ auth, params, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      await databasesService.remove(database);
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "database.delete", resourceType: "database", resourceId: database.id, metadata: { name: database.name }, ip });
      return { deleted: true };
    })
  );

  // ---- properties ----
  app.get(
    "/api/v1/databases/:id/properties",
    authed(async ({ auth, params }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "viewer");
      return databasesService.listProperties(database.id);
    })
  );

  app.post(
    "/api/v1/databases/:id/properties",
    authed(async ({ auth, params, body, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const property = await databasesService.addProperty(database.id, {
        name: requireString(body, "name", { max: 100 }),
        type: requireString(body, "type", { max: 30 }),
        config: body.config
      });
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "property.create", resourceType: "database", resourceId: database.id, metadata: { propertyId: property.id, type: property.type }, ip });
      return json(property, 201);
    })
  );

  app.patch(
    "/api/v1/databases/:id/properties/:propertyId",
    authed(async ({ auth, params, body, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const property = await databasesService.updateProperty(database.id, requireUuid(params.propertyId, "propertyId"), {
        name: optionalString(body, "name", 100),
        type: optionalString(body, "type", 30),
        config: body.config,
        position: optionalString(body, "position", 40)
      });
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "property.update", resourceType: "database", resourceId: database.id, metadata: { propertyId: property.id }, ip });
      return property;
    })
  );

  app.delete(
    "/api/v1/databases/:id/properties/:propertyId",
    authed(async ({ auth, params, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const property = await databasesService.removeProperty(database.id, requireUuid(params.propertyId, "propertyId"));
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "property.delete", resourceType: "database", resourceId: database.id, metadata: { propertyId: property.id, name: property.name }, ip });
      return property;
    })
  );

  // ---- entries ----
  app.get(
    "/api/v1/databases/:id/entries",
    authed(async ({ auth, params, query }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "viewer");
      let config: ViewConfig | undefined;
      if (query.config) {
        try {
          config = JSON.parse(query.config) as ViewConfig;
        } catch {
          throw badRequest("config must be JSON");
        }
      }
      return databasesService.listEntries(database.id, { viewId: query.viewId ? requireUuid(query.viewId, "viewId") : undefined, config });
    })
  );

  app.post(
    "/api/v1/databases/:id/entries",
    authed(async ({ auth, params, body, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const entry = await databasesService.addEntry(database.id, {
        title: optionalString(body, "title", 500),
        values: optionalObject(body.values, "values"),
        userId: auth.userId
      });
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "entry.create", resourceType: "database", resourceId: database.id, metadata: { entryId: entry.id }, ip });
      return json(entry, 201);
    })
  );

  app.get(
    "/api/v1/databases/:id/entries/:entryId",
    authed(async ({ auth, params }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "viewer");
      return databasesService.getEntry(database.id, requireUuid(params.entryId, "entryId"));
    })
  );

  app.patch(
    "/api/v1/databases/:id/entries/:entryId",
    authed(async ({ auth, params, body, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const entry = await databasesService.updateEntry(database.id, requireUuid(params.entryId, "entryId"), {
        title: optionalString(body, "title", 500),
        values: optionalObject(body.values, "values"),
        position: optionalString(body, "position", 40)
      });
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "entry.update", resourceType: "database", resourceId: database.id, metadata: { entryId: entry.id }, ip });
      return entry;
    })
  );

  app.delete(
    "/api/v1/databases/:id/entries/:entryId",
    authed(async ({ auth, params, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const removed = await databasesService.removeEntry(database.id, requireUuid(params.entryId, "entryId"));
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "entry.delete", resourceType: "database", resourceId: database.id, metadata: { entryId: removed.id }, ip });
      return removed;
    })
  );

  // ---- views ----
  app.get(
    "/api/v1/databases/:id/views",
    authed(async ({ auth, params }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "viewer");
      return databasesService.listViewsWithPreference(auth.userId, database.id);
    })
  );

  app.post(
    "/api/v1/databases/:id/views",
    authed(async ({ auth, params, body, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const view = await databasesService.upsertView(database.id, {
        name: requireString(body, "name", { max: 100 }),
        type: requireString(body, "type", { max: 20 }),
        config: optionalObject(body.config, "config")
      });
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "view.save", resourceType: "database", resourceId: database.id, metadata: { viewId: view.id }, ip });
      return json(view, 201);
    })
  );

  const updateView = authed(async ({ auth, params, body, ip }) => {
    const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
    const view = await databasesService.updateView(database.id, requireUuid(params.viewId, "viewId"), {
      name: optionalString(body, "name", 100),
      type: optionalString(body, "type", 20),
      config: optionalObject(body.config, "config")
    });
    await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "view.update", resourceType: "database", resourceId: database.id, metadata: { viewId: view.id }, ip });
    return view;
  });
  app.patch("/api/v1/databases/:id/views/:viewId", updateView);
  // Backwards compatible alias used by earlier clients.
  app.post("/api/v1/databases/:id/views/:viewId", updateView);

  app.delete(
    "/api/v1/databases/:id/views/:viewId",
    authed(async ({ auth, params, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const removed = await databasesService.removeView(database.id, requireUuid(params.viewId, "viewId"));
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "view.delete", resourceType: "database", resourceId: database.id, metadata: { viewId: removed.id }, ip });
      return removed;
    })
  );

  app.post(
    "/api/v1/databases/:id/views/:viewId/select",
    authed(async ({ auth, params }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "viewer");
      return databasesService.setUserPreferredView(auth.userId, database.id, requireUuid(params.viewId, "viewId"));
    })
  );

  return app;
};
