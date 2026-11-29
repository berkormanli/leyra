import { createBlock, type BlockNode } from "./blocks";

/** Built-in page templates (Phase 6 — template gallery). Workspace templates are stored server-side. */
export interface PageTemplate {
  id: string;
  name: string;
  description: string;
  icon: string;
  title: string;
  blocks: () => BlockNode[];
}

export const BUILTIN_TEMPLATES: PageTemplate[] = [
  {
    id: "builtin:blank",
    name: "Blank page",
    description: "Start from an empty page.",
    icon: "📄",
    title: "Untitled",
    blocks: () => [createBlock("paragraph")]
  },
  {
    id: "builtin:meeting-notes",
    name: "Meeting notes",
    description: "Agenda, notes and action items.",
    icon: "🗓️",
    title: "Meeting notes",
    blocks: () => [
      createBlock("heading", { text: "Agenda", level: 2 }),
      createBlock("bulleted_list", { text: "" }),
      createBlock("heading", { text: "Notes", level: 2 }),
      createBlock("paragraph", { text: "" }),
      createBlock("heading", { text: "Action items", level: 2 }),
      createBlock("todo", { text: "", done: false })
    ]
  },
  {
    id: "builtin:project-brief",
    name: "Project brief",
    description: "Goals, scope, milestones and risks.",
    icon: "🎯",
    title: "Project brief",
    blocks: () => [
      createBlock("quote", { text: "One sentence on why this project matters." }),
      createBlock("heading", { text: "Goals", level: 2 }),
      createBlock("numbered_list", { text: "" }),
      createBlock("heading", { text: "Scope", level: 2 }),
      createBlock("paragraph", { text: "" }),
      createBlock("heading", { text: "Milestones", level: 2 }),
      createBlock("todo", { text: "Kick-off", done: false }),
      createBlock("todo", { text: "First release", done: false }),
      createBlock("heading", { text: "Risks", level: 2 }),
      createBlock("bulleted_list", { text: "" })
    ]
  },
  {
    id: "builtin:todo",
    name: "To-do list",
    description: "A simple checklist.",
    icon: "✅",
    title: "To-do",
    blocks: () => [
      createBlock("todo", { text: "", done: false }),
      createBlock("todo", { text: "", done: false }),
      createBlock("todo", { text: "", done: false })
    ]
  },
  {
    id: "builtin:docs",
    name: "Technical doc",
    description: "Context, design, and code samples.",
    icon: "🛠️",
    title: "Technical design",
    blocks: () => [
      createBlock("heading", { text: "Context", level: 1 }),
      createBlock("paragraph", { text: "" }),
      createBlock("heading", { text: "Design", level: 1 }),
      createBlock("paragraph", { text: "" }),
      createBlock("code", { text: "// example", language: "ts" }),
      createBlock("divider"),
      createBlock("heading", { text: "Open questions", level: 2 }),
      createBlock("bulleted_list", { text: "" })
    ]
  }
];

export const findBuiltinTemplate = (id: string) => BUILTIN_TEMPLATES.find((t) => t.id === id);
