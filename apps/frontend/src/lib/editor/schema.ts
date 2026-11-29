/** Block schema + props validation (§6 Custom properties). Shared with the backend via @leyra/shared. */
export {
  BLOCK_TYPES,
  TEXT_BLOCK_TYPES,
  MAX_HEADING_LEVEL,
  createBlock,
  normalizeBlock,
  validateBlock,
  isBlockType,
  blockText,
  type BlockNode,
  type BlockProps,
  type BlockType
} from "@leyra/shared";
import { createBlock, type BlockNode } from "@leyra/shared";

export const defaultBlock = (): BlockNode => createBlock("paragraph");
