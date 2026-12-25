//! `woofer plugin …`: the author's loop, outside the app.
//!
//! `check` loads a module the way an install would and prints what it
//! claims; `run` drives it through the real sandbox — the same fuel,
//! memory, domain allowlist, rounds, and network the app uses — and prints
//! every request, every log line the plugin wrote, and the answer. Nothing
//! is installed and nothing is cached, so an edit-build-run loop sees each
//! change at once.

use std::path::Path;

use crate::plugins::{SettingKind, host};

/// What a `run` asks the plugin about.
pub struct RunArgs<'a> {
    pub kind: &'a str,
    pub target: &'a str,
    pub lines: &'a [String],
    pub settings: &'a [(String, String)],
}

/// Prints the manifest a module declares, or why it would be refused.
pub fn check(path: &Path) -> i32 {
    let wasm = match read(path) {
        Ok(wasm) => wasm,
        Err(code) => return code,
    };
    match host::validate(&wasm) {
        Ok(manifest) => {
            println!(
                "{} {} by {}",
                manifest.name, manifest.version, manifest.publisher
            );
            println!("  id            {}", manifest.id);
            println!("  capabilities  {}", manifest.capabilities.join(", "));
            println!(
                "  domains       {}",
                if manifest.domains.is_empty() {
                    "none (offline)".to_string()
                } else {
                    manifest.domains.join(", ")
                }
            );
            for setting in &manifest.settings {
                let hint = match setting.kind {
                    SettingKind::Choice => format!("choose from {}", setting.options.join(", ")),
                    SettingKind::Toggle => "true or false".into(),
                    SettingKind::Text => "text".into(),
                    SettingKind::Secret => "secret".into(),
                };
                println!("  setting       {} ({hint})", setting.key);
            }
            println!("  sha256        {}", crate::plugins::manager::sha256(&wasm));
            println!("ok: this module would install");
            0
        }
        Err(error) => {
            eprintln!("refused: {error}");
            1
        }
    }
}

/// Runs one question through the module and prints the whole trip.
pub fn run(path: &Path, args: &RunArgs) -> i32 {
    let wasm = match read(path) {
        Ok(wasm) => wasm,
        Err(code) => return code,
    };
    let settings: serde_json::Map<String, serde_json::Value> = args
        .settings
        .iter()
        .map(|(key, value)| (key.clone(), value.clone().into()))
        .collect();
    let input = serde_json::json!({
        "kind": args.kind,
        "target": if args.kind == "lyrics" { "" } else { args.target },
        "lines": args.lines,
        "settings": settings,
    });
    let (output, trace) = host::run_traced(&wasm, args.kind, &input);
    for line in trace {
        println!("· {line}");
    }
    match output {
        Ok(output) => {
            println!(
                "{}",
                serde_json::to_string_pretty(&output).unwrap_or_else(|_| output.to_string())
            );
            if output.get("error").is_some() { 1 } else { 0 }
        }
        Err(error) => {
            eprintln!("failed: {error}");
            1
        }
    }
}

fn read(path: &Path) -> Result<Vec<u8>, i32> {
    std::fs::read(path).map_err(|error| {
        eprintln!("cannot read {}: {error}", path.display());
        2
    })
}
