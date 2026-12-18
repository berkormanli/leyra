/**
 * Phase 0 / part A, reverse direction: Yjs must read what yrs wrote (spike/rust-out/*.json,
 * produced by `cargo run -p yrs-compat`).
 *
 *   bun spike/yrs-compat/js/verify.ts
 */
import * as Y from "yjs";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fromBase64, readBlocks } from "../../../packages/shared/src/index";

const DIR = join(import.meta.dir, "..", "..", "rust-out");

/** Key-order-insensitive JSON (serde_json sorts object keys, JS keeps insertion order). */
const canonical = (v: unknown): unknown => {
  if (Array.isArray(v)) return v.map(canonical);
  if (v && typeof v === "object") {
    return Object.fromEntries(Object.keys(v as object).sort().map((k) => [k, canonical((v as Record<string, unknown>)[k])]));
  }
  return v;
};

let passed = 0;
const failed: string[] = [];
for (const file of readdirSync(DIR).filter((f) => f.endsWith(".json")).sort()) {
  const fx = JSON.parse(readFileSync(join(DIR, file), "utf8")) as { name: string; updates: string[]; expected: unknown; jsBytes?: number; rustBytes?: number };
  const doc = new Y.Doc();
  for (const u of fx.updates) Y.applyUpdate(doc, fromBase64(u));
  const got = JSON.stringify(canonical(readBlocks(doc)));
  const want = JSON.stringify(canonical(fx.expected));
  const sizes = fx.rustBytes !== undefined ? ` (yrs state ${fx.rustBytes} B, Yjs updates ${fx.jsBytes} B)` : "";
  if (got === want) {
    passed++;
    console.log(`  ok    ${fx.name}: Yjs reads yrs output${sizes}`);
  } else {
    failed.push(fx.name);
    console.log(`  FAIL  ${fx.name}\n    yjs:  ${got}\n    want: ${want}`);
  }
}
console.log(`\n${passed} passed, ${failed.length} failed`);
if (failed.length) process.exit(1);
