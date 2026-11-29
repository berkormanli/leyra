import { MeiliSearch } from "meilisearch";
import { config } from "../../config";
import { logger } from "../../logger";

export const PAGES_INDEX = "pages";
export const ENTRIES_INDEX = "db_entries";

export interface SearchDoc {
  id: string;
  workspaceId: string;
  [key: string]: unknown;
}

export interface SearchQuery {
  filter?: string;
  limit: number;
  offset: number;
}

export interface SearchResponse {
  hits: Array<SearchDoc & { _rankingScore?: number; _formatted?: Record<string, unknown> }>;
  estimatedTotalHits: number;
}

export interface SearchClient {
  ensureIndexes(): Promise<void>;
  upsert(index: string, docs: SearchDoc[]): Promise<void>;
  remove(index: string, ids: string[]): Promise<void>;
  removeByFilter(index: string, filter: string): Promise<void>;
  search(index: string, q: string, query: SearchQuery): Promise<SearchResponse>;
  healthy(): Promise<boolean>;
}

export class MeiliSearchClient implements SearchClient {
  private client = new MeiliSearch({ host: config.search.host, apiKey: config.search.apiKey });
  private ready: Promise<void> | null = null;

  ensureIndexes() {
    this.ready ??= (async () => {
      for (const [uid, filterable] of [
        [PAGES_INDEX, ["workspaceId", "id", "parentId"]],
        [ENTRIES_INDEX, ["workspaceId", "dbId", "id"]]
      ] as const) {
        await this.client.createIndex(uid, { primaryKey: "id" }).catch(() => undefined);
        await this.client.index(uid).updateSettings({
          filterableAttributes: [...filterable],
          sortableAttributes: ["updatedAt"],
          searchableAttributes: uid === PAGES_INDEX ? ["title", "plaintext", "tags"] : ["title", "text"]
        });
      }
    })().catch((err) => {
      this.ready = null;
      throw err;
    });
    return this.ready;
  }

  async upsert(index: string, docs: SearchDoc[]) {
    await this.ensureIndexes();
    await this.client.index(index).updateDocuments(docs);
  }

  async remove(index: string, ids: string[]) {
    await this.ensureIndexes();
    await this.client.index(index).deleteDocuments(ids);
  }

  async removeByFilter(index: string, filter: string) {
    await this.ensureIndexes();
    await this.client.index(index).deleteDocuments({ filter });
  }

  async search(index: string, q: string, query: SearchQuery): Promise<SearchResponse> {
    await this.ensureIndexes();
    const res = await this.client.index(index).search(q, {
      filter: query.filter,
      limit: query.limit,
      offset: query.offset,
      showRankingScore: true,
      attributesToCrop: ["plaintext", "text"],
      cropLength: 24,
      attributesToHighlight: ["title"],
      highlightPreTag: "<mark>",
      highlightPostTag: "</mark>"
    });
    return { hits: res.hits as SearchResponse["hits"], estimatedTotalHits: res.estimatedTotalHits ?? res.hits.length };
  }

  async healthy() {
    try {
      await this.client.health();
      return true;
    } catch {
      return false;
    }
  }
}

/** In-memory implementation used by tests and when SEARCH_ENABLED=false. */
export class MemorySearchClient implements SearchClient {
  indexes = new Map<string, Map<string, SearchDoc>>();
  private idx(name: string) {
    let found = this.indexes.get(name);
    if (!found) {
      found = new Map();
      this.indexes.set(name, found);
    }
    return found;
  }
  async ensureIndexes() {}
  async upsert(index: string, docs: SearchDoc[]) {
    const target = this.idx(index);
    for (const doc of docs) target.set(doc.id, { ...(target.get(doc.id) ?? {}), ...doc });
  }
  async remove(index: string, ids: string[]) {
    for (const id of ids) this.idx(index).delete(id);
  }
  async removeByFilter(index: string, filter: string) {
    const match = filter.match(/^(\w+) = "([^"]+)"$/);
    if (!match) return;
    for (const [id, doc] of this.idx(index)) if (String(doc[match[1]]) === match[2]) this.idx(index).delete(id);
  }
  async search(index: string, q: string, query: SearchQuery): Promise<SearchResponse> {
    const terms = q.toLowerCase().split(/\s+/).filter(Boolean);
    const allowed = parseSimpleFilter(query.filter);
    const hits = Array.from(this.idx(index).values()).filter((doc) => {
      if (allowed && !allowed(doc)) return false;
      const haystack = JSON.stringify(doc).toLowerCase();
      return terms.every((t) => haystack.includes(t));
    });
    return { hits: hits.slice(query.offset, query.offset + query.limit), estimatedTotalHits: hits.length };
  }
  async healthy() {
    return true;
  }
}

/** Understands the filters produced by `buildAccessFilter` (`a IN [..] OR b IN [..]`). */
const parseSimpleFilter = (filter?: string) => {
  if (!filter) return null;
  const clauses = filter.split(" OR ").map((clause) => {
    const m = clause.trim().replace(/^\(|\)$/g, "").match(/^(\w+) IN \[(.*)\]$/);
    if (!m) return () => false;
    const values = m[2].split(",").map((v) => v.trim().replace(/^"|"$/g, "")).filter(Boolean);
    return (doc: SearchDoc) => values.includes(String(doc[m[1]]));
  });
  return (doc: SearchDoc) => clauses.some((c) => c(doc));
};

let active: SearchClient = config.search.enabled ? new MeiliSearchClient() : new MemorySearchClient();

export const searchClient = () => active;
export const setSearchClient = (client: SearchClient) => {
  active = client;
};

export const safeSearchCall = async <T>(label: string, fn: () => Promise<T>): Promise<T | null> => {
  try {
    return await fn();
  } catch (err) {
    logger.warn(`search ${label} failed`, { error: String(err) });
    return null;
  }
};
