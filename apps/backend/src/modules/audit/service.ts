import { and, desc, eq, lt } from "drizzle-orm";
import { auditLogs, users } from "@leyra/db/src/schema";
import { db } from "../../db";
import { logger } from "../../logger";

export interface AuditEntry {
  workspaceId?: string | null;
  actorId?: string | null;
  action: string;
  resourceType: string;
  resourceId?: string | null;
  metadata?: Record<string, unknown>;
  ip?: string | null;
}

/** Audit trail (Phase 4). Writes never fail the calling request. */
export class AuditService {
  async record(entry: AuditEntry) {
    try {
      await db.insert(auditLogs).values({
        workspaceId: entry.workspaceId ?? null,
        actorId: entry.actorId ?? null,
        action: entry.action,
        resourceType: entry.resourceType,
        resourceId: entry.resourceId ?? null,
        metadata: entry.metadata ?? {},
        ip: entry.ip ?? null
      });
    } catch (err) {
      logger.error("audit write failed", { action: entry.action, error: String(err) });
    }
  }

  async list(workspaceId: string, opts: { limit?: number; before?: Date } = {}) {
    const conditions = [eq(auditLogs.workspaceId, workspaceId)];
    if (opts.before) conditions.push(lt(auditLogs.createdAt, opts.before));
    return db
      .select({
        id: auditLogs.id,
        action: auditLogs.action,
        resourceType: auditLogs.resourceType,
        resourceId: auditLogs.resourceId,
        metadata: auditLogs.metadata,
        actorId: auditLogs.actorId,
        actorEmail: users.email,
        actorName: users.name,
        ip: auditLogs.ip,
        createdAt: auditLogs.createdAt
      })
      .from(auditLogs)
      .leftJoin(users, eq(users.id, auditLogs.actorId))
      .where(and(...conditions))
      .orderBy(desc(auditLogs.createdAt))
      .limit(Math.min(opts.limit ?? 50, 200));
  }
}

export const audit = new AuditService();
