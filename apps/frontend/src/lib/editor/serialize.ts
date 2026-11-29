import { blocksToMarkdown, markdownToBlocks } from "@leyra/shared";
import type { BlockNode } from "./schema";

/** Markdown-ish import/export (§6 Parsing/serialization). */
export const serializePlainText = (blocks: BlockNode[]): string => blocksToMarkdown(blocks);
export const parsePlainText = (text: string): BlockNode[] => markdownToBlocks(text);
export { blocksToMarkdown, markdownToBlocks };
