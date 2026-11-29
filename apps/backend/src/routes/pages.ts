import { blocksToMarkdown, hasRole, isRole, markdownToBlocks } from "@leyra/shared";
import { badRequest, forbidden, json, optionalString, optionalUuid, requireString, requireUuid } from "../http";
import { normalizeBlocks, pagesService } from "../modules/workspaces/pages";
import { permissionsService } from "../modules/permissions/service";
import { membershipsService } from "../modules/workspaces/memberships";
import { templatesService } from "../modules/templates/service";
import { docStore } from "../modules/docs/store";
import { audit } from "../modules/audit/service";
import { authed, type App } from "./context";

const optionalIcon = (value: unknown) => (value === null ? null : typeof value === "string" ? value.slice(0, 16) : undefined);

export const registerPageRoutes = (app: App) => {
  app.get(
    "/api/v1/pages",
    authed(async ({ auth, query }) => {
      const workspaceId = requireUuid(query.workspaceId, "workspaceId");
      await permissionsService.requireWorkspaceRole(workspaceId, auth.userId, "viewer");
      return pagesService.list(workspaceId, { archived: query.archived === "true" });
    })
  );

  app.post(
    "/api/v1/pages",
    authed(async ({ auth, body, ip }) => {
      const workspaceId = requireUuid(body.workspaceId, "workspaceId");
      await permissionsService.requireWorkspaceRole(workspaceId, auth.userId, "editor");
      const templateId = optionalString(body, "templateId", 100);
      const template = templateId ? await templatesService.resolve(workspaceId, templateId) : null;
      const blocks = body.blocks !== undefined ? normalizeBlocks(body.blocks) : typeof body.markdown === "string" ? markdownToBlocks(body.markdown) : template?.blocks;
      const page = await pagesService.create({
        workspaceId,
        title: optionalString(body, "title", 200) ?? template?.title,
        icon: optionalIcon(body.icon) ?? template?.icon ?? null,
        parentId: optionalUuid(body.parentId, "parentId"),
        userId: auth.userId,
        blocks
      });
      await audit.record({ workspaceId, actorId: auth.userId, action: "page.create", resourceType: "page", resourceId: page.id, metadata: { title: page.title, templateId }, ip });
      return json(page, 201);
    })
  );

  app.get(
    "/api/v1/pages/:id",
    authed(async ({ auth, params }) => {
      const { page, role } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "viewer");
      const { snapshot: _snapshot, ...meta } = page;
      void _snapshot;
      return { ...meta, role };
    })
  );

  app.patch(
    "/api/v1/pages/:id",
    authed(async ({ auth, params, body, ip }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "editor");
      const updated = await pagesService.update(page, {
        title: optionalString(body, "title", 200),
        icon: optionalIcon(body.icon),
        parentId: body.parentId === null ? null : optionalUuid(body.parentId, "parentId"),
        position: optionalString(body, "position", 40),
        version: typeof body.version === "number" ? body.version : undefined
      });
      await audit.record({ workspaceId: page.workspaceId, actorId: auth.userId, action: "page.update", resourceType: "page", resourceId: page.id, metadata: { fields: Object.keys(body) }, ip });
      return updated;
    })
  );

  /** Soft delete (trash). `?permanent=true` deletes the page and its subpages for good (admins or the creator). */
  app.delete(
    "/api/v1/pages/:id",
    authed(async ({ auth, params, query, ip }) => {
      const { page, role } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "editor");
      if (query.permanent === "true") {
        if (!hasRole(role, "admin") && page.createdBy !== auth.userId) throw forbidden("only admins or the page creator can delete permanently");
        const result = await pagesService.destroy(page);
        await audit.record({ workspaceId: page.workspaceId, actorId: auth.userId, action: "page.delete", resourceType: "page", resourceId: page.id, metadata: { title: page.title }, ip });
        return result;
      }
      const result = await pagesService.archive(page);
      await audit.record({ workspaceId: page.workspaceId, actorId: auth.userId, action: "page.archive", resourceType: "page", resourceId: page.id, metadata: { title: page.title }, ip });
      return result;
    })
  );

  app.post(
    "/api/v1/pages/:id/restore",
    authed(async ({ auth, params, ip }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "editor");
      const result = await pagesService.restore(page);
      await audit.record({ workspaceId: page.workspaceId, actorId: auth.userId, action: "page.restore", resourceType: "page", resourceId: page.id, ip });
      return result;
    })
  );

  // ---- blocks (REST view of the Yjs document) ----
  app.get(
    "/api/v1/pages/:id/blocks",
    authed(async ({ auth, params }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "viewer");
      return docStore.readPageBlocks(page.id);
    })
  );

  app.post(
    "/api/v1/pages/:id/blocks",
    authed(async ({ auth, params, body, ip }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "editor");
      const mode = body.mode === "replace" ? "replace" : "append";
      const blocks = typeof body.markdown === "string" ? markdownToBlocks(body.markdown) : normalizeBlocks(body.blocks);
      const result = await docStore.applyPageBlocks(page.id, blocks, mode, auth.userId);
      await audit.record({ workspaceId: page.workspaceId, actorId: auth.userId, action: `page.blocks_${mode}`, resourceType: "page", resourceId: page.id, metadata: { count: blocks.length }, ip });
      return result.blocks;
    })
  );

  app.get(
    "/api/v1/pages/:id/export",
    authed(async ({ auth, params, query }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "viewer");
      const blocks = await docStore.readPageBlocks(page.id);
      if (query.format === "json") return { title: page.title, blocks };
      const markdown = `# ${page.title}\n\n${blocksToMarkdown(blocks)}\n`;
      const filename = `${page.title.replace(/[^\w.-]+/g, "_").slice(0, 60) || "page"}.md`;
      return new Response(markdown, {
        headers: { "content-type": "text/markdown; charset=utf-8", "content-disposition": `attachment; filename="${filename}"` }
      });
    })
  );

  // ---- versions ----
  app.get(
    "/api/v1/pages/:id/versions",
    authed(async ({ auth, params }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "viewer");
      return pagesService.listVersions(page.id);
    })
  );

  app.post(
    "/api/v1/pages/:id/versions",
    authed(async ({ auth, params, body }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "editor");
      const version = await docStore.createVersion(page.id, auth.userId, optionalString(body, "label", 120));
      return json({ id: version.id, revision: version.revision, createdAt: version.createdAt }, 201);
    })
  );

  app.get(
    "/api/v1/pages/:id/versions/:versionId",
    authed(async ({ auth, params }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "viewer");
      const version = await pagesService.getVersion(page.id, requireUuid(params.versionId, "versionId"));
      return { id: version.id, revision: version.revision, createdAt: version.createdAt, plaintext: (version.data as { plaintext?: string } | null)?.plaintext ?? "" };
    })
  );

  app.post(
    "/api/v1/pages/:id/versions/:versionId/restore",
    authed(async ({ auth, params, ip }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "editor");
      const version = await pagesService.getVersion(page.id, requireUuid(params.versionId, "versionId"));
      const state = (version.data as { state?: string } | null)?.state;
      if (!state) throw badRequest("version has no content");
      const result = await docStore.restoreVersion(page.id, state, auth.userId);
      await audit.record({ workspaceId: page.workspaceId, actorId: auth.userId, action: "page.version_restore", resourceType: "page", resourceId: page.id, metadata: { versionId: version.id }, ip });
      return result.blocks;
    })
  );

  // ---- resource-level sharing ----
  app.get(
    "/api/v1/pages/:id/permissions",
    authed(async ({ auth, params }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "admin");
      return permissionsService.listGrants("page", page.id);
    })
  );

  app.post(
    "/api/v1/pages/:id/permissions",
    authed(async ({ auth, params, body, ip }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "admin");
      const role = requireString(body, "role", { max: 20 });
      if (!isRole(role) || role === "owner") throw badRequest("invalid role");
      const user = await membershipsService.resolveUser({ userId: optionalUuid(body.userId, "userId"), email: optionalString(body, "email", 254) });
      const grant = await permissionsService.grant(page.workspaceId, "page", page.id, user.id, role);
      await audit.record({ workspaceId: page.workspaceId, actorId: auth.userId, action: "permission.grant", resourceType: "page", resourceId: page.id, metadata: { userId: user.id, role }, ip });
      return json(grant, 201);
    })
  );

  app.delete(
    "/api/v1/pages/:id/permissions/:userId",
    authed(async ({ auth, params, ip }) => {
      const { page } = await permissionsService.requirePage(requireUuid(params.id, "id"), auth.userId, "admin");
      const userId = requireUuid(params.userId, "userId");
      const removed = await permissionsService.revoke("page", page.id, userId);
      await audit.record({ workspaceId: page.workspaceId, actorId: auth.userId, action: "permission.revoke", resourceType: "page", resourceId: page.id, metadata: { userId }, ip });
      return removed ?? { revoked: false };
    })
  );

  return app;
};
