#!/usr/bin/env php
<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// Compares two phpt-runner reports and lists the tests whose outcome changed.
//
//   php scripts/compare_phpt_results.php OLD.txt NEW.txt
//
// Each file may be either:
//   - a JSON report from `phpt-runner --json report.json` (an object with a
//     `tests` array, or JSON-lines with one result per line, as --resume
//     writes), or
//   - plain text result lines as the runner prints them, e.g.
//     `FAIL Some test [Zend/tests/foo.phpt] `, including the baseline-mode
//     `NEW FAILURE path` / `UNEXPECTED PASS path` summary lines.
//
// A test "passes" when its result is PASS or WARN (the runner counts WARN as
// a pass) and "fails" when it is FAIL or TIMEOUT; SKIP/XFAIL/BORK/OUT are
// neutral and only reported when they appear in one report and not the other.
//
// Exit status: 0 when there are no regressions, 1 otherwise.

$argv0 = array_shift($argv);
if (count($argv) !== 2) {
    fwrite(STDERR, "usage: php {$argv0} OLD_REPORT NEW_REPORT\n");
    exit(2);
}

/**
 * Parse one report file into path => result (plus a `new_failure` override
 * set from baseline-mode summary lines).
 *
 * @return array{0: array<string, string>, 1: array<string, true>, 2: array<string, true>}
 *         [results, baseline NEW FAILURE paths, baseline UNEXPECTED PASS paths]
 */
function parse_report(string $file): array {
    $bytes = file_get_contents($file);
    if ($bytes === false) {
        fwrite(STDERR, "cannot read {$file}\n");
        exit(2);
    }
    $results = [];
    $newFailures = [];
    $unexpectedPasses = [];

    // JSON object report: {"tests": [{"path": ..., "result": ...}, ...]}.
    $json = json_decode($bytes, true);
    if (is_array($json) && isset($json['tests']) && is_array($json['tests'])) {
        foreach ($json['tests'] as $t) {
            if (isset($t['path'], $t['result'])) {
                $results[$t['path']] = $t['result'];
            }
        }
        return [$results, $newFailures, $unexpectedPasses];
    }

    // Text: result lines, JSON-lines results, and baseline summary lines.
    foreach (preg_split('/\r\n|\r|\n/', $bytes) as $line) {
        if (preg_match('/^(NEW FAILURE|UNEXPECTED PASS) (\S+)/', $line, $m)) {
            if ($m[1] === 'NEW FAILURE') {
                $newFailures[$m[2]] = true;
            } else {
                $unexpectedPasses[$m[2]] = true;
            }
            continue;
        }
        // JSON-lines (one TestResult per line).
        if (($t = json_decode($line, true)) !== null && is_array($t)
            && isset($t['path'], $t['result'])) {
            $results[$t['path']] = $t['result'];
            continue;
        }
        // Runner result line: `STATUS name [path] info`.
        if (preg_match('/^(PASS|WARN|FAIL|XFAIL|SKIP|BORK|OUT|TIMEOUT)\s.*\[(.+?)\]/', $line, $m)) {
            $results[$m[2]] = $m[1];
        }
    }
    return [$results, $newFailures, $unexpectedPasses];
}

function is_pass(string $status): bool {
    return $status === 'PASS' || $status === 'WARN';
}

function is_fail(string $status): bool {
    return $status === 'FAIL' || $status === 'TIMEOUT';
}

[$old, $oldNewFail, $oldUp] = parse_report($argv[0]);
[$new, $newNewFail, $newUp] = parse_report($argv[1]);

// Baseline-mode summary lines override the parsed result for that path.
foreach ($oldNewFail as $p => $_) {
    $old[$p] = 'FAIL';
}
foreach ($oldUp as $p => $_) {
    unset($old[$p]);
}
foreach ($newNewFail as $p => $_) {
    $new[$p] = 'FAIL';
}
foreach ($newUp as $p => $_) {
    unset($new[$p]);
}

$regressions = [];
$fixes = [];
$gone = [];
$added = [];
$neutralChanged = [];

foreach ($new as $path => $status) {
    $was = $old[$path] ?? null;
    if ($was === null) {
        $added[] = $path;
        continue;
    }
    if (is_pass($was) && is_fail($status)) {
        $regressions[] = $path;
    } elseif (is_fail($was) && is_pass($status)) {
        $fixes[] = $path;
    } elseif (is_pass($was) !== is_pass($status)
        || (is_fail($was) !== is_fail($status))) {
        // PASS<->SKIP, FAIL<->BORK and the like: neither win nor loss.
        $neutralChanged[] = "{$path}: {$was} -> {$status}";
    }
}
foreach ($old as $path => $status) {
    if (!isset($new[$path])) {
        $gone[] = $path;
    }
}

sort($regressions);
sort($fixes);
sort($gone);
sort($added);
sort($neutralChanged);

echo " regressions (pass -> fail): ", count($regressions), "\n";
foreach ($regressions as $p) {
    echo "   {$p}\n";
}
echo " fixes (fail -> pass): ", count($fixes), "\n";
foreach ($fixes as $p) {
    echo "   {$p}\n";
}
if ($neutralChanged !== []) {
    echo " outcome class changed (skip/bork/etc): ", count($neutralChanged), "\n";
    foreach ($neutralChanged as $l) {
        echo "   {$l}\n";
    }
}
if ($gone !== [] || $added !== []) {
    echo " tests only in OLD: ", count($gone), "; only in NEW: ", count($added), "\n";
}
echo " TOTAL: ", count($regressions), " regression(s), ", count($fixes), " fix(es)\n";

exit($regressions === [] ? 0 : 1);