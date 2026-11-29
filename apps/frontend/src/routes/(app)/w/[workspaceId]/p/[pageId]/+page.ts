import { error } from "@sveltejs/kit";
import type { PageLoad } from "./$types";
import { pagesApi, ApiError } from "$lib/api";
import { withOfflineCache } from "$lib/offline/db";

export const load: PageLoad = async ({ params }) => {
  try {
    const page = await withOfflineCache(`page:${params.pageId}`, () => pagesApi.get(params.pageId));
    return { params, page };
  } catch (err) {
    if (err instanceof ApiError && (err.status === 404 || err.status === 403)) error(404, "Page not found");
    throw err;
  }
};
