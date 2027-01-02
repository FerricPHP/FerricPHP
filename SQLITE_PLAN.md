# SQLite: the open items of issue #235 — Implementation Plan

> **For agentic workers:** use superpowers:executing-plans (or superpowers:subagent-driven-development) to work through this task by task. Steps use checkboxes. Where a skill asks for a test run after each task, the rule on SQLite tests under "Decided" comes first.

**Goal:** close the 14 SQLite items that are open in [issue #235](https://github.com/FerricPHP/FerricPHP/issues/235) and one found while this was written. The engine moves to Turso 0.9.0-pre.13 first, and everything else is built on that.

**Architecture:** most fixes are in the engine, our fork [FerricPHP/turso](https://github.com/FerricPHP/turso) (branch `ferric/0.9.0-pre.13`). Full-text search is our own code in `crates/php-sqlite`, because Turso has no FTS3/4/5. For six items Remo has written the PHP half and tests, which we have taken; the engine half is ours.

**Tech stack:** Rust; `turso_core` 0.9.0-pre.13 with our commits; PHP 8.5 with SQLite 3.45.1 as the oracle; `sqlite3.c` (public domain) as the source to port from.

**Spec:** issue #235, sections 2, 3, 4 and 6. Every figure below was measured on 1 January 2027.

## The items, and where each one goes

| # | Item | State today | Task |
|---|---|---|---|
| 1 | A damaged page with 0 cells loses its rows without an error | done | 2 |
| 2 | `REINDEX` and `DROP INDEX` of a damaged index fail | done | 3, 7 |
| 3 | Whole numbers in `REAL` columns take 8 bytes | done | 4 |
| 4 | A row changed during an open `SELECT` (`WITHOUT ROWID`) | done | 5 |
| 5 | `INSERT INTO a SELECT * FROM b` gives new rowids | done | 7 |
| 6 | `VACUUM` keeps rowids that C renumbers | done | 7 |
| 7 | `INSERT … SELECT *` with generated columns fails | done | 7 |
| 8 | `VACUUM` is slow | 22 ms, C 17; 272 before (100,000 rows and an index) | 7 |
| 9 | Small statements are slow | `querySingle()` takes fewer instructions than C; prepared select 20 µs, C 7; prepared insert 3.6 µs, C 0.6: both slower still | 7 |
| 10 | Row order without `ORDER BY` | 3 of 760 tested queries differ | 8 |
| 11 | A newer Turso | done: 0.9.0-pre.13 | 1 |
| 12 | FTS tables made by us can't be read by C | done, but for the kinds named in phase D | 9, 10 |
| 13 | FTS tables made by C can't be written to | done, but for the same kinds | 9, 10 |
| 14 | UTF-16 databases | built: read and written as C does | 11 |
| 15 | `PRAGMA auto_vacuum` isn't kept (not in #235) | done | 6 |

## Decided

- **The upgrade comes first** (owner, 1 January). It repairs none of the other items: each that could be tried was tried on 0.9.0-pre.13 and fails there as it does here. What it saves is doing the engine work twice.
- **The target is the release 0.9.0-pre.13** (30 December), not `main`, which changes every day. If a newer release is out when the work starts, take that one.
- **SQLite tests don't have to pass, and don't have to be run, until the end of the plan** (owner, 1 January). That covers `php_sqlite_tests`, the `ext/sqlite3` and `ext/pdo_sqlite` tests, and the engine's own tests. Until phase F:
  - a task is done when its code is written, it builds, and its test is written with C's output beside it
  - nobody runs a SQLite test to finish a task, reports one as failing, or stops for one
  - a failing SQLite test holds up no commit, no publishing of the engine and no next phase
  - each commit message says that the SQLite tests haven't been run
  - phase F runs all of them and repairs what fails; the plan isn't finished before that
  - `master` uses the new engine as soon as task 1 is done, not only after phase F (owner)
  - so from task 1 to phase F the SQLite in `master`, and in the nightly builds made from it, is unchecked

- **The engine is edited in `modules/turso`**, a git-ignored checkout of our fork. Builds use the commit that `Cargo.toml` names.

## Remo's work: what we took, and what we write ourselves

`ready/sqlite-speed` and `ready/sqlite-copy` (remote `ortic`, fetch only) name the engine commits `91b72d522` and `5d46495f3`, which GitHub doesn't have. We don't wait for them (owner, 1 January): we take the PHP half and write the engine half.

- **Taken on 1 January**, with Remo as the author: the log's index is looked at once less; a statement that has ended isn't reset again; a statement with nothing bound isn't asked for its hooks; and the tests `writes_reused_statement` and `vacuum_copies_the_trees`.
- **Taken as the target for our engine work**, ignored in `gaps.rs` until then: `rowids_after_vacuum`, `insert_select_star`, `not_indexed_without_rowid` and `damaged_copies`.
- **Waits for functions that we have to write in the engine:**

| Remo's commit | Needs from the engine |
|---|---|
| `f87a4c3d9`, long texts are looked through faster | `raw_text::is_ascii(&[u8]) -> bool`, public (it is `types::is_ascii` today) |
| `3b3527db8`, `LIKE` and `GLOB` look at each text once | `Value::exec_like_ascii` and `Value::exec_glob_ascii`, `(pattern: &str, text: &str) -> Result<Option<bool>>`: `None` if a text isn't ASCII |
| `977daab0f`, a program's `VACUUM` gives new rowids | `Connection::set_vacuum_keeps_rowids(Option<bool>)`, and the copying of trees |

## Still to decide

Nothing. Decided on 1 January, after phase F (owner): UTF-16 is built, and every difference from C that a user can see is a fault to be repaired at once. That is phase G, and then phase E.

## Order and time

The times are my own working time with builds, without waiting for anybody. They are estimates; phases A, D, E and F are the uncertain ones. F most of all: it meets the faults of all the phases at once.

| Phase | Tasks | Time | Waits for |
|---|---|---|---|
| A. The Turso upgrade | 1 | 1½ to 3 h | nobody |
| B. Wrong or lost data | 2, 3, 4, 5, 6 | 1 to 2 h | phase A |
| C. Remo's branches, then row order | 7, 8 | 3 to 5 h | phase A |
| D. Full-text search | 9, 10 | 2 to 3½ h | phase A |
| E. UTF-16 | 11 | 2 to 4 h | phase G |
| F. Run the tests, repair what fails | 12 | 2 to 5 h, and the test runs | everything before |
| G. What still differs from C | 13 to 18 | 9 to 11 h | phase F |

There are no test runs between the phases. In total about 10½ to 20½ hours of work, and 1½ to 2½ hours of test runs at the end.

The line and function names of the engine in tasks 2 to 8 are those of 0.9.0-pre.10. Upstream has rewritten much of `btree.rs`, `insert.rs` and `types.rs` since, so look each one up again after phase A.

## Global Constraints

- C's behaviour is the specification, bugs included. Where PHP 8.5 and php-src master differ, master counts.
- Oracle: `/usr/bin/php8.5 -n -d memory_limit=1G -d extension=pdo -d extension=pdo_sqlite -d extension=sqlite3`.
- At most 8 CPUs, one heavy job at a time, and builds and tests in the background.
- The fast builds only, never `--release`: `dev` to see that it builds, `cargo build --profile release-iter` where speed counts, `WASM_PROFILE=dev` for WebAssembly.
- Code ported from SQLite gets a row in `THIRD_PARTY.md` (public domain, as R*Tree has) and a header that names the C file.
- One commit per idea in the engine, as the 51 before, so that each can go upstream or be rebased by itself. Authors are kept.
- `Cargo.toml` names an engine commit only once that commit is in `FerricPHP/turso`; publishing is the owner's step. All six `turso_*` lines change together.
- A file that we write must pass C's `PRAGMA integrity_check`. Each task that writes files has this in its test, and phase F runs it.

## Review Focus

What the issue doesn't mention and a person is likely to meet. Each has a test, written in the task named and run in phase F.

- A file written by the build before the upgrade, and one left in WAL mode by it: the new engine reads both (task 1).
- An empty table has a root page with 0 cells, which is correct: no error for it (task 2).
- An index on a `REAL` column that has old 8-byte entries beside new short ones: searches find both (task 4).
- An FTS table written by C, then by us, then by C again (tasks 9 and 10).
- `ROLLBACK`, and a savepoint rolled back, after an FTS write: the index and the rows still agree (tasks 9 and 10).
- `ATTACH` of a database with another encoding: C has an error for that (task 11).

---

## Phase A: the Turso upgrade

### Task 1: our fork on 0.9.0-pre.13

**What it takes:** our 51 commits conflict with upstream in 60 files. Upstream has changed about 300 files of the crates we use. `crates/php-sqlite` calls the engine directly in many places, so it has to follow changes of the engine's interface too; how many shows only when it is built.

**Files:** `modules/turso` (all of it); `Cargo.toml` and `Cargo.lock`; `crates/php-sqlite/Cargo.toml` (five versions `=0.9.0-pre.10`); `crates/php-sqlite/src`, where the interface changed. Test: `gaps/files_of_the_engine_before`.

**Setup**

- [x] Clone the fork to `modules/turso` at `6a8126518`, add upstream as a second remote, and add `/modules/turso` to `.gitignore`.
- [x] Create `scripts/turso-local.toml`, so that a local engine can be built without changing `Cargo.toml`:

```toml
# cargo --config scripts/turso-local.toml build -p php-cli
# (Don't commit the Cargo.lock that this writes.)
[patch.crates-io]
turso_ast = { path = "modules/turso/ast" }
turso_core = { path = "modules/turso/core" }
turso_ext = { path = "modules/turso/extensions/core" }
turso_macros = { path = "modules/turso/macros" }
turso_parser = { path = "modules/turso/sqlite/parser" }
turso_sqlite = { path = "modules/turso/sqlite/frontend" }
```

- [x] Build with it, and check that `cargo tree -p php-sqlite` shows the path. If Cargo reads the paths from another folder, correct them here.

**Before anything changes**

- [x] Write files with today's build for the new test, because the new engine can't make them any more: all column types, an index, a `WITHOUT ROWID` table, TEXT that isn't UTF-8, whole numbers in `REAL` columns, an R*Tree and an FTS5 table, and one file left in WAL mode by a process that was killed. Write the test that reads, changes and checks each of them.
- [x] Note the commit of this build. Phase F builds it again where it needs a "before". It is `1b31aa4a3`, with the engine at `6a8126518`.

**The upgrade**

- [x] New branch `ferric/0.9.0-pre.13` from the tag `v0.9.0-pre.13`. The old branch stays as it is.
- [x] Move our commits over in their order, in these groups, and build `turso_core` after each:
  1. `WITHOUT ROWID` tables (about 20 commits)
  2. rows with equal keys in a sort, and TEXT that isn't UTF-8
  3. fewer instructions for reading and writing
  4. opening, `VACUUM`, `AUTOINCREMENT`, `REINDEX`
  5. subqueries, conditions, pragmas
- [x] For each conflict, look first whether upstream has the same by now. If it does, drop our commit, and note it in the list below.
- [x] Build `php-sqlite` with `scripts/turso-local.toml`, and follow the interface where it changed.
- [x] Build for WebAssembly (`scripts/build-wasm.sh`): `turso_core` has to compile for Emscripten.

**Done when** `php`, `php-cgi`, `php-fpm` and `php-server` build on the new engine.

- [x] Set the six revisions in `Cargo.toml`, the five versions in `crates/php-sqlite/Cargo.toml`, and the version in the comments of `Cargo.toml`, `TODO.md`, `FEATURE_GAP.md` and `CVEs.md`, and commit, with the engine at `d9ad82a14`. This plan is in the same commit.
- [x] The engine branch is published (2 January 2027).

**When to stop and ask:** if a group takes more than an hour, or if the work passes 3 hours. Nothing is lost then: the old branch is still there, and `Cargo.toml` still names it.

**Commits dropped because upstream has them:**

- `011204d2a4`, insert into a unique index where the check left the cursor: upstream's `USE_SEEK` after a probe
- `d2a6e7e815` and `8d3b3b94ed`, a balance reads the size of a cell when it needs it, from its first bytes: upstream's `collect_cells` and `size_of_usual_cell`
- `412ba604e6`, a cached header page is returned at once
- `1aa328eb3f`, a quoted name without quotes in it is copied as it is
- `6a8126518e`, a PRAGMA that is on or off reads its value as SQLite does: upstream's `pragma_boolean`

**Commits added for the new interface:**

- "a dialect can have virtual tables of its own in every schema": `Dialect::tables()`, because upstream removed `schema_builder()`. Our `pragma_*`, `dbstat` and `sqlite_stmt` tables come in through it.
- "what php-sqlite reads and calls is public": upstream made about 45 functions and fields private.

Upstream also removed `Func::Dialect` and `exec_scalar_function()`. Our own functions (`rtreecheck`, `__ferric_*`, ...) are native extension functions now (`own()` in `crates/php-sqlite/src/dialect.rs`).

`Cargo.toml` has `exclude = ["modules/turso"]`, without which Cargo takes the engine's crates for members of our workspace.

**Later:** offer upstream the commits that aren't about PHP, if the owner and Remo want that. Each one taken is one less to carry next time.

---

## Phase B: wrong or lost data

**The test of each task** is written in the task and run in phase F. The script goes in `crates/php-sqlite/tests/gaps/NAME.php`, C's output in `NAME.out`, and `NAME,` in the list in `tests/gaps.rs`.

### Task 2: a page without cells is damage

**Files:** modify `modules/turso/core/storage/btree.rs` (`descend`, `descend_backwards`, and the pushes of child pages in the seeks). Test: `gaps/page_without_cells`.

**The rule** (`sqlite3.c`, `moveToChild()`): a child page is malformed if it has no cells, or if it is a table page in an index or the reverse. The root page isn't checked for cells.

- [x] Write the test. For `t(a INTEGER PRIMARY KEY, b)`, `t(a, b)` with an index on `b`, and a `WITHOUT ROWID` table, 100 rows of 400 bytes each:
  - set the cell count (bytes 3 and 4) of a leaf to 0, in the table and then in the index
  - print the result or error of `SELECT count(b)`, `SELECT max(a)`, `SELECT … WHERE a = 50`, `ORDER BY a DESC`, `INSERT`, `DELETE`, and `PRAGMA integrity_check`
  - print the same for an empty, undamaged table: `0`, no error
- [x] Add `fn check_child(&self, page: &PageRef) -> Result<()>` to `BTreeCursor`, which returns `LimboError::Corrupt`, and call it wherever a child page is pushed for reading or seeking. Not in `balance`, where pages are empty for a moment. (If phase F finds that it costs a prepared select more than 1%, the check moves to where the page is read in.)
- [x] Commit in the engine: `core/storage: a child page without cells is damage`.

### Task 3: a damaged index can be dropped and built again

**Files:** modify `btree.rs` (`destroy_btree_contents`) and `storage/sqlite3_ondisk.rs`. Test: `gaps/damaged_index_repaired`.

**The rule** (`clearDatabasePage()`): freeing a page looks at a cell only for its left child and its first overflow page. The offset is masked to the page (`maskPage`), and a cell that reaches past the end has no overflow page unless its size says so.

- [x] Write the test: an index of 3 entries and one of 500. Damage it in each of these ways: the first cell pointer set to `0x0fff`, a cell pointer past the page, a payload size of `ff 7f`, and the last overflow page number past the end of the file. Then print the results of `REINDEX i`, `SELECT count(*) FROM t WHERE a > 0`, `DROP INDEX i`, `PRAGMA integrity_check` and `PRAGMA freelist_count`, and what C says of the file after it.
- [x] Add `fn cell_links(&self, idx: usize, usable: usize) -> Result<CellLinks>` with `struct CellLinks { left_child: Option<u32>, first_overflow: Option<u32> }`, which reads as `clearDatabasePage()` does, and use it in `destroy_btree_contents` in place of `cell_get`.
- [x] Commit: `core/storage: a damaged index can be emptied`.

### Task 4: whole numbers in REAL columns are stored short

**Files:** modify `core/types.rs` (`SerialType`, `ImmutableRecord::build`) and `core/vdbe/execute.rs` (`op_make_record`). Test: `gaps/real_columns_stored_short`.

**The rule** (`sqlite3VdbeMakeRecord()`): a value for a column with `REAL` affinity that has no fraction and fits in 6 bytes (from -140737488355328 to 140737488355327) is stored as an integer. All others take 8 bytes. `-0.0` becomes `0`.

- [x] Write the test. It prints, for a file:
  - `PRAGMA page_count` after 20,000 rows of three whole numbers in `REAL` columns (C: 77)
  - `quote(a)`, `typeof(a)` and `hex(a)` of 0, 1, -1, 1.5, -0.0, 127, 128, 32768, 2147483648, 140737488355327, 140737488355328, 2^53, 9e18, 1e300 and `NULL`, read through the table and through an index on it
  - `WHERE a = 5`, `a > 4.5`, `ORDER BY a`, `UNIQUE` conflicts of `5` and `5.0`, and `GROUP BY a`
- [x] Add the mixed file: the fixture of task 1, with 8-byte entries in the table and its index, which then gets new rows. The same searches find old and new rows, `UNIQUE` still refuses duplicates, and C says `ok`.
- [x] Add `SerialType::of_real_column(value: f64) -> (SerialType, Option<i64>)`, and have `op_make_record` build the record with it for the positions that have `REAL` in `affinity_str`. Registers keep their float; only the record changes.
- [x] Commit: `core/vdbe: a whole number in a REAL column is stored as an integer`.

### Task 5: a row changed under an open query

**Files:** modify `btree.rs` (saving and restoring the place of an index cursor). Test: `gaps/rows_changed_under_a_query`.

**The rule** (`saveCursorKey()`, `btreeRestoreCursorPosition()`): the cursor of a `WITHOUT ROWID` table notes the whole stored record, and compares its PRIMARY KEY and the one column that is stored after the key (`sqlite3VdbeRecordUnpack()` takes `nKeyField + 1` fields). If that column changed to a value that sorts after the old one, the query returns the row again. If it sorts before, or another column changed, it doesn't. So `v3` changed to `vv` comes twice, and `v3` changed to `new` comes once.

- [x] Write the test. Tables of 5 and 400 rows, `t(a PRIMARY KEY, b) WITHOUT ROWID` with `b` = `'v' || a`, and an open `SELECT a, b FROM t`. At row 3, run one of these, and print rows 3 to 6:

```
REPLACE INTO t VALUES(3, 'new')        -- C: 3=v3 4=v4
REPLACE INTO t VALUES(3, 'vv')         -- C: 3=v3 3=vv 4=v4
UPDATE t SET b = 'zz' WHERE a = 3      -- C: 3=v3 3=zz 4=v4
REPLACE INTO t SELECT 3, 'zz'          -- C: 3=v3 3=zz 4=v4
```

  Also: with `ORDER BY a DESC`, inside a transaction, with `b UNIQUE`, and through an index on `b`.
- [x] Compare one column more than the key when a saved place in a `WITHOUT ROWID` table is restored.
- [x] Commit: `core/storage: the place in a WITHOUT ROWID table includes a column after its key`.

### Task 6: `auto_vacuum` is kept

**Files:** modify `modules/turso/core/storage/pager.rs` (freeing and moving pages in an auto-vacuum database); `crates/php-sqlite/src/disk.rs` (`PointerMap`, `had_mode`) and `ffi.rs` (`database_opts`). Test: `gaps/auto_vacuum_written`.

**Why it is so today:** the engine writes a wrong pointer map, so `disk.rs` shows it every database without the setting, and our first write takes it out of the file. Turso's open report [#14577](https://github.com/tursodatabase/turso/issues/14577) is this fault: a page that `DROP TABLE` freed stays a root page in the map. Our build doesn't damage the file with that example, because it doesn't use the map.

- [x] Look whether upstream has repaired it since 0.9.0-pre.13: it hasn't.
- [x] Write the test: `FULL`, `INCREMENTAL` and `2`, each set before the first table, in one `exec()` with it, after `PRAGMA page_size`, in a transaction, and after a table followed by `VACUUM`. Print `PRAGMA auto_vacuum` on the same connection and after opening again, the header's bytes 52 and 64, and the page count (C: `1`, `1`, `3,0`, 3 for `FULL`).
- [x] Add a file with 6 tables that loses three of them and gets new rows, and a file of C's that we write to: `integrity_check` of C says `ok`, and the setting is still there.
- [x] Repair the map in the engine, then remove the part of `disk.rs` that hides it.
- [x] Commit: `core/storage: the pointer map of an auto_vacuum database`.

**How it works now:** `core/storage/pointer_map.rs` writes the map when a transaction commits, from the pages that it wrote. Creating and dropping tables move root pages as C does, a commit with `FULL` leaves no free page, and `PRAGMA incremental_vacuum` and `VACUUM` work in the engine. C found no fault with 104 files of ours, nor with two that C and we wrote to in turns, 60 times each.

**End of phase B:** the owner publishes the engine commits. Then set the six revisions in `Cargo.toml`, and commit with the tests.

---

## Phase C: Remo's branches, then row order

### Task 7: copying and speed, from Remo's branches

Remo's PHP half is there (see above). The engine half is ours to write.

- [x] **The small functions:** `raw_text::is_ascii`, `Value::exec_like_ascii` and `Value::exec_glob_ascii`. Then take `f87a4c3d9` and `3b3527db8`, with Remo as the author.
- [x] **Copying:** port `xferOptimization()` from `insert.c` for `INSERT INTO a SELECT * FROM b`, and use the same copy of whole trees for `VACUUM`. Add `Connection::set_vacuum_keeps_rowids`, then take the code of `977daab0f`. That covers items 5 to 8.
- [x] Take the `ignore` from the four tests that wait for this.
- [x] **Speed:** the ideas in the message of `3daba5050` are in the engine now; the last one leaves out a `LEFT JOIN` that nothing depends on (`gaps/left_joins_without_effect`), whose functions C doesn't call either. Instructions against C on 2 January 2027: reading many rows, `DISTINCT` and `GROUP BY` 0.6 to 0.9 times, joins, `LIKE` and `ORDER BY` 1.1 to 1.7, `UNION` and recursive queries 1.9 to 2.2, prepared statements of one row 2.1 to 2.7, `a IN (SELECT …)` with many values 3.3. None of these has a single cause.
- [x] Read the code that copies trees page by page against tasks 2 and 4: it mustn't bring back 8-byte numbers or pass over a damaged page.

The four operations these branches are about, for the comparison in phase F:

| Operation | C | Ours on 1 January, before the upgrade |
|---|---:|---:|
| `VACUUM`, 100,000 rows and an index | 51 ms | 370 ms |
| `INSERT INTO u SELECT * FROM t`, the same | 52 ms | 290 ms |
| prepared select by key | 8.2 µs | 19 µs |
| `querySingle()` | 7.2 µs | 44 µs |

### Task 8: row order without ORDER BY

**Files:** modify `core/translate/optimizer/{cost,access_method,mod}.rs` and `core/schema.rs`. Test: `gaps/order_without_order_by`.

760 queries (8 tables × 5 indexes × 19 queries) give 61 differences, of four kinds:

1. **`SELECT DISTINCT a`** with an index that begins with `a`: C reads along the index.
2. **`GROUP BY a`** with an index on `a DESC`: C gives the groups in descending order.
3. **`a IN (…)`** with an index on `a DESC`: C goes through the values from the largest down.
4. **A narrower index that covers the query:** C scans it in place of the table, if its estimated row is smaller (`szIdxRow < szTabRow`). This is the kind the issue describes.

- [x] Write the test: every query on every table with every index, each table with the rows `(a, b)` = (3, 2), (1, 4), (4, 1), (2, 3):

```php
$tables = ['(a,b)','(a INT,b INT)','(a TEXT,b TEXT)','(a VARCHAR(10),b TEXT)','(a INTEGER PRIMARY KEY,b INT,c TEXT)','(id INTEGER PRIMARY KEY,a INT,b INT,c TEXT)','(id INTEGER PRIMARY KEY,a VARCHAR(255),b TEXT,c TEXT)','(a INT,b INT,c TEXT,d TEXT)'];
$indexes = ['(a)','(b)','(a,b)','(b,a)','(a DESC)'];
$queries = ['SELECT a FROM t',
    'SELECT b FROM t',
    'SELECT a,b FROM t',
    'SELECT count(a) FROM t',
    'SELECT DISTINCT a FROM t',
    'SELECT DISTINCT b FROM t',
    'SELECT a FROM t WHERE a<>99',
    'SELECT a FROM t WHERE b>=0',
    'SELECT a FROM t WHERE a IN(1,2,3)',
    'SELECT a FROM t WHERE a>0 OR b>0',
    'SELECT a FROM t LIMIT 2',
    'SELECT group_concat(a) FROM t',
    'SELECT a,count(*) FROM t GROUP BY a',
    'SELECT b,max(a) FROM t GROUP BY b',
    'SELECT rowid,a FROM t',
    'SELECT a FROM t UNION ALL SELECT b FROM t',
    'SELECT a FROM (SELECT a FROM t)',
    'SELECT x.a,y.b FROM t x JOIN t y ON x.a=y.a',
    'SELECT a FROM t WHERE a IN (SELECT b FROM t)'];
```

- [x] Port the estimate: `estimateTableWidth()`, `estimateIndexWidth()` and the width part of `sqlite3AffinityType()`, as `BTreeTable::row_width() -> u32` and `Index::row_width() -> u32`.
- [x] Use it for kind 4 as `whereLoopAddBtree()` does, then fix kinds 1 to 3 (one commit in the engine for all: they share the choice of the index).

What this left, 3 of the 760 queries and 403 of 5,544 in `gaps/order_without_order_by_more`, is done since: see task 15.

---

## Phase D: full-text tables that C can read and write

Today a search goes through all rows of `<name>_content` and looks at the words. There is no index, so C can't open our tables, and a write to one of C's would leave its index wrong.

**Decision:** we write C's index in C's format, and go on searching as today. That solves both items with the smaller half of the work. Reading the index, which would also make searches fast, is a later step.

**Done.** What this phase left is tasks 17 and 18.

### Task 9: FTS5

**Files:** `crates/php-sqlite/src/fts5/{mod,format,segment,index}.rs`, and for both kinds `fts/{mod,definition,tokenize,unicode}.rs`; `vtabs.rs`, `ffi.rs`, `rtree_sql.rs`. Port of `ext/fts5/fts5_index.c`, `fts5_storage.c`, `fts5_config.c` and the tokenizers. Tests: `gaps/fts5_index`, `fts_of_sqlite`, `fts_of_sqlite_written`, `fts_of_other_tables`, `star_of_full_text_tables`, `virtual_table_definitions`, `virtual_tables_copied`.

- **Tables:** `_data`, `_idx`, `_content`, `_docsize` and `_config`, with the texts C gives them, and `version` 4.
- **A write** adds one segment per transaction at level 0, with the words of the new rows. Deleted rows get delete marks, made from their old text. `_docsize` and the averages record are kept.
- **Merging:** when there are 16 segments on a level, as `fts5IndexAutomerge()` and `fts5IndexCrisismerge()` do.
- **How it hangs together:** triggers that only the schema in memory has note each row that comes or goes. Before the transaction commits, a new hook of the engine (`ConnectionHooks::before_commit`) writes their words to the index, through the trait `FtsIndex`.
- **A merge** goes to its end. C does it in pieces, a few pages with each write.
- **`content=` with the name of a table** works too, with the command `delete`.
- **Tables with `content=''`, `contentless_delete=1` or another `detail=` than `full`** came with task 18.

**Checked on the way:** C and we took turns with one file, 20 rounds of random changes for each of 11 kinds of tables. After each round C's `integrity-check` has to pass, and both have to find the same rows for 20 searches. Our existing tables, which have no index, get one at their first write.

### Task 10: FTS3 and FTS4

**Files:** `crates/php-sqlite/src/fts3/{mod,segment}.rs`. Port of `ext/fts3/fts3_write.c` and the arguments of `fts3.c`. Tests: `gaps/fts3_index` and those of task 9.

- **Tables:** `_content`, `_segments` and `_segdir`; for FTS4 also `_docsize` and `_stat`.
- **Differences from FTS5:** the format of the word lists, the `simple` and `porter` tokenizers, `prefix=` and `order=`.
- **Tables with `languageid=`, `compress=` or `content=""`**, and the searches with the index, came with tasks 17 and 18.

---

## Phase E: UTF-16

### Task 11: read and write UTF-16 databases

**Done on 2 January.** C and ours changed 100 files in turns, 10 steps each, in UTF-16le, UTF-16be and UTF-8: every file stays sound and has what a file has that C alone wrote. 3 of 3,720 random queries on UTF-16 databases give their rows in another order, with `unlikely()` or joined sorted subqueries. `gaps/utf16_database`, `utf16_values` (3,739 lines) and `utf16_files` are equal to C. A UTF-8 database takes 0.2 to 0.5% more instructions.

**Files:** `modules/turso/core/raw_text.rs` and its callers (`types.rs`, `btree.rs`, `vdbe/sorter.rs`, `translate/collate.rs`), `core/database.rs`; in `crates/php-sqlite`, `compat.rs`, `rawtext.rs` and `disk.rs`. Test: `gaps/utf16_database`, which is there and ignored, and a new `gaps/utf16_shared_with_c`.

**The way in:** `raw_text.rs` already has the border between the bytes in a cell and the text in a register, for TEXT that isn't UTF-8. UTF-16 goes through the same border. Two things make it more than that:

- `raw_text` is switched on for the whole process, and the encoding belongs to a database. It has to come from the pager.
- C's `BINARY` collation compares the stored bytes. In UTF-16le that isn't the order of the characters: `Ā` comes before `A`. An index in another order would be damaged in C's eyes.

It also gets a step-by-step plan of its own when it starts.

**What has to hold in phase F:**
- C and we take turns with UTF-16le and UTF-16be files, and `integrity_check` says `ok` after each turn
- `ORDER BY`, `UNIQUE`, `LIKE`, `length()`, `substr()`, `hex()` and `CAST` give C's results, also for surrogate pairs and for half of one
- `ATTACH` of a database with another encoding gives C's error: "attached databases must use the same text encoding as main database"
- UTF-8 databases need no more instructions than before
- the refusal of 362510247, its test and the comment "THIS PRETENDS TO SUPPORT UTF-16" are gone

---

## Phase F: run the tests, repair what fails

**Found on the way, to look at here:**

- A `DELETE` or `UPDATE` in a damaged file can change another number of rows than C's before it stops.

Done since: `INSERT … SELECT … FROM b ON CONFLICT` is a syntax error as in C, `DROP … IF EXISTS nodb.x` does nothing, and a database with pages of another size can be attached.

### Task 12: the SQLite tests pass

This is the first time that any SQLite test is run. **First run, 1 January:** 3 of 353 tests of `php_sqlite_tests` failed, 3 of 156 unit tests of `php-sqlite`, and none of php-src's 347 for the two extensions. Found and repaired:

- An index with a collation of the application was read as one with a locale's order: the new engine reads the text of an index by another way than ours. A write would have damaged it.
- `DROP TABLE` of an R*Tree table that a build before this format made.
- `VACUUM` copied a damaged index of `NOCASE` as it was, where C sorts it anew.
- The others were tests that held the old engine's words.

The engine's own tests, without its fuzz tests: 16 of 2,783 integration tests and 44 of 22,508 conformance tests failed. Real faults among them, all repaired: `max(rowid)` read the whole table, `UPDATE OR IGNORE … LIKE` changed rows in another order, joins put their tables in another order for a small gain, and copied rows went past a `STRICT` type or a `CHECK` of the rowid. The rest held what changed on purpose.

**State now:** all of them pass.


**Run**

- [x] All of `php_sqlite_tests` with `--no-fail-fast`, then the `ext/sqlite3` and `ext/pdo_sqlite` tests with the baseline, and the engine's tests in `modules/turso`. Keep the lists of failures.
- [x] Sort the failures into groups of one cause each. For a cause that isn't plain, `git bisect` in the engine: the branch has one commit per idea, and each group of task 1 built.

**Repair, in this order**

- [x] 1. Damaged files and lost rows. First of all the files of the build before the upgrade (`files_of_the_engine_before`), then everything for which C's `integrity_check` doesn't say `ok`.
- [x] 2. Tests that passed on 1 January. The last full run had no failure among them. Some commits changed SQLite after it without a test run (`5ce095ae8`, `362510247` and Remo's of 1 January), so look at those as well. All others come from this plan. The baseline isn't changed for them.
- [x] 3. The new tests of tasks 2 to 10.
- [x] Each repair in the engine is a commit of its own, as before.

**Measure**, with a `release-iter` build, and with the build noted in task 1 for the "before":

- [x] The four operations of task 7: none needs more instructions than before. User-space instructions for each, and the time:

| Operation | Before | Now | C |
|---|---:|---:|---:|
| `VACUUM`, 100,000 rows and an index | 2,191 M, 272 ms | 93 M, 22 ms | 128 M, 17 ms |
| `INSERT INTO u SELECT * FROM t`, the same, with a `DELETE` of all | 473 M, 57 ms | 73 M, 13 ms | 254 M, 25 ms |
| prepared select by key | 35,212, 20.5 µs | 35,101, 19.9 µs | 11,136, 7.4 µs |
| `querySingle()` | 77,618, 47 µs | 21,316, 10 µs | 18,999, 6.8 µs |

- [x] The costs of C for `DISTINCT`, `min()` and `max()` on one table, so that both take the same index. Task 15 put a port of C's planner in its place.
- [x] `INSERT` with integers and texts, and a select of a UTF-8 database: no more than 1% above before. The insert takes 19,225 instructions (before 20,149, C 6,063), a select of 100,000 rows 345 M (before 345 M, 0.1% less; C 312 M).
- [x] The 760 queries of task 8 and 120 more, on 50,000 rows: 15.7 s in all, before 412 s, C 9.8 s. By instructions, two kinds of query are more than 10% slower than before: `SELECT DISTINCT b,a FROM t WHERE a>1000` (41%) and a join of `t` with itself by its `INTEGER PRIMARY KEY` (31%). Both read the index that C reads, which the order of C's rows needs.
- [x] Upstream's open reports on damaged files, beginning with [#14577](https://github.com/tursodatabase/turso/issues/14577): the examples of #14577, #14387, #14509, #14117, #11291, #14548, #12728 and #11661 give what C gives (`gaps/reports_upstream`). Two faults were ours and are repaired: a page count in the header that isn't valid was believed, and `PRAGMA index_list` called a `UNIQUE` with another collation the index of the `PRIMARY KEY`.

**Found here:** still over twice C's instructions are a prepared select of one row, a prepared insert, a select of a subquery and `group_concat()` (task 16). The two other faults are repaired (tasks 13 and 14).

**Finish**

- [x] One run of `./run-all-tests.sh` (2 January 2027, 48 minutes, `02-JAN-2027.full-test-run.log`): 22,535 of php-src's tests pass and 9,384 Rust tests; running time 0.86 times C's, WordPress and MediaWiki 1.00 times. 30 examples in documentation didn't compile, because a cleanup timer deleted their libraries during the run; by themselves all 30 pass. One FPM test ran out of time (not SQLite; another one each run).
- [x] The engine is published (`e52a83f968`), and the six revisions in `Cargo.toml` name it.
- [x] Tick the items in #235, and only those whose tests passed: all of sections 3 and 4, and the move to a newer Turso.

**When to stop and ask:** if a file of the build before the upgrade is damaged by the new engine and the cause isn't found within an hour.

---

## Phase G: what still differs from C

Every item gets a test with C's output, and a commit in the engine where the change is there. The times are my own working time with builds.

- [x] **Task 13: `a IN (SELECT b FROM t)`** reads an index on `b`, or the table for its rowid, as `sqlite3FindInIndex()` does (`gaps/in_operator_reads_index`).
- [x] **Task 14: small faults.**
  - [x] a schema row without SQL (#14381): the file opens, and the first query fails. All other damage to a schema as well (`gaps/damaged_schemas`)
  - [x] an index whose own `COLLATE` names a collation of the application (`gaps/collation_in_schema`)
  - [x] `OR FAIL` and `OR ROLLBACK` for R*Tree tables (`gaps/rtree_or_fail`)
  - [x] `PRAGMA integrity_check` and `quick_check` say what C says
  - [x] damaged files: what can still be read, what the checks say, and where a write stops (`gaps/damaged_files`, 3,532 lines). Of 500 more files with random damage, one differs because it is in UTF-16, and 4 after writes and a `VACUUM`: there it shows which free page was used first
- [x] **Task 15: row order.** The engine has a port of C's planner (`where.c`) and merges subqueries as `flattenSubquery()` does. None of 43,400 random queries gives its rows in another order (`gaps/order_of_random_queries`, `order_of_subqueries`, `merged_subqueries`, `like_reads_index`), and none of the 760 and 5,544 above.
  - [x] The authorizer is asked about the queries in a query after all their names, as C does it (`gaps/authorizer_order`).
  - [x] Comparisons of row values, `likely()`, window functions, JSON out of a subquery, `GROUP BY` with an `ORDER BY` of something else, and writes with `RETURNING` (`gaps/order_of_rows_and_windows`). The engine's own tests found wrong results there that the port of the planner had brought.
  - [x] `(a, b) IN (SELECT …)` and `(VALUES …)` search with an index that has one of the columns or several (`gaps/row_in_subquery_index`), and `c = 1 AND a IN (SELECT …)` with an index on `(c, a)`. An aggregate function with `DISTINCT` reads the index that C reads (`gaps/distinct_aggregate_order`).
- [x] **Task 16: speed.** Instructions for each query, 2 January 2027:

  | Query | C | before | now |
  |---|---|---|---|
  | as text, by the primary key | 21,506 | 17,782 | 17,834 |
  | as text, by an index | 25,716 | 98,080 | 20,284 |
  | as text, a join | 76,084 | 51,587 | 51,209 |
  | as text, an aggregate | 65,861 | 192,134 | 55,149 |
  | as text, insert / update / delete | 27,782 / 21,024 / 16,981 | 48,187 / 26,826 / 25,808 | 48,335 / 26,900 / 25,943 |
  | prepared, one row | 20,100 | 48,000 | 47,300 |
  | prepared, insert | 8,100 | 19,900 | 20,000 |

  - [x] A query that differs from an earlier one only in its values uses that one's program again, also with an index, an aggregate or a `NULL`.
  - [x] An index on several columns is searched for with all of them where one is compared by `IN`: `c = 1 AND a IN (SELECT …)` took 64 ms on 200,000 rows and takes 0.09 ms (C 0.02 ms).
  - Prepared statements still take about 2.4 times C's instructions. They have no single place left that takes much: a row goes through more layers than in C.
- [x] **Task 17: full-text searches with the index,** with C's language for searches, `bm25()`, `snippet()`, `matchinfo()` and tables with `content=''`.
- [x] **Task 18: the other full-text options and modules:** `detail=none` and `column`, `contentless_delete=1`, `languageid=`, `compress=`; `fts5vocab`, `fts4aux` and `fts3tokenize`.

**C's results that we don't give, because C is wrong there:** `(a, b) IN (SELECT x, y FROM t)` over an index on `(y, x)` converts `a` as if it were `b`, and misses rows; `x COLLATE NOCASE = 'a' OR x COLLATE BINARY = 'Z'` loses a row in 3.45.1, `NOT IN` with a NULL finds rows over a `DESC` index, and some searches in an FTS5 table with `detail=column` crash it.

**What still differs:** a number such as `1_000` is taken, which SQLite takes from 3.46 on; the numbers and the shape of `EXPLAIN QUERY PLAN`; a full-text search with `languageid` and an `IN` of several values.

**Tests on 2 January 2027:** the engine 1,938 and 2,787, its conformance files 24,581 tests to their end, 275 files with C's output, and php-src's 347 for SQLite: none fails. The conformance files found six more faults, which are repaired (`gaps/analyze_in_transaction`, `gaps/sql_of_others`).

---

## Not in this plan

- The other four items of section 6 in #235: functions and linked classes stored once for all workers, less work at the end of a request, and program code on 2 MB pages.
