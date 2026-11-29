import { error } from "@sveltejs/kit";
import type { LayoutLoad } from "./$types";
import { workspacesApi, ApiError, type Workspace } from "$lib/api";
import { withOfflineCache } from "$lib/offline/db";

export const load: LayoutLoad = async ({ params }) => {
  try {
    const [workspace, tree, all] = await Promise.all([
      withOfflineCache(`ws:${params.workspaceId}`, () => workspacesApi.get(params.workspaceId)),
      withOfflineCache(`ws:${params.workspaceId}:tree`, () => workspacesApi.tree(params.workspaceId)),
      withOfflineCache<Workspace[]>("workspaces", () => workspacesApi.list()).catch(() => [] as Workspace[])
    ]);
    return { workspace, tree, workspaces: all, offline: Boolean((tree as { _offline?: boolean })._offline) };
  } catch (err) {
    if (err instanceof ApiError && (err.status === 404 || err.status === 403)) error(404, "Workspace not found");
    throw err;
  }
};
