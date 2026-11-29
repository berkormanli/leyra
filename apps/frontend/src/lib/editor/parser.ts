import type { BlockProps, BlockType } from "./schema";

export interface ShortcutMatch {
  type: BlockType;
  props: Partial<BlockProps>;
  /** Remaining text after the trigger is removed. */
  text: string;
}

/**
 * Markdown shortcuts typed at the start of a paragraph:
 * `# ` heading, `- `/`* ` bullet, `1. ` numbered, `[] `/`[x] ` todo, `> ` quote, "```" code, `---` divider.
 */
export const detectShortcut = (text: string): ShortcutMatch | null => {
  let m: RegExpMatchArray | null;
  if ((m = text.match(/^(#{1,3}) (.*)$/s))) return { type: "heading", props: { level: m[1].length }, text: m[2] };
  if ((m = text.match(/^[-*+] (.*)$/s))) return { type: "bulleted_list", props: {}, text: m[1] };
  if ((m = text.match(/^1[.)] (.*)$/s))) return { type: "numbered_list", props: {}, text: m[1] };
  if ((m = text.match(/^\[( |x|X)?\] (.*)$/s))) return { type: "todo", props: { done: (m[1] ?? "").toLowerCase() === "x" }, text: m[2] };
  if ((m = text.match(/^> (.*)$/s))) return { type: "quote", props: {}, text: m[1] };
  if ((m = text.match(/^```(\w*)$/))) return { type: "code", props: m[1] ? { language: m[1] } : {}, text: "" };
  if (/^(---|\*\*\*)$/.test(text)) return { type: "divider", props: {}, text: "" };
  return null;
};

export { markdownToBlocks as parseTextToBlocks } from "@leyra/shared";
