// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! What `stream_context_create()` adds to `memory_get_usage()`, context by
//! context. C keeps no table of its contexts (it finds a context's
//! resource from `context->res`), so the only steps in its series are the
//! resource list's growth at resources 8 and 16, the same as for streams;
//! a table of ours that has no C counterpart must not add steps of its own.
//! The figures are php8.5 -n's, relative to a context's steady cost: the
//! first context's 32 is a measuring artefact both show.

fn php(code: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .output()
        .expect("spawn php");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

#[test]
fn a_context_series_steps_only_where_cs_resource_list_grows() {
    let out = php(r#"$x = strlen("warm");
$h = array_fill(0, 40, null);
for ($i = 0; $i < 20; $i++) {
    $a = memory_get_usage();
    $h[$i] = stream_context_create();
    echo get_resource_id($h[$i]), ':', memory_get_usage() - $a, ' ';
}"#);
    let costs: Vec<(i64, i64)> = out
        .split_whitespace()
        .filter_map(|p| {
            let (id, cost) = p.split_once(':')?;
            Some((id.parse().ok()?, cost.parse().ok()?))
        })
        .collect();
    assert_eq!(costs.len(), 20, "{out}");
    // php8.5: 4:152 5:120 6:120 7:120 8:280 ... 16:440 17:120 ... 23:120.
    let c = |id: i64| match id {
        4 => 32,
        8 => 160,
        16 => 320,
        _ => 0,
    };
    let steady = costs[1].1;
    let steps: Vec<(i64, i64)> = costs.iter().map(|&(id, b)| (id, b - steady)).collect();
    let expected: Vec<(i64, i64)> = (4..24).map(|id| (id, c(id))).collect();
    assert_eq!(steps, expected, "{out}");
}
