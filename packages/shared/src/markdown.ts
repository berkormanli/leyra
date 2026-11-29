import { createBlock, MAX_HEADING_LEVEL, type BlockNode } from "./blocks";

/** Markdown-ish export/import (TECHNICAL_SOURCE_OF_TRUTH.md §6 Parsing/serialization). */
export const blocksToMarkdown = (blocks: BlockNode[]): string => {
  let ordinal = 0;
  return blocks
    .map((b) => {
      const text = typeof b.props.text === "string" ? b.props.text : "";
      if (b.type === "numbered_list") ordinal += 1;
      else ordinal = 0;
      switch (b.type) {
        case "heading":
          return `${"#".repeat(Math.min(MAX_HEADING_LEVEL, Math.max(1, Number(b.props.level ?? 1))))} ${text}`;
        case "bulleted_list":
          return `- ${text}`;
        case "numbered_list":
          return `${ordinal}. ${text}`;
        case "todo":
          return `${b.props.done ? "[x]" : "[ ]"} ${text}`;
        case "quote":
          return text
            .split("\n")
            .map((line) => `> ${line}`)
            .join("\n");
        case "code":
          return "```" + String(b.props.language ?? "") + "\n" + text + "\n```";
        case "divider":
          return "---";
        case "embed":
          return b.props.url ? String(b.props.url) : b.props.name ? `[${String(b.props.name)}](file:${String(b.props.fileId ?? "")})` : "";
        case "database_view":
          return `<!-- database:${String(b.props.dbId ?? "")}${b.props.viewId ? `:${String(b.props.viewId)}` : ""} -->`;
        default:
          return text;
      }
    })
    .join("\n");
};

const URL_ONLY = /^https?:\/\/\S+$/;
const DB_COMMENT = /^<!--\s*database:([0-9a-zA-Z-]+)(?::([0-9a-zA-Z-]+))?\s*-->$/;

export const markdownToBlocks = (markdown: string): BlockNode[] => {
  const lines = markdown.replace(/\r\n?/g, "\n").split("\n");
  const blocks: BlockNode[] = [];
  let i = 0;
  while (i < lines.length) {
    const line = lines[i];
    const trimmed = line.trim();
    if (trimmed.startsWith("```")) {
      const language = trimmed.slice(3).trim();
      const body: string[] = [];
      i++;
      while (i < lines.length && !lines[i].trim().startsWith("```")) {
        body.push(lines[i]);
        i++;
      }
      i++; // closing fence (or EOF)
      blocks.push(createBlock("code", { text: body.join("\n"), ...(language ? { language } : {}) }));
      continue;
    }
    i++;
    if (trimmed === "") continue;
    if (/^(-{3,}|\*{3,}|_{3,})$/.test(trimmed)) {
      blocks.push(createBlock("divider"));
      continue;
    }
    const heading = trimmed.match(/^(#{1,6})\s+(.*)$/);
    if (heading) {
      blocks.push(createBlock("heading", { text: heading[2], level: Math.min(MAX_HEADING_LEVEL, heading[1].length) }));
      continue;
    }
    const todo = trimmed.match(/^(?:[-*]\s+)?\[( |x|X)\]\s?(.*)$/);
    if (todo) {
      blocks.push(createBlock("todo", { text: todo[2], done: todo[1].toLowerCase() === "x" }));
      continue;
    }
    const bullet = trimmed.match(/^[-*+]\s+(.*)$/);
    if (bullet) {
      blocks.push(createBlock("bulleted_list", { text: bullet[1] }));
      continue;
    }
    const numbered = trimmed.match(/^\d+[.)]\s+(.*)$/);
    if (numbered) {
      blocks.push(createBlock("numbered_list", { text: numbered[1] }));
      continue;
    }
    if (trimmed.startsWith(">")) {
      const quoteLines = [trimmed.replace(/^>\s?/, "")];
      while (i < lines.length && lines[i].trim().startsWith(">")) {
        quoteLines.push(lines[i].trim().replace(/^>\s?/, ""));
        i++;
      }
      blocks.push(createBlock("quote", { text: quoteLines.join("\n") }));
      continue;
    }
    const db = trimmed.match(DB_COMMENT);
    if (db) {
      blocks.push(createBlock("database_view", { dbId: db[1], ...(db[2] ? { viewId: db[2] } : {}) }));
      continue;
    }
    if (URL_ONLY.test(trimmed)) {
      blocks.push(createBlock("embed", { url: trimmed }));
      continue;
    }
    blocks.push(createBlock("paragraph", { text: line }));
  }
  return blocks;
};
