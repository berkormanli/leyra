import type { PageLoad } from "./$types";

export const load: PageLoad = ({ params, url }) => ({
  params,
  viewId: url.searchParams.get("viewId") ?? undefined,
  entryId: url.searchParams.get("entry") ?? undefined
});
