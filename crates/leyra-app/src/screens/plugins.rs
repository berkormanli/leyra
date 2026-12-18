//! Port of lib/components/PluginsPanel.svelte: installed plugins (enable, run, dry run, run log,
//! uninstall) and installing one from a manifest + .wasm module, or the built-in example.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Icon, IconName, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::api::{self, InstalledPlugin, PluginRun, PluginRunResult};
use crate::style::LookExt as _;
use crate::ui::{self, button, dialog, toast};

/// `PLUGIN_EVENTS` / `PLUGIN_PERMISSIONS` from packages/shared/src/plugins.ts.
pub const PLUGIN_EVENTS: [&str; 3] = ["entry.created", "entry.updated", "manual"];
pub const PLUGIN_PERMISSIONS: [&str; 4] = ["entries:read", "entries:write", "pages:write", "notify"];

/// `buildExamplePlugin({ logs: ["Hello from the Leyra sandbox"], echoInput: true, actions:
/// [create_page …] })`, generated once with the TS builder (leyra-shared's Rust port of the
/// builder is still a stub; swap to it when it lands).
const EXAMPLE_WASM: &[u8] = include_bytes!("../assets/example-plugin.wasm");

pub struct PluginsPanel {
    workspace_id: String,
    pub plugins: Vec<InstalledPlugin>,
    runs: HashMap<String, Vec<PluginRun>>,
    last_result: HashMap<String, PluginRunResult>,
    manifest: Entity<TextareaState>,
    wasm_file: Option<PathBuf>,
    installing: bool,
    pub loaded: bool,
}

impl PluginsPanel {
    pub fn new(workspace_id: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let text = serde_json::to_string_pretty(&json!({ "name": "My plugin", "version": "1.0.0", "events": ["manual"], "permissions": [] })).unwrap_or_default();
        let manifest = cx.new(|cx| {
            let mut s = TextareaState::new(window, cx).default_value(text);
            s.set_rows(7, cx);
            s
        });
        let mut this = PluginsPanel { workspace_id, plugins: vec![], runs: HashMap::new(), last_result: HashMap::new(), manifest, wasm_file: None, installing: false, loaded: false };
        this.load(cx);
        this
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_id.clone();
        ui::spawn_api(cx, move |c| api::plugins(c, &ws).unwrap_or_default(), |this: &mut Self, list, cx| {
            this.plugins = list;
            this.loaded = true;
            cx.notify();
        });
    }

    fn choose_wasm(&mut self, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: None });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = this.update(cx, |this, cx| {
                    this.wasm_file = paths.into_iter().next();
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn install(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.wasm_file.clone() else { return toast::error(cx, "Choose a .wasm module") };
        let Ok(manifest) = serde_json::from_str::<Value>(&self.manifest.read(cx).value()) else { return toast::error(cx, "Manifest is not valid JSON") };
        self.installing = true;
        cx.notify();
        let ws = self.workspace_id.clone();
        ui::spawn_api(
            cx,
            move |c| {
                let wasm = std::fs::read(&path).map_err(|e| api::ApiError { status: 0, code: "read".into(), message: e.to_string(), details: None })?;
                api::install_plugin(c, &ws, manifest, &wasm)
            },
            |this: &mut Self, res, cx| {
                this.installing = false;
                match res {
                    Ok(_) => {
                        toast::success(cx, "Plugin installed");
                        this.load(cx);
                    }
                    Err(err) => toast::error(cx, err.detail_text()),
                }
                cx.notify();
            },
        );
    }

    /// Installs a small built-in example: on manual runs it creates a page and logs its input.
    pub fn install_example(&mut self, cx: &mut Context<Self>) {
        let ws = self.workspace_id.clone();
        let manifest = json!({ "name": "Hello plugin", "version": "1.0.0", "description": "Example: logs its input and creates a page.", "events": ["manual"], "permissions": ["pages:write"] });
        ui::spawn_api(cx, move |c| api::install_plugin(c, &ws, manifest, EXAMPLE_WASM), |this: &mut Self, res, cx| match res {
            Ok(_) => {
                toast::success(cx, "Example plugin installed");
                this.load(cx);
            }
            Err(err) => toast::error(cx, err.detail_text()),
        });
    }

    fn toggle(&mut self, p: &InstalledPlugin, cx: &mut Context<Self>) {
        let (id, enabled) = (p.id.clone(), !p.enabled);
        ui::spawn_api(cx, move |c| api::update_plugin(c, &id, json!({ "enabled": enabled })), |this: &mut Self, res, cx| {
            if let Err(err) = res {
                toast::error(cx, err.detail_text());
            }
            this.load(cx);
        });
    }

    fn remove(&mut self, p: &InstalledPlugin, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        let id = p.id.clone();
        dialog::confirm(cx, format!("Uninstall {}?", p.name), "Uninstall", true, move |_, cx| {
            let _ = me.update(cx, |_, cx| {
                ui::spawn_api(cx, move |c| api::remove_plugin(c, &id), |this: &mut Self, res, cx| {
                    if let Err(err) = res {
                        toast::error(cx, err.detail_text());
                    }
                    this.load(cx);
                });
            });
        });
    }

    fn run(&mut self, p: &InstalledPlugin, dry_run: bool, cx: &mut Context<Self>) {
        let id = p.id.clone();
        ui::spawn_api(
            cx,
            move |c| {
                let result = api::run_plugin(c, &id, dry_run)?;
                let runs = api::plugin_runs(c, &id)?;
                Ok::<_, api::ApiError>((id, result, runs))
            },
            |this: &mut Self, res, cx| {
                match res {
                    Ok((id, result, runs)) => {
                        this.last_result.insert(id.clone(), result);
                        this.runs.insert(id, runs);
                    }
                    Err(err) => toast::error(cx, err.detail_text()),
                }
                cx.notify();
            },
        );
    }

    fn show_runs(&mut self, p: &InstalledPlugin, cx: &mut Context<Self>) {
        let id = p.id.clone();
        ui::spawn_api(cx, move |c| (id.clone(), api::plugin_runs(c, &id).unwrap_or_default()), |this: &mut Self, (id, runs), cx| {
            this.runs.insert(id, runs);
            cx.notify();
        });
    }

    fn plugin_card(&self, ix: usize, plugin: &InstalledPlugin, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let events = plugin.events();
        let perms = plugin.permissions();
        let manual = events.iter().any(|e| e == "manual");
        let enabled = plugin.enabled;
        let (p1, p2, p3, p4, p5) = (plugin.clone(), plugin.clone(), plugin.clone(), plugin.clone(), plugin.clone());
        let sha: String = plugin.sha256.chars().take(12).collect();
        v_flex()
            .gap(px(6.))
            .px_3()
            .py(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(p.line)
            .when(!enabled, |d| d.opacity(0.6))
            .child(
                h_flex()
                    .justify_between()
                    .gap_2()
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(h_flex().gap_1().child(div().font_weight(FontWeight::SEMIBOLD).child(plugin.name.clone())).child(ui::faint(format!("v{} · {:.1} KB · sha256 {sha}…", plugin.version, plugin.size as f64 / 1024.), cx).text_size(px(13.))))
                            .when_some(plugin.description(), |d, desc| d.child(ui::muted(desc, cx).text_size(px(13.)))),
                    )
                    .child(
                        h_flex()
                            .id(("plugin-enabled", ix))
                            .gap_1p5()
                            .cursor_pointer()
                            .text_size(px(13.))
                            .child(
                                div()
                                    .size(px(15.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .map(|d| if enabled { d.bg(p.accent).border_color(p.accent) } else { d.border_color(p.ink_faint) })
                                    .when(enabled, |d| d.child(Icon::new(IconName::Check).size_3().text_color(p.accent_ink))),
                            )
                            .child("enabled")
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle(&p1, cx))),
                    ),
            )
            .child(div().text_size(px(13.)).child(format!("Events: {} · Permissions: {}", events.join(", "), if perms.is_empty() { "none".into() } else { perms.join(", ") })))
            .child(
                h_flex()
                    .gap_1()
                    .when(manual, |d| {
                        d.child(button(("dry-run", ix), "Dry run").small().disabled(!enabled).on_click(cx.listener(move |this, _, _, cx| this.run(&p2, true, cx))))
                            .child(button(("run", ix), "Run").small().disabled(!enabled).on_click(cx.listener(move |this, _, _, cx| this.run(&p3, false, cx))))
                    })
                    .child(button(("run-log", ix), "Run log").small().ghost().on_click(cx.listener(move |this, _, _, cx| this.show_runs(&p4, cx))))
                    .child(button(("uninstall", ix), "Uninstall").small().ghost().danger().on_click(cx.listener(move |this, _, _, cx| this.remove(&p5, cx)))),
            )
            .when_some(self.last_result.get(&plugin.id), |d, r| {
                let err = r.status != "success";
                d.child(
                    v_flex()
                        .gap_1()
                        .p_2()
                        .rounded(px(6.))
                        .bg(p.sidebar)
                        .text_size(px(13.))
                        .when(err, |d| d.text_color(p.danger))
                        .child(format!("Last run: {} in {} ms{}", r.status, r.duration_ms, r.error.as_ref().map(|e| format!(" — {e}")).unwrap_or_default()))
                        .children(r.logs.iter().map(|l| div().font_family(p.mono_font).text_color(p.ink).child(l.clone())))
                        .children(r.actions.iter().map(|a| div().child(format!("→ {}: {}{}", a.outcome, a.raw, a.error.as_ref().map(|e| format!(" ({e})")).unwrap_or_default())))),
                )
            })
            .when_some(self.runs.get(&plugin.id), |d, runs| {
                d.child(v_flex().pl_4().text_size(px(13.)).map(|d| {
                    if runs.is_empty() {
                        d.child(ui::faint("No runs yet", cx))
                    } else {
                        d.children(runs.iter().map(|run| {
                            let r = &run.result;
                            div().when(r.status != "success", |d| d.text_color(p.danger)).child(format!(
                                "• {} · {} · {} · {} ms{}",
                                ui::local_datetime(&run.created_at),
                                run.event,
                                r.status,
                                r.duration_ms,
                                r.error.as_ref().map(|e| format!(" — {e}")).unwrap_or_default()
                            ))
                        }))
                    }
                }))
            })
    }
}

impl Render for PluginsPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.look();
        let plugins = self.plugins.clone();
        let cards: Vec<AnyElement> = plugins.iter().enumerate().map(|(ix, pl)| self.plugin_card(ix, pl, cx).into_any_element()).collect();
        let file_label = self.wasm_file.as_ref().and_then(|f| f.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "No file chosen".into());
        let intro = format!(
            "Plugins are WebAssembly modules that run in an isolated sandbox: no network, files or clock — only the Leyra host API, a 4\u{a0}MiB memory cap and a 1\u{a0}s time budget per run. Actions they emit are applied only when the manifest grants the permission. Supported events: {}; permissions: {}.",
            PLUGIN_EVENTS.join(", "),
            PLUGIN_PERMISSIONS.join(", ")
        );
        v_flex()
            .gap_3()
            .child(ui::muted(intro, cx).text_size(px(14.)))
            .map(|d| if cards.is_empty() && self.loaded { d.child(ui::faint("No plugins installed.", cx)) } else { d.children(cards) })
            .child(
                v_flex()
                    .gap(px(6.))
                    .px_3()
                    .py(px(10.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(p.line)
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Install a plugin"))
                    .child(ui::field("Manifest (JSON)", div().font_family(p.mono_font).text_size(px(12.)).child(Textarea::new(&self.manifest)), cx))
                    .child(ui::field(
                        "Module (.wasm)",
                        h_flex().gap_2().child(button("choose-wasm", "Choose file").small().on_click(cx.listener(|this, _, _, cx| this.choose_wasm(cx)))).child(ui::faint(file_label, cx).text_size(px(13.))),
                        cx,
                    ))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(button("install", "Install").primary().small().disabled(self.installing).on_click(cx.listener(|this, _, _, cx| this.install(cx))))
                            .child(button("install-example", "Install example plugin").small().on_click(cx.listener(|this, _, _, cx| this.install_example(cx)))),
                    ),
            )
    }
}
