// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Collects repository contributors from `git log` at build time for the
//! `FerricPHP Port` block in HTML `phpinfo()` / `phpcredits()`.

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

const FALLBACK: &str = "David Buzz (davidbuzz), Remo Laubacher (Remo), aleks (git001)";

fn display_name(name: &str, email: &str) -> Option<String> {
    let n = name.trim();
    let e = email.trim().to_ascii_lowercase();
    if n.is_empty()
        || e == "x@y"
        || e.ends_with("@example.com")
        || e.contains("[bot]")
        || n.eq_ignore_ascii_case("openai")
        || n.eq_ignore_ascii_case("wt")
    {
        return None;
    }
    if e.contains("davidbuzz") || n.eq_ignore_ascii_case("david buzz") {
        return Some("David Buzz (davidbuzz)".to_string());
    }
    if e.contains("remo") || n.eq_ignore_ascii_case("remo laubacher") {
        return Some("Remo Laubacher (Remo)".to_string());
    }
    if e.contains("git001") || n.eq_ignore_ascii_case("aleks") {
        return Some("aleks (git001)".to_string());
    }
    Some(n.to_string())
}

fn collect_contributors() -> Option<String> {
    let manifest_dir = std::env::var("CARGO_MANIFEST_DIR").ok()?;
    let root = Path::new(&manifest_dir).join("../..");
    let git_head = root.join(".git/HEAD");
    if git_head.exists() {
        println!("cargo:rerun-if-changed={}", git_head.display());
    }
    let out = Command::new("git")
        .args(["log", "--format=%aN|%aE"])
        .current_dir(&root)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut counts: HashMap<String, usize> = HashMap::new();
    for line in text.lines() {
        let Some((name, email)) = line.split_once('|') else {
            continue;
        };
        if let Some(label) = display_name(name, email) {
            *counts.entry(label).or_insert(0) += 1;
        }
    }
    if counts.is_empty() {
        return None;
    }
    let mut ranked: Vec<(String, usize)> = counts.into_iter().collect();
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let joined = ranked
        .into_iter()
        .map(|(label, _)| label)
        .collect::<Vec<_>>()
        .join(", ");
    Some(joined)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let contributors = collect_contributors().unwrap_or_else(|| FALLBACK.to_string());
    println!("cargo:rustc-env=FERRICPHP_CONTRIBUTORS={contributors}");
}
