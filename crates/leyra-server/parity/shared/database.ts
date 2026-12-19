/**
 * Database engine model (TECHNICAL_SOURCE_OF_TRUTH.md §3 "Database engine model").
 * Entries carry `values` keyed by property id; `title` is a built-in column.
 */

export const PROPERTY_TYPES = [
  "text",
  "number",
  "select",
  "multi_select",
  "relation",
  "date",
  "checkbox",
  "url",
  "user",
  "file"
] as const;

export type PropertyType = (typeof PROPERTY_TYPES)[number];

export const VIEW_TYPES = ["table", "board", "gallery"] as const;
export type ViewType = (typeof VIEW_TYPES)[number];

export const TITLE_KEY = "title";

export interface SelectOption {
  id: string;
  name: string;
  color?: string;
}

export interface PropertyConfig {
  options?: SelectOption[];
  /** relation target database id */
  dbId?: string;
  [key: string]: unknown;
}

export interface DbProperty {
  id: string;
  dbId?: string;
  name: string;
  type: PropertyType;
  config: PropertyConfig;
  position?: string;
}

export interface DbEntry {
  id: string;
  dbId?: string;
  title: string;
  values: Record<string, unknown>;
  createdAt?: string | Date;
  updatedAt?: string | Date;
}

export const FILTER_OPS = [
  "equals",
  "not_equals",
  "contains",
  "not_contains",
  "is_empty",
  "is_not_empty",
  "gt",
  "gte",
  "lt",
  "lte",
  "checked",
  "unchecked"
] as const;
export type FilterOp = (typeof FILTER_OPS)[number];

export interface FilterRule {
  propertyId: string;
  op: FilterOp;
  value?: unknown;
}

export interface SortRule {
  propertyId: string;
  direction: "asc" | "desc";
}

export interface ViewConfig {
  sorts?: SortRule[];
  filters?: FilterRule[];
  groupBy?: string;
  descriptionField?: string;
  visibleProperties?: string[];
  /** legacy single-key sort (property name or id) */
  sortBy?: string;
  sortDir?: "asc" | "desc";
  [key: string]: unknown;
}

export const normalizePropertyType = (value: unknown): PropertyType | null => {
  if (typeof value !== "string") return null;
  const normalized = value.replace("-", "_");
  return (PROPERTY_TYPES as readonly string[]).includes(normalized) ? (normalized as PropertyType) : null;
};

export type CoerceResult = { ok: true; value: unknown } | { ok: false; error: string };

const isEmptyValue = (value: unknown) =>
  value === null || value === undefined || value === "" || (Array.isArray(value) && value.length === 0);

const DATE_RE = /^\d{4}-\d{2}-\d{2}(T[\d:.]+(Z|[+-]\d{2}:?\d{2})?)?$/;

/** Validates and coerces a raw value for a property; `null` clears the value. */
export const coercePropertyValue = (property: Pick<DbProperty, "type" | "config" | "name">, raw: unknown): CoerceResult => {
  if (isEmptyValue(raw)) {
    if (property.type === "checkbox") return { ok: true, value: false };
    if (property.type === "multi_select" || property.type === "relation") return { ok: true, value: [] };
    return { ok: true, value: null };
  }
  const fail = (why: string): CoerceResult => ({ ok: false, error: `${property.name}: ${why}` });
  const options = property.config?.options ?? [];
  const resolveOption = (value: unknown) => {
    const str = String(value);
    return options.find((o) => o.id === str) ?? options.find((o) => o.name.toLowerCase() === str.toLowerCase());
  };
  switch (property.type) {
    case "text":
      return { ok: true, value: String(raw) };
    case "number": {
      const n = typeof raw === "number" ? raw : Number(String(raw).trim());
      return Number.isFinite(n) ? { ok: true, value: n } : fail("must be a number");
    }
    case "checkbox":
      if (typeof raw === "boolean") return { ok: true, value: raw };
      if (raw === "true" || raw === 1 || raw === "1") return { ok: true, value: true };
      if (raw === "false" || raw === 0 || raw === "0") return { ok: true, value: false };
      return fail("must be a boolean");
    case "date": {
      const str = raw instanceof Date ? raw.toISOString() : String(raw);
      return DATE_RE.test(str) && !Number.isNaN(Date.parse(str)) ? { ok: true, value: str } : fail("must be an ISO date");
    }
    case "url": {
      try {
        const url = new URL(String(raw));
        return url.protocol === "http:" || url.protocol === "https:" ? { ok: true, value: url.toString() } : fail("must be http(s)");
      } catch {
        return fail("must be a valid URL");
      }
    }
    case "select": {
      const option = resolveOption(raw);
      return option ? { ok: true, value: option.id } : fail(`unknown option "${String(raw)}"`);
    }
    case "multi_select": {
      const list = Array.isArray(raw) ? raw : String(raw).split(",").map((s) => s.trim()).filter(Boolean);
      const ids: string[] = [];
      for (const item of list) {
        const option = resolveOption(item);
        if (!option) return fail(`unknown option "${String(item)}"`);
        if (!ids.includes(option.id)) ids.push(option.id);
      }
      return { ok: true, value: ids };
    }
    case "relation": {
      const list = Array.isArray(raw) ? raw : [raw];
      if (!list.every((v) => typeof v === "string" && v.length > 0)) return fail("must be a list of entry ids");
      return { ok: true, value: Array.from(new Set(list as string[])) };
    }
    case "user":
    case "file":
      return typeof raw === "string" ? { ok: true, value: raw } : fail("must be an id");
    default:
      return fail("unsupported property type");
  }
};

export const getEntryValue = (entry: DbEntry, propertyId: string): unknown =>
  propertyId === TITLE_KEY ? entry.title : entry.values?.[propertyId];

/** Human-readable value (select ids resolved to option names). */
export const formatValue = (property: DbProperty | undefined, value: unknown): string => {
  if (isEmptyValue(value)) return "";
  if (!property) return Array.isArray(value) ? value.join(", ") : String(value);
  const options = property.config?.options ?? [];
  const optionName = (id: unknown) => options.find((o) => o.id === id)?.name ?? String(id);
  switch (property.type) {
    case "select":
      return optionName(value);
    case "multi_select":
      return (Array.isArray(value) ? value : [value]).map(optionName).join(", ");
    case "checkbox":
      return value ? "✓" : "";
    case "relation":
      return Array.isArray(value) ? `${value.length} linked` : String(value);
    default:
      return Array.isArray(value) ? value.join(", ") : String(value);
  }
};

const resolvePropertyKey = (properties: DbProperty[], key: string | undefined): string | undefined => {
  if (!key) return undefined;
  if (key === TITLE_KEY) return TITLE_KEY;
  return properties.find((p) => p.id === key)?.id ?? properties.find((p) => p.name === key)?.id;
};

const matchesFilter = (entry: DbEntry, property: DbProperty | undefined, rule: FilterRule): boolean => {
  const value = getEntryValue(entry, rule.propertyId);
  const asText = formatValue(property, value).toLowerCase();
  const target = rule.value;
  switch (rule.op) {
    case "is_empty":
      return isEmptyValue(value) || value === false;
    case "is_not_empty":
      return !isEmptyValue(value) && value !== false;
    case "checked":
      return value === true;
    case "unchecked":
      return value !== true;
    case "equals":
    case "not_equals": {
      let eq: boolean;
      if (Array.isArray(value)) eq = value.includes(target as string);
      else if (property?.type === "number") eq = Number(value) === Number(target);
      else if (property?.type === "select") {
        const option = property.config.options?.find((o) => o.id === target || o.name === target);
        eq = value === (option?.id ?? target);
      } else eq = String(value ?? "").toLowerCase() === String(target ?? "").toLowerCase();
      return rule.op === "equals" ? eq : !eq;
    }
    case "contains":
      return asText.includes(String(target ?? "").toLowerCase());
    case "not_contains":
      return !asText.includes(String(target ?? "").toLowerCase());
    case "gt":
    case "gte":
    case "lt":
    case "lte": {
      if (isEmptyValue(value)) return false;
      const left = property?.type === "date" ? Date.parse(String(value)) : Number(value);
      const right = property?.type === "date" ? Date.parse(String(target)) : Number(target);
      if (Number.isNaN(left) || Number.isNaN(right)) return false;
      if (rule.op === "gt") return left > right;
      if (rule.op === "gte") return left >= right;
      if (rule.op === "lt") return left < right;
      return left <= right;
    }
    default:
      return true;
  }
};

const compareValues = (property: DbProperty | undefined, a: unknown, b: unknown): number => {
  const emptyA = isEmptyValue(a);
  const emptyB = isEmptyValue(b);
  if (emptyA && emptyB) return 0;
  if (emptyA) return 1;
  if (emptyB) return -1;
  switch (property?.type) {
    case "number":
      return Number(a) - Number(b);
    case "date":
      return Date.parse(String(a)) - Date.parse(String(b));
    case "checkbox":
      return Number(Boolean(a)) - Number(Boolean(b));
    case "select": {
      const options = property.config.options ?? [];
      return options.findIndex((o) => o.id === a) - options.findIndex((o) => o.id === b);
    }
    default:
      return formatValue(property, a).localeCompare(formatValue(property, b), undefined, { numeric: true, sensitivity: "base" });
  }
};

export const resolveSorts = (properties: DbProperty[], config: ViewConfig): SortRule[] => {
  if (config.sorts && config.sorts.length > 0) {
    return config.sorts
      .map((s) => ({ ...s, propertyId: resolvePropertyKey(properties, s.propertyId) ?? "" }))
      .filter((s) => s.propertyId);
  }
  const legacy = resolvePropertyKey(properties, config.sortBy);
  return legacy ? [{ propertyId: legacy, direction: config.sortDir ?? "asc" }] : [];
};

/** Applies a view's filters and sorts. Pure: used server-side for `?viewId=` and client-side for instant feedback. */
export const applyView = (entries: DbEntry[], properties: DbProperty[], config: ViewConfig = {}): DbEntry[] => {
  const byId = new Map(properties.map((p) => [p.id, p]));
  const filters = (config.filters ?? [])
    .map((f) => ({ ...f, propertyId: resolvePropertyKey(properties, f.propertyId) ?? "" }))
    .filter((f) => f.propertyId && (FILTER_OPS as readonly string[]).includes(f.op));
  const sorts = resolveSorts(properties, config);
  let result = entries.filter((entry) => filters.every((rule) => matchesFilter(entry, byId.get(rule.propertyId), rule)));
  if (sorts.length > 0) {
    result = result
      .map((entry, index) => ({ entry, index }))
      .sort((x, y) => {
        for (const sort of sorts) {
          const property = byId.get(sort.propertyId);
          const cmp = compareValues(property, getEntryValue(x.entry, sort.propertyId), getEntryValue(y.entry, sort.propertyId));
          if (cmp !== 0) {
            const bothPresent = !isEmptyValue(getEntryValue(x.entry, sort.propertyId)) && !isEmptyValue(getEntryValue(y.entry, sort.propertyId));
            return sort.direction === "desc" && bothPresent ? -cmp : cmp;
          }
        }
        return x.index - y.index;
      })
      .map((item) => item.entry);
  }
  return result;
};

export interface EntryGroup {
  key: string;
  label: string;
  color?: string;
  entries: DbEntry[];
}

export const NO_VALUE_GROUP = "__none__";

/** Groups entries for the board view. Select options keep their configured order. */
export const groupEntries = (entries: DbEntry[], property: DbProperty | undefined): EntryGroup[] => {
  if (!property) return [{ key: NO_VALUE_GROUP, label: "All", entries }];
  const groups = new Map<string, EntryGroup>();
  if (property.type === "select" || property.type === "multi_select") {
    for (const option of property.config.options ?? []) {
      groups.set(option.id, { key: option.id, label: option.name, color: option.color, entries: [] });
    }
  }
  if (property.type === "checkbox") {
    groups.set("true", { key: "true", label: "Checked", entries: [] });
    groups.set("false", { key: "false", label: "Unchecked", entries: [] });
  }
  const none: EntryGroup = { key: NO_VALUE_GROUP, label: `No ${property.name}`, entries: [] };
  for (const entry of entries) {
    const value = getEntryValue(entry, property.id);
    if (property.type === "checkbox") {
      groups.get(value === true ? "true" : "false")!.entries.push(entry);
      continue;
    }
    const keys = Array.isArray(value) ? (value as unknown[]).map(String) : isEmptyValue(value) ? [] : [String(value)];
    if (keys.length === 0) {
      none.entries.push(entry);
      continue;
    }
    for (const key of keys) {
      const group = groups.get(key) ?? { key, label: formatValue(property, key), entries: [] };
      group.entries.push(entry);
      groups.set(key, group);
    }
  }
  const result = Array.from(groups.values());
  if (none.entries.length > 0 || property.type === "select") result.unshift(none);
  return result;
};

/** The value to write when a card is dropped into a board group. */
export const valueForGroup = (property: DbProperty, groupKey: string): unknown => {
  if (groupKey === NO_VALUE_GROUP) return property.type === "multi_select" ? [] : null;
  if (property.type === "checkbox") return groupKey === "true";
  if (property.type === "multi_select") return [groupKey];
  if (property.type === "number") return Number(groupKey);
  return groupKey;
};
