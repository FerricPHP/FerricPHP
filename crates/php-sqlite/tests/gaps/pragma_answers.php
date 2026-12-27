<?php // Pragmas that answer with their value.
require __DIR__ . '/ask.php';
$d = new PDO('sqlite::memory:');
ask($d, ...array_map(fn($p) => "pragma $p", ['analysis_limit', 'cell_size_check', 'checkpoint_fullfsync', 'empty_result_callbacks', 'fullfsync', 'journal_size_limit', 'legacy_alter_table', 'read_uncommitted', 'recursive_triggers', 'reverse_unordered_selects', 'secure_delete', 'threads', 'trusted_schema', 'writable_schema', 'hard_heap_limit', 'soft_heap_limit', 'locking_mode', 'wal_checkpoint', 'page_count']));
