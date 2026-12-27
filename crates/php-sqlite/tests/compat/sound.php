<?php
// sound($file): whether each page of a database file is used exactly once and
// its pointer map, if it has one, says so: what C's integrity_check looks for.
function sound(string $file): string
{
    $roots = (new PDO("sqlite:$file"))->query('select rootpage from sqlite_master where rootpage > 0')->fetchAll(PDO::FETCH_COLUMN);
    $b = file_get_contents($file);
    $u16 = fn($o) => unpack('n', $b, $o)[1];
    $u32 = fn($o) => unpack('N', $b, $o)[1];
    $ps = $u16(16) === 1 ? 65536 : $u16(16);
    $us = $ps - ord($b[20]);
    $n = $u32(28);
    if (strlen($b) !== $n * $ps) return "size: $n pages, " . strlen($b) . ' bytes';
    $seen = $bad = [];
    $use = function ($p, $kind, $from) use (&$seen, &$bad, $n) {
        if ($p < 1 || $p > $n || isset($seen[$p])) { $bad[] = "page $p of $from used twice or missing"; return false; }
        $seen[$p] = [$kind, $from];
        return true;
    };
    $varint = function ($o) use ($b) {
        for ($v = $i = 0; $i < 8; $i++) {
            $c = ord($b[$o + $i]);
            $v = $v << 7 | $c & 127;
            if ($c < 128) return [$v, $o + $i + 1];
        }
        return [$v << 8 | ord($b[$o + 8]), $o + 9];
    };
    $walk = function ($p, $kind, $from) use (&$walk, &$bad, $use, $varint, $b, $u16, $u32, $ps, $us) {
        if (!$use($p, $kind, $from)) return;
        $at = ($p - 1) * $ps;
        $h = $at + ($p === 1 ? 100 : 0);
        $t = ord($b[$h]);
        if (!in_array($t, [2, 5, 10, 13], true)) { $bad[] = "page $p is no tree page"; return; }
        $leaf = $t > 5;
        if (!$leaf) $walk($u32($h + 8), 5, $p);
        for ($i = 0, $c = $u16($h + 3); $i < $c; $i++) {
            $o = $at + $u16($h + ($leaf ? 8 : 12) + 2 * $i);
            if (!$leaf) { $walk($u32($o), 5, $p); $o += 4; }
            if ($t === 5) continue;
            [$size, $o] = $varint($o);
            if ($t === 13) [, $o] = $varint($o);
            $max = $t === 13 ? $us - 35 : intdiv(($us - 12) * 64, 255) - 23;
            $min = intdiv(($us - 12) * 32, 255) - 23;
            if ($size <= $max) continue;
            $k = $min + ($size - $min) % ($us - 4);
            $next = $u32($o + ($k <= $max ? $k : $min));
            for ($prev = $p, $kind = 3; $next && $use($next, $kind, $prev); $prev = $next, $kind = 4, $next = $u32(($next - 1) * $ps));
        }
    };
    $walk(1, 1, 0);
    foreach ($roots as $r) $walk((int) $r, 1, 0);
    for ($free = 0, $t = $u32(32); $t && $use($t, 2, 0); $t = $u32(($t - 1) * $ps)) {
        $free++;
        for ($i = 0, $c = $u32(($t - 1) * $ps + 4); $i < $c; $i++, $free++) $use($u32(($t - 1) * $ps + 8 + 4 * $i), 2, 0);
    }
    if ($free !== $u32(36)) $bad[] = "$free free pages";
    if ($u32(52)) {
        if ($u32(52) !== max([1, ...array_map(intval(...), $roots)])) $bad[] = 'largest root page';
        for ($step = intdiv($us, 5) + 1, $m = 2; $m <= $n; $m += $step) {
            $use($m, 0, 0);
            for ($p = $m + 1; $p < $m + $step && $p <= $n; $p++) {
                $e = ($m - 1) * $ps + 5 * ($p - $m - 1);
                if ([ord($b[$e]), $u32($e + 1)] !== ($seen[$p] ?? null)) $bad[] = "pointer map of page $p";
            }
        }
    }
    if (count($seen) !== $n) $bad[] = $n - count($seen) . ' pages never used';
    return $bad ? implode(', ', array_slice($bad, 0, 5)) : 'sound';
}
