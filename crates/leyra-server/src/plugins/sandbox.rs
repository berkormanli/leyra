//! Plugin sandbox (port of modules/plugins/sandbox.ts + sandbox-worker.ts).
//!
//! Bun ran each plugin in a fresh Worker and terminated it at the time budget. Here each run gets
//! a fresh wasmtime store (modules compiled to machine code, as JavaScriptCore compiled them); the
//! instance receives only the `leyra` host ABI, its memory is created by the host (max
//! [`limits::MAX_MEMORY_PAGES`]), and a run is interrupted at its wall-clock budget (epoch
//! interruption, checked by the compiled code), so nothing keeps running afterwards. The epoch
//! ticker runs only while a plugin does. [`run_in_worker`] is
//! `runInSandbox`: each run on a new thread of its own (the Worker), which ends with the run, and
//! the host's own timer at the budget, as Bun's `setTimeout` + `worker.terminate()`.

use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use leyra_shared::plugins::{inspect_plugin_module, limits};
use serde::Serialize;
use serde_json::Value;
use wasmtime::{Caller, Config, Engine, Linker, Memory, MemoryType, Module, Store, Trap, UpdateDeadline, Val};

/// How often a running plugin's budget is checked.
const TICK: Duration = Duration::from_millis(5);

/// One engine for every run (its compiler settings); each run has its own store.
static ENGINE: LazyLock<Engine> = LazyLock::new(|| {
    let mut config = Config::new();
    config.epoch_interruption(true);
    // Plugin memory is small (MAX_MEMORY_PAGES): reserve only that, not 4 GiB per instance.
    config.memory_reservation(u64::from(limits::MAX_MEMORY_PAGES) * 65_536);
    config.memory_guard_size(65_536);
    config.memory_reservation_for_growth(0);
    Engine::new(&config).expect("wasmtime engine")
});
static RUNNING: AtomicUsize = AtomicUsize::new(0);
static TICKING: AtomicBool = AtomicBool::new(false);

/// Advances the engine's epoch every [`TICK`] while any plugin runs (each run's deadline callback
/// then checks its own budget); the thread ends when none does.
struct Running;

impl Running {
    fn start() -> Running {
        RUNNING.fetch_add(1, Ordering::AcqRel);
        if !TICKING.swap(true, Ordering::AcqRel) {
            let _ = std::thread::Builder::new().name("leyra-plugin-ticker".into()).spawn(|| {
                loop {
                    std::thread::sleep(TICK);
                    ENGINE.increment_epoch();
                    if RUNNING.load(Ordering::Acquire) == 0 {
                        TICKING.store(false, Ordering::Release);
                        // A run that started just now saw TICKING still set: keep ticking for it.
                        if RUNNING.load(Ordering::Acquire) == 0 || TICKING.swap(true, Ordering::AcqRel) {
                            break;
                        }
                    }
                }
            });
        }
        Running
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SandboxOutcome {
    /// "success" | "error" | "timeout"
    pub status: &'static str,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<i32>,
    pub emitted: Vec<String>,
    pub logs: Vec<String>,
    pub rejected: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl SandboxOutcome {
    fn failed(error: String) -> SandboxOutcome {
        SandboxOutcome { status: "error", ok: false, result: None, emitted: vec![], logs: vec![], rejected: 0, error: Some(error) }
    }

    fn timeout(timeout_ms: u64) -> SandboxOutcome {
        SandboxOutcome { status: "timeout", ok: false, result: None, emitted: vec![], logs: vec![], rejected: 0, error: Some(format!("exceeded {timeout_ms}ms time budget")) }
    }
}

struct HostState {
    input: Vec<u8>,
    memory: Option<Memory>,
    emitted: Vec<String>,
    logs: Vec<String>,
    rejected: u32,
}

/// `TextDecoder().decode`: lossy UTF-8 without a leading BOM.
fn decode(bytes: &[u8]) -> String {
    let s = String::from_utf8_lossy(bytes);
    s.strip_prefix('\u{feff}').unwrap_or(&s).to_string()
}

fn oob() -> wasmtime::Error {
    wasmtime::Error::msg("out-of-bounds memory access")
}

fn range(mem: &[u8], ptr: i32, len: i32) -> Result<std::ops::Range<usize>, wasmtime::Error> {
    if ptr < 0 || len < 0 || (ptr as usize) + (len as usize) > mem.len() {
        return Err(oob());
    }
    Ok(ptr as usize..ptr as usize + len as usize)
}

fn memory_of(caller: &Caller<'_, HostState>) -> Result<Memory, wasmtime::Error> {
    caller.data().memory.ok_or_else(oob)
}

fn linker(engine: &Engine) -> Result<Linker<HostState>, wasmtime::Error> {
    let mut linker = Linker::<HostState>::new(engine);
    linker.func_wrap("leyra", "input_len", |caller: Caller<'_, HostState>| -> i32 { caller.data().input.len() as i32 })?;
    linker.func_wrap("leyra", "read_input", |mut caller: Caller<'_, HostState>, ptr: i32| -> Result<(), wasmtime::Error> {
        let memory = memory_of(&caller)?;
        let (mem, state) = memory.data_and_store_mut(&mut caller);
        let r = range(mem, ptr, state.input.len() as i32)?;
        mem[r].copy_from_slice(&state.input);
        Ok(())
    })?;
    linker.func_wrap("leyra", "emit", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> Result<i32, wasmtime::Error> {
        let memory = memory_of(&caller)?;
        let (mem, state) = memory.data_and_store_mut(&mut caller);
        if state.emitted.len() >= limits::MAX_ACTIONS || len > limits::MAX_ACTION_BYTES {
            state.rejected += 1;
            return Ok(-1);
        }
        let r = range(mem, ptr, len)?;
        state.emitted.push(decode(&mem[r]));
        Ok(0)
    })?;
    linker.func_wrap("leyra", "log", |mut caller: Caller<'_, HostState>, ptr: i32, len: i32| -> Result<(), wasmtime::Error> {
        let memory = memory_of(&caller)?;
        let (mem, state) = memory.data_and_store_mut(&mut caller);
        if state.logs.len() < limits::MAX_LOG_LINES {
            let r = range(mem, ptr, len.min(limits::MAX_LOG_BYTES))?;
            state.logs.push(decode(&mem[r]));
        }
        Ok(())
    })?;
    Ok(linker)
}

/// `WebAssembly.validate`
pub fn validate(wasm: &[u8]) -> bool {
    Module::validate(&ENGINE, wasm).is_ok()
}

/// `runInSandbox`: runs a plugin module once with `input` (JSON) and a wall-clock budget. The
/// module is re-checked against the ABI before every run.
/// `runInSandbox`: the run on a new thread (Bun's `new Worker`), resolved with its outcome, a worker
/// error, or a timeout at the budget, whichever comes first. The thread stops itself at the budget
/// (epoch interruption), so nothing outlives the run.
pub async fn run_in_worker(wasm: Vec<u8>, input: Value, timeout_ms: u64) -> SandboxOutcome {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new().name("leyra-plugin-worker".into()).spawn(move || {
        let _ = tx.send(run_in_sandbox(&wasm, &input, timeout_ms));
    });
    if let Err(e) = spawned {
        return SandboxOutcome::failed(format!("worker error: {e}"));
    }
    match tokio::time::timeout(Duration::from_millis(timeout_ms), rx).await {
        Ok(Ok(outcome)) => outcome,
        // The thread ended without an outcome (it panicked): Bun's `worker.onerror`.
        Ok(Err(_)) => SandboxOutcome::failed("worker error: the plugin worker stopped".into()),
        Err(_) => SandboxOutcome::timeout(timeout_ms),
    }
}

pub fn run_in_sandbox(wasm: &[u8], input: &Value, timeout_ms: u64) -> SandboxOutcome {
    let started = Instant::now();
    let deadline = started + Duration::from_millis(timeout_ms);
    let inspection = inspect_plugin_module(wasm);
    if !inspection.ok {
        return SandboxOutcome::failed(inspection.errors.join("; "));
    }
    let trap = |e: &dyn std::fmt::Display| SandboxOutcome::failed(format!("trap: {e}"));

    let _running = Running::start();
    let engine = &*ENGINE;
    let host = HostState { input: input.to_string().into_bytes(), memory: None, emitted: vec![], logs: vec![], rejected: 0 };
    let mut store = Store::new(engine, host);
    // Checked at every tick: carry on until the budget is spent, then interrupt the plugin.
    store.set_epoch_deadline(1);
    store.epoch_deadline_callback(move |_| if Instant::now() >= deadline { Err(Trap::Interrupt.into()) } else { Ok(UpdateDeadline::Continue(1)) });
    let min_pages = inspection.memory_min_pages.unwrap_or(1).max(1);
    let memory = match MemoryType::new(min_pages, Some(limits::MAX_MEMORY_PAGES)).and_then(|t| Memory::new(&mut store, t)) {
        Ok(m) => m,
        Err(e) => return trap(&e),
    };
    store.data_mut().memory = Some(memory);
    let mut linker = match linker(engine) {
        Ok(l) => l,
        Err(e) => return trap(&e),
    };
    if let Err(e) = linker.define(&store, "leyra", "memory", memory) {
        return trap(&e);
    }
    let module = match Module::new(engine, wasm) {
        Ok(m) => m,
        Err(e) => return trap(&e),
    };
    let interrupted = |e: &wasmtime::Error| e.downcast_ref::<Trap>() == Some(&Trap::Interrupt);
    let instance = match linker.instantiate(&mut store, &module) {
        Ok(i) => i,
        Err(e) if interrupted(&e) => return SandboxOutcome::timeout(timeout_ms),
        Err(e) => return trap(&e),
    };
    let Some(handle) = instance.get_func(&mut store, "handle") else { return trap(&"handle is not a function") };
    let ty = handle.ty(&store);
    let inputs: Vec<Val> = ty.params().map(|t| Val::default_for_ty(&t).unwrap_or(Val::I32(0))).collect();
    let mut outputs: Vec<Val> = ty.results().map(|t| Val::default_for_ty(&t).unwrap_or(Val::I32(0))).collect();
    match handle.call(&mut store, &inputs, &mut outputs) {
        Ok(()) => {}
        Err(e) if interrupted(&e) => return SandboxOutcome::timeout(timeout_ms),
        Err(e) => return trap(&e.root_cause()),
    }
    if Instant::now() >= deadline {
        return SandboxOutcome::timeout(timeout_ms);
    }
    let result = match outputs.first() {
        Some(Val::I32(n)) => Some(*n),
        _ => None,
    };
    let host = store.into_data();
    let ok = result == Some(0);
    SandboxOutcome {
        status: if ok { "success" } else { "error" },
        ok,
        result,
        emitted: host.emitted,
        logs: host.logs,
        rejected: host.rejected,
        error: if ok {
            None
        } else {
            Some(format!("handle() returned {}", result.map(|r| r.to_string()).unwrap_or_else(|| "undefined".into())))
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use leyra_shared::plugins::{ExampleModuleOptions, build_example_plugin};
    use serde_json::json;

    #[test]
    fn runs_handle_with_the_host_abi() {
        let wasm = build_example_plugin(&ExampleModuleOptions {
            logs: vec!["hello".into()],
            echo_input: true,
            actions: vec![json!({ "type": "create_page", "title": "t" })],
            ..Default::default()
        });
        let outcome = run_in_sandbox(&wasm, &json!({ "event": "manual", "n": 1 }), 1000);
        assert_eq!(outcome.status, "success", "{:?}", outcome.error);
        assert_eq!(outcome.logs, ["hello", r#"{"event":"manual","n":1}"#]);
        // Compare parsed: key order depends on whether serde_json's preserve_order is unified in.
        let emitted: Vec<serde_json::Value> = outcome.emitted.iter().map(|e| serde_json::from_str(e).unwrap()).collect();
        assert_eq!(emitted, [json!({ "type": "create_page", "title": "t" })]);
        assert!(validate(&wasm));
    }

    #[test]
    fn stops_runaway_plugins_at_the_budget() {
        let started = Instant::now();
        let outcome = run_in_sandbox(&build_example_plugin(&ExampleModuleOptions { spin: true, ..Default::default() }), &json!({}), 300);
        assert_eq!(outcome.status, "timeout");
        assert!(started.elapsed() < Duration::from_millis(2000));
    }

    /// `runInSandbox`: a worker per run, resolved at the budget, and nothing left running after.
    #[tokio::test]
    async fn runs_each_plugin_in_its_own_worker() {
        let threads = || std::fs::read_dir("/proc/self/task").map(|d| d.count()).ok();
        let before = threads();
        let started = Instant::now();
        let spin = run_in_worker(build_example_plugin(&ExampleModuleOptions { spin: true, ..Default::default() }), json!({}), 300).await;
        assert_eq!(spin.status, "timeout");
        assert_eq!(spin.error.as_deref(), Some("exceeded 300ms time budget"));
        assert!(started.elapsed() < Duration::from_millis(1500));
        let fine = run_in_worker(build_example_plugin(&ExampleModuleOptions::default()), json!({ "event": "manual" }), 1000).await;
        assert_eq!(fine.status, "success", "{:?}", fine.error);
        // The runaway worker stopped itself (Linux shows the process's threads).
        if let Some(before) = before {
            let deadline = Instant::now() + Duration::from_secs(2);
            while threads().unwrap() > before && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(threads().unwrap() <= before, "a plugin worker is still running");
        }
    }

    #[test]
    fn caps_emitted_actions_and_rejects_bad_modules() {
        let actions = (0..25).map(|i| json!({ "type": "create_page", "title": format!("p{i}") })).collect();
        let outcome = run_in_sandbox(&build_example_plugin(&ExampleModuleOptions { actions, ..Default::default() }), &json!({}), 1000);
        assert_eq!(outcome.emitted.len(), 20);
        assert_eq!(outcome.rejected, 5);
        let bad = run_in_sandbox(&build_example_plugin(&ExampleModuleOptions { forbidden_import: Some("fetch".into()), ..Default::default() }), &json!({}), 1000);
        assert_eq!(bad.status, "error");
        assert_eq!(bad.error.as_deref(), Some("forbidden import env.fetch"));
    }
}
