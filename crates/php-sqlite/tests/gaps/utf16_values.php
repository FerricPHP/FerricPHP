<?php // Databases in UTF-16le and UTF-16be: what is in them, in which order it comes, and what the functions say of it.
require __DIR__ . '/ask.php';
chdir($argv[1]);
foreach (['UTF-16le', 'UTF-16be', 'UTF-16', 'UTF-8', 'utf16be', 'UTF-7'] as $encoding) {
    echo "== $encoding\n";
    $f = "" . strtolower($encoding) . '.db';
    $d = new PDO("sqlite:$f");
    ask($d, "pragma encoding = '$encoding'", 'pragma encoding', 'create table t(id integer primary key, a, b collate nocase, c text unique)', 'create index ta on t(a)', 'create index tb on t(b, a desc)', 'create index tr on t(a collate rtrim)',
        'create table w(k text primary key, v) without rowid', 'create table n(i int, r real, x text)');
    $words = ['', 'a', 'B', 'b', 'A', 'z', 'é', 'É', 'Ā', 'ā', 'Ω', '漢字', '😀', '😀a', '', "\u{E000}", "\u{FFFF}", "\u{FFFD}", "\u{10000}", 'a b', 'a ', 'a  ', "a\u{100}", "a\u{1}", "it's", '12', '1.5', str_repeat('ab', 300), str_repeat('ж', 5000), str_repeat('😀', 1200)];
    $s = $d->prepare('insert into t(a, b, c) values(?, ?, ?)');
    $w = $d->prepare('insert or ignore into w values(?, ?)');
    foreach ($words as $i => $word) {
        $s->execute([$word, $word, "$i$word"]);
        $w->execute([$word, $i]);
    }
    ask($d, "insert into t(a, b, c) values(x'c3a9', 1, 2), (1.5, null, 'blob')", "insert into n values('7', '7', 7), ('x', 'x', x'41'), (7, 7.5, 7.5)", 'select * from n where i = 7 and x = 7');
    $short = fn(string $of) => "case when length($of) > 9 then length($of) || substr($of, 1, 2) else $of end";
    ask($d, "select id, {$short('a')} from t order by a", "select id, {$short('a')} from t order by a desc limit 9", "select id, {$short('b')} from t order by b, id", "select id, {$short('a')} from t order by a collate rtrim, id", "select id, {$short('a')} from t order by a || '', id", "select id from t order by c", "select {$short('k')}, v from w", 'select max(a) = (select a from t order by a desc limit 1), min(c) from t where id < 29');
    foreach (['a', 'é', 'É', 'Ā', '漢字', '😀', "\u{E000}", 'a ', "it's", '12'] as $word) {
        $q = $d->quote($word);
        ask($d, "select id from t where a = $q", "select count(*) from t where a > $q", "select count(*) from t where a < $q", "select count(*) from t where b = $q", "select v from w where k = $q", "select id, a from t where a like $q || '%' and id < 28", "select id from t where a glob $q || '*' and id < 31 order by id", "select instr(a, $q) from t where id < 20 and a like '%' || $q || '%'");
    }
    ask($d, 'select id, hex(a), length(a), octet_length(a), unicode(a), typeof(a) from t where id < 28', "select hex('é'), hex(cast('é' as blob)), typeof(cast(x'e900' as text)), cast(x'e900' as text), hex(cast(x'e9004100' as text)), length(cast('é' as blob)), x'e900' = 'é', cast('é' as blob) = x'e900'",
        "select upper('éaß'), lower('ÉAß'), substr('a😀b漢', 2, 2), substr('a😀b漢', -2), replace('a漢b', '漢', '😀'), trim('éaé', 'é'), quote('é'), quote(x'e900'), printf('%s|%5s|%c', 'é', 'é', 'é'), char(233, 128512), 'é' || x'e900', group_concat(a, 'é') from (select 'x' as a union all select 'ж')",
        "select hex('é' || 'a'), hex(substr('a😀b', 2, 1)), hex(char(128512)), hex(upper('a')), hex(12), hex(1.5), hex(x'01'), hex(null)", "select json_extract('{\"é\":\"😀\"}', '$.é'), json_array('é'), json_quote('é'), length(json_array('é'))", "select '12' + 1, 'é' + 1, cast('12é' as int), '1e1' * 2, cast(12 as text), cast(1.5 as text) || 'é'",
        "select date('2024-01-02', '+1 day'), strftime('%Y-é', 0)", "select count(distinct a), count(distinct b), count(distinct a collate nocase) from t", "select b, count(*) from t where id < 28 group by b order by 2 desc, 1 limit 6", "select a from t where id < 20 intersect select b from t", "select count(*) from (select a from t union select b from t)");
    ask($d, "update t set a = a || 'é' where id % 3 = 0", "delete from t where id % 5 = 0", "update w set v = k || v where length(k) < 4", "insert into t(c) values('0')", "insert into w values('é', 1)", "select id, {$short('a')} from t order by a", "select {$short('k')}, {$short('v')} from w");
    ask($d, 'alter table t add column d text default \'é\'', 'select d, hex(d) from t limit 1', 'alter table t rename column d to "é"', 'select sql from sqlite_schema where name = \'t\'', 'create table "漢"("ж" text, check("ж" <> \'é\'))', "insert into \"漢\" values('é')", "insert into \"漢\" values('ok')", 'select * from "漢"', 'create view v as select a as "ā" from t where a > \'é\'', 'select count(*) from v', 'create trigger tt after insert on "漢" begin insert into w values(new."ж" || \'é\', \'ж\'); end', "insert into \"漢\" values('q')", "select * from w where v = 'ж'");
    ask($d, 'pragma integrity_check', 'reindex', 'pragma integrity_check', 'vacuum', 'pragma integrity_check', 'pragma encoding', "select id, {$short('a')} from t order by a");
    $d = null;
    $d = new PDO("sqlite:$f");
    ask($d, "pragma encoding = 'UTF-8'", 'pragma encoding', 'pragma integrity_check', "select id, hex(a) from t where id < 9", 'select ж from 漢', "attach ':memory:' as m", "create table m.x(a)", "insert into m.x values('é')", 'select hex(a) from m.x', "create temp table y as select * from m.x", 'select hex(a) from y', 'begin', "insert into w values('sp', 'é')", 'rollback', "select count(*) from w");
    echo bin2hex(substr(file_get_contents($f), 56, 4)), "\n";
}
echo "== attached\n";
foreach ([['utf-16le', 'utf-8'], ['utf-8', 'utf-16be'], ['utf-16be', 'utf-16le'], ['utf-16le', 'utf-16le']] as [$a, $b]) {
    $d = new PDO("sqlite:$a.db");
    ask($d, "attach '$b.db' as o", 'select count(*) from o.t');
}
$d = new PDO("sqlite::memory:");
ask($d, "attach 'utf-16be.db' as o", 'select count(*), max(length(a)) from o.t', 'pragma encoding', 'create table t(a)', 'pragma encoding');
$d = new PDO("sqlite::memory:");
ask($d, 'create table t(a)', "attach 'utf-16be.db' as o", 'select 1');
