import type { ComponentType } from "svelte";
import Divider from "./blocks/Divider.svelte";
import Embed from "./blocks/Embed.svelte";
import DatabaseView from "./blocks/DatabaseView.svelte";
import { TEXT_BLOCK_TYPES, type BlockType } from "./schema";

/**
 * Renderer registry (§6 Rendering abstraction): non-text block types map to components;
 * text blocks render through the shared editable text surface with per-type chrome.
 */
export const rendererMap: Partial<Record<BlockType, ComponentType>> = {
  divider: Divider,
  embed: Embed,
  database_view: DatabaseView
};

export const isTextBlock = (type: BlockType) => TEXT_BLOCK_TYPES.has(type);

export const placeholderFor = (type: BlockType, level?: number): string => {
  switch (type) {
    case "heading":
      return `Heading ${level ?? 1}`;
    case "todo":
      return "To-do";
    case "bulleted_list":
    case "numbered_list":
      return "List";
    case "quote":
      return "Quote";
    case "code":
      return "Code";
    default:
      return "Type '/' for commands";
  }
};
