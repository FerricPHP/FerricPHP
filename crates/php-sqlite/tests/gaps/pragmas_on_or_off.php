<?php
// How a PRAGMA that is on or off reads its value: ON, YES, TRUE and numbers
// other than 0 (the number is one byte), quoted or not; anything else is off.
$values = ['1', '0', 'ON', 'on', 'OFF', 'off', 'YES', 'no', 'TRUE', 'false', "'on'", '"on"', '[on]', "'yes'", "'1'", "'0'", "'true'", "'x'", 'x', 'full', 'extra', "'full'", '2', '256', '257', '-1', '+1', '1.5', '0.5', '0x1', "'1x'", "'0x1'", "''", "' 1'", 'onn', 'default', 'delete'];
foreach (['query_only', 'foreign_keys', 'recursive_triggers', 'defer_foreign_keys', 'ignore_check_constraints', 'reverse_unordered_selects', 'fullfsync', 'checkpoint_fullfsync', 'automatic_index', 'trusted_schema', 'read_uncommitted', 'writable_schema', 'secure_delete', 'count_changes', 'full_column_names', 'short_column_names'] as $pragma) {
    foreach (['%s = %s', '%s(%s)'] as $form) {
        echo "$form $pragma:";
        foreach ($values as $value) {
            $out = [];
            foreach ([0, 1] as $before) {
                $db = new SQLite3(':memory:');
                $db->exec('CREATE TABLE t(a)');
                @$db->exec("PRAGMA $pragma = $before");
                $ok = @$db->exec('PRAGMA ' . sprintf($form, $pragma, $value));
                $error = $ok ? '' : $db->lastErrorMsg();
                $writes = $pragma != 'query_only' ? '' : (@$db->exec('INSERT INTO t VALUES(1)') ? 'w' : 'r');
                $out[] = $error . (@$db->querySingle("PRAGMA $pragma") ?? 'null') . $writes;
            }
            echo " $value:", implode(',', $out);
        }
        echo "\n";
    }
}
