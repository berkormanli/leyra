import { keymap } from "./keymap";
import type { Mark } from "./ops";

/** Floating selection toolbar actions (§2 Editor toolbar). */
export interface ToolbarItem {
  id: Mark | "link";
  label: string;
  title: string;
  shortcut: string;
}

export const toolbarItems: ToolbarItem[] = [
  { id: "bold", label: "B", title: "Bold", shortcut: keymap.bold },
  { id: "italic", label: "I", title: "Italic", shortcut: keymap.italic },
  { id: "strike", label: "S", title: "Strikethrough", shortcut: keymap.strike },
  { id: "code", label: "</>", title: "Inline code", shortcut: keymap.code },
  { id: "link", label: "🔗", title: "Link", shortcut: keymap.link }
];
