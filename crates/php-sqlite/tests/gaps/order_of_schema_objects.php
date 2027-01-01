<?php // The order in which SQLite lists tables and indexes: that of its hash table.
foreach([3,14,40] as $n){ foreach([0,1] as $re){ $f=$argv[1]."/h$n.db"; @unlink($f); $d=new SQLite3($f);
for($i=0;$i<$n;$i++) $d->exec("CREATE TABLE tab$i(a PRIMARY KEY,b REFERENCES tab".(($i+1)%$n)."(a)); CREATE INDEX ix{$i}b ON tab$i(b); CREATE INDEX a{$i}x ON tab$i(b,a); INSERT INTO tab$i VALUES($i, 999)");
$d->exec("DROP TABLE tab1; CREATE VIEW v AS SELECT 1; CREATE TABLE zz(x); ANALYZE");
if($re){$d->close(); $d=new SQLite3($f);}
foreach(['PRAGMA table_list','PRAGMA foreign_key_check','SELECT tbl,idx FROM sqlite_stat1','PRAGMA index_list(tab0)','PRAGMA foreign_key_list(tab0)','PRAGMA collation_list'] as $q){ echo "$n $re $q:"; $r=$d->query($q); while($x=$r->fetchArray(SQLITE3_NUM)) echo ' ',implode(',',$x); echo "\n"; $r=null; } } }
