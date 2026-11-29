import { inspectPluginModule, PLUGIN_LIMITS } from "@leyra/shared";
import type { SandboxRequest, SandboxResponse } from "./sandbox-worker";

export type SandboxOutcome = (SandboxResponse & { status: "success" | "error" }) | { status: "timeout"; ok: false; emitted: string[]; logs: string[]; rejected: number; error: string };

/**
 * Runs a plugin module once in a fresh worker with a hard wall-clock budget. The module is re-checked
 * against the ABI before every run.
 */
export const runInSandbox = (wasm: Uint8Array, input: unknown, timeoutMs: number = PLUGIN_LIMITS.timeoutMs): Promise<SandboxOutcome> => {
  const inspection = inspectPluginModule(wasm);
  if (!inspection.ok) return Promise.resolve({ status: "error", ok: false, emitted: [], logs: [], rejected: 0, error: inspection.errors.join("; ") });
  return new Promise((resolve) => {
    const worker = new Worker(new URL("./sandbox-worker.ts", import.meta.url).href);
    let settled = false;
    const finish = (outcome: SandboxOutcome) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      worker.terminate();
      resolve(outcome);
    };
    const timer = setTimeout(
      () => finish({ status: "timeout", ok: false, emitted: [], logs: [], rejected: 0, error: `exceeded ${timeoutMs}ms time budget` }),
      timeoutMs
    );
    worker.onmessage = (event: MessageEvent<SandboxResponse>) => finish({ ...event.data, status: event.data.ok ? "success" : "error" });
    worker.onerror = (event) => finish({ status: "error", ok: false, emitted: [], logs: [], rejected: 0, error: `worker error: ${event.message}` });
    const request: SandboxRequest = { wasm, input: JSON.stringify(input), memoryMinPages: inspection.memoryMinPages ?? 1 };
    worker.postMessage(request);
  });
};
