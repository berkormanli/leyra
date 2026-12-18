//! Phase 0 / part A runner.
//!
//!   1. Reads every JS fixture (spike/fixtures), applies its updates with yrs and compares blocks,
//!      plaintext and state vector with what Yjs produced.
//!   2. Writes spike/rust-out/*.json for the reverse check (`bun spike/yrs-compat/js/verify.ts`):
//!      - <name>.full.json: yrs re-encodes the whole doc; Yjs must read the same blocks back.
//!      - <name>.edit.json: yrs edits on top of the JS doc and sends only the diff against the JS
//!        state vector; Yjs applies the fixture updates + that diff and must match.
//!      - rust_built.json: a page built and edited from scratch in yrs, one update per step.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};
use yrs::{Array, GetString, ReadTxn, Text, Transact};
use yrs_compat::*;

const FIXTURES: &[&str] = &["basic", "edits", "concurrent", "unicode", "large", "snapshot"];

struct Report {
    passed: usize,
    failed: Vec<String>,
}

impl Report {
    fn check(&mut self, what: String, ok: bool, detail: impl FnOnce() -> String) {
        if ok {
            self.passed += 1;
            println!("  ok    {what}");
        } else {
            println!("  FAIL  {what}\n{}", detail());
            self.failed.push(what);
        }
    }
}

fn b64(v: &Value) -> Vec<u8> {
    B64.decode(v.as_str().expect("base64 string")).expect("valid base64")
}

fn main() -> anyhow::Result<()> {
    let spike = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let fixtures = spike.join("fixtures");
    let out = spike.join("rust-out");
    fs::create_dir_all(&out)?;
    let mut report = Report { passed: 0, failed: vec![] };

    for (i, name) in FIXTURES.iter().enumerate() {
        println!("{name}");
        let f: Value = serde_json::from_str(&fs::read_to_string(fixtures.join(format!("{name}.json")))?)?;
        let updates: Vec<Vec<u8>> = f["updates"].as_array().unwrap().iter().map(b64).collect();
        let expected: Vec<Value> = f["expected"].as_array().unwrap().clone();

        // 1. Yjs -> yrs
        let doc = new_doc(Some(9_000 + i as u64));
        let started = Instant::now();
        for u in &updates {
            apply_update(&doc, u)?;
        }
        let apply_ms = started.elapsed().as_secs_f64() * 1000.0;
        let blocks = read_blocks(&doc);
        report.check(format!("{name}: blocks match Yjs ({} blocks, {} updates, {apply_ms:.2} ms)", expected.len(), updates.len()), blocks == expected, || {
            format!("    rust: {}\n    js:   {}", serde_json::to_string(&blocks).unwrap(), serde_json::to_string(&expected).unwrap())
        });
        let text = plaintext(&blocks);
        report.check(format!("{name}: plaintext matches"), text == f["plaintext"].as_str().unwrap(), || format!("    rust: {text:?}\n    js:   {}", f["plaintext"]));
        let js_sv = decode_state_vector(&b64(&f["stateVector"]))?;
        let rs_sv = doc.transact().state_vector();
        report.check(format!("{name}: state vector matches"), js_sv == rs_sv, || format!("    rust: {rs_sv:?}\n    js:   {js_sv:?}"));

        if *name == "snapshot" {
            // The stored snapshot JSON is the same state as updates[0]; its plaintext must match ours.
            let snap = &f["snapshot"];
            let sdoc = new_doc(Some(9_100));
            apply_update(&sdoc, &b64(&snap["state"]))?;
            let stext = plaintext(&read_blocks(&sdoc));
            report.check("snapshot: stored {state, seq, plaintext} reads back".into(), stext == snap["plaintext"].as_str().unwrap(), || format!("    rust: {stext:?}\n    js: {}", snap["plaintext"]));
        }

        if *name == "concurrent" {
            // Same updates, other order: base, left, right. CRDT merge must not depend on order.
            let other = new_doc(Some(9_200));
            for idx in [0usize, 2, 1] {
                apply_update(&other, &updates[idx])?;
            }
            let other_blocks = read_blocks(&other);
            report.check("concurrent: other apply order converges".into(), other_blocks == expected, || format!("    rust: {}", serde_json::to_string(&other_blocks).unwrap()));
        }

        // 2a. yrs -> Yjs: whole state re-encoded by yrs
        let full = encode_state(&doc);
        fs::write(out.join(format!("{name}.full.json")), serde_json::to_string_pretty(&json!({
            "name": format!("{name}.full"),
            "updates": [B64.encode(&full)],
            "expected": blocks,
            "jsBytes": updates.iter().map(Vec::len).sum::<usize>(),
            "rustBytes": full.len(),
        }))?)?;

        // 2b. yrs edits on top of the JS doc, sends a diff against the JS state vector
        let before_sv = encode_state_vector(&doc);
        {
            let arr = blocks_array(&doc);
            let mut txn = doc.transact_mut();
            let len = arr.len(&txn);
            // edit the first text block found: insert after its first astral char if any (UTF-16 offsets)
            for idx in 0..len {
                if let Some(t) = block_text_ref(&txn, &arr, idx) {
                    let s = t.get_string(&txn);
                    let at: u32 = s.char_indices().find(|(_, c)| c.len_utf16() == 2).map(|(b, c)| (s[..b].encode_utf16().count() + c.len_utf16()) as u32).unwrap_or(0);
                    t.insert(&mut txn, at, "[rust]");
                    break;
                }
            }
            append_blocks(&mut txn, &arr, &[json!({ "id": format!("rust-{name}"), "type": "todo", "props": { "text": "added by yrs ✓ 🦀", "done": false, "weight": 1.5 }, "children": [] })]);
        }
        let diff = encode_diff(&doc, &before_sv)?;
        let mut all: Vec<String> = updates.iter().map(|u| B64.encode(u)).collect();
        all.push(B64.encode(&diff));
        fs::write(out.join(format!("{name}.edit.json")), serde_json::to_string_pretty(&json!({
            "name": format!("{name}.edit"),
            "updates": all,
            "expected": read_blocks(&doc),
        }))?)?;
    }

    // 3. A page built from scratch in yrs, one update per step (what a Rust client would send).
    println!("rust_built");
    {
        let doc = new_doc(Some(77));
        let arr = blocks_array(&doc);
        let mut steps: Vec<String> = vec![];
        let mut step = |f: &dyn Fn(&mut yrs::TransactionMut)| {
            let sv = encode_state_vector(&doc);
            {
                let mut txn = doc.transact_mut();
                f(&mut txn);
            }
            steps.push(B64.encode(encode_diff(&doc, &sv).unwrap()));
        };
        step(&|txn| {
            append_blocks(txn, &arr, &[
                json!({"id": "r1", "type": "heading", "props": {"text": "Built in Rust", "level": 1}, "children": []}),
                json!({"id": "r2", "type": "paragraph", "props": {"text": "emoji 👍🏽 and Türkçe ğüşıöç"}, "children": []}),
                json!({"id": "r3", "type": "code", "props": {"text": "let x = 1;", "language": "rust"}, "children": []}),
                json!({"id": "r4", "type": "divider", "props": {}, "children": []}),
                json!({"id": "r5", "type": "embed", "props": {"url": "https://example.com/a.png", "name": "a.png"}, "children": []}),
            ]);
        });
        step(&|txn| {
            let t = block_text_ref(txn, &arr, 1).unwrap();
            apply_text_diff(txn, &t, "emoji 👍🏽 🇹🇷 and Türkçe ğüşıöç, edited");
        });
        step(&|txn| {
            arr.remove_range(txn, 2, 1);
        });
        step(&|txn| {
            let t = block_text_ref(txn, &arr, 0).unwrap();
            apply_text_diff(txn, &t, "Built in Rust, then edited");
        });
        let blocks = read_blocks(&doc);
        fs::write(out.join("rust_built.json"), serde_json::to_string_pretty(&json!({ "name": "rust_built", "updates": steps, "expected": blocks }))?)?;
        report.check("rust_built: written".into(), true, String::new);
    }

    println!("\n{} passed, {} failed", report.passed, report.failed.len());
    if !report.failed.is_empty() {
        for f in &report.failed {
            println!("  failed: {f}");
        }
        std::process::exit(1);
    }
    Ok(())
}
