/**
 * Block model shared by the editor (frontend) and the sync/persistence layer (backend).
 * Base block: { id, type, props, children } — see TECHNICAL_SOURCE_OF_TRUTH.md §6.
 * Text-bearing blocks keep their text in `props.text`.
 */

export const BLOCK_TYPES = [
  "paragraph",
  "heading",
  "bulleted_list",
  "numbered_list",
  "todo",
  "quote",
  "code",
  "divider",
  "database_view",
  "embed"
] as const;

export type BlockType = (typeof BLOCK_TYPES)[number];

export type BlockProps = {
  text?: string;
  level?: number;
  done?: boolean;
  language?: string;
  url?: string;
  fileId?: string;
  name?: string;
  mime?: string;
  dbId?: string;
  viewId?: string;
  [key: string]: unknown;
};

export interface BlockNode {
  id: string;
  type: BlockType;
  props: BlockProps;
  children: BlockNode[];
}

/** Blocks whose content is editable text. */
export const TEXT_BLOCK_TYPES: ReadonlySet<BlockType> = new Set<BlockType>([
  "paragraph",
  "heading",
  "bulleted_list",
  "numbered_list",
  "todo",
  "quote",
  "code"
]);

export const MAX_HEADING_LEVEL = 3;

export const isBlockType = (value: unknown): value is BlockType =>
  typeof value === "string" && (BLOCK_TYPES as readonly string[]).includes(value);

export const newBlockId = (): string => crypto.randomUUID();

export const createBlock = (type: BlockType = "paragraph", props: BlockProps = {}): BlockNode => ({
  id: newBlockId(),
  type,
  props: TEXT_BLOCK_TYPES.has(type) ? { text: "", ...props } : { ...props },
  children: []
});

export const blockText = (block: BlockNode): string =>
  typeof block.props.text === "string" ? block.props.text : "";

export interface BlockValidationResult {
  ok: boolean;
  errors: string[];
}

const PROP_SCHEMA: Record<BlockType, Record<string, "string" | "number" | "boolean">> = {
  paragraph: { text: "string" },
  heading: { text: "string", level: "number" },
  bulleted_list: { text: "string" },
  numbered_list: { text: "string" },
  todo: { text: "string", done: "boolean" },
  quote: { text: "string" },
  code: { text: "string", language: "string" },
  divider: {},
  database_view: { dbId: "string", viewId: "string" },
  embed: { url: "string", fileId: "string", name: "string", mime: "string" }
};

/** Validates a block's props against the per-type schema (unknown keys are rejected). */
export const validateBlock = (block: unknown): BlockValidationResult => {
  const errors: string[] = [];
  if (typeof block !== "object" || block === null) return { ok: false, errors: ["block must be an object"] };
  const candidate = block as Partial<BlockNode>;
  if (typeof candidate.id !== "string" || candidate.id.length === 0) errors.push("id must be a non-empty string");
  if (!isBlockType(candidate.type)) {
    errors.push(`unknown block type: ${String(candidate.type)}`);
    return { ok: false, errors };
  }
  const props = candidate.props ?? {};
  if (typeof props !== "object" || props === null) {
    errors.push("props must be an object");
    return { ok: false, errors };
  }
  const schema = PROP_SCHEMA[candidate.type];
  for (const [key, value] of Object.entries(props)) {
    if (value === undefined || value === null) continue;
    const expected = schema[key];
    if (!expected) {
      errors.push(`unexpected prop "${key}" for ${candidate.type}`);
      continue;
    }
    if (typeof value !== expected) errors.push(`prop "${key}" must be ${expected}`);
  }
  if (candidate.type === "heading" && typeof props.level === "number") {
    if (props.level < 1 || props.level > MAX_HEADING_LEVEL) errors.push(`heading level must be 1-${MAX_HEADING_LEVEL}`);
  }
  if (candidate.children !== undefined && !Array.isArray(candidate.children)) errors.push("children must be an array");
  return { ok: errors.length === 0, errors };
};

/** Normalises arbitrary input into a valid block, dropping unknown props. */
export interface BlockInput {
  id?: string;
  type?: string;
  props?: Record<string, unknown>;
}

export const normalizeBlock = (input: BlockInput): BlockNode => {
  const type: BlockType = isBlockType(input.type) ? input.type : "paragraph";
  const schema = PROP_SCHEMA[type];
  const props: BlockProps = {};
  for (const [key, value] of Object.entries(input.props ?? {})) {
    if (schema[key] && typeof value === schema[key]) props[key] = value;
  }
  if (TEXT_BLOCK_TYPES.has(type) && typeof props.text !== "string") props.text = "";
  if (type === "heading") {
    const level = typeof props.level === "number" ? props.level : 1;
    props.level = Math.min(MAX_HEADING_LEVEL, Math.max(1, Math.round(level)));
  }
  return {
    id: typeof input.id === "string" && input.id ? input.id : newBlockId(),
    type,
    props,
    children: []
  };
};
