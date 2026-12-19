# API reference

REST JSON under `/api/v1` on the server (`leyra-server`, default `:3000`); WebSocket sync at `/sync` on the same port, and on
`SYNC_PORT` (default `:3001`, off when `0`, as in the Docker image).
Errors are `{ "error": "<code>", "message": "...", "details"?: [...] }` with conventional status codes
(400 validation, 401 unauthenticated, 403 insufficient role, 404 missing *or not visible*, 409 conflict, 413 too large, 429 rate limited).

## Authentication

Requests authenticate with `Authorization: Bearer <access token>` or the httpOnly `leyra_access` cookie. Cookie-authenticated
state-changing requests must also send `x-leyra-client: <anything>` (CSRF guard). CORS allows credentialed requests from `CORS_ORIGINS`.

```yaml
openapi: 3.1.0
info: { title: Leyra API, version: 1.0.0 }
servers: [{ url: http://localhost:3000 }]
components:
  securitySchemes:
    bearer: { type: http, scheme: bearer, bearerFormat: JWT }
    cookie: { type: apiKey, in: cookie, name: leyra_access }
  schemas:
    Tokens:
      type: object
      properties:
        token: { type: string, description: "JWT access token (15 min)" }
        refresh: { type: string, description: "Opaque refresh token (also set as httpOnly cookie, rotated on use)" }
        expiresIn: { type: integer }
        user: { $ref: "#/components/schemas/User" }
    User: { type: object, properties: { id: { type: string, format: uuid }, email: { type: string }, name: { type: string, nullable: true } } }
    Block:
      type: object
      required: [id, type, props]
      properties:
        id: { type: string }
        type: { enum: [paragraph, heading, bulleted_list, numbered_list, todo, quote, code, divider, database_view, embed] }
        props: { type: object, description: "text, level, done, language, url, fileId, name, mime, dbId, viewId (per type)" }
        children: { type: array, items: { $ref: "#/components/schemas/Block" } }
    Entry:
      type: object
      properties:
        id: { type: string, format: uuid }
        title: { type: string }
        values: { type: object, additionalProperties: true, description: "keyed by property id" }
security: [{ bearer: [] }, { cookie: [] }]
paths:
  /api/v1/auth/register: { post: { security: [], summary: "email, password (≥8), name? → Tokens (201)" } }
  /api/v1/auth/login: { post: { security: [], summary: "email, password → Tokens" } }
  /api/v1/auth/magic: { post: { security: [], summary: "email → { status: sent, devLink? } (devLink only when MAGIC_LINK_DEV_EXPOSE)" } }
  /api/v1/auth/magic/verify: { post: { security: [], summary: "token → Tokens (single use, 15 min)" } }
  /api/v1/auth/refresh: { post: { security: [], summary: "refresh (body or cookie) → rotated Tokens; reuse revokes the token family" } }
  /api/v1/auth/logout: { post: { security: [], summary: "revokes the refresh family and clears cookies" } }
  /api/v1/auth/me: { get: { summary: User }, patch: { summary: "name?, currentPassword?, newPassword? (password change signs out other sessions)" } }
```

## Endpoints

| Method & path | Role | Notes |
| --- | --- | --- |
| `GET /health` | – | `{status, checks: {db, search, storage}}`; 503 when the DB is down |
| **Workspaces** | | |
| `GET /workspaces` | member | Workspaces of the caller with role and member count |
| `POST /workspaces` `{name, slug?}` | any user | Creates workspace + owner membership + “Getting started” page; taken slug → 409 |
| `GET /workspaces/:id` · `GET /workspaces/:id/tree` | viewer | Workspace (+role) · sidebar payload `{role, pages, databases}` |
| `PATCH /workspaces/:id` `{name}` · `DELETE /workspaces/:id` | admin · owner | |
| `GET/POST /workspaces/:id/members` `{email \| userId, role}` | viewer / admin | Unknown emails get a passwordless account (magic-link sign-in) |
| `POST /workspaces/:id/members/:userId/role` · `DELETE …/members/:userId` | admin (self may leave) | Only owners grant/alter owner; last owner is protected (409) |
| `GET /workspaces/:id/audit?limit&before` | admin | Audit trail |
| `GET/POST /workspaces/:id/templates` `{pageId, name, description}` · `DELETE …/templates/:templateId` | viewer / editor | Built-in + workspace templates |
| `GET /workspaces/:id/trash` | viewer | Top-most archived pages |
| **Pages** | | |
| `GET /pages?workspaceId&archived` · `POST /pages` | viewer · editor | Create with `title, icon, parentId, templateId, blocks[] or markdown` |
| `GET /pages/:id` · `PATCH /pages/:id` `{title, icon, parentId, position, version?}` | viewer · editor | `version` enables optimistic concurrency (409 on mismatch); cycles rejected |
| `DELETE /pages/:id[?permanent=true]` · `POST /pages/:id/restore` | editor (permanent: admin or creator) | Soft delete includes subpages |
| `GET /pages/:id/blocks` · `POST /pages/:id/blocks` `{blocks \| markdown, mode: append\|replace}` | viewer · editor | REST view of the Yjs doc; writes are merged into live sessions |
| `GET /pages/:id/export[?format=json]` | viewer | Markdown download (or JSON blocks) |
| `GET/POST /pages/:id/versions` · `GET …/versions/:vid` · `POST …/versions/:vid/restore` | viewer / editor | Automatic (≤ every 10 min) + manual versions |
| `GET/POST /pages/:id/permissions` `{email \| userId, role}` · `DELETE …/permissions/:userId` | admin | Page grants inherit to subpages |
| **Databases** | | |
| `GET /databases?workspaceId` · `POST /databases` `{workspaceId, name}` | viewer · editor | New databases get a default table view |
| `GET /databases/:id` | viewer | Database + role + properties + views + preferredViewId |
| `PATCH /databases/:id` · `DELETE /databases/:id` | editor | |
| `GET/POST /databases/:id/properties` `{name, type, config}` · `PATCH/DELETE …/properties/:pid` | viewer / editor | Types: text, number, select, multi_select, relation, date, checkbox, url, user, file; type change clears values |
| `GET /databases/:id/entries?viewId&config` · `POST` `{title, values}` | viewer · editor | `values` keyed by property id or name, validated per type |
| `GET/PATCH/DELETE /databases/:id/entries/:entryId` | viewer / editor | PATCH merges values |
| `GET/POST /databases/:id/views` `{name, type, config}` · `PATCH/DELETE …/views/:viewId` · `POST …/views/:viewId/select` | viewer / editor | Config: `sorts, filters, groupBy, descriptionField, visibleProperties` |
| `GET/POST /databases/:id/automations` · `PATCH/DELETE /automations/:id` · `GET /automations/:id/runs` | viewer / editor | See Automations below |
| `GET/POST /workspaces/:id/plugins` `{manifest, wasm (base64)}` · `PATCH/DELETE /plugins/:id` · `POST /plugins/:id/run` `{payload?, dryRun?}` · `GET /plugins/:id/runs` | admin | See Plugins below |
| **Files** | | |
| `POST /files/sign` `{workspaceId, filename, mime, size}` | editor | → `{fileId, key, url, method: PUT, headers, expiresAt}`; ≤ `MAX_UPLOAD_BYTES` |
| `POST /files/metadata` `{workspaceId, key, name?}` | editor | Finalises after verifying the object exists |
| `GET /files?workspaceId` · `GET /files/:id` · `GET /files/:id/download` · `GET /files/:id/content` (302) · `DELETE /files/:id` | viewer / editor | Signed GET URLs expire after `MINIO_EXPIRES` (600 s) |
| **Search** | | |
| `GET /search?q&workspaceId&limit&offset` | member | Pages + entries, filtered to the caller's workspaces and direct grants |

### Automations

```json
{
  "name": "Escalate",
  "trigger": {
    "event": "entry.updated",
    "watch": ["<priorityPropertyId>"],
    "conditions": [{ "propertyId": "<priorityPropertyId>", "op": "equals", "value": "High" }]
  },
  "actions": [
    { "type": "set_property", "propertyId": "<statusPropertyId>", "value": "Triaged" },
    { "type": "create_page", "title": "Incident: {{title}}" },
    { "type": "send_email", "userId": "<memberId>", "subject": "Escalated: {{title}} ({{Priority}})" }
  ]
}
```

Writes performed by automations never trigger other automations. Each execution is logged in `automation_runs`.

### Plugins

A plugin is a WebAssembly module plus a manifest:

```json
{ "name": "Lead triage", "version": "1.0.0", "events": ["entry.created"], "permissions": ["entries:read", "entries:write", "pages:write"], "databases": ["<dbId>"], "config": {} }
```

Module ABI — imports only from `leyra`: `memory` (required; the module must not define its own), `input_len() -> i32`,
`read_input(ptr)`, `emit(ptr, len) -> i32`, `log(ptr, len)`; export `handle() -> i32`. The input is JSON
`{event, workspaceId, plugin, config, payload?, dbId?, entryId?, changed?, entry?, properties?}` (`entry`/`properties` only with `entries:read`).
Emitted actions: `{"type":"set_property","entryId"?,"propertyId","value"}` (`entries:write`), `{"type":"create_page","title","parentId"?,"markdown"?}` (`pages:write`),
`{"type":"send_email","userId","subject","body"?}` (`notify`, members only). String fields may use `{{entry.id}}`, `{{entry.title}}`, `{{event}}`.
Limits per run: 1 s, 4 MiB memory, 20 actions, 50 log lines; modules ≤ 1 MiB.

## Sync WebSocket

`ws://<server>/sync?docId=<page:ID | db:ID | workspace:ID>&token=<access token>` (or the access cookie).
All frames are JSON envelopes `{type, ...}`; Yjs updates are base64 in `payload`.

| Direction | Message | Meaning |
| --- | --- | --- |
| S→C | `{type: "ready", clientId, role, readOnly, persistent}` | Connection accepted; viewers/commenters are read-only |
| S→C | `{type: "sync", initial: true, payload, stateVector}` | Full state on join; reply with `Y.encodeStateAsUpdate(doc, stateVector)` to upload offline edits |
| C↔S | `{type: "sync", payload}` | Incremental Yjs update (persisted as a delta, relayed to peers) |
| C→S / S→C | `{type: "awareness", payload}` / `{type: "awareness", states, removed?}` | Presence; identity is stamped by the server from the token |
| C→S / S→C | `{type: "view_select", viewId}` / `{…, actorId, actorName, serverTime}` | Database view switch awareness |
| S→C | `{type: "doc_changed", reason, entityId?}` | REST-side change (page meta, entries, views, sidebar) — refetch |
| C→S / S→C | `{type: "ping"}` / `{type: "pong", serverTime}` | Keep-alive |
