import { TITLE_KEY, type DbProperty, type ViewConfig, type ViewType } from "@leyra/shared";

export interface TableViewConfig {
  viewId: string;
}

export const createTableViewState = (config: TableViewConfig) => ({
  viewId: config.viewId,
  columns: [] as string[]
});

/** Properties shown by a view: explicit `visibleProperties` order, else all properties. */
export const visibleProperties = (properties: DbProperty[], config: ViewConfig = {}): DbProperty[] => {
  if (!config.visibleProperties || config.visibleProperties.length === 0) return properties;
  const byId = new Map(properties.map((p) => [p.id, p]));
  return config.visibleProperties.map((id) => byId.get(id)).filter((p): p is DbProperty => Boolean(p));
};

/** Picks a sensible board grouping property when the view doesn't specify one. */
export const defaultGroupBy = (properties: DbProperty[], config: ViewConfig = {}): DbProperty | undefined => {
  const explicit = config.groupBy ? properties.find((p) => p.id === config.groupBy || p.name === config.groupBy) : undefined;
  return explicit ?? properties.find((p) => p.type === "select") ?? properties.find((p) => p.type === "checkbox") ?? properties.find((p) => p.type === "multi_select");
};

export const defaultViewName = (type: ViewType, existing: string[]) => {
  const base = { table: "Table", board: "Board", gallery: "Gallery" }[type];
  if (!existing.includes(base)) return base;
  let i = 2;
  while (existing.includes(`${base} ${i}`)) i++;
  return `${base} ${i}`;
};

export const PROPERTY_LABELS: Record<string, string> = {
  text: "Text",
  number: "Number",
  select: "Select",
  multi_select: "Multi-select",
  relation: "Relation",
  date: "Date",
  checkbox: "Checkbox",
  url: "URL",
  user: "Person",
  file: "File"
};

export const OPTION_COLORS = ["#e3e2e0", "#fadec9", "#fdecc8", "#dbeddb", "#d3e5ef", "#e8deee", "#f5e0e9", "#ffe2dd"];

export { TITLE_KEY };

export interface BoardColumn {
  name: string;
  items: Array<{ id: string; title: string }>;
}

export interface GalleryCard {
  id: string;
  title: string;
  description?: string;
}

/** Readable text color (dark or white) for a tag background, by relative luminance. */
export const tagTextColor = (background: string | undefined): string => {
  const hex = (background ?? "").replace("#", "");
  if (!/^[0-9a-f]{6}$/i.test(hex)) return "inherit";
  const [r, g, b] = [0, 2, 4].map((i) => {
    const c = parseInt(hex.slice(i, i + 2), 16) / 255;
    return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  const luminance = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return luminance > 0.4 ? "#37352f" : "#ffffff";
};

export const tagStyle = (background: string | undefined) => (background ? `background:${background}; color:${tagTextColor(background)}` : "");
