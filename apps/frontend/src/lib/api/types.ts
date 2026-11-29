import type { BlockNode, DbEntry, DbProperty, Role, ViewConfig, ViewType } from "@leyra/shared";

export interface User {
  id: string;
  email: string;
  name: string | null;
}

export interface Workspace {
  id: string;
  name: string;
  slug: string;
  role: Role;
  memberCount?: number;
  createdAt?: string;
  defaultPageId?: string;
}

export interface PageSummary {
  id: string;
  workspaceId: string;
  parentId: string | null;
  title: string;
  icon: string | null;
  position: string;
  version: number;
  archivedAt: string | null;
  updatedAt: string;
  createdAt: string;
  createdBy: string | null;
}

export interface Page extends PageSummary {
  role: Role;
}

export interface Database {
  id: string;
  workspaceId: string;
  name: string;
  icon: string | null;
  version: number;
  updatedAt: string;
  createdAt: string;
}

export interface DbView {
  id: string;
  dbId: string;
  name: string;
  type: ViewType;
  config: ViewConfig;
  position: string;
}

export interface DatabaseDetail extends Database {
  role: Role;
  properties: DbProperty[];
  views: DbView[];
  preferredViewId?: string;
}

export interface Member {
  id: string;
  userId: string;
  email: string;
  name: string | null;
  role: Role;
  createdAt: string;
}

export interface FileRecord {
  id: string;
  workspaceId: string;
  name: string;
  mime: string;
  size: number;
  storageKey: string;
  status: string;
  createdAt: string;
}

export interface AuditEvent {
  id: string;
  action: string;
  resourceType: string;
  resourceId: string | null;
  metadata: Record<string, unknown>;
  actorId: string | null;
  actorEmail: string | null;
  actorName: string | null;
  createdAt: string;
}

export interface Template {
  id: string;
  name: string;
  description: string;
  icon: string | null;
  title: string;
  builtin: boolean;
  blockCount: number;
}

export interface PageVersion {
  id: string;
  revision: string;
  createdAt: string;
  createdBy: string | null;
}

export interface SearchHit {
  id: string;
  kind: "page" | "entry";
  title: string;
  snippet?: string;
  workspaceId: string;
  dbId?: string;
  dbName?: string;
  icon?: string | null;
}

export interface SearchResult {
  hits: SearchHit[];
  total: number;
  query: string;
  error?: string;
}

export type { BlockNode, DbEntry, DbProperty };
