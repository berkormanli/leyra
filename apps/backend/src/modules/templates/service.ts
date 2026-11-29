import { and, desc, eq } from "drizzle-orm";
import { pageTemplates } from "@leyra/db/src/schema";
import { BUILTIN_TEMPLATES, findBuiltinTemplate, newBlockId, normalizeBlock, type BlockInput, type BlockNode } from "@leyra/shared";
import { db } from "../../db";
import { badRequest, notFound } from "../../http";
import { docStore } from "../docs/store";

export interface TemplateSummary {
  id: string;
  name: string;
  description: string;
  icon: string | null;
  title: string;
  builtin: boolean;
  blockCount: number;
}

/** Template gallery (Phase 6): built-in templates plus templates saved from workspace pages. */
export class TemplatesService {
  async list(workspaceId: string): Promise<TemplateSummary[]> {
    const custom = await db.select().from(pageTemplates).where(eq(pageTemplates.workspaceId, workspaceId)).orderBy(desc(pageTemplates.createdAt));
    return [
      ...BUILTIN_TEMPLATES.map((t) => ({ id: t.id, name: t.name, description: t.description, icon: t.icon, title: t.title, builtin: true, blockCount: t.blocks().length })),
      ...custom.map((t) => ({ id: t.id, name: t.name, description: t.description, icon: t.icon, title: t.title, builtin: false, blockCount: t.blocks.length }))
    ];
  }

  /** Returns a fresh copy of the template's blocks (new ids) ready to seed a page. */
  async resolve(workspaceId: string, templateId: string): Promise<{ title: string; icon: string | null; blocks: BlockNode[] }> {
    const builtin = findBuiltinTemplate(templateId);
    if (builtin) return { title: builtin.title, icon: builtin.icon, blocks: builtin.blocks() };
    const [row] = await db
      .select()
      .from(pageTemplates)
      .where(and(eq(pageTemplates.id, templateId), eq(pageTemplates.workspaceId, workspaceId)))
      .limit(1)
      .catch(() => []);
    if (!row) throw notFound("template");
    return {
      title: row.title,
      icon: row.icon,
      blocks: row.blocks.map((b) => ({ ...normalizeBlock(b as BlockInput), id: newBlockId() }))
    };
  }

  async createFromPage(workspaceId: string, page: { id: string; title: string; icon: string | null }, input: { name?: string; description?: string; userId: string }) {
    const blocks = await docStore.readPageBlocks(page.id);
    const name = (input.name ?? page.title).trim().slice(0, 100);
    if (!name) throw badRequest("name required");
    const [row] = await db
      .insert(pageTemplates)
      .values({
        workspaceId,
        name,
        description: (input.description ?? "").slice(0, 500),
        icon: page.icon,
        title: page.title,
        blocks: blocks.map((b) => ({ id: b.id, type: b.type, props: b.props })),
        createdBy: input.userId
      })
      .returning();
    return row;
  }

  async remove(workspaceId: string, templateId: string) {
    const [row] = await db
      .delete(pageTemplates)
      .where(and(eq(pageTemplates.id, templateId), eq(pageTemplates.workspaceId, workspaceId)))
      .returning();
    if (!row) throw notFound("template");
    return row;
  }
}

export const templatesService = new TemplatesService();
