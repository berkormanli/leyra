import type { BlockProps, BlockType } from "./schema";

export interface Command {
  id: string;
  label: string;
  description: string;
  keywords: string[];
  blockType: BlockType;
  props?: Partial<BlockProps>;
  icon: string;
}

/** Slash-command palette (§6 Command system). */
export const commands: Command[] = [
  { id: "paragraph", label: "Text", description: "Plain paragraph", keywords: ["text", "paragraph", "p"], blockType: "paragraph", icon: "¶" },
  { id: "h1", label: "Heading 1", description: "Big section heading", keywords: ["h1", "heading", "title"], blockType: "heading", props: { level: 1 }, icon: "H1" },
  { id: "h2", label: "Heading 2", description: "Medium heading", keywords: ["h2", "heading", "subtitle"], blockType: "heading", props: { level: 2 }, icon: "H2" },
  { id: "h3", label: "Heading 3", description: "Small heading", keywords: ["h3", "heading"], blockType: "heading", props: { level: 3 }, icon: "H3" },
  { id: "todo", label: "To-do", description: "Checkbox item", keywords: ["todo", "task", "check", "checkbox"], blockType: "todo", props: { done: false }, icon: "☐" },
  { id: "bulleted_list", label: "Bulleted list", description: "Simple list", keywords: ["bullet", "list", "ul"], blockType: "bulleted_list", icon: "•" },
  { id: "numbered_list", label: "Numbered list", description: "Ordered list", keywords: ["number", "ordered", "ol", "list"], blockType: "numbered_list", icon: "1." },
  { id: "quote", label: "Quote", description: "Call out a quote", keywords: ["quote", "blockquote", "callout"], blockType: "quote", icon: "❝" },
  { id: "code", label: "Code", description: "Code snippet", keywords: ["code", "snippet", "pre"], blockType: "code", icon: "</>" },
  { id: "divider", label: "Divider", description: "Visual separator", keywords: ["divider", "hr", "line", "separator"], blockType: "divider", icon: "—" },
  { id: "embed", label: "Embed / file", description: "Link, video or uploaded file", keywords: ["embed", "link", "url", "video", "file", "image", "upload"], blockType: "embed", icon: "🔗" },
  { id: "database_view", label: "Database", description: "Inline database view", keywords: ["database", "table", "db", "board"], blockType: "database_view", icon: "▦" }
];

export const filterCommands = (query: string): Command[] => {
  const q = query.trim().toLowerCase();
  if (!q) return commands;
  return commands
    .map((c) => {
      const label = c.label.toLowerCase();
      const score = label.startsWith(q) ? 3 : c.keywords.some((k) => k.startsWith(q)) ? 2 : label.includes(q) || c.keywords.some((k) => k.includes(q)) ? 1 : 0;
      return { c, score };
    })
    .filter((x) => x.score > 0)
    .sort((a, b) => b.score - a.score)
    .map((x) => x.c);
};
