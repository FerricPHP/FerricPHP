<?php
// A connection knows the tables as they were when it read the file last. Another
// one changes them. A statement that the old ones refuse has to look again.
// The file is one that php8.5 made:
//   CREATE TABLE notes(note, title, id INTEGER, PRIMARY KEY(id, title)) WITHOUT ROWID;
//   INSERT INTO notes VALUES('5', 'a', 5), (5, 'b', 6); CREATE TABLE p(a)
$made = gzinflate(base64_decode(<<<'FILE'
7dm9TsMwFIZhO+mPhITcLSNnTKQKBsROQdm6AL2BVDHUom2CcVWVjZvgOhkZSUKRYGIv7yOd78jW8eLN8t3N1AUr95VfFUHO1Uhp
rS5FlFLxvr5FTfV+rLX6W6xOX56O28Nmo8xbEwAAAAAA/Bcn0SAxRp+FYr60dR1f3+aTWS6zydU0lzotsoUeJkmiX78m1lWwz11E
vya7rbTNsQQXlk1zpbh1sA/Wj6X2blX4nTzaXerK/UiWydaFRbUJ4qutK4+6t/m7Mh9NAAAAAACAgzDsaaMH837bTb+4aP/m1Yh7
AQAAAADgkH0C
FILE));
$dir = $argv[1];
$changes = [
    'VACUUM' => 'VACUUM',
    'another table' => 'DROP TABLE notes; CREATE TABLE notes(note, title, id INTEGER)',
];
$writes = [
    "INSERT INTO notes(note, title, id) VALUES('7', 'c', 7)",
    'DELETE FROM notes WHERE id = 5',
    "UPDATE notes SET note = '6' WHERE id = 6",
    "REPLACE INTO notes(note, title, id) VALUES('8', 'b', 6)",
];
foreach (['delete', 'wal'] as $mode) {
    foreach ($changes as $name => $change) {
        foreach (['another connection', 'the same one'] as $who) {
            foreach ($writes as $write) {
                $file = "$dir/a.db";
                array_map('unlink', glob("$file*"));
                file_put_contents($file, $made);
                $db = new SQLite3($file);
                $db->querySingle("PRAGMA journal_mode = $mode");
                $db->querySingle('SELECT count(*) FROM notes');
                $other = $who === 'the same one' ? $db : new SQLite3($file);
                $other->exec($change);
                $done = @$db->exec($write) ? 'done' : $db->lastErrorMsg();
                $rows = $db->querySingle("SELECT group_concat(quote(note) || title || id, ' ') FROM (SELECT * FROM notes ORDER BY id, title)");
                echo "$mode, $name by $who, ", strtok($write, ' '), ": $done, $rows, ", $db->querySingle('PRAGMA integrity_check'), "\n";
                $other->close();
                $db->close();
            }
        }
    }
}
