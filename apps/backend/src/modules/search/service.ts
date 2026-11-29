import { isUuid } from "@leyra/shared";
import { forbidden } from "../../http";
import { permissionsService } from "../permissions/service";
import { ENTRIES_INDEX, PAGES_INDEX, searchClient } from "./client";

const quoteList = (ids: string[]) => ids.filter(isUuid).map((id) => `"${id}"`).join(", ");

/**
 * Builds a Meilisearch filter restricted to what the caller may read: every workspace they belong to,
 * plus pages/databases shared with them directly. Only uuids are interpolated (no injection).
 */
export const buildAccessFilter = (opts: {
  workspaceIds: string[];
  grantedIds?: string[];
  grantedField?: "id" | "dbId";
}): string | null => {
  const clauses: string[] = [];
  if (opts.workspaceIds.length > 0) clauses.push(`workspaceId IN [${quoteList(opts.workspaceIds)}]`);
  if (opts.grantedIds && opts.grantedIds.length > 0) clauses.push(`${opts.grantedField ?? "id"} IN [${quoteList(opts.grantedIds)}]`);
  return clauses.length > 0 ? clauses.join(" OR ") : null;
};

export interface SearchHit {
  id: string;
  kind: "page" | "entry";
  title: string;
  snippet?: string;
  workspaceId: string;
  dbId?: string;
  dbName?: string;
  icon?: string | null;
  score?: number;
  updatedAt?: number;
}

export class SearchService {
  async query(userId: string, q: string, opts: { workspaceId?: string; limit?: number; offset?: number } = {}) {
    const limit = Math.min(Math.max(opts.limit ?? 20, 1), 50);
    const offset = Math.max(opts.offset ?? 0, 0);
    let workspaceIds = await permissionsService.workspaceIds(userId);
    const granted = await permissionsService.grantedResourceIds(userId);
    if (opts.workspaceId) {
      if (!workspaceIds.includes(opts.workspaceId)) throw forbidden("not a member of this workspace");
      workspaceIds = [opts.workspaceId];
    }
    const pageFilter = buildAccessFilter({ workspaceIds, grantedIds: opts.workspaceId ? [] : granted.pageIds, grantedField: "id" });
    const entryFilter = buildAccessFilter({ workspaceIds, grantedIds: opts.workspaceId ? [] : granted.dbIds, grantedField: "dbId" });
    if (!pageFilter && !entryFilter) return { hits: [], total: 0, query: q, limit, offset };
    try {
      const [pagesRes, entriesRes] = await Promise.all([
        pageFilter ? searchClient().search(PAGES_INDEX, q, { filter: pageFilter, limit, offset }) : null,
        entryFilter ? searchClient().search(ENTRIES_INDEX, q, { filter: entryFilter, limit, offset }) : null
      ]);
      const hits: SearchHit[] = [
        ...(pagesRes?.hits ?? []).map((h) => ({
          id: h.id,
          kind: "page" as const,
          title: String(h.title ?? "Untitled"),
          snippet: String((h._formatted?.plaintext as string | undefined) ?? h.plaintext ?? "").slice(0, 240),
          workspaceId: h.workspaceId,
          icon: (h.icon as string | null) ?? null,
          score: h._rankingScore,
          updatedAt: h.updatedAt as number | undefined
        })),
        ...(entriesRes?.hits ?? []).map((h) => ({
          id: h.id,
          kind: "entry" as const,
          title: String(h.title ?? "Untitled"),
          snippet: String((h._formatted?.text as string | undefined) ?? h.text ?? "").slice(0, 240),
          workspaceId: h.workspaceId,
          dbId: h.dbId as string,
          dbName: h.dbName as string | undefined,
          score: h._rankingScore,
          updatedAt: h.updatedAt as number | undefined
        }))
      ].sort((a, b) => (b.score ?? 0) - (a.score ?? 0));
      return {
        hits: hits.slice(0, limit),
        total: (pagesRes?.estimatedTotalHits ?? 0) + (entriesRes?.estimatedTotalHits ?? 0),
        query: q,
        limit,
        offset
      };
    } catch {
      return { hits: [], total: 0, query: q, limit, offset, error: "search_unavailable" };
    }
  }
}

export const searchService = new SearchService();
