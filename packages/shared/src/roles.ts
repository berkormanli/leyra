/** Role-based permissions model (TECHNICAL_SOURCE_OF_TRUTH.md §3 "Permissions model"). */
export const ROLES = ["viewer", "commenter", "editor", "admin", "owner"] as const;
export type Role = (typeof ROLES)[number];

export const isRole = (value: unknown): value is Role =>
  typeof value === "string" && (ROLES as readonly string[]).includes(value);

export const roleRank = (role: Role): number => ROLES.indexOf(role);

export const hasRole = (actual: Role | null | undefined, required: Role): boolean =>
  Boolean(actual) && roleRank(actual as Role) >= roleRank(required);

export const maxRole = (a: Role | null | undefined, b: Role | null | undefined): Role | null => {
  if (!a) return b ?? null;
  if (!b) return a;
  return roleRank(a) >= roleRank(b) ? a : b;
};

/** Roles that may write page/database content. */
export const canEdit = (role: Role | null | undefined) => hasRole(role, "editor");
