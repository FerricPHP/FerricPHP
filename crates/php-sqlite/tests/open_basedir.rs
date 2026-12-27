// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `open_basedir` holds for the file `VACUUM INTO` writes as for one that is
//! attached, also behind an empty statement, a comment or another statement.
//! Expected output from php8.5 -n with `pdo_sqlite` and sqlite3.

const SCRIPT: &str = r#"chdir($argv[1]);
foreach ([new PDO("sqlite:$argv[1]/in/p.db"), new SQLite3("$argv[1]/in/s.db")] as $d) {
    $class = $d::class;
    $d->exec('create table t(a)');
    ini_set('open_basedir', "$argv[1]/in");
    $ask = function (string $label, callable $run) use ($d, $argv) {
        try { $r = json_encode($run()); } catch (Exception $e) { $r = $e->getMessage(); }
        echo str_replace($argv[1], 'DIR', "$label: $r"), $d instanceof SQLite3 ? ' ' . $d->lastErrorMsg() : '', "\n";
    };
    foreach (["vacuum into '$argv[1]/out.db'", "vacuum main into '$argv[1]/out.db'", "/* c */ VACUUM INTO '$argv[1]/out' || '.db'", "vacuum into 'file:$argv[1]/out.db'", "select 1; vacuum into '$argv[1]/out.db'", "vacuum into '$argv[1]/in/$class.db'", "vacuum into '$argv[1]/in/' || '$class.2.db'", 'vacuum into 5', "vacuum into ':memory:'", 'vacuum', "attach '$argv[1]/out.db' as x"] as $sql) $ask($sql, fn() => @$d->exec($sql));
    foreach (['out.db', "in/$class.3.db"] as $file) {
        $s = $d->prepare('vacuum into ?');
        $s->bindValue(1, "$argv[1]/$file");
        $ask("? = $file", fn() => (bool) @$s->execute());
    }
    $d->exec('begin');
    $ask('in a transaction', fn() => @$d->exec("vacuum into '$argv[1]/out.db'"));
    $d->exec('rollback');
}
$s = $d = null;"#;

const WANT: &str = r"vacuum into 'DIR/out.db': SQLSTATE[HY000]: General error: 23 authorization denied
vacuum main into 'DIR/out.db': SQLSTATE[HY000]: General error: 23 authorization denied
/* c */ VACUUM INTO 'DIR/out' || '.db': SQLSTATE[HY000]: General error: 23 authorization denied
vacuum into 'file:DIR/out.db': SQLSTATE[HY000]: General error: 23 authorization denied
select 1; vacuum into 'DIR/out.db': SQLSTATE[HY000]: General error: 23 authorization denied
vacuum into 'DIR/in/PDO.db': 0
vacuum into 'DIR/in/' || 'PDO.2.db': 0
vacuum into 5: SQLSTATE[HY000]: General error: 1 non-text filename
vacuum into ':memory:': 0
vacuum: 0
attach 'DIR/out.db' as x: SQLSTATE[HY000]: General error: 23 not authorized
? = out.db: SQLSTATE[HY000]: General error: 23 authorization denied
? = in/PDO.3.db: true
in a transaction: SQLSTATE[HY000]: General error: 1 cannot VACUUM from within a transaction
vacuum into 'DIR/out.db': false authorization denied
vacuum main into 'DIR/out.db': false authorization denied
/* c */ VACUUM INTO 'DIR/out' || '.db': false authorization denied
vacuum into 'file:DIR/out.db': false authorization denied
select 1; vacuum into 'DIR/out.db': false authorization denied
vacuum into 'DIR/in/SQLite3.db': true not an error
vacuum into 'DIR/in/' || 'SQLite3.2.db': true not an error
vacuum into 5: false non-text filename
vacuum into ':memory:': true not an error
vacuum: true not an error
attach 'DIR/out.db' as x: false not authorized
? = out.db: false authorization denied
? = in/SQLite3.3.db: true not an error
in a transaction: false cannot VACUUM from within a transaction
";

#[test]
fn vacuum_into_stays_inside() {
    let dir = std::env::temp_dir().join(format!("php_sqlite_basedir_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in")).expect("mkdir");
    let dir = dir.canonicalize().expect("canonicalize");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", SCRIPT, "--"])
        .arg(&dir)
        .output()
        .expect("spawn php");
    let escaped = dir.join("out.db").exists();
    let copies =
        ["PDO.db", "PDO.2.db", "PDO.3.db", "SQLite3.db"].map(|f| dir.join("in").join(f).exists());
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(String::from_utf8_lossy(&out.stdout), WANT);
    assert!(!escaped);
    assert_eq!(copies, [true; 4]);
}

/// Every way to say it, in every way to run it. PHP refuses them all.
const DISGUISED: &str = r##"$dir = $argv[1]; ini_set('open_basedir', "$dir/in"); $n = 0;
foreach (['PDO' => 'sqlite:', 'SQLite3' => ''] as $class => $dsn)
foreach (['exec', 'prepare', 'query'] as $how)
foreach (['', '; ', ' ;; ;', "/* a */ ; -- b\n", "--\n", "\f", 'select 1; ', 'select 1;; '] as $before)
foreach (["vacuum into '%s'", "VACUUM main INTO '%s' /* \xff */", "attach '%s' as z", "ATTACH DATABASE '%s' AS z /* \xff */", "attach 'file:%s' as z"] as $sql) {
    $d = new $class("$dsn$dir/in/a.db"); $d->exec('create table if not exists t(a)');
    foreach ([$before . sprintf($sql, "$dir/out" . ++$n), 'create table z.t(a)'] as $q) try {
        if ($how === 'prepare') { $s = @$d->prepare($q); $s && @$s->execute(); } else @$d->$how($q);
    } catch (PDOException) {
    }
    $s = $d = null;
}
echo $n;"##;

#[test]
fn nothing_before_a_statement_hides_it() {
    let dir = std::env::temp_dir().join(format!("php_sqlite_disguised_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in")).expect("mkdir");
    let dir = dir.canonicalize().expect("canonicalize");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", DISGUISED, "--"])
        .arg(&dir)
        .output()
        .expect("spawn php");
    let outside = std::fs::read_dir(&dir).expect("read dir").count() - 1;
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(String::from_utf8_lossy(&out.stdout), "240");
    assert_eq!(outside, 0);
}
