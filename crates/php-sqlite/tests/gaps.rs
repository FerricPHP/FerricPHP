// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Where `ext/pdo_sqlite` and `ext/sqlite3` still differ from C's: one script for
//! each gap, `gaps/NAME.php` prints `gaps/NAME.out`, which php8.5 wrote with
//! `SQLite` 3.46. A test that is ignored fails; the change that closes a gap
//! takes its `ignore` away. The gaps that are left:
//! `cargo test -p php-cli --test suite -- --ignored php_sqlite_tests::gaps`

use std::path::Path;

fn check(name: &str) {
    let scripts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../php-sqlite/tests/gaps");
    let dir = std::env::temp_dir().join(format!("php_sqlite_gap_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G"])
        .arg(scripts.join(format!("{name}.php")))
        .arg(&dir)
        .output()
        .expect("spawn php");
    let _ = std::fs::remove_dir_all(&dir);
    let want = std::fs::read(scripts.join(format!("{name}.out"))).expect("read expected output");
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&want),
        "{name}"
    );
}

macro_rules! gaps {
    ($($(#[$attr:meta])* $name:ident,)*) => {
        $(
            #[test]
            $(#[$attr])*
            fn $name() {
                check(stringify!($name));
            }
        )*
    };
}

gaps! {
    // Rows changed, lost or read wrongly, and what the application relies on for safety.
    cast_to_function,
    #[ignore = "text of the engine is UTF-8 only: other bytes are kept as a BLOB, and typeof() says so"]
    cast_typeof,
    #[ignore = "CAST and string functions put U+FFFD in place of bytes that aren't UTF-8"]
    cast_keeps_bytes,
    #[ignore = "the same for what functions of the application get and return"]
    function_results_keep_bytes,
    #[ignore = "a string that isn't UTF-8 is a BLOB to typeof(), CHECK, STRICT and ORDER BY"]
    bytes_are_text,
    #[ignore = "text that isn't UTF-8 in a file of SQLite's can't be read"]
    text_written_by_sqlite,
    #[ignore = "a trigger that would fire itself is refused"]
    recursive_triggers,
    recursive_triggers_set,
    #[ignore = "REPLACE on a table with delete triggers is refused"]
    replace_fires_delete_triggers,
    case_sensitive_like,
    functions_replace_builtins,
    #[ignore = "rows written to a removed file are lost without an error"]
    removed_file,
    #[ignore = "mode=ro is ignored for a file that is open in the process"]
    attach_read_only,
    #[ignore = "auto_vacuum is off from the first write on"]
    auto_vacuum_kept,
    persistent_beside_another,
    authorizer_ignore,
    authorizer_calls,
    authorizer_schema,

    // Several connections and processes.
    #[ignore = "transactions of one connection don't lock out the other"]
    transactions_lock,
    #[ignore = "PRAGMA data_version has no answer"]
    data_version,
    #[ignore = "every journal mode but WAL keeps a -wal file"]
    journal_files,
    #[ignore = "a transaction in a directory without write access fails"]
    read_only_directory,
    #[ignore = "one process at a time can open a file"]
    process_reads_open_file,
    #[ignore = "one process at a time can open a file"]
    process_locked_out,
    #[ignore = "one process at a time can open a file"]
    process_waits,
    #[ignore = "one process at a time can open a file"]
    process_changes_schema,
    #[ignore = "one process at a time can open a file"]
    process_in_wal_mode,

    // SQL.
    update_delete_limit,
    #[ignore = "no UNIQUE columns in WITHOUT ROWID tables"]
    without_rowid_unique,
    #[ignore = "no foreign keys with WITHOUT ROWID tables"]
    without_rowid_foreign_keys,
    #[ignore = "no FTS3 and FTS4"]
    full_text_search_3_4,
    #[ignore = "no R*Tree"]
    rtree,
    #[ignore = "no dbstat and sqlite_stmt"]
    dbstat,
    #[ignore = "an index with a COLLATE of its own that names one of the application can't be made"]
    collation_in_schema,
    collation_in_columns,
    collation_in_indexes,
    #[ignore = "no collation of the application in DISTINCT"]
    collation_distinct,
    collation_not_used,
    collation_inside,
    collation_unused,
    collation_alter,
    collation_compound,
    order_of_joins,
    #[ignore = "no databases in UTF-16"]
    utf16_database,
    long_conditions,
    #[ignore = "a composite key named in another order isn't found"]
    foreign_key_in_other_order,
    foreign_key_mismatch,
    attach_names,
    attach_same_table_name,
    attach_schema_argument,
    #[ignore = "CREATE VIEW fails when the column list doesn't fit"]
    view_checked_late,
    too_much_accepted,
    compile_options,
    #[ignore = "a subquery has no rowid"]
    rowid_of_subquery,

    // What the schema says about itself.
    #[ignore = "AUTOINCREMENT leaves tables of the engine in the file"]
    autoincrement_file,
    text_after_alter,
    texts_after_rename,
    one_transaction,
    default_values_text,
    index_column_names,
    quotes_in_constraints,
    foreign_key_names,
    view_column_types,
    names_of_columns,
    schema_words,
    writable_schema,

    // Pragmas.
    pragma_answers,
    #[ignore = "deleted content stays in the file, so PRAGMA secure_delete answers 0"]
    pragma_answers_engine,
    pragma_settings,
    #[ignore = "secure_delete, schema_version and trusted_schema can't be set"]
    pragma_settings_engine,
    pragma_effects,
    #[ignore = "reverse_unordered_selects does nothing, VACUUM keeps the page size"]
    pragma_effects_engine,

    // The classes of PHP.
    exception_codes,
    #[ignore = "backup() knows only main"]
    backup_databases,
    column_meta,
    #[ignore = "opening the file already fails"]
    not_a_database,
    read_only_statements,

    // Messages.
    messages_schema,
    messages_data,
    messages_syntax,
    #[ignore = "other messages and codes for files that can't be used"]
    messages_files,

    // Closed in part: what works of the scripts above, and more cases.
    authorizer_again,
    authorizer_inside,
    chains_of_conditions,
    pragmas_kept,
    pragmas_of_databases,
    texts_of_objects,
    update_delete_limit_more,

    // Found with the test suites of Laravel and Doctrine.
    empty_statements,
    ends_of_statements,
    vacuum_empty,
    unknown_database,
    pragma_encoding,
}
