// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! External general entities load as libxml2 2.9.14 loads them, in a parser
//! context of their own (xmlCreateEntityParserCtxtInternal): the entity
//! loader gets `ent->URI` and an all-NULL `$context`, a failed load is an
//! "I/O warning" with no position, and each warning comes before the next
//! callback's output. Expected output: php8.5 -n.

fn php(code: &str, dir: &std::path::Path) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .env("XXE_DIR", dir)
        .output()
        .expect("spawn php");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    s.replace(&dir.display().to_string(), "DIR")
}

#[test]
fn external_general_entities_load_in_a_context_of_their_own() {
    let dir = std::env::temp_dir().join(format!("php-ext-dom-xxe-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::write(dir.join("payload.txt"), "SECRET").unwrap();
    std::fs::write(dir.join("sub/p.txt"), "SUB").unwrap();
    let out = php(
        r#"$dir = getenv('XXE_DIR');
chdir($dir);
$xml = "<?xml version=\"1.0\"?>\n<!DOCTYPE t [<!ENTITY a SYSTEM \"$dir/payload.txt\"><!ENTITY b SYSTEM \"sub/p.txt\">]>\n<t>&a;&b;</t>";
$show = fn ($s) => str_replace($dir, 'DIR', (string) $s);
libxml_set_external_entity_loader(function ($p, $s, $c) use ($show) {
    echo $show($s), ' ', json_encode($c), "\n";
    return null;
});
$d = new DOMDocument; $d->substituteEntities = true; $d->resolveExternals = true;
$d->loadXML($xml);
simplexml_load_string($xml, null, LIBXML_NOENT);
$r = XMLReader::XML($xml, null, LIBXML_NOENT); while ($r->read());
libxml_set_external_entity_loader(null);
@libxml_disable_entity_loader(true);
$d = new DOMDocument; $d->substituteEntities = true; $d->resolveExternals = true;
$d->loadXML($xml);
simplexml_load_string($xml, null, LIBXML_NOENT);
$r = XMLReader::XML($xml, null, LIBXML_NOENT); while ($r->read());
libxml_use_internal_errors(true);
$d = new DOMDocument; $d->substituteEntities = true; $d->resolveExternals = true;
$d->loadXML($xml);
foreach (libxml_get_errors() as $e) echo $e->level, ' ', $e->code, ' ', $e->line, ' ', $e->column, ' [', $e->file, '] ', $show($e->message);"#,
        &dir,
    );
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        out,
        r#"DIR/payload.txt {"directory":null,"intSubName":null,"extSubURI":null,"extSubSystem":null}

Warning: DOMDocument::loadXML(): Failed to load external entity because the resolver function returned null in Command line code on line 10
DIR/sub/p.txt {"directory":null,"intSubName":null,"extSubURI":null,"extSubSystem":null}

Warning: DOMDocument::loadXML(): Failed to load external entity because the resolver function returned null in Command line code on line 10
DIR/payload.txt {"directory":null,"intSubName":null,"extSubURI":null,"extSubSystem":null}

Warning: simplexml_load_string(): Failed to load external entity because the resolver function returned null in Command line code on line 11
sub/p.txt {"directory":null,"intSubName":null,"extSubURI":null,"extSubSystem":null}

Warning: simplexml_load_string(): Failed to load external entity because the resolver function returned null in Command line code on line 11
DIR/payload.txt {"directory":null,"intSubName":null,"extSubURI":null,"extSubSystem":null}

Warning: XMLReader::read(): Failed to load external entity because the resolver function returned null in Command line code on line 12
DIR/sub/p.txt {"directory":null,"intSubName":null,"extSubURI":null,"extSubSystem":null}

Warning: XMLReader::read(): Failed to load external entity because the resolver function returned null in Command line code on line 12

Warning: DOMDocument::loadXML(): I/O warning : failed to load external entity "DIR/payload.txt" in Command line code on line 16

Warning: DOMDocument::loadXML(): I/O warning : failed to load external entity "DIR/sub/p.txt" in Command line code on line 16

Warning: simplexml_load_string(): I/O warning : failed to load external entity "DIR/payload.txt" in Command line code on line 17

Warning: simplexml_load_string(): I/O warning : failed to load external entity "sub/p.txt" in Command line code on line 17

Warning: XMLReader::read(): I/O warning : failed to load external entity "DIR/payload.txt" in Command line code on line 18

Warning: XMLReader::read(): I/O warning : failed to load external entity "DIR/sub/p.txt" in Command line code on line 18
1 1549 0 0 [] failed to load external entity "DIR/payload.txt"
1 1549 0 0 [] failed to load external entity "DIR/sub/p.txt"
"#
    );
}
