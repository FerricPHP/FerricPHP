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

/// The cost of one context against php8.5 -n's: C's 120 (the context 32,
/// its resource 32, its options array 56; ours 40, 32 and 48). A
/// notification callback costs C 88 on top (its notifier and the
/// callback's `zend_fcall_info_cache`) and us 272: the notifier's 48 and
/// an `Rc` of the resolved `PendingCall` (184 bytes, 96 of them the inline
/// argument slots, empty here) with the callable it stands for. Memory
/// figures are not a deliverable (owner, 26 Dec 2026), so the bound is
/// ours, to keep it from growing.
#[test]
fn a_context_costs_what_cs_does() {
    let out = php(r#"function cb() {}
$x = strlen("warm");
$h = array_fill(0, 8, null);
$h[0] = stream_context_create();
$a = memory_get_usage(); $h[1] = stream_context_create(); echo memory_get_usage() - $a, ' ';
$a = memory_get_usage(); $h[2] = stream_context_create([], ['notification' => 'cb']); echo memory_get_usage() - $a, ' ';
$a = memory_get_usage(); unset($h[1]); echo memory_get_usage() - $a, ' ';
$a = memory_get_usage(); stream_context_set_params($h[0], ['notification' => 'cb']); echo memory_get_usage() - $a, ' ';
$a = memory_get_usage(); stream_context_set_params($h[0], ['notification' => 'cb']); echo memory_get_usage() - $a;"#);
    let v: Vec<i64> = out
        .split_whitespace()
        .filter_map(|p| p.parse().ok())
        .collect();
    // php8.5: 120 208 -120 88 0; ours 120 392 -120 272 0.
    assert_eq!(v.len(), 5, "{out}");
    assert_eq!((v[0], v[2], v[4]), (120, -120, 0), "{out}");
    assert!(v[1] <= 120 + 272 && v[3] <= 272, "{out}");
}
