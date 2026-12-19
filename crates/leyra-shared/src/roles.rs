//! Role-based permissions model (port of packages/shared/src/roles.ts).

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Commenter,
    Editor,
    Admin,
    Owner,
}

pub const ROLES: [Role; 5] = [Role::Viewer, Role::Commenter, Role::Editor, Role::Admin, Role::Owner];

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Viewer => "viewer",
            Role::Commenter => "commenter",
            Role::Editor => "editor",
            Role::Admin => "admin",
            Role::Owner => "owner",
        }
    }

    pub fn parse(value: &str) -> Option<Role> {
        ROLES.iter().copied().find(|r| r.as_str() == value)
    }

    pub fn rank(self) -> usize {
        self as usize
    }
}

impl std::fmt::Display for Role {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

pub fn is_role(value: &str) -> bool {
    Role::parse(value).is_some()
}

/// `actual` is at least `required`.
pub fn has_role(actual: Option<Role>, required: Role) -> bool {
    actual.is_some_and(|a| a >= required)
}

pub fn max_role(a: Option<Role>, b: Option<Role>) -> Option<Role> {
    match (a, b) {
        (None, b) => b,
        (a, None) => a,
        (Some(a), Some(b)) => Some(a.max(b)),
    }
}

/// Roles that may write page/database content.
pub fn can_edit(role: Option<Role>) -> bool {
    has_role(role, Role::Editor)
}

#[cfg(test)]
mod tests {
    use super::*;

    // packages/shared/tests/shared.test.ts: "ranks roles"
    #[test]
    fn ranks_roles() {
        assert!(has_role(Some(Role::Admin), Role::Editor));
        assert!(!has_role(Some(Role::Viewer), Role::Editor));
        assert!(!has_role(None, Role::Viewer));
    }
}
