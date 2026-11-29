import { json, notFound, optionalInt, optionalString, optionalUuid, requireString, badRequest } from "../http";
import { workspacesService } from "../modules/workspaces/workspaces";
import { membershipsService } from "../modules/workspaces/memberships";
import { permissionsService } from "../modules/permissions/service";
import { audit } from "../modules/audit/service";
import { templatesService } from "../modules/templates/service";
import { pagesService } from "../modules/workspaces/pages";
import { databasesService } from "../modules/workspaces/databases";
import { notifyRoom } from "../modules/events";
import { workspaceDocId } from "@leyra/shared";
import { authed, type App } from "./context";

export const registerWorkspaceRoutes = (app: App) => {
  app.get("/api/v1/workspaces", authed(({ auth }) => workspacesService.listForUser(auth.userId)));

  app.post(
    "/api/v1/workspaces",
    authed(async ({ auth, body, ip }) => {
      const name = requireString(body, "name", { max: 80 });
      const workspace = await workspacesService.create(name, auth.userId, optionalString(body, "slug", 48));
      await audit.record({ workspaceId: workspace.id, actorId: auth.userId, action: "workspace.create", resourceType: "workspace", resourceId: workspace.id, ip });
      return json(workspace, 201);
    })
  );

  app.get(
    "/api/v1/workspaces/:id",
    authed(async ({ auth, params }) => {
      const id = optionalUuid(params.id, "id")!;
      const role = await permissionsService.requireWorkspaceRole(id, auth.userId, "viewer");
      const workspace = await workspacesService.get(id);
      if (!workspace) throw notFound("workspace");
      return { ...workspace, role };
    })
  );

  /** Sidebar payload: page tree + databases in one call. */
  app.get(
    "/api/v1/workspaces/:id/tree",
    authed(async ({ auth, params }) => {
      const id = optionalUuid(params.id, "id")!;
      const role = await permissionsService.requireWorkspaceRole(id, auth.userId, "viewer");
      const [pages, databases] = await Promise.all([pagesService.list(id), databasesService.list(id)]);
      return { role, pages, databases };
    })
  );

  app.patch(
    "/api/v1/workspaces/:id",
    authed(async ({ auth, params, body, ip }) => {
      const id = optionalUuid(params.id, "id")!;
      await permissionsService.requireWorkspaceRole(id, auth.userId, "admin");
      const updated = await workspacesService.update(id, { name: optionalString(body, "name", 80) });
      await audit.record({ workspaceId: id, actorId: auth.userId, action: "workspace.update", resourceType: "workspace", resourceId: id, metadata: { name: updated.name }, ip });
      await notifyRoom({ room: workspaceDocId(id), event: "changed", reason: "workspace.updated" });
      return updated;
    })
  );

  app.delete(
    "/api/v1/workspaces/:id",
    authed(async ({ auth, params, ip }) => {
      const id = optionalUuid(params.id, "id")!;
      await permissionsService.requireWorkspaceRole(id, auth.userId, "owner");
      await workspacesService.remove(id);
      await audit.record({ actorId: auth.userId, action: "workspace.delete", resourceType: "workspace", resourceId: id, ip });
      return { deleted: true };
    })
  );

  // ---- members ----
  app.get(
    "/api/v1/workspaces/:id/members",
    authed(async ({ auth, params }) => {
      const id = optionalUuid(params.id, "id")!;
      await permissionsService.requireWorkspaceRole(id, auth.userId, "viewer");
      return membershipsService.list(id);
    })
  );

  app.post(
    "/api/v1/workspaces/:id/members",
    authed(async ({ auth, params, body, ip }) => {
      const id = optionalUuid(params.id, "id")!;
      const actorRole = await permissionsService.requireWorkspaceRole(id, auth.userId, "admin");
      const member = await membershipsService.invite(id, actorRole, {
        userId: optionalUuid(body.userId, "userId"),
        email: optionalString(body, "email", 254),
        role: optionalString(body, "role", 20)
      });
      await audit.record({ workspaceId: id, actorId: auth.userId, action: "member.invite", resourceType: "membership", resourceId: member.userId, metadata: { role: member.role, email: member.email }, ip });
      return json(member, 201);
    })
  );

  app.post(
    "/api/v1/workspaces/:id/members/:userId/role",
    authed(async ({ auth, params, body, ip }) => {
      const id = optionalUuid(params.id, "id")!;
      const userId = optionalUuid(params.userId, "userId")!;
      const actorRole = await permissionsService.requireWorkspaceRole(id, auth.userId, "admin");
      const role = requireString(body, "role", { max: 20 });
      const updated = await membershipsService.changeRole(id, actorRole, userId, role);
      await audit.record({ workspaceId: id, actorId: auth.userId, action: "member.role_change", resourceType: "membership", resourceId: userId, metadata: { role }, ip });
      return updated;
    })
  );

  app.delete(
    "/api/v1/workspaces/:id/members/:userId",
    authed(async ({ auth, params, ip }) => {
      const id = optionalUuid(params.id, "id")!;
      const userId = optionalUuid(params.userId, "userId")!;
      const actorRole = await permissionsService.requireWorkspaceRole(id, auth.userId, "viewer");
      const removed = await membershipsService.remove(id, { userId: auth.userId, role: actorRole }, userId);
      await audit.record({ workspaceId: id, actorId: auth.userId, action: userId === auth.userId ? "member.leave" : "member.remove", resourceType: "membership", resourceId: userId, ip });
      return removed;
    })
  );

  // ---- audit ----
  app.get(
    "/api/v1/workspaces/:id/audit",
    authed(async ({ auth, params, query }) => {
      const id = optionalUuid(params.id, "id")!;
      await permissionsService.requireWorkspaceRole(id, auth.userId, "admin");
      const before = query.before ? new Date(query.before) : undefined;
      if (before && Number.isNaN(before.getTime())) throw badRequest("before must be a date");
      return audit.list(id, { limit: optionalInt(query.limit, "limit", { min: 1, max: 200 }), before });
    })
  );

  // ---- templates ----
  app.get(
    "/api/v1/workspaces/:id/templates",
    authed(async ({ auth, params }) => {
      const id = optionalUuid(params.id, "id")!;
      await permissionsService.requireWorkspaceRole(id, auth.userId, "viewer");
      return templatesService.list(id);
    })
  );

  app.post(
    "/api/v1/workspaces/:id/templates",
    authed(async ({ auth, params, body, ip }) => {
      const id = optionalUuid(params.id, "id")!;
      await permissionsService.requireWorkspaceRole(id, auth.userId, "editor");
      const pageId = optionalUuid(body.pageId, "pageId");
      if (!pageId) throw badRequest("pageId required");
      const { page } = await permissionsService.requirePage(pageId, auth.userId, "viewer");
      if (page.workspaceId !== id) throw badRequest("page belongs to another workspace");
      const template = await templatesService.createFromPage(id, page, {
        name: optionalString(body, "name", 100),
        description: optionalString(body, "description", 500),
        userId: auth.userId
      });
      await audit.record({ workspaceId: id, actorId: auth.userId, action: "template.create", resourceType: "template", resourceId: template.id, ip });
      return json(template, 201);
    })
  );

  app.delete(
    "/api/v1/workspaces/:id/templates/:templateId",
    authed(async ({ auth, params, ip }) => {
      const id = optionalUuid(params.id, "id")!;
      const templateId = optionalUuid(params.templateId, "templateId")!;
      await permissionsService.requireWorkspaceRole(id, auth.userId, "editor");
      const removed = await templatesService.remove(id, templateId);
      await audit.record({ workspaceId: id, actorId: auth.userId, action: "template.delete", resourceType: "template", resourceId: templateId, ip });
      return removed;
    })
  );

  // ---- trash ----
  app.get(
    "/api/v1/workspaces/:id/trash",
    authed(async ({ auth, params }) => {
      const id = optionalUuid(params.id, "id")!;
      await permissionsService.requireWorkspaceRole(id, auth.userId, "viewer");
      const archived = await pagesService.list(id, { archived: true });
      const archivedIds = new Set(archived.map((p) => p.id));
      // Only show the top-most archived page of each archived subtree.
      return archived.filter((p) => !p.parentId || !archivedIds.has(p.parentId));
    })
  );

  return app;
};
