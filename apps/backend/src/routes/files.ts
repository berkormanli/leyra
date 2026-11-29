import { badRequest, json, notFound, optionalString, requireString, requireUuid } from "../http";
import { filesService } from "../modules/files/service";
import { permissionsService } from "../modules/permissions/service";
import { audit } from "../modules/audit/service";
import { authed, type App } from "./context";

export const registerFileRoutes = (app: App) => {
  app.post(
    "/api/v1/files/sign",
    authed(async ({ auth, body }) => {
      const workspaceId = requireUuid(body.workspaceId, "workspaceId");
      await permissionsService.requireWorkspaceRole(workspaceId, auth.userId, "editor");
      if (typeof body.size !== "number") throw badRequest("size required");
      return filesService.signUpload({
        workspaceId,
        filename: requireString(body, "filename", { max: 255 }),
        mime: requireString(body, "mime", { max: 255 }),
        size: body.size,
        userId: auth.userId
      });
    })
  );

  app.post(
    "/api/v1/files/metadata",
    authed(async ({ auth, body, ip }) => {
      const workspaceId = requireUuid(body.workspaceId, "workspaceId");
      await permissionsService.requireWorkspaceRole(workspaceId, auth.userId, "editor");
      const record = await filesService.finalize(workspaceId, requireString(body, "key", { max: 600 }), { name: optionalString(body, "name", 255) });
      await audit.record({ workspaceId, actorId: auth.userId, action: "file.upload", resourceType: "file", resourceId: record.id, metadata: { name: record.name, size: record.size }, ip });
      return record;
    })
  );

  app.get(
    "/api/v1/files",
    authed(async ({ auth, query }) => {
      const workspaceId = requireUuid(query.workspaceId, "workspaceId");
      await permissionsService.requireWorkspaceRole(workspaceId, auth.userId, "viewer");
      return filesService.list(workspaceId);
    })
  );

  const loadFile = async (id: string, userId: string, min: "viewer" | "editor") => {
    const record = await filesService.get(requireUuid(id, "id"));
    if (!record || record.status !== "ready") throw notFound("file");
    await permissionsService.requireWorkspaceRole(record.workspaceId, userId, min);
    return record;
  };

  app.get("/api/v1/files/:id", authed(async ({ auth, params }) => loadFile(params.id, auth.userId, "viewer")));

  app.get(
    "/api/v1/files/:id/download",
    authed(async ({ auth, params }) => filesService.signDownload(await loadFile(params.id, auth.userId, "viewer")))
  );

  /** Redirects to a short-lived signed URL; usable directly as <img src> (cookie auth). */
  app.get(
    "/api/v1/files/:id/content",
    authed(async ({ auth, params }) => {
      const signed = filesService.signDownload(await loadFile(params.id, auth.userId, "viewer"));
      return new Response(null, { status: 302, headers: { location: signed.url, "cache-control": "private, max-age=60" } });
    })
  );

  /** Legacy key-based download signing. */
  app.post(
    "/api/v1/files/sign-download",
    authed(async ({ auth, body }) => {
      const workspaceId = requireUuid(body.workspaceId, "workspaceId");
      await permissionsService.requireWorkspaceRole(workspaceId, auth.userId, "viewer");
      const record = await filesService.getByKey(workspaceId, requireString(body, "key", { max: 600 }));
      if (!record || record.status !== "ready") throw notFound("file");
      return filesService.signDownload(record);
    })
  );

  app.delete(
    "/api/v1/files/:id",
    authed(async ({ auth, params, ip }) => {
      const record = await loadFile(params.id, auth.userId, "editor");
      await filesService.remove(record.id);
      await audit.record({ workspaceId: record.workspaceId, actorId: auth.userId, action: "file.delete", resourceType: "file", resourceId: record.id, metadata: { name: record.name }, ip });
      return json({ deleted: true });
    })
  );

  return app;
};
