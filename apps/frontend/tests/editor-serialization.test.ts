import { describe, it, expect } from "bun:test";
import { parsePlainText, serializePlainText } from "../src/lib/editor/serialize";
import { parseTextToBlocks } from "../src/lib/editor/parser";

describe("serialization", () => {
  it("round-trips markdown", () => {
    const md = "# Title\nHello\n- a\n1. b\n[ ] c\n> d\n---";
    expect(serializePlainText(parsePlainText(md))).toBe(md);
    expect(parseTextToBlocks("Hello")[0].props.text).toBe("Hello");
  });
});
