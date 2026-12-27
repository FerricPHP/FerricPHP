// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Where `ext/pdo_sqlite` and `ext/sqlite3` still differ from C's: one script for
//! each gap, `gaps/NAME.php` prints `gaps/NAME.out`, which php8.5 wrote with
//! `SQLite` 3.46. Every test here fails and is ignored; the change that closes
//! a gap takes its `ignore` away. All of them:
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
    #[ignore = "CAST and string functions put U+FFFD in place of bytes that aren't UTF-8"]
    cast_keeps_bytes,
    #[ignore = "the same for what functions of the application get and return"]
    function_results_keep_bytes,
    #[ignore = "a string that isn't UTF-8 is a BLOB to typeof(), CHECK, STRICT and ORDER BY"]
    bytes_are_text,
    #[ignore = "text that isn't UTF-8 in a file of SQLite's can't be read"]
    text_written_by_sqlite,
    #[ignore = "a trigger never fires itself"]
    recursive_triggers,
    #[ignore = "REPLACE never fires delete triggers"]
    replace_fires_delete_triggers,
    #[ignore = "PRAGMA case_sensitive_like has no effect"]
    case_sensitive_like,
    #[ignore = "functions of the application don't replace built-in ones"]
    functions_replace_builtins,
    #[ignore = "rows written to a removed file are lost without an error"]
    removed_file,
    #[ignore = "mode=ro is ignored for a file that is open in the process"]
    attach_read_only,
    #[ignore = "auto_vacuum is off from the first write on"]
    auto_vacuum_kept,
    #[ignore = "the process aborts at its end"]
    persistent_beside_another,
    #[ignore = "SQLite3::IGNORE shows the column instead of hiding it"]
    authorizer_ignore,
    #[ignore = "the authorizer isn't asked about functions and columns of WHERE"]
    authorizer_calls,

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
    #[ignore = "no UPDATE and DELETE with ORDER BY and LIMIT"]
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
    #[ignore = "no collation of the application in a schema"]
    collation_in_schema,
    #[ignore = "no collation of the application in DISTINCT"]
    collation_distinct,
    #[ignore = "an unknown collation is an error where nothing is compared"]
    collation_not_used,
    #[ignore = "no databases in UTF-16"]
    utf16_database,
    #[ignore = "at most 100 terms in an expression, not 1,000"]
    long_conditions,
    #[ignore = "a composite key named in another order isn't found"]
    foreign_key_in_other_order,
    #[ignore = "a foreign key without its key is error 19, not 1"]
    foreign_key_mismatch,
    #[ignore = "ATTACH takes only plain words as names"]
    attach_names,
    #[ignore = "tables of the same name in two databases are ambiguous"]
    attach_same_table_name,
    #[ignore = "the pragma functions know only main"]
    attach_schema_argument,
    #[ignore = "CREATE VIEW fails when the column list doesn't fit"]
    view_checked_late,
    #[ignore = "statements are taken that SQLite refuses"]
    too_much_accepted,
    #[ignore = "no sqlite_compileoption_used() and lists of pragmas and modules"]
    compile_options,
    #[ignore = "a subquery has no rowid"]
    rowid_of_subquery,

    // What the schema says about itself.
    #[ignore = "AUTOINCREMENT leaves tables of the engine in the file"]
    autoincrement_file,
    #[ignore = "ALTER TABLE writes the text of the schema anew"]
    text_after_alter,
    #[ignore = "default values are written anew"]
    default_values_text,
    #[ignore = "names of columns are in lower case"]
    index_column_names,
    #[ignore = "columns of a view without a type have an empty one"]
    view_column_types,
    #[ignore = "sqlite_master can't be changed"]
    writable_schema,

    // Pragmas.
    #[ignore = "17 pragmas have no answer"]
    pragma_answers,
    #[ignore = "values that are set aren't kept"]
    pragma_settings,
    #[ignore = "page_size, ignore_check_constraints and temp in database_list"]
    pragma_effects,

    // The classes of PHP.
    #[ignore = "SQLite3Exception has the extended code"]
    exception_codes,
    #[ignore = "backup() knows only main"]
    backup_databases,
    #[ignore = "a scalar subquery has no table and no decl_type"]
    column_meta,
    #[ignore = "opening the file already fails"]
    not_a_database,
    #[ignore = "VACUUM is read-only in a database in memory"]
    read_only_statements,

    // Messages.
    #[ignore = "other messages for statements that change the schema"]
    messages_schema,
    #[ignore = "other messages for statements on rows"]
    messages_data,
    #[ignore = "other messages for text that is no SQL"]
    messages_syntax,
    #[ignore = "other messages and codes for files that can't be used"]
    messages_files,
}
