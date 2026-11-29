import { FILTER_OPS, type FilterRule } from "./database";

/** Phase 7 automation model shared by the API and the UI. */
export const AUTOMATION_EVENTS = ["entry.created", "entry.updated"] as const;
export type AutomationEvent = (typeof AUTOMATION_EVENTS)[number];

export interface AutomationTrigger {
  event: AutomationEvent;
  /** Only fire when the entry matches every condition (same semantics as view filters). */
  conditions?: FilterRule[];
  /** For entry.updated: only fire when one of these properties changed ("title" allowed). */
  watch?: string[];
}

export type AutomationAction =
  | { type: "set_property"; propertyId: string; value: unknown }
  | { type: "create_page"; title: string; parentId?: string | null }
  | { type: "send_email"; userId: string; subject: string; body?: string };

export const AUTOMATION_ACTION_TYPES = ["set_property", "create_page", "send_email"] as const;

export interface AutomationValidation {
  ok: boolean;
  errors: string[];
}

export const validateAutomation = (trigger: unknown, actions: unknown): AutomationValidation => {
  const errors: string[] = [];
  const t = trigger as Partial<AutomationTrigger> | null;
  if (!t || typeof t !== "object" || !(AUTOMATION_EVENTS as readonly string[]).includes(String(t.event))) {
    errors.push(`trigger.event must be one of ${AUTOMATION_EVENTS.join(", ")}`);
  }
  if (t?.conditions !== undefined) {
    if (!Array.isArray(t.conditions)) errors.push("trigger.conditions must be an array");
    else
      t.conditions.forEach((c, i) => {
        if (!c || typeof c.propertyId !== "string" || !(FILTER_OPS as readonly string[]).includes(c.op)) errors.push(`trigger.conditions[${i}] is invalid`);
      });
  }
  if (t?.watch !== undefined && (!Array.isArray(t.watch) || !t.watch.every((w) => typeof w === "string"))) errors.push("trigger.watch must be a list of property ids");
  if (!Array.isArray(actions) || actions.length === 0) errors.push("at least one action is required");
  else if (actions.length > 10) errors.push("at most 10 actions");
  else
    actions.forEach((a: Partial<AutomationAction> & Record<string, unknown>, i) => {
      if (a?.type === "set_property") {
        if (typeof a.propertyId !== "string") errors.push(`actions[${i}].propertyId required`);
      } else if (a?.type === "create_page") {
        if (typeof a.title !== "string" || !a.title.trim()) errors.push(`actions[${i}].title required`);
      } else if (a?.type === "send_email") {
        if (typeof a.userId !== "string" || typeof a.subject !== "string") errors.push(`actions[${i}] needs userId and subject`);
      } else errors.push(`actions[${i}].type must be one of ${AUTOMATION_ACTION_TYPES.join(", ")}`);
    });
  return { ok: errors.length === 0, errors };
};

/** Replaces `{{title}}` and `{{PropertyName}}` placeholders with entry values. */
export const interpolate = (template: string, values: Record<string, string>): string =>
  template.replace(/\{\{\s*([^}]+?)\s*\}\}/g, (_m, key: string) => values[key] ?? "").slice(0, 500);
