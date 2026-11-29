/**
 * Idempotent development seed: demo user, workspace, pages (with Yjs snapshots) and a task database.
 * Login: demo@leyra.dev / leyra-demo (development only).
 */
import postgres from "postgres";
import { drizzle } from "drizzle-orm/postgres-js";
import { and, eq } from "drizzle-orm";
import * as Y from "yjs";
import {
  createDocFromBlocks,
  markdownToBlocks,
  plaintextFromBlocks,
  toBase64,
  type BlockNode
} from "@leyra/shared";
import * as schema from "../src/schema";
import { resolveDatabaseUrl, runMigrations } from "../src/migrate";

export const DEMO_EMAIL = "demo@leyra.dev";
export const DEMO_PASSWORD = "leyra-demo";
export const DEMO_SLUG = "demo";

const WELCOME = `# Welcome to Leyra
Leyra is a collaborative workspace for **pages** and **databases**.
- Type \`/\` in an empty block to open the command menu
- Use markdown shortcuts like \`# \`, \`- \`, \`[] \` and \`> \`
- Press Cmd/Ctrl+K to search everything
[ ] Invite a teammate from Settings → Members
[x] Open this page
> Edits sync in real time and keep working offline.
---
\`\`\`ts
const leyra = "local-first";
\`\`\``;

const ROADMAP = `# Roadmap
Track work in the Tasks database below.
## Now
- Editor core and sync
- Workspaces and permissions
## Next
- Search and file storage`;

const snapshotFor = (blocks: BlockNode[]) => {
  const doc = createDocFromBlocks(blocks);
  const snapshot = { state: toBase64(Y.encodeStateAsUpdate(doc)), seq: 0, plaintext: plaintextFromBlocks(blocks), updatedAt: new Date().toISOString() };
  doc.destroy();
  return snapshot;
};

export const seed = async (url = resolveDatabaseUrl()) => {
  await runMigrations(url, () => {});
  const client = postgres(url, { max: 1, onnotice: () => {} });
  const db = drizzle(client, { schema });
  try {
    const passwordHash = await Bun.password.hash(DEMO_PASSWORD);
    const [user] = await db
      .insert(schema.users)
      .values({ email: DEMO_EMAIL, name: "Demo User", passwordHash })
      .onConflictDoUpdate({ target: schema.users.email, set: { passwordHash } })
      .returning();

    const existing = await db.select().from(schema.workspaces).where(eq(schema.workspaces.slug, DEMO_SLUG)).limit(1);
    if (existing.length > 0) {
      await db
        .insert(schema.memberships)
        .values({ workspaceId: existing[0].id, userId: user.id, role: "owner" })
        .onConflictDoNothing();
      console.log(`seed: workspace "${DEMO_SLUG}" already exists (${existing[0].id})`);
      return { userId: user.id, workspaceId: existing[0].id };
    }

    const [workspace] = await db.insert(schema.workspaces).values({ name: "Demo Workspace", slug: DEMO_SLUG }).returning();
    await db.insert(schema.memberships).values({ workspaceId: workspace.id, userId: user.id, role: "owner" });

    const [database] = await db.insert(schema.databases).values({ workspaceId: workspace.id, name: "Tasks", icon: "✅" }).returning();
    const statusOptions = [
      { id: crypto.randomUUID(), name: "Todo", color: "#94a3b8" },
      { id: crypto.randomUUID(), name: "In progress", color: "#2563eb" },
      { id: crypto.randomUUID(), name: "Done", color: "#16a34a" }
    ];
    const [status, points, due, shipped] = await db
      .insert(schema.dbProperties)
      .values([
        { dbId: database.id, name: "Status", type: "select", config: { options: statusOptions }, position: "1" },
        { dbId: database.id, name: "Points", type: "number", config: {}, position: "2" },
        { dbId: database.id, name: "Due", type: "date", config: {}, position: "3" },
        { dbId: database.id, name: "Shipped", type: "checkbox", config: {}, position: "4" }
      ])
      .returning();
    const tasks: Array<[string, number, number, string, boolean]> = [
      ["Editor core", 2, 8, "2026-01-15", true],
      ["Realtime sync", 2, 5, "2026-01-30", true],
      ["Database views", 1, 5, "2026-02-14", false],
      ["Search", 0, 3, "2026-03-01", false],
      ["File storage", 0, 3, "2026-03-15", false]
    ];
    for (const [index, [title, statusIdx, pts, date, done]] of tasks.entries()) {
      const [entry] = await db
        .insert(schema.dbEntries)
        .values({ dbId: database.id, title, position: String(index + 1), createdBy: user.id })
        .returning();
      await db.insert(schema.dbEntryProperties).values([
        { entryId: entry.id, propertyId: status.id, value: statusOptions[statusIdx].id },
        { entryId: entry.id, propertyId: points.id, value: pts },
        { entryId: entry.id, propertyId: due.id, value: date },
        { entryId: entry.id, propertyId: shipped.id, value: done }
      ]);
    }
    await db.insert(schema.dbViews).values([
      { dbId: database.id, name: "All tasks", type: "table", config: { sorts: [{ propertyId: due.id, direction: "asc" }] }, position: "1" },
      { dbId: database.id, name: "Board", type: "board", config: { groupBy: status.id }, position: "2" },
      { dbId: database.id, name: "Gallery", type: "gallery", config: { descriptionField: status.id }, position: "3" }
    ]);

    const welcomeBlocks = markdownToBlocks(WELCOME);
    const roadmapBlocks = [...markdownToBlocks(ROADMAP), { id: crypto.randomUUID(), type: "database_view" as const, props: { dbId: database.id }, children: [] }];
    const [welcome] = await db
      .insert(schema.pages)
      .values({ workspaceId: workspace.id, title: "Welcome", icon: "👋", position: "1", createdBy: user.id, snapshot: snapshotFor(welcomeBlocks) })
      .returning();
    const [roadmap] = await db
      .insert(schema.pages)
      .values({ workspaceId: workspace.id, title: "Roadmap", icon: "🗺️", position: "2", createdBy: user.id, snapshot: snapshotFor(roadmapBlocks) })
      .returning();
    await db.insert(schema.pages).values({
      workspaceId: workspace.id,
      parentId: roadmap.id,
      title: "Release notes",
      icon: "📝",
      position: "1",
      createdBy: user.id,
      snapshot: snapshotFor(markdownToBlocks("# Release notes\n- First public preview"))
    });
    for (const [page, blocks] of [
      [welcome, welcomeBlocks],
      [roadmap, roadmapBlocks]
    ] as const) {
      await db.insert(schema.blocks).values(
        blocks.map((b: BlockNode, i: number) => ({ id: b.id, pageId: page.id, type: b.type, props: b.props, position: String(i).padStart(6, "0") }))
      );
    }
    const check = await db
      .select()
      .from(schema.memberships)
      .where(and(eq(schema.memberships.workspaceId, workspace.id), eq(schema.memberships.userId, user.id)));
    console.log(`seed: created workspace ${workspace.id} (${check.length} member) — login ${DEMO_EMAIL} / ${DEMO_PASSWORD}`);
    return { userId: user.id, workspaceId: workspace.id };
  } finally {
    await client.end();
  }
};

if (import.meta.main) {
  seed().catch((err) => {
    console.error(err);
    process.exit(1);
  });
}
