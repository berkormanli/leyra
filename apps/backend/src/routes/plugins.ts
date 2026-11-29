import { badRequest, json, requireUuid } from "../http";
import { pluginsService } from "../modules/plugins/service";
import { permissionsService } from "../modules/permissions/service";
import { audit } from "../modules/audit/service";
import { PLUGIN_LIMITS, fromBase64, type PluginEvent } from "@leyra/shared";
import { authed, type App } from "./context";

const decodeWasm = (value: unknown): Uint8Array | undefined => {
  if (value === undefined) return undefined;
  if (typeof value !== "string" || !value) throw badRequest("wasm must be a base64 string");
  if (value.length > Math.ceil((PLUGIN_LIMITS.maxModuleBytes * 4) / 3) + 4) throw badRequest(`module exceeds ${PLUGIN_LIMITS.maxModuleBytes} bytes`);
  return fromBase64(value);
};

/** Plugin management is restricted to workspace admins (plugins act on behalf of the workspace). */
export const registerPluginRoutes = (app: App) => {
  app.get(
    "/api/v1/workspaces/:id/plugins",
    authed(async ({ auth, params }) => {
      const id = requireUuid(params.id, "id");
      await permissionsService.requireWorkspaceRole(id, auth.userId, "admin");
      return pluginsService.list(id);
    })
  );

  app.post(
    "/api/v1/workspaces/:id/plugins",
    authed(async ({ auth, params, body, ip }) => {
      const id = requireUuid(params.id, "id");
      await permissionsService.requireWorkspaceRole(id, auth.userId, "admin");
      const wasm = decodeWasm(body.wasm);
      if (!wasm) throw badRequest("wasm required");
      const plugin = await pluginsService.install(id, { manifest: body.manifest, wasm, userId: auth.userId });
      await audit.record({ workspaceId: id, actorId: auth.userId, action: "plugin.install", resourceType: "plugin", resourceId: plugin.id, metadata: { name: plugin.name, version: plugin.version, sha256: plugin.sha256 }, ip });
      return json(plugin, 201);
    })
  );

  const load = async (pluginId: string, userId: string) => {
    const plugin = await pluginsService.get(requireUuid(pluginId, "pluginId"));
    await permissionsService.requireWorkspaceRole(plugin.workspaceId, userId, "admin");
    return plugin;
  };

  app.patch(
    "/api/v1/plugins/:pluginId",
    authed(async ({ auth, params, body, ip }) => {
      const plugin = await load(params.pluginId, auth.userId);
      const updated = await pluginsService.update(plugin, {
        enabled: typeof body.enabled === "boolean" ? body.enabled : undefined,
        manifest: body.manifest,
        wasm: decodeWasm(body.wasm)
      });
      await audit.record({ workspaceId: plugin.workspaceId, actorId: auth.userId, action: "plugin.update", resourceType: "plugin", resourceId: plugin.id, metadata: { fields: Object.keys(body) }, ip });
      return updated;
    })
  );

  app.delete(
    "/api/v1/plugins/:pluginId",
    authed(async ({ auth, params, ip }) => {
      const plugin = await load(params.pluginId, auth.userId);
      await pluginsService.remove(plugin.id);
      await audit.record({ workspaceId: plugin.workspaceId, actorId: auth.userId, action: "plugin.uninstall", resourceType: "plugin", resourceId: plugin.id, metadata: { name: plugin.name }, ip });
      return { deleted: true };
    })
  );

  /** Manual trigger (event "manual", optional payload); `dryRun` reports actions without applying them. */
  app.post(
    "/api/v1/plugins/:pluginId/run",
    authed(async ({ auth, params, body }) => {
      const plugin = await load(params.pluginId, auth.userId);
      if (!plugin.enabled) throw badRequest("plugin is disabled");
      const event: PluginEvent = "manual";
      return pluginsService.execute(plugin, event, { payload: body.payload }, { dryRun: body.dryRun === true });
    })
  );

  app.get(
    "/api/v1/plugins/:pluginId/runs",
    authed(async ({ auth, params }) => {
      const plugin = await load(params.pluginId, auth.userId);
      return pluginsService.runs(plugin.id);
    })
  );

  return app;
};
