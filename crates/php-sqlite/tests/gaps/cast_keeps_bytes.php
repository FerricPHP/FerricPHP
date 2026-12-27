<?php // Bytes that aren't UTF-8 pass through casts and string functions unchanged.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, "select hex(cast(x'61ff' as text))", "select hex(cast(x'61ff62' as text) || 'c')", "select hex(x'61ff' || 'b')",
    "select hex(substr(cast(x'61ff62' as text), 2, 1))", "select hex(replace(x'61ff', 'a', 'b'))", "select hex(trim(x'20ff20'))", "select hex(upper(x'61ff'))",
    "select hex(group_concat(x'ff'))", "select hex(printf('%s', x'ff'))", "select hex(coalesce(cast(x'ff' as text), 1))", "select hex(quote(cast(x'ff' as text)))");
$s = $d->prepare("select ? || 'x', upper(?)");
$s->execute(["caf\xe9", "caf\xe9"]);
echo show($s->fetch(PDO::FETCH_NUM)), "\n";
