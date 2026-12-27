<?php // The pragma functions with a schema, as Laravel's Schema::hasColumn(), getIndexes() and getForeignKeys() call them.
$d = new PDO('sqlite::memory:'); $d->exec('create table p(id integer primary key); create table t(a integer not null, b text references p(id)); create index i on t(b)');
foreach (["select name, type, \"notnull\" from pragma_table_xinfo('t', 'main')", "select name from pragma_table_info('t', 'main')", "select name from pragma_index_list('t', 'main')", "select name from pragma_index_info('i', 'main')", "select \"table\", \"from\" from pragma_foreign_key_list('t', 'main')"] as $q) {
    try { echo json_encode($d->query($q)->fetchAll(PDO::FETCH_NUM)), "\n"; } catch (PDOException $e) { echo $e->getMessage(), "\n"; }
}
