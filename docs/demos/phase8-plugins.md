# Phase 8 — Plugin API (WebAssembly sandbox)

1. Settings → *Plugins* (admins) → **Install example plugin**. The app installs a small bundled example module (`crates/leyra-app/src/assets/example-plugin.wasm`).
2. **Dry run** shows the plugin's logs (including the JSON input it read through `read_input`) and the actions it emitted, without applying them.
3. **Run** applies them: a page “Created by a sandboxed plugin” appears in the sidebar. Uninstall or disable at any time; installs/uninstalls are in the audit log.
4. Bring your own module: compile Rust/Zig/AssemblyScript/TinyGo to `wasm32` importing only the `leyra` ABI (see `docs/api.md` → Plugins), paste a manifest and upload the `.wasm`.
5. Safety properties covered by `crates/leyra-server/parity/plugins.test.ts` and `crates/leyra-server/src/plugins/sandbox.rs`: modules importing anything else (e.g. `env.fetch`) are rejected at install; an infinite loop is stopped at the time budget (wasmtime epoch interruption, each run on its own thread) while the API stays responsive; actions without the granted permission are denied; databases outside the manifest scope are ignored; plugin writes don't re-trigger plugins or automations.
