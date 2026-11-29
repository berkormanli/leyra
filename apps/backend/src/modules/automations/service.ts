import { and, desc, eq } from "drizzle-orm";
import { automationRuns, automations, memberships, users } from "@leyra/db/src/schema";
import {
  applyView,
  createBlock,
  formatValue,
  interpolate,
  validateAutomation,
  type AutomationAction,
  type AutomationTrigger
} from "@leyra/shared";
import { db } from "../../db";
import { badRequest, notFound } from "../../http";
import { logger } from "../../logger";
import { events, type DomainEvents } from "../events";
import { databasesService } from "../workspaces/databases";
import { pagesService } from "../workspaces/pages";
import { sendMail } from "../mail/mailer";

export const AUTOMATION_ORIGIN = "automation";

type AutomationRow = typeof automations.$inferSelect;

/**
 * Phase 7 automations: entry events (created/updated) are matched against enabled automations of
 * the database; matching ones run their actions. Writes made by automations carry
 * `origin: "automation"` and never re-trigger automations (no loops, no cascades).
 */
export class AutomationsService {
  private pending = new Set<Promise<unknown>>();

  async list(dbId: string) {
    return db.select().from(automations).where(eq(automations.dbId, dbId)).orderBy(automations.createdAt);
  }

  async get(id: string) {
    const [row] = await db.select().from(automations).where(eq(automations.id, id)).limit(1);
    if (!row) throw notFound("automation");
    return row;
  }

  private async assertActionsReferToDb(dbId: string, workspaceId: string, actions: AutomationAction[]) {
    const props = await databasesService.listProperties(dbId);
    for (const action of actions) {
      if (action.type === "set_property" && !props.some((p) => p.id === action.propertyId)) throw badRequest(`unknown property ${action.propertyId}`);
      if (action.type === "send_email") {
        const [member] = await db
          .select({ id: memberships.id })
          .from(memberships)
          .where(and(eq(memberships.workspaceId, workspaceId), eq(memberships.userId, action.userId)))
          .limit(1);
        if (!member) throw badRequest("send_email recipients must be workspace members");
      }
    }
  }

  async create(database: { id: string; workspaceId: string }, input: { name: string; trigger: unknown; actions: unknown; enabled?: boolean; userId: string }) {
    const check = validateAutomation(input.trigger, input.actions);
    if (!check.ok) throw badRequest("invalid automation", check.errors);
    await this.assertActionsReferToDb(database.id, database.workspaceId, input.actions as AutomationAction[]);
    const [row] = await db
      .insert(automations)
      .values({
        workspaceId: database.workspaceId,
        dbId: database.id,
        name: input.name.trim().slice(0, 120) || "Automation",
        enabled: input.enabled ?? true,
        trigger: input.trigger as Record<string, unknown>,
        actions: input.actions as Array<Record<string, unknown>>,
        createdBy: input.userId
      })
      .returning();
    return row;
  }

  async update(row: AutomationRow, patch: { name?: string; trigger?: unknown; actions?: unknown; enabled?: boolean }) {
    const trigger = patch.trigger ?? row.trigger;
    const actions = patch.actions ?? row.actions;
    const check = validateAutomation(trigger, actions);
    if (!check.ok) throw badRequest("invalid automation", check.errors);
    await this.assertActionsReferToDb(row.dbId, row.workspaceId, actions as AutomationAction[]);
    const [updated] = await db
      .update(automations)
      .set({
        ...(patch.name !== undefined ? { name: patch.name.trim().slice(0, 120) || row.name } : {}),
        ...(patch.enabled !== undefined ? { enabled: patch.enabled } : {}),
        trigger: trigger as Record<string, unknown>,
        actions: actions as Array<Record<string, unknown>>,
        updatedAt: new Date()
      })
      .where(eq(automations.id, row.id))
      .returning();
    return updated;
  }

  async remove(id: string) {
    const [row] = await db.delete(automations).where(eq(automations.id, id)).returning();
    return row ?? null;
  }

  async runs(automationId: string) {
    return db.select().from(automationRuns).where(eq(automationRuns.automationId, automationId)).orderBy(desc(automationRuns.createdAt)).limit(50);
  }

  /** Resolves once every automation triggered so far has finished (tests / shutdown). */
  async idle() {
    while (this.pending.size > 0) await Promise.all(Array.from(this.pending));
  }

  handleEntryEvent(event: DomainEvents["entry.changed"]) {
    // Neither automation nor plugin writes re-trigger automations (no loops between the two engines).
    if (event.origin === AUTOMATION_ORIGIN || event.origin === "plugin") return;
    const job = this.process(event).catch((err) => logger.error("automation processing failed", { error: String(err) }));
    this.pending.add(job);
    void job.finally(() => this.pending.delete(job));
  }

  private async process(event: DomainEvents["entry.changed"]) {
    const kind = event.created ? "entry.created" : "entry.updated";
    const candidates = (await this.list(event.dbId)).filter((a) => a.enabled && (a.trigger as unknown as AutomationTrigger).event === kind);
    if (candidates.length === 0) return;
    const [entry, properties] = await Promise.all([databasesService.getEntry(event.dbId, event.entryId).catch(() => null), databasesService.listProperties(event.dbId)]);
    if (!entry) return;
    for (const automation of candidates) {
      const trigger = automation.trigger as unknown as AutomationTrigger;
      if (kind === "entry.updated" && trigger.watch?.length && !trigger.watch.some((w) => event.changed?.includes(w))) continue;
      if (trigger.conditions?.length && applyView([entry], properties, { filters: trigger.conditions }).length === 0) {
        continue;
      }
      try {
        for (const action of automation.actions as unknown as AutomationAction[]) {
          await this.runAction(automation, action, entry, properties);
        }
        await db.insert(automationRuns).values({ automationId: automation.id, entryId: entry.id, status: "success" });
      } catch (err) {
        await db.insert(automationRuns).values({ automationId: automation.id, entryId: entry.id, status: "error", error: (err as Error).message.slice(0, 500) });
      }
    }
  }

  private async runAction(
    automation: AutomationRow,
    action: AutomationAction,
    entry: Awaited<ReturnType<typeof databasesService.getEntry>>,
    properties: Awaited<ReturnType<typeof databasesService.listProperties>>
  ) {
    const values: Record<string, string> = { title: entry.title };
    for (const p of properties) values[p.name] = formatValue(p, entry.values[p.id]);
    switch (action.type) {
      case "set_property":
        await databasesService.updateEntry(automation.dbId, entry.id, { values: { [action.propertyId]: action.value } }, AUTOMATION_ORIGIN);
        return;
      case "create_page":
        await pagesService.create({
          workspaceId: automation.workspaceId,
          parentId: action.parentId ?? null,
          title: interpolate(action.title, values) || "Untitled",
          userId: automation.createdBy ?? undefined,
          blocks: [createBlock("paragraph", { text: `Created by automation “${automation.name}” for “${entry.title}”.` })]
        });
        return;
      case "send_email": {
        const [user] = await db.select({ email: users.email }).from(users).where(eq(users.id, action.userId)).limit(1);
        if (!user) throw new Error("recipient not found");
        await sendMail({ to: user.email, subject: interpolate(action.subject, values), text: interpolate(action.body ?? `Entry “{{title}}” triggered “${automation.name}”.`, values) });
        return;
      }
    }
  }
}

export const automationsService = new AutomationsService();

export const registerAutomationHooks = (service = automationsService) => events.on("entry.changed", (e) => service.handleEntryEvent(e));
