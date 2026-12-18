//! Built-in page templates (port of packages/shared/src/templates.ts). Workspace templates are
//! stored server-side.

use serde_json::{Value, json};

use crate::blocks::{BlockNode, BlockProps, BlockType, create_block};

pub struct PageTemplate {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub icon: &'static str,
    pub title: &'static str,
    build: fn() -> Vec<BlockNode>,
}

impl PageTemplate {
    /// A fresh copy of the template's blocks (new ids).
    pub fn blocks(&self) -> Vec<BlockNode> {
        (self.build)()
    }
}

fn block(block_type: BlockType, props: Value) -> BlockNode {
    let props: BlockProps = props.as_object().cloned().unwrap_or_default();
    create_block(block_type, props)
}

fn heading(text: &str, level: i64) -> BlockNode {
    block(BlockType::Heading, json!({ "text": text, "level": level }))
}

fn blank() -> Vec<BlockNode> {
    vec![block(BlockType::Paragraph, json!({}))]
}

fn meeting_notes() -> Vec<BlockNode> {
    vec![
        heading("Agenda", 2),
        block(BlockType::BulletedList, json!({ "text": "" })),
        heading("Notes", 2),
        block(BlockType::Paragraph, json!({ "text": "" })),
        heading("Action items", 2),
        block(BlockType::Todo, json!({ "text": "", "done": false })),
    ]
}

fn project_brief() -> Vec<BlockNode> {
    vec![
        block(BlockType::Quote, json!({ "text": "One sentence on why this project matters." })),
        heading("Goals", 2),
        block(BlockType::NumberedList, json!({ "text": "" })),
        heading("Scope", 2),
        block(BlockType::Paragraph, json!({ "text": "" })),
        heading("Milestones", 2),
        block(BlockType::Todo, json!({ "text": "Kick-off", "done": false })),
        block(BlockType::Todo, json!({ "text": "First release", "done": false })),
        heading("Risks", 2),
        block(BlockType::BulletedList, json!({ "text": "" })),
    ]
}

fn todo_list() -> Vec<BlockNode> {
    (0..3).map(|_| block(BlockType::Todo, json!({ "text": "", "done": false }))).collect()
}

fn technical_doc() -> Vec<BlockNode> {
    vec![
        heading("Context", 1),
        block(BlockType::Paragraph, json!({ "text": "" })),
        heading("Design", 1),
        block(BlockType::Paragraph, json!({ "text": "" })),
        block(BlockType::Code, json!({ "text": "// example", "language": "ts" })),
        block(BlockType::Divider, json!({})),
        heading("Open questions", 2),
        block(BlockType::BulletedList, json!({ "text": "" })),
    ]
}

/// `BUILTIN_TEMPLATES`, in the TS order.
pub const BUILTIN_TEMPLATES: &[PageTemplate] = &[
    PageTemplate { id: "builtin:blank", name: "Blank page", description: "Start from an empty page.", icon: "📄", title: "Untitled", build: blank },
    PageTemplate {
        id: "builtin:meeting-notes",
        name: "Meeting notes",
        description: "Agenda, notes and action items.",
        icon: "🗓️",
        title: "Meeting notes",
        build: meeting_notes,
    },
    PageTemplate {
        id: "builtin:project-brief",
        name: "Project brief",
        description: "Goals, scope, milestones and risks.",
        icon: "🎯",
        title: "Project brief",
        build: project_brief,
    },
    PageTemplate { id: "builtin:todo", name: "To-do list", description: "A simple checklist.", icon: "✅", title: "To-do", build: todo_list },
    PageTemplate {
        id: "builtin:docs",
        name: "Technical doc",
        description: "Context, design, and code samples.",
        icon: "🛠️",
        title: "Technical design",
        build: technical_doc,
    },
];

/// `findBuiltinTemplate`
pub fn find_builtin_template(id: &str) -> Option<&'static PageTemplate> {
    BUILTIN_TEMPLATES.iter().find(|t| t.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins() {
        assert_eq!(BUILTIN_TEMPLATES.len(), 5);
        let t = find_builtin_template("builtin:meeting-notes").unwrap();
        let a = t.blocks();
        let b = t.blocks();
        assert_eq!(a.len(), 6);
        assert_ne!(a[0].id, b[0].id);
        assert!(a.iter().any(|b| b.block_type == BlockType::Todo));
        assert_eq!(find_builtin_template("builtin:docs").unwrap().blocks()[4].props["language"], "ts");
        assert!(find_builtin_template("nope").is_none());
    }
}
