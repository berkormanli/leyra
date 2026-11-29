/// <reference lib="webworker" />
/**
 * Plugin sandbox worker. The WebAssembly instance receives only the `leyra` host ABI; everything
 * else in this worker (fetch, Bun APIs, …) is unreachable from plugin code. The parent terminates
 * the worker when the time budget is exceeded, which also stops infinite loops.
 */
import { PLUGIN_LIMITS } from "@leyra/shared";

export interface SandboxRequest {
  wasm: Uint8Array;
  input: string;
  memoryMinPages: number;
}

export interface SandboxResponse {
  ok: boolean;
  result?: number;
  emitted: string[];
  logs: string[];
  rejected: number;
  error?: string;
}

declare const self: Worker;

self.onmessage = async (event: MessageEvent<SandboxRequest>) => {
  const { wasm, input, memoryMinPages } = event.data;
  const emitted: string[] = [];
  const logs: string[] = [];
  let rejected = 0;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder();
  const inputBytes = encoder.encode(input);
  const memory = new WebAssembly.Memory({ initial: Math.max(1, memoryMinPages), maximum: PLUGIN_LIMITS.maxMemoryPages });
  const view = (ptr: number, len: number) => {
    if (ptr < 0 || len < 0 || ptr + len > memory.buffer.byteLength) throw new Error("out-of-bounds memory access");
    return new Uint8Array(memory.buffer, ptr, len);
  };
  const imports = {
    leyra: {
      memory,
      input_len: () => inputBytes.length,
      read_input: (ptr: number) => {
        view(ptr, inputBytes.length).set(inputBytes);
      },
      emit: (ptr: number, len: number) => {
        if (emitted.length >= PLUGIN_LIMITS.maxActions || len > PLUGIN_LIMITS.maxActionBytes) {
          rejected++;
          return -1;
        }
        emitted.push(decoder.decode(view(ptr, len)));
        return 0;
      },
      log: (ptr: number, len: number) => {
        if (logs.length < PLUGIN_LIMITS.maxLogLines) logs.push(decoder.decode(view(ptr, Math.min(len, PLUGIN_LIMITS.maxLogBytes))));
      }
    }
  };
  try {
    const { instance } = await WebAssembly.instantiate(wasm, imports);
    const handle = instance.exports.handle as () => number;
    const result = handle();
    self.postMessage({ ok: result === 0, result, emitted, logs, rejected, error: result === 0 ? undefined : `handle() returned ${result}` } satisfies SandboxResponse);
  } catch (err) {
    self.postMessage({ ok: false, emitted, logs, rejected, error: `trap: ${(err as Error).message}` } satisfies SandboxResponse);
  }
};
