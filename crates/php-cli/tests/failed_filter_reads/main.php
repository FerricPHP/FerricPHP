<?php
// A read filter that fails: what stream_get_contents() still returns, and
// what the stream has left.
function state($f): string
{
    $eof = feof($f);
    $at = ftell($f);
    $rest = @fread($f, 100000);
    return sprintf('eof %d at %d then %s eof %d', $eof, $at,
        is_string($rest) ? strlen($rest) . ':' . crc32($rest) : 'false', feof($f));
}

function report(string $name, string $data, string $filter, array $params = []): void
{
    $file = tempnam(sys_get_temp_dir(), 'ffr');
    file_put_contents($file, $data);
    foreach (['memory', 'file', 'ahead', 'data'] as $kind) {
        if ($kind === 'file' || $kind === 'ahead') {
            $f = fopen($file, 'r');
        } elseif ($kind === 'data') {
            $f = fopen('data:application/octet-stream;base64,' . base64_encode($data), 'r');
        } else {
            $f = fopen('php://memory', 'w+');
            fwrite($f, $data);
            rewind($f);
        }
        stream_filter_append($f, $filter, STREAM_FILTER_READ, $params);
        if ($kind === 'ahead') {
            @fread($f, 7);
        }
        $got = @stream_get_contents($f);
        echo "$name $kind: ", is_string($got) ? strlen($got) . ':' . crc32($got) : 'false', ' ', state($f), "\n";
        fclose($f);
    }
    unlink($file);
}

foreach (['abc', 'abcd', "ab\xff"] as $s) {
    report('ucs-2 ' . bin2hex($s), $s, 'convert.iconv.ucs-2/utf-8');
}
foreach ([100, 5000, 8191, 8192, 8193, 12000, 16384, 20000, 30000, 70001] as $n) {
    report("utf-8 bad at $n", str_repeat('a', $n) . "\xff" . str_repeat('b', 9000), 'convert.iconv.utf-8/iso-8859-1');
}

mt_srand(5);
$mixed = $flat = '';
for ($i = 0; $i < 90000; $i++) {
    $mixed .= chr(97 + mt_rand(0, 15));
}
$flat = str_repeat('0123456789abcdef', 20000);
foreach (['mixed' => $mixed, 'flat' => $flat] as $name => $plain) {
    // Stored blocks split where the damage is put exactly.
    foreach ([1, 6] as $level) {
        $z = gzdeflate($plain, $level);
        $n = strlen($z);
        foreach ([1, 2, 4, 5, 7] as $eighth) {
            $at = intdiv($n * $eighth, 8);
            // An invalid block type after a good first part.
            $bad = '';
            $c = deflate_init(ZLIB_ENCODING_RAW, ['level' => $level]);
            $bad .= deflate_add($c, substr($plain, 0, intdiv(strlen($plain) * $eighth, 8)), ZLIB_FULL_FLUSH);
            $bad .= "\x07" . str_repeat("\xff", 9000);
            report("inflate $name level $level bad after $eighth/8", $bad, 'zlib.inflate');
        }
        report("inflate $name level $level good", $z, 'zlib.inflate');
    }
}
