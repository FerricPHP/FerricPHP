<?php // Rows of a join without ORDER BY come in the order of the first table, though nothing promises it: programs take the first one.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
$rows = function (string ...$queries) use ($d) {
    foreach ($queries as $q) {
        $s = $d->query($q);
        echo $q, "\n  ", implode(' ', array_map(fn($r) => implode(',', array_map(fn($v) => $v ?? '-', $r)), $s->fetchAll(PDO::FETCH_NUM))), "\n";
    }
};
$d->exec("create table a(id integer primary key, k, n); create table b(id integer primary key, k, m); create table c(id integer primary key, k collate nocase)");
$d->exec("insert into a(k, n) values(3,'x'),(1,'y'),(2,'z'),(9,'w'),(null,'u'),(1,'v'),(7,'t'),('A','s')");
$d->exec("insert into b(k, m) values(1,'p'),(2,'q'),(null,'o'),(1,'r'),(3,'s'),('a','n')"); $d->exec("insert into c(k) values(2),(1),(3),('a'),(null)");
$rows('select a.id, b.id from a left join b on a.k = b.k', 'select a.id, b.id from a left join b on b.k = a.k', 'select a.id, b.id from a join b on a.k = b.k', 'select a.id, b.id from a, b where a.k = b.k', 'select a.id, b.id from a cross join b on (b.k = a.k)',
    'select a.id, b.id from a left join b on a.k = b.k and b.m <> \'r\'', 'select a.id from a left join b on a.k = b.k where b.id is null', 'select a.id, b.id, c.id from a left join b on a.k = b.k left join c on c.k = b.k',
    'select a.id, b.id, c.id from a left join b on a.k = b.k left join c on c.k = a.k', 'select a.id, c.id from a left join c on a.k = c.k', 'select a.id, c.id from a left join c on c.k = a.k collate binary', 'select a.id, c.id from a left join c on (c.k = (a.k collate nocase))',
    'select a.id from a where not exists (select 1 from b where b.k = a.k)', 'select a.id from a where not exists (select 1 from b where b.k = a.k and b.m > \'p\')', 'select a.id from a where exists (select 1 from b where b.k = a.k)', 'select id from a where k not in (select k from b where k is not null)',
    'select a.id, b.id from a left join b on +a.k = b.k', 'select a.id, b.id from a left join b on a.k + 1 = b.k + 1', 'select a.id, b.id from a left join b on a.k = b.k limit 3', 'select a.id, b.id from a left join b on a.k = b.k where a.id > 2 limit 2 offset 1',
    'select n, m from a left join b on a.k = b.k order by a.k is null, m is null', 'select group_concat(a.id), group_concat(b.id) from a left join b on a.k = b.k', 'select x.id, x.o from (select a.id, b.id as o from a left join b on a.k = b.k) x',
    'with x as (select a.id, b.id as o from a left join b on a.k = b.k) select * from x', 'select a.id, (select group_concat(b.id) from b left join c on c.k = b.k) from a limit 1', 'select a.k = b.k, a.id from a left join b on a.k = b.k');
echo "-- the same rows elsewhere\n";
$d->exec('create table t(i integer primary key, a, b); insert into t(a, b) select a.id, b.id from a left join b on a.k = b.k; create table u as select a.id as x, b.id as y from a left join b on a.k = b.k');
$rows('select * from t', 'select rowid, * from u');
$s = $d->prepare('select a.id, b.id from a left join b on a.k = b.k and b.id > :m -- a comment');
foreach ([0, 1] as $m) {
    $s->execute(['m' => $m]);
    echo json_encode($s->fetchAll(PDO::FETCH_NUM)), "\n";
    $d->exec('create table later' . $m . '(a)');
}
echo $s->queryString, "\n", $s->getColumnMeta(1)['name'], ' ', $s->getColumnMeta(1)['table'], "\n";
$d->exec('select a.id from a left join b on a.k = b.k; insert into t(a) values(\'after\')');
$rows("select a from t where a = 'after'");
$rows('select a.id, b.id from a full join b on a.k = b.k', "select a.id, b.id from a left join b on a.k = b.k and a.k = 1 where a.id < 4", 'select a.id, B.id from a left join main.b on main.a.k = main.b.k', 'select count(*) from a join b on a.k = b.k');
$p = PDO::connect('sqlite::memory:');
$p->exec('create table a(k); create table b(k); insert into a values(2),(1),(3); insert into b values(1),(2)');
$s = $p->prepare('select a.k, b.k, ? from a left join b on a.k = b.k  ; select 2');
$s->execute(["it's"]);
echo json_encode($s->fetchAll(PDO::FETCH_NUM)), "\n";
ob_start();
$s->debugDumpParams();
echo strtok(ob_get_clean(), "\n"), "\n";
$l = new SQLite3(':memory:');
$l->exec('create table a(k); create table b(k); insert into a values(2),(1),(3); insert into b values(1),(2)');
$s = $l->prepare('select a.k, b.k from a left join b on a.k = b.k where a.k <> :no ; ');
$s->bindValue(':no', 1);
$r = $s->execute();
while ($row = $r->fetchArray(SQLITE3_NUM)) echo json_encode($row), "\n";
$r->finalize();
echo $s->getSQL(), '|', $s->getSQL(true), "|\n";
$l->setAuthorizer(fn($action, ...$names) => $action === SQLite3::READ && $names[1] === 'x' ? SQLite3::IGNORE : SQLite3::OK);
$l->exec('alter table a add column x default 5');
echo json_encode($l->querySingle('select group_concat(a.k), max(a.x) from a left join b on a.k = b.k', true)), "\n";
$l->exec('alter table a add column secret');
foreach (['select a.k, b.k from a join b on a.k = b.k', 'select count(*) from a join b on a.k = b.k', 'select group_concat(b.k) from a join b on a.k = b.k'] as $q) {
    $asked = [];
    $l->setAuthorizer(function ($action, ...$names) use (&$asked) {
        $asked[] = json_encode([$action, ...$names]);
        return in_array($names[1], ['secret', 'ROWID'], true) ? SQLite3::DENY : SQLite3::OK;
    });
    echo $q, ': ', json_encode($l->querySingle($q, true)), "\n  ", implode(' ', $asked), "\n";
}
$l->setAuthorizer(null);
foreach (['select distinct a.k from a join b on a.k = b.k where b.k = 1', 'select a.k, row_number() over (order by b.k) from a join b on a.k = b.k'] as $q) echo json_encode($l->querySingle($q)), "\n";
