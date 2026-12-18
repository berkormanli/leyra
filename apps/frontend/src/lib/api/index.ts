import { toBase64, type AutomationAction, type AutomationTrigger, type BlockNode, type DbEntry, type DbProperty, type PluginManifest, type ViewConfig } from "@leyra/shared";
import { api, type TokenResponse } from "./client";
import type {
  AuditEvent,
  Database,
  DatabaseDetail,
  DbView,
  FileRecord,
  Member,
  Page,
  PageSummary,
  PageVersion,
  SearchResult,
  Template,
  User,
  Workspace
} from "./types";

export * from "./types";
export { api, ApiError } from "./client";

const q = (params: Record<string, string | number | undefined>) => {
  const search = new URLSearchParams();
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== "") search.set(k, String(v));
  const s = search.toString();
  return s ? `?${s}` : "";
};

export const authApi = {
  register: (body: { email: string; password: string; name?: string }) => api.post<TokenResponse>("/api/v1/auth/register", body, { noRefresh: true }),
  login: (body: { email: string; password: string }) => api.post<TokenResponse>("/api/v1/auth/login", body, { noRefresh: true }),
  magic: (email: string) => api.post<{ status: string; devLink?: string }>("/api/v1/auth/magic", { email }, { noRefresh: true }),
  verifyMagic: (token: string) => api.post<TokenResponse>("/api/v1/auth/magic/verify", { token }, { noRefresh: true }),
  logout: () => api.post("/api/v1/auth/logout", {}, { noRefresh: true }),
  me: () => api.get<User>("/api/v1/auth/me"),
  updateMe: (body: { name?: string; currentPassword?: string; newPassword?: string }) => api.patch<User>("/api/v1/auth/me", body)
};

export const workspacesApi = {
  list: () => api.get<Workspace[]>("/api/v1/workspaces"),
  create: (name: string) => api.post<Workspace>("/api/v1/workspaces", { name }),
  get: (id: string) => api.get<Workspace>(`/api/v1/workspaces/${id}`),
  tree: (id: string) => api.get<{ role: Workspace["role"]; pages: PageSummary[]; databases: Database[] }>(`/api/v1/workspaces/${id}/tree`),
  update: (id: string, body: { name: string }) => api.patch<Workspace>(`/api/v1/workspaces/${id}`, body),
  remove: (id: string) => api.del(`/api/v1/workspaces/${id}`),
  members: (id: string) => api.get<Member[]>(`/api/v1/workspaces/${id}/members`),
  invite: (id: string, email: string, role: string) => api.post<Member>(`/api/v1/workspaces/${id}/members`, { email, role }),
  changeRole: (id: string, userId: string, role: string) => api.post<Member>(`/api/v1/workspaces/${id}/members/${userId}/role`, { role }),
  removeMember: (id: string, userId: string) => api.del(`/api/v1/workspaces/${id}/members/${userId}`),
  audit: (id: string, before?: string) => api.get<AuditEvent[]>(`/api/v1/workspaces/${id}/audit${q({ before, limit: 100 })}`),
  templates: (id: string) => api.get<Template[]>(`/api/v1/workspaces/${id}/templates`),
  saveTemplate: (id: string, pageId: string, name: string, description = "") =>
    api.post<Template>(`/api/v1/workspaces/${id}/templates`, { pageId, name, description }),
  deleteTemplate: (id: string, templateId: string) => api.del(`/api/v1/workspaces/${id}/templates/${templateId}`),
  trash: (id: string) => api.get<PageSummary[]>(`/api/v1/workspaces/${id}/trash`)
};

export const pagesApi = {
  create: (body: { workspaceId: string; title?: string; parentId?: string | null; templateId?: string; icon?: string | null }) =>
    api.post<PageSummary>("/api/v1/pages", body),
  get: (id: string) => api.get<Page>(`/api/v1/pages/${id}`),
  update: (id: string, body: { title?: string; icon?: string | null; parentId?: string | null; position?: string; version?: number }) =>
    api.patch<PageSummary>(`/api/v1/pages/${id}`, body),
  archive: (id: string) => api.del(`/api/v1/pages/${id}`),
  destroy: (id: string) => api.del(`/api/v1/pages/${id}?permanent=true`),
  restore: (id: string) => api.post(`/api/v1/pages/${id}/restore`),
  blocks: (id: string) => api.get<BlockNode[]>(`/api/v1/pages/${id}/blocks`),
  exportUrl: (id: string) => `${api.baseUrl}/api/v1/pages/${id}/export`,
  exportMarkdown: (id: string) => api.get<string>(`/api/v1/pages/${id}/export`),
  versions: (id: string) => api.get<PageVersion[]>(`/api/v1/pages/${id}/versions`),
  saveVersion: (id: string, label?: string) => api.post<PageVersion>(`/api/v1/pages/${id}/versions`, { label }),
  version: (id: string, versionId: string) => api.get<PageVersion & { plaintext: string }>(`/api/v1/pages/${id}/versions/${versionId}`),
  restoreVersion: (id: string, versionId: string) => api.post<BlockNode[]>(`/api/v1/pages/${id}/versions/${versionId}/restore`)
};

export const databasesApi = {
  list: (workspaceId: string) => api.get<Database[]>(`/api/v1/databases${q({ workspaceId })}`),
  create: (workspaceId: string, name: string) => api.post<Database>("/api/v1/databases", { workspaceId, name }),
  get: (id: string) => api.get<DatabaseDetail>(`/api/v1/databases/${id}`),
  update: (id: string, body: { name?: string; icon?: string | null }) => api.patch<Database>(`/api/v1/databases/${id}`, body),
  remove: (id: string) => api.del(`/api/v1/databases/${id}`),
  entries: (id: string, opts: { viewId?: string; config?: ViewConfig } = {}) =>
    api.get<DbEntry[]>(`/api/v1/databases/${id}/entries${q({ viewId: opts.viewId, config: opts.config ? JSON.stringify(opts.config) : undefined })}`),
  addEntry: (id: string, body: { title?: string; values?: Record<string, unknown> }) => api.post<DbEntry>(`/api/v1/databases/${id}/entries`, body),
  updateEntry: (id: string, entryId: string, body: { title?: string; values?: Record<string, unknown> }) =>
    api.patch<DbEntry>(`/api/v1/databases/${id}/entries/${entryId}`, body),
  removeEntry: (id: string, entryId: string) => api.del(`/api/v1/databases/${id}/entries/${entryId}`),
  addProperty: (id: string, body: { name: string; type: string; config?: Record<string, unknown> }) => api.post<DbProperty>(`/api/v1/databases/${id}/properties`, body),
  updateProperty: (id: string, propertyId: string, body: { name?: string; type?: string; config?: Record<string, unknown> }) =>
    api.patch<DbProperty>(`/api/v1/databases/${id}/properties/${propertyId}`, body),
  removeProperty: (id: string, propertyId: string) => api.del(`/api/v1/databases/${id}/properties/${propertyId}`),
  views: (id: string) => api.get<{ views: DbView[]; preferredViewId?: string }>(`/api/v1/databases/${id}/views`),
  saveView: (id: string, body: { name: string; type: string; config: ViewConfig }) => api.post<DbView>(`/api/v1/databases/${id}/views`, body),
  updateView: (id: string, viewId: string, body: { name?: string; type?: string; config?: ViewConfig }) => api.patch<DbView>(`/api/v1/databases/${id}/views/${viewId}`, body),
  removeView: (id: string, viewId: string) => api.del(`/api/v1/databases/${id}/views/${viewId}`),
  selectView: (id: string, viewId: string) => api.post(`/api/v1/databases/${id}/views/${viewId}/select`)
};

export interface Automation {
  id: string;
  dbId: string;
  name: string;
  enabled: boolean;
  trigger: AutomationTrigger;
  actions: AutomationAction[];
  updatedAt: string;
}

export interface AutomationRun {
  id: string;
  entryId: string | null;
  status: "success" | "error" | "skipped";
  error: string | null;
  createdAt: string;
}

export const automationsApi = {
  list: (dbId: string) => api.get<Automation[]>(`/api/v1/databases/${dbId}/automations`),
  create: (dbId: string, body: { name: string; trigger: AutomationTrigger; actions: AutomationAction[]; enabled?: boolean }) =>
    api.post<Automation>(`/api/v1/databases/${dbId}/automations`, body),
  update: (id: string, body: Partial<Pick<Automation, "name" | "enabled" | "trigger" | "actions">>) => api.patch<Automation>(`/api/v1/automations/${id}`, body),
  remove: (id: string) => api.del(`/api/v1/automations/${id}`),
  runs: (id: string) => api.get<AutomationRun[]>(`/api/v1/automations/${id}/runs`)
};

export interface InstalledPlugin {
  id: string;
  name: string;
  version: string;
  manifest: PluginManifest;
  enabled: boolean;
  sha256: string;
  size: number;
  createdAt: string;
}

export interface PluginRunResult {
  status: "success" | "error" | "timeout";
  durationMs: number;
  logs: string[];
  actions: Array<{ action: unknown; raw: string; outcome: string; error?: string }>;
  error?: string;
}

export interface PluginRun extends PluginRunResult {
  id: string;
  event: string;
  createdAt: string;
}

export const pluginsApi = {
  list: (workspaceId: string) => api.get<InstalledPlugin[]>(`/api/v1/workspaces/${workspaceId}/plugins`),
  install: (workspaceId: string, manifest: unknown, wasm: Uint8Array) =>
    api.post<InstalledPlugin>(`/api/v1/workspaces/${workspaceId}/plugins`, { manifest, wasm: toBase64(wasm) }),
  update: (id: string, body: { enabled?: boolean; manifest?: unknown }) => api.patch<InstalledPlugin>(`/api/v1/plugins/${id}`, body),
  remove: (id: string) => api.del(`/api/v1/plugins/${id}`),
  run: (id: string, opts: { dryRun?: boolean; payload?: unknown } = {}) => api.post<PluginRunResult>(`/api/v1/plugins/${id}/run`, opts),
  runs: (id: string) => api.get<PluginRun[]>(`/api/v1/plugins/${id}/runs`)
};

export const filesApi = {
  list: (workspaceId: string) => api.get<FileRecord[]>(`/api/v1/files${q({ workspaceId })}`),
  get: (id: string) => api.get<FileRecord>(`/api/v1/files/${id}`),
  download: (id: string) => api.get<{ url: string; expiresAt: number }>(`/api/v1/files/${id}/download`),
  contentUrl: (id: string) => `${api.baseUrl}/api/v1/files/${id}/content`,
  remove: (id: string) => api.del(`/api/v1/files/${id}`),
  /** sign → PUT to storage → finalize (TECHNICAL_SOURCE_OF_TRUTH.md §8). */
  upload: async (workspaceId: string, file: File, onProgress?: (fraction: number) => void): Promise<FileRecord> => {
    const signed = await api.post<{ url: string; key: string; headers: Record<string, string> }>("/api/v1/files/sign", {
      workspaceId,
      filename: file.name,
      mime: file.type || "application/octet-stream",
      size: file.size
    });
    await new Promise<void>((resolve, reject) => {
      const xhr = new XMLHttpRequest();
      xhr.open("PUT", signed.url);
      for (const [k, v] of Object.entries(signed.headers)) xhr.setRequestHeader(k, v);
      xhr.upload.onprogress = (e) => e.lengthComputable && onProgress?.(e.loaded / e.total);
      xhr.onload = () => (xhr.status < 300 ? resolve() : reject(new Error(`upload failed (${xhr.status})`)));
      xhr.onerror = () => reject(new Error("upload failed: storage unreachable"));
      xhr.send(file);
    });
    return api.post<FileRecord>("/api/v1/files/metadata", { workspaceId, key: signed.key, name: file.name });
  }
};

export const searchApi = {
  search: (query: string, workspaceId?: string) => api.get<SearchResult>(`/api/v1/search${q({ q: query, workspaceId, limit: 20 })}`)
};
