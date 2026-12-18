import { describe, it, expect } from "bun:test";
import { rendererMap, isTextBlock, placeholderFor } from "../src/lib/editor/renderers";
import { BLOCK_TYPES } from "../src/lib/editor/schema";

describe("renderers", () => {
  it("covers every block type with either text editing or a component", () => {
    for (const type of BLOCK_TYPES) {
      expect(isTextBlock(type) || Boolean(rendererMap[type])).toBe(true);
    }
    expect(rendererMap.database_view).toBeDefined();
    expect(placeholderFor("heading", 2)).toBe("Heading 2");
  });
});
