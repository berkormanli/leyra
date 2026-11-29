import { redirect } from "@sveltejs/kit";
import type { LayoutLoad } from "./$types";
import { restoreSession } from "$lib/stores/session";

/** Auth guard for every workspace route: restores the session from the refresh cookie. */
export const load: LayoutLoad = async ({ url }) => {
  const state = await restoreSession();
  if (state.status !== "authenticated") {
    redirect(307, `/login?next=${encodeURIComponent(url.pathname + url.search)}`);
  }
  return { user: state.user };
};
