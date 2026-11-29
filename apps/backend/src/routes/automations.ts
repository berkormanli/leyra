import { json, optionalString, requireString, requireUuid } from "../http";
import { automationsService } from "../modules/automations/service";
import { permissionsService } from "../modules/permissions/service";
import { audit } from "../modules/audit/service";
import { authed, type App } from "./context";

export const registerAutomationRoutes = (app: App) => {
  app.get(
    "/api/v1/databases/:id/automations",
    authed(async ({ auth, params }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "viewer");
      return automationsService.list(database.id);
    })
  );

  app.post(
    "/api/v1/databases/:id/automations",
    authed(async ({ auth, params, body, ip }) => {
      const { database } = await permissionsService.requireDatabase(requireUuid(params.id, "id"), auth.userId, "editor");
      const automation = await automationsService.create(database, {
        name: requireString(body, "name", { max: 120 }),
        trigger: body.trigger,
        actions: body.actions,
        enabled: typeof body.enabled === "boolean" ? body.enabled : undefined,
        userId: auth.userId
      });
      await audit.record({ workspaceId: database.workspaceId, actorId: auth.userId, action: "automation.create", resourceType: "database", resourceId: database.id, metadata: { automationId: automation.id, name: automation.name }, ip });
      return json(automation, 201);
    })
  );

  const load = async (id: string, userId: string, min: "viewer" | "editor") => {
    const automation = await automationsService.get(requireUuid(id, "automationId"));
    await permissionsService.requireDatabase(automation.dbId, userId, min);
    return automation;
  };

  app.patch(
    "/api/v1/automations/:automationId",
    authed(async ({ auth, params, body, ip }) => {
      const automation = await load(params.automationId, auth.userId, "editor");
      const updated = await automationsService.update(automation, {
        name: optionalString(body, "name", 120),
        trigger: body.trigger,
        actions: body.actions,
        enabled: typeof body.enabled === "boolean" ? body.enabled : undefined
      });
      await audit.record({ workspaceId: automation.workspaceId, actorId: auth.userId, action: "automation.update", resourceType: "database", resourceId: automation.dbId, metadata: { automationId: automation.id }, ip });
      return updated;
    })
  );

  app.delete(
    "/api/v1/automations/:automationId",
    authed(async ({ auth, params, ip }) => {
      const automation = await load(params.automationId, auth.userId, "editor");
      await automationsService.remove(automation.id);
      await audit.record({ workspaceId: automation.workspaceId, actorId: auth.userId, action: "automation.delete", resourceType: "database", resourceId: automation.dbId, metadata: { automationId: automation.id }, ip });
      return { deleted: true };
    })
  );

  app.get(
    "/api/v1/automations/:automationId/runs",
    authed(async ({ auth, params }) => {
      const automation = await load(params.automationId, auth.userId, "viewer");
      return automationsService.runs(automation.id);
    })
  );

  return app;
};
