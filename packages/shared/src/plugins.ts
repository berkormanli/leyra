/**
 * Phase 8 plugin API (TECHNICAL_SOURCE_OF_TRUTH.md §3 "Plugins").
 *
 * A plugin is a WebAssembly module + manifest. The module runs in a sandbox with no ambient authority:
 * it may import only the `leyra` host ABI below (no WASI, network, filesystem or clock), its memory is
 * owned and capped by the host, every run is time-boxed, and the actions it emits are checked against
 * the permissions granted in the manifest before the host executes them.
 *
 * ABI (all imports from module "leyra"):
 *   memory                       (memory, required — the module must not define its own)
 *   input_len() -> i32           byte length of the UTF-8 JSON event
 *   read_input(ptr: i32)         copies the event JSON into memory at ptr
 *   emit(ptr: i32, len: i32) -> i32   queue one JSON action; 0 = accepted, -1 = rejected (limits)
 *   log(ptr: i32, len: i32)      append a UTF-8 log line
 * Exports: handle() -> i32       entry point; non-zero return marks the run as failed
 */

export const PLUGIN_EVENTS = ["entry.created", "entry.updated", "manual"] as const;
export type PluginEvent = (typeof PLUGIN_EVENTS)[number];

export const PLUGIN_PERMISSIONS = ["entries:read", "entries:write", "pages:write", "notify"] as const;
export type PluginPermission = (typeof PLUGIN_PERMISSIONS)[number];

export const PLUGIN_HOST_FUNCTIONS = ["input_len", "read_input", "emit", "log"] as const;

export interface PluginManifest {
  name: string;
  version: string;
  description?: string;
  events: PluginEvent[];
  permissions: PluginPermission[];
  /** Restrict entry events (and entry writes) to these databases; empty = whole workspace. */
  databases?: string[];
  /** Free-form settings passed to the plugin in its input. */
  config?: Record<string, unknown>;
}

export type PluginAction =
  | { type: "set_property"; entryId?: string; propertyId: string; value: unknown }
  | { type: "create_page"; title: string; parentId?: string | null; markdown?: string }
  | { type: "send_email"; userId: string; subject: string; body?: string };

export const PLUGIN_ACTION_PERMISSION: Record<PluginAction["type"], PluginPermission> = {
  set_property: "entries:write",
  create_page: "pages:write",
  send_email: "notify"
};

export const PLUGIN_LIMITS = {
  maxModuleBytes: 1024 * 1024,
  maxMemoryPages: 64, // 4 MiB
  timeoutMs: 1000,
  maxActions: 20,
  maxActionBytes: 16 * 1024,
  maxLogLines: 50,
  maxLogBytes: 2048
} as const;

const SEMVER = /^\d+\.\d+\.\d+(?:[-+][\w.-]+)?$/;

export const validateManifest = (input: unknown): { ok: true; manifest: PluginManifest } | { ok: false; errors: string[] } => {
  const errors: string[] = [];
  const m = (input ?? {}) as Partial<PluginManifest>;
  if (typeof m.name !== "string" || !m.name.trim() || m.name.length > 80) errors.push("name must be 1-80 characters");
  if (typeof m.version !== "string" || !SEMVER.test(m.version)) errors.push("version must be semver (e.g. 1.0.0)");
  if (m.description !== undefined && (typeof m.description !== "string" || m.description.length > 500)) errors.push("description must be ≤ 500 characters");
  if (!Array.isArray(m.events) || m.events.length === 0 || !m.events.every((e) => (PLUGIN_EVENTS as readonly string[]).includes(e))) {
    errors.push(`events must be a non-empty subset of ${PLUGIN_EVENTS.join(", ")}`);
  }
  if (!Array.isArray(m.permissions) || !m.permissions.every((p) => (PLUGIN_PERMISSIONS as readonly string[]).includes(p))) {
    errors.push(`permissions must be a subset of ${PLUGIN_PERMISSIONS.join(", ")}`);
  }
  if (m.databases !== undefined && (!Array.isArray(m.databases) || !m.databases.every((d) => typeof d === "string"))) errors.push("databases must be a list of ids");
  if (m.config !== undefined && (typeof m.config !== "object" || m.config === null || Array.isArray(m.config))) errors.push("config must be an object");
  if (m.config !== undefined && JSON.stringify(m.config).length > 8192) errors.push("config too large");
  if (errors.length > 0) return { ok: false, errors };
  return {
    ok: true,
    manifest: {
      name: m.name!.trim(),
      version: m.version!,
      description: m.description,
      events: Array.from(new Set(m.events!)),
      permissions: Array.from(new Set(m.permissions!)),
      databases: m.databases,
      config: m.config
    }
  };
};

/** Parses an emitted action; returns null when malformed. */
export const parsePluginAction = (raw: string): PluginAction | null => {
  let data: Record<string, unknown>;
  try {
    data = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!data || typeof data !== "object") return null;
  switch (data.type) {
    case "set_property":
      return typeof data.propertyId === "string" && (data.entryId === undefined || typeof data.entryId === "string")
        ? { type: "set_property", propertyId: data.propertyId, entryId: data.entryId as string | undefined, value: data.value }
        : null;
    case "create_page":
      return typeof data.title === "string"
        ? {
            type: "create_page",
            title: data.title,
            parentId: typeof data.parentId === "string" ? data.parentId : null,
            markdown: typeof data.markdown === "string" ? data.markdown : undefined
          }
        : null;
    case "send_email":
      return typeof data.userId === "string" && typeof data.subject === "string"
        ? { type: "send_email", userId: data.userId, subject: data.subject, body: typeof data.body === "string" ? data.body : undefined }
        : null;
    default:
      return null;
  }
};

// ---------------------------------------------------------------------------------------------
// Static module inspection (no instantiation): imports/exports, memory limits, forbidden sections.
// ---------------------------------------------------------------------------------------------

export interface ModuleInspection {
  ok: boolean;
  errors: string[];
  memoryMinPages?: number;
  memoryMaxPages?: number | null;
}

const readLeb = (bytes: Uint8Array, pos: number): [number, number] => {
  let result = 0;
  let shift = 0;
  let byte: number;
  do {
    byte = bytes[pos++];
    result |= (byte & 0x7f) << shift;
    shift += 7;
  } while (byte & 0x80 && shift < 35);
  return [result >>> 0, pos];
};

const SECTION_IMPORT = 2;
const SECTION_MEMORY = 5;
const SECTION_EXPORT = 7;
const SECTION_START = 8;

/** Validates a plugin module against the ABI without running it. */
export const inspectPluginModule = (bytes: Uint8Array): ModuleInspection => {
  const errors: string[] = [];
  if (bytes.length > PLUGIN_LIMITS.maxModuleBytes) return { ok: false, errors: [`module exceeds ${PLUGIN_LIMITS.maxModuleBytes} bytes`] };
  if (bytes.length < 8 || bytes[0] !== 0x00 || bytes[1] !== 0x61 || bytes[2] !== 0x73 || bytes[3] !== 0x6d) {
    return { ok: false, errors: ["not a WebAssembly module"] };
  }
  let pos = 8;
  let memoryMin: number | undefined;
  let memoryMax: number | null | undefined;
  let hasHandle = false;
  const decoder = new TextDecoder();
  const readName = (p: number): [string, number] => {
    const [len, after] = readLeb(bytes, p);
    return [decoder.decode(bytes.subarray(after, after + len)), after + len];
  };
  try {
    while (pos < bytes.length) {
      const id = bytes[pos++];
      const [size, start] = readLeb(bytes, pos);
      const end = start + size;
      if (end > bytes.length) throw new Error("truncated section");
      if (id === SECTION_MEMORY) errors.push("module must import leyra.memory instead of defining its own memory");
      if (id === SECTION_START) errors.push("start functions are not allowed (use the exported handle)");
      if (id === SECTION_IMPORT) {
        const [count, first] = readLeb(bytes, start);
        let p = first;
        for (let i = 0; i < count; i++) {
          let mod: string;
          let name: string;
          [mod, p] = readName(p);
          [name, p] = readName(p);
          const kind = bytes[p++];
          if (kind === 0x00) {
            [, p] = readLeb(bytes, p); // type index
            if (mod !== "leyra" || !(PLUGIN_HOST_FUNCTIONS as readonly string[]).includes(name)) errors.push(`forbidden import ${mod}.${name}`);
          } else if (kind === 0x02) {
            const flags = bytes[p++];
            let min: number;
            [min, p] = readLeb(bytes, p);
            let max: number | null = null;
            if (flags & 0x01) [max, p] = readLeb(bytes, p);
            if (mod !== "leyra" || name !== "memory") errors.push(`forbidden import ${mod}.${name}`);
            if (flags & 0x02) errors.push("shared memory is not allowed");
            memoryMin = min;
            memoryMax = max;
          } else {
            errors.push(`forbidden import ${mod}.${name} (only functions and memory may be imported)`);
            break;
          }
        }
      }
      if (id === SECTION_EXPORT) {
        const [count, first] = readLeb(bytes, start);
        let p = first;
        for (let i = 0; i < count; i++) {
          let name: string;
          [name, p] = readName(p);
          const kind = bytes[p++];
          [, p] = readLeb(bytes, p);
          if (name === "handle" && kind === 0x00) hasHandle = true;
        }
      }
      pos = end;
    }
  } catch (err) {
    return { ok: false, errors: [`malformed module: ${(err as Error).message}`] };
  }
  if (memoryMin === undefined) errors.push("module must import leyra.memory");
  else if (memoryMin > PLUGIN_LIMITS.maxMemoryPages) errors.push(`module requests ${memoryMin} memory pages (max ${PLUGIN_LIMITS.maxMemoryPages})`);
  if (!hasHandle) errors.push("module must export a handle() function");
  return { ok: errors.length === 0, errors, memoryMinPages: memoryMin, memoryMaxPages: memoryMax };
};

// ---------------------------------------------------------------------------------------------
// Minimal WebAssembly encoder for example plugins (and tests). Real plugins are compiled from
// Rust / Zig / AssemblyScript / TinyGo targeting wasm32 with the `leyra` imports above.
// ---------------------------------------------------------------------------------------------

const leb = (n: number): number[] => {
  const out: number[] = [];
  do {
    let byte = n & 0x7f;
    n >>>= 7;
    if (n !== 0) byte |= 0x80;
    out.push(byte);
  } while (n !== 0);
  return out;
};
const sleb = (n: number): number[] => {
  const out: number[] = [];
  let more = true;
  while (more) {
    let byte = n & 0x7f;
    n >>= 7;
    if ((n === 0 && (byte & 0x40) === 0) || (n === -1 && (byte & 0x40) !== 0)) more = false;
    else byte |= 0x80;
    out.push(byte);
  }
  return out;
};
const str = (s: string) => {
  const b = Array.from(new TextEncoder().encode(s));
  return [...leb(b.length), ...b];
};
const vec = (items: number[][]) => [...leb(items.length), ...items.flat()];
const section = (id: number, body: number[]) => [id, ...leb(body.length), ...body];

const I32 = 0x7f;
const OP = { call: 0x10, i32const: 0x41, drop: 0x1a, loop: 0x03, br: 0x0c, end: 0x0b, localGet: 0x20, localSet: 0x21, void: 0x40 };

export interface ExampleModuleOptions {
  /** JSON actions written into the data segment and emitted in order. */
  actions?: unknown[];
  /** Log lines emitted before the actions. */
  logs?: string[];
  /** Log the raw input JSON (exercises input_len/read_input). */
  echoInput?: boolean;
  /** Spin forever (to demonstrate the timeout). */
  spin?: boolean;
  /** Add a forbidden import (to demonstrate install-time rejection). */
  forbiddenImport?: string;
}

/** Assembles a tiny plugin module that emits fixed actions/logs (host interpolates {{entry.*}}). */
export const buildExamplePlugin = (opts: ExampleModuleOptions = {}): Uint8Array => {
  const strings = [...(opts.logs ?? []).map((s) => ({ kind: "log" as const, s })), ...(opts.actions ?? []).map((a) => ({ kind: "emit" as const, s: JSON.stringify(a) }))];
  const enc = new TextEncoder();
  let offset = 0;
  const segments = strings.map((item) => {
    const bytes = Array.from(enc.encode(item.s));
    const seg = { ...item, offset, bytes };
    offset += bytes.length;
    return seg;
  });
  const inputOffset = Math.max(1024, offset + 16);

  // types: 0 () -> i32, 1 (i32) -> (), 2 (i32,i32) -> i32, 3 (i32,i32) -> ()
  const types = vec([
    [0x60, 0, 1, I32],
    [0x60, 1, I32, 0],
    [0x60, 2, I32, I32, 1, I32],
    [0x60, 2, I32, I32, 0]
  ]);
  const imports: number[][] = [
    [...str("leyra"), ...str("memory"), 0x02, 0x00, ...leb(1)],
    [...str("leyra"), ...str("input_len"), 0x00, ...leb(0)],
    [...str("leyra"), ...str("read_input"), 0x00, ...leb(1)],
    [...str("leyra"), ...str("emit"), 0x00, ...leb(2)],
    [...str("leyra"), ...str("log"), 0x00, ...leb(3)]
  ];
  if (opts.forbiddenImport) imports.push([...str("env"), ...str(opts.forbiddenImport), 0x00, ...leb(0)]);
  const importedFuncs = opts.forbiddenImport ? 5 : 4;
  const F = { input_len: 0, read_input: 1, emit: 2, log: 3 };

  const body: number[] = [];
  const locals: number[][] = [];
  if (opts.spin) body.push(OP.loop, OP.void, OP.br, 0, OP.end);
  for (const seg of segments.filter((s) => s.kind === "log")) {
    body.push(OP.i32const, ...sleb(seg.offset), OP.i32const, ...sleb(seg.bytes.length), OP.call, F.log);
  }
  if (opts.echoInput) {
    locals.push([1, I32]);
    body.push(OP.call, F.input_len, OP.localSet, 0);
    body.push(OP.i32const, ...sleb(inputOffset), OP.call, F.read_input);
    body.push(OP.i32const, ...sleb(inputOffset), OP.localGet, 0, OP.call, F.log);
  }
  for (const seg of segments.filter((s) => s.kind === "emit")) {
    body.push(OP.i32const, ...sleb(seg.offset), OP.i32const, ...sleb(seg.bytes.length), OP.call, F.emit, OP.drop);
  }
  body.push(OP.i32const, 0, OP.end);
  const funcBody = [...vec(locals), ...body];

  const data = segments.length
    ? section(11, vec(segments.map((seg) => [0x00, OP.i32const, ...sleb(seg.offset), OP.end, ...leb(seg.bytes.length), ...seg.bytes])))
    : [];

  return new Uint8Array([
    0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00,
    ...section(1, types),
    ...section(2, vec(imports)),
    ...section(3, vec([leb(0)])),
    ...section(7, vec([[...str("handle"), 0x00, ...leb(importedFuncs)]])),
    ...section(10, vec([[...leb(funcBody.length), ...funcBody]])),
    ...data
  ]);
};
