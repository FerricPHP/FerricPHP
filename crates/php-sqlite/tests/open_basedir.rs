// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! `open_basedir` holds for the file `VACUUM INTO` writes as for one that is
//! attached, also behind an empty statement, a comment or another statement,
//! and the file that is opened is the one that was checked.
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

/// Names that count from PHP's directory, that a function gives, which would
/// give another one the next time, and that a double quote is around.
const NAMES: &str = r##"$dir = $argv[1]; chdir("$dir/in/a/b"); ini_set('open_basedir', "$dir/in"); $n = 0;
foreach ([new Pdo\Sqlite("sqlite:$dir/in/p.db"), new SQLite3("$dir/in/s.db"), new Pdo\Sqlite('sqlite::memory:')] as $d) {
    $d->exec('create table t(a)'); $calls = 0;
    $d->createFunction('f', function () use (&$calls, &$n, $dir) { return $calls++ ? "$dir/out/f$n" : "$dir/in/f$n"; }, 0);
    foreach (["vacuum into 'r%d'", "vacuum into '../R%d'", "vacuum into 'r' || %d", 'vacuum into "../../R%d"', "vacuum into '../../../r%d'", 'vacuum into f()', "vacuum into (select f() || '')",
        "attach 'r%d' as z", "attach '../R%d' as z", 'attach "../../R%d" as z', "attach [R%d] as z", "attach '../../../r%d' as z", "attach '../../it''s%d' as z", "vacuum into 'it''s%d'"] as $sql) {
        $n++; $calls = 0; $sql = sprintf($sql, $n);
        foreach (['exec', 'prepare'] as $how) {
            if ($how === 'prepare') $n++;
            $q = str_replace((string) ($n - 1), (string) $n, $sql); $calls = 0;
            try {
                if ($how === 'exec') $r = @$d->exec($q = $sql); else { $s = @$d->prepare($q); $r = $s && @$s->execute(); $s = null; }
                if ($q[0] === 'a' && $r !== false) { $d->exec('create table z.t(a)'); $d->exec('detach z'); }
            } catch (PDOException $e) { $r = $e->errorInfo[2]; }
            echo "$how $q: ", json_encode($r), $calls ? ", $calls call" : '', "\n";
        }
    }
}
$d = new SQLite3(':memory:'); $s = $d->prepare("attach 'moved' as z"); chdir('..'); var_dump((bool) $s->execute()); $d->exec('create table z.t(a)');"##;

const NAMES_WANT: &str = r#"exec vacuum into 'r1': 0
prepare vacuum into 'r2': true
exec vacuum into '../R3': 0
prepare vacuum into '../R4': true
exec vacuum into 'r' || 5: 0
prepare vacuum into 'r' || 6: true
exec vacuum into "../../R7": 0
prepare vacuum into "../../R8": true
exec vacuum into '../../../r9': "authorization denied"
prepare vacuum into '../../../r10': "authorization denied"
exec vacuum into f(): 0, 1 call
prepare vacuum into f(): true, 1 call
exec vacuum into (select f() || ''): 0, 1 call
prepare vacuum into (select f() || ''): true, 1 call
exec attach 'r15' as z: 0
prepare attach 'r16' as z: true
exec attach '../R17' as z: 0
prepare attach '../R18' as z: true
exec attach "../../R19" as z: 0
prepare attach "../../R20" as z: true
exec attach [R21] as z: 0
prepare attach [R22] as z: true
exec attach '../../../r23' as z: "not authorized"
prepare attach '../../../r24' as z: "not authorized"
exec attach '../../it''s25' as z: 0
prepare attach '../../it''s26' as z: true
exec vacuum into 'it''s27': 0
prepare vacuum into 'it''s28': true
exec vacuum into 'r29': true
prepare vacuum into 'r30': true
exec vacuum into '../R31': true
prepare vacuum into '../R32': true
exec vacuum into 'r' || 33: true
prepare vacuum into 'r' || 34: true
exec vacuum into "../../R35": true
prepare vacuum into "../../R36": true
exec vacuum into '../../../r37': false
prepare vacuum into '../../../r38': false
exec vacuum into f(): true, 1 call
prepare vacuum into f(): true, 1 call
exec vacuum into (select f() || ''): true, 1 call
prepare vacuum into (select f() || ''): true, 1 call
exec attach 'r43' as z: true
prepare attach 'r44' as z: true
exec attach '../R45' as z: true
prepare attach '../R46' as z: true
exec attach "../../R47" as z: true
prepare attach "../../R48" as z: true
exec attach [R49] as z: true
prepare attach [R50] as z: true
exec attach '../../../r51' as z: false
prepare attach '../../../r52' as z: false
exec attach '../../it''s53' as z: true
prepare attach '../../it''s54' as z: true
exec vacuum into 'it''s55': true
prepare vacuum into 'it''s56': true
exec vacuum into 'r57': 0
prepare vacuum into 'r58': true
exec vacuum into '../R59': 0
prepare vacuum into '../R60': true
exec vacuum into 'r' || 61: 0
prepare vacuum into 'r' || 62: true
exec vacuum into "../../R63": 0
prepare vacuum into "../../R64": true
exec vacuum into '../../../r65': "authorization denied"
prepare vacuum into '../../../r66': "authorization denied"
exec vacuum into f(): 0, 1 call
prepare vacuum into f(): true, 1 call
exec vacuum into (select f() || ''): 0, 1 call
prepare vacuum into (select f() || ''): true, 1 call
exec attach 'r71' as z: 0
prepare attach 'r72' as z: true
exec attach '../R73' as z: 0
prepare attach '../R74' as z: true
exec attach "../../R75" as z: 0
prepare attach "../../R76" as z: true
exec attach [R77] as z: 0
prepare attach [R78] as z: true
exec attach '../../../r79' as z: "not authorized"
prepare attach '../../../r80' as z: "not authorized"
exec attach '../../it''s81' as z: 0
prepare attach '../../it''s82' as z: true
exec vacuum into 'it''s83': 0
prepare vacuum into 'it''s84': true
bool(true)
"#;

/// The files C makes, by directory.
const NAMES_FILES: [(&str, &[&str]); 3] = [
    (
        "in",
        &[
            "R19", "R20", "R35", "R36", "R47", "R48", "R63", "R64", "R7", "R75", "R76", "R8",
            "f11", "f12", "f13", "f14", "f39", "f40", "f41", "f42", "f67", "f68", "f69", "f70",
            "it's25", "it's26", "it's53", "it's54", "it's81", "it's82", "p.db", "s.db",
        ],
    ),
    (
        "in/a",
        &[
            "R17", "R18", "R3", "R31", "R32", "R4", "R45", "R46", "R59", "R60", "R73", "R74",
            "moved",
        ],
    ),
    (
        "in/a/b",
        &[
            "R21", "R22", "R49", "R50", "R77", "R78", "it's27", "it's28", "it's55", "it's56",
            "it's83", "it's84", "r1", "r15", "r16", "r2", "r29", "r30", "r33", "r34", "r43", "r44",
            "r5", "r57", "r58", "r6", "r61", "r62", "r71", "r72",
        ],
    ),
];

/// The databases below `dir`, as [`NAMES_FILES`] has them.
fn databases(dir: &std::path::Path, below: &str, all: &mut Vec<(String, Vec<String>)>) {
    let mut files = Vec::new();
    let mut entries: Vec<_> = std::fs::read_dir(dir.join(below))
        .expect("read dir")
        .map(|e| e.expect("entry"))
        .collect();
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for e in entries {
        let name = e.file_name().into_string().expect("name");
        if e.path().is_dir() {
            databases(dir, format!("{below}/{name}").trim_start_matches('/'), all);
        } else if !name.ends_with("-wal") {
            files.push(name);
        }
    }
    if !files.is_empty() {
        all.push((below.to_string(), files));
    }
}

#[test]
fn the_file_opened_is_the_one_checked() {
    let dir = std::env::temp_dir().join(format!("php_sqlite_names_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["in/a/b", "out", "start"] {
        std::fs::create_dir_all(dir.join(d)).expect("mkdir");
    }
    let dir = dir.canonicalize().expect("canonicalize");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", NAMES, "--"])
        .arg(&dir)
        .current_dir(dir.join("start"))
        .output()
        .expect("spawn php");
    let mut files = Vec::new();
    databases(&dir, "", &mut files);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(String::from_utf8_lossy(&out.stdout), NAMES_WANT);
    files.sort();
    let mut want = NAMES_FILES.map(|(d, names)| (d.to_string(), names.to_vec()));
    want.sort();
    assert_eq!(files.len(), want.len(), "{files:?}");
    for ((dir, files), (want_dir, want)) in files.iter().zip(&want) {
        assert_eq!(
            (dir, files),
            (want_dir, &want.iter().map(ToString::to_string).collect())
        );
    }
}

/// The directory changes after the question: between prepare() and execute(),
/// or in the authorizer. The one thing here where C opens a file outside.
const MOVED: &str = r#"$dir = $argv[1]; $n = 0; chdir("$dir/in/a/b"); ini_set('open_basedir', "$dir/in");
$d = new SQLite3("$dir/in/m.db"); $d->exec('create table t(a)');
$s = $d->prepare("attach '../../moved' as z"); chdir('..');
var_dump((bool) @$s->execute(), $d->lastErrorMsg(), @$d->exec('create table z.t(a)'));
$d->setAuthorizer(function (int $action) use ($dir) { if ($action === SQLite3::ATTACH) chdir("$dir/in"); return SQLite3::OK; });
foreach (["attach '../asked' as z", "vacuum into '../vacuumed'"] as $sql) {
    chdir("$dir/in/a"); var_dump(@$d->exec($sql), $d->lastErrorMsg());
}"#;

#[test]
fn a_change_of_directory_after_the_check_leads_nowhere() {
    let dir = std::env::temp_dir().join(format!("php_sqlite_moved_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("in/a/b")).expect("mkdir");
    let dir = dir.canonicalize().expect("canonicalize");
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", MOVED, "--"])
        .arg(&dir)
        .output()
        .expect("spawn php");
    let mut files = Vec::new();
    databases(&dir, "", &mut files);
    let _ = std::fs::remove_dir_all(&dir);
    let denied = "bool(false)\nstring(14) \"not authorized\"\n";
    let want = format!("{denied}bool(false)\n{denied}bool(true)\nstring(12) \"not an error\"\n");
    assert_eq!(String::from_utf8_lossy(&out.stdout), want);
    let files: Vec<_> = files.iter().map(|(d, f)| (&d[..], f.join(" "))).collect();
    assert_eq!(files, [("in", "m.db vacuumed".to_string())]);
}
