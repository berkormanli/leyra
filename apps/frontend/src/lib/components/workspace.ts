import { writable } from "svelte/store";
import type { Database, PageSummary, Workspace } from "$lib/api";

export interface WorkspaceState {
  workspace: Workspace | null;
  pages: PageSummary[];
  databases: Database[];
  offline: boolean;
}

/** Sidebar/workspace state shared by the workspace layout and its pages. */
export const workspaceState = writable<WorkspaceState>({ workspace: null, pages: [], databases: [], offline: false });

export interface TreeNode {
  page: PageSummary;
  children: TreeNode[];
}

export const buildTree = (pages: PageSummary[]): TreeNode[] => {
  const byParent = new Map<string | null, PageSummary[]>();
  const ids = new Set(pages.map((p) => p.id));
  for (const page of pages) {
    const key = page.parentId && ids.has(page.parentId) ? page.parentId : null;
    byParent.set(key, [...(byParent.get(key) ?? []), page]);
  }
  const sort = (list: PageSummary[]) => [...list].sort((a, b) => Number(a.position) - Number(b.position) || a.createdAt.localeCompare(b.createdAt));
  const build = (parent: string | null, depth: number): TreeNode[] =>
    depth > 32 ? [] : sort(byParent.get(parent) ?? []).map((page) => ({ page, children: build(page.id, depth + 1) }));
  return build(null, 0);
};

/** Breadcrumb trail from the root to `pageId`. */
export const ancestors = (pages: PageSummary[], pageId: string): PageSummary[] => {
  const byId = new Map(pages.map((p) => [p.id, p]));
  const trail: PageSummary[] = [];
  let current = byId.get(pageId);
  while (current && trail.length < 32) {
    trail.unshift(current);
    current = current.parentId ? byId.get(current.parentId) : undefined;
  }
  return trail;
};
