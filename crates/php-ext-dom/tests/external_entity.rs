// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! External entities as libxml2 2.9.14 handles them. A general entity loads
//! in a parser context of its own (xmlCreateEntityParserCtxtInternal): the
//! entity loader gets `ent->URI` and an all-NULL `$context`, a failed load is
//! an "I/O warning" with no position, and each warning comes before the next
//! callback's output. A system identifier is checked as a URI when declared.
//! Expected output: php8.5 -n.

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

/// A system identifier that is not a URI ("Invalid URI", the entity has no
/// URI and "failed to parse"), one with a fragment ("Fragment not allowed",
/// fatal, so nothing more is declared), the same for parameter entities
/// (not declared: "PEReference: %p; not found"), a public identifier with no
/// usable URI ("failed to load external entity" naming the public ID), and
/// a reader stopping after the DOCTYPE once a fatal error disabled SAX, as
/// libxml2 2.9.14's xmlParseEntityDecl and push loop have them.
#[test]
fn entity_system_ids_that_are_not_uris_are_diagnosed_as_c_does() {
    let dir = std::env::temp_dir().join(format!("php-ext-dom-uri-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("payload.txt"), "SECRET").unwrap();
    let out = php(
        r##"chdir(getenv('XXE_DIR'));
$cases = [
  'space-noent' => ["<!ENTITY a SYSTEM \"pay load.txt\"><!ENTITY b SYSTEM \"payload.txt\">", "&a;&b;", true],
  'space-plain' => ["<!ENTITY a SYSTEM \"pay load.txt\">", "&a;", false],
  'fragment' => ["<!ENTITY a SYSTEM \"payload.txt#x\">", "&a;", true],
  'pe-space' => ["<!ENTITY % p SYSTEM \"pay load.txt\">%p;", "x", true],
  'pe-fragment' => ["<!ENTITY % p SYSTEM \"payload.txt#f\">", "x", true],
  'public-space' => ["<!ENTITY a PUBLIC \"-//X//EN\" \"pay load.txt\">", "&a;", true],
  'valid' => ["<!ENTITY a SYSTEM \"payload.txt\">", "&a;", true],
];
foreach ($cases as $name => [$decl, $body, $noent]) {
  echo "== $name\n";
  $xml = "<?xml version=\"1.0\"?>\n<!DOCTYPE t [$decl]>\n<t>$body</t>";
  $d = new DOMDocument; $d->substituteEntities = $noent; $d->resolveExternals = true;
  var_dump($d->loadXML($xml));
  echo $d->saveXML();
  $x = simplexml_load_string($xml, null, $noent ? LIBXML_NOENT | LIBXML_DTDLOAD : LIBXML_DTDLOAD);
  echo $x ? $x->asXML() : "false\n";
  $r = XMLReader::XML($xml, null, $noent ? LIBXML_NOENT : 0); while ($r->read());
  libxml_use_internal_errors(true);
  $d = new DOMDocument; $d->substituteEntities = $noent; $d->resolveExternals = true; $d->loadXML($xml);
  foreach (libxml_get_errors() as $e) echo $e->level, ' ', $e->code, ' ', $e->line, ' ', $e->column, ' ', $e->message;
  libxml_clear_errors(); libxml_use_internal_errors(false);
}"##,
        &dir,
    );
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        out,
        r##"== space-noent

Warning: DOMDocument::loadXML(): Invalid URI: pay load.txt in Entity, line: 2 in Command line code on line 15

Warning: DOMDocument::loadXML(): Entity 'a' failed to parse in Entity, line: 3 in Command line code on line 15
bool(false)
<?xml version="1.0"?>

Warning: simplexml_load_string(): Entity: line 2: parser error : Invalid URI: pay load.txt in Command line code on line 17

Warning: simplexml_load_string(): <!DOCTYPE t [<!ENTITY a SYSTEM "pay load.txt"><!ENTITY b SYSTEM "payload.txt">]> in Command line code on line 17

Warning: simplexml_load_string():                                              ^ in Command line code on line 17

Warning: simplexml_load_string(): Entity: line 3: parser error : Entity 'a' failed to parse in Command line code on line 17

Warning: simplexml_load_string(): <t>&a;&b;</t> in Command line code on line 17

Warning: simplexml_load_string():       ^ in Command line code on line 17
false

Warning: XMLReader::read(): DIR/:2: parser error : Invalid URI: pay load.txt in Command line code on line 19

Warning: XMLReader::read(): <!DOCTYPE t [<!ENTITY a SYSTEM "pay load.txt"><!ENTITY b SYSTEM "payload.txt">]> in Command line code on line 19

Warning: XMLReader::read():                                              ^ in Command line code on line 19

Warning: XMLReader::read(): DIR/:3: parser error : Entity 'a' failed to parse in Command line code on line 19

Warning: XMLReader::read(): <t>&a;&b;</t> in Command line code on line 19

Warning: XMLReader::read():       ^ in Command line code on line 19
2 91 2 46 Invalid URI: pay load.txt
3 26 3 7 Entity 'a' failed to parse
== space-plain

Warning: DOMDocument::loadXML(): Invalid URI: pay load.txt in Entity, line: 2 in Command line code on line 15
bool(true)
<?xml version="1.0"?>
<!DOCTYPE t [
<!ENTITY a SYSTEM "pay load.txt">
]>
<t>&a;</t>

Warning: simplexml_load_string(): Entity: line 2: parser error : Invalid URI: pay load.txt in Command line code on line 17

Warning: simplexml_load_string(): <!DOCTYPE t [<!ENTITY a SYSTEM "pay load.txt">]> in Command line code on line 17

Warning: simplexml_load_string():                                              ^ in Command line code on line 17
<?xml version="1.0"?>
<!DOCTYPE t [
<!ENTITY a SYSTEM "pay load.txt">
]>
<t>&a;</t>

Warning: XMLReader::read(): DIR/:2: parser error : Invalid URI: pay load.txt in Command line code on line 19

Warning: XMLReader::read(): <!DOCTYPE t [<!ENTITY a SYSTEM "pay load.txt">]> in Command line code on line 19

Warning: XMLReader::read():                                              ^ in Command line code on line 19
2 91 2 46 Invalid URI: pay load.txt
== fragment

Warning: DOMDocument::loadXML(): Fragment not allowed in Entity, line: 2 in Command line code on line 15

Warning: DOMDocument::loadXML(): Entity 'a' not defined in Entity, line: 3 in Command line code on line 15
bool(false)
<?xml version="1.0"?>

Warning: simplexml_load_string(): Entity: line 2: parser error : Fragment not allowed in Command line code on line 17

Warning: simplexml_load_string(): <!DOCTYPE t [<!ENTITY a SYSTEM "payload.txt#x">]> in Command line code on line 17

Warning: simplexml_load_string():                                               ^ in Command line code on line 17

Warning: simplexml_load_string(): Entity: line 3: parser error : Entity 'a' not defined in Command line code on line 17

Warning: simplexml_load_string(): <t>&a;</t> in Command line code on line 17

Warning: simplexml_load_string():       ^ in Command line code on line 17
false

Warning: XMLReader::read(): DIR/:2: parser error : Fragment not allowed in Command line code on line 19

Warning: XMLReader::read(): <!DOCTYPE t [<!ENTITY a SYSTEM "payload.txt#x">]> in Command line code on line 19

Warning: XMLReader::read():                                               ^ in Command line code on line 19
3 92 2 47 Fragment not allowed
3 26 3 7 Entity 'a' not defined
== pe-space

Warning: DOMDocument::loadXML(): Invalid URI: pay load.txt in Entity, line: 2 in Command line code on line 15

Warning: DOMDocument::loadXML(): PEReference: %p; not found in Entity, line: 2 in Command line code on line 15
bool(false)
<?xml version="1.0"?>

Warning: simplexml_load_string(): Entity: line 2: parser error : Invalid URI: pay load.txt in Command line code on line 17

Warning: simplexml_load_string(): <!DOCTYPE t [<!ENTITY % p SYSTEM "pay load.txt">%p;]> in Command line code on line 17

Warning: simplexml_load_string():                                                ^ in Command line code on line 17

Warning: simplexml_load_string(): Entity: line 2: parser error : PEReference: %p; not found in Command line code on line 17

Warning: simplexml_load_string(): <!DOCTYPE t [<!ENTITY % p SYSTEM "pay load.txt">%p;]> in Command line code on line 17

Warning: simplexml_load_string():                                                    ^ in Command line code on line 17
false

Warning: XMLReader::read(): DIR/:2: parser error : Invalid URI: pay load.txt in Command line code on line 19

Warning: XMLReader::read(): <!DOCTYPE t [<!ENTITY % p SYSTEM "pay load.txt">%p;]> in Command line code on line 19

Warning: XMLReader::read():                                                ^ in Command line code on line 19

Warning: XMLReader::read(): DIR/:2: parser error : PEReference: %p; not found in Command line code on line 19

Warning: XMLReader::read(): <!DOCTYPE t [<!ENTITY % p SYSTEM "pay load.txt">%p;]> in Command line code on line 19

Warning: XMLReader::read():                                                    ^ in Command line code on line 19
2 91 2 48 Invalid URI: pay load.txt
3 26 2 52 PEReference: %p; not found
== pe-fragment

Warning: DOMDocument::loadXML(): Fragment not allowed in Entity, line: 2 in Command line code on line 15
bool(false)
<?xml version="1.0"?>

Warning: simplexml_load_string(): Entity: line 2: parser error : Fragment not allowed in Command line code on line 17

Warning: simplexml_load_string(): <!DOCTYPE t [<!ENTITY % p SYSTEM "payload.txt#f">]> in Command line code on line 17

Warning: simplexml_load_string():                                                 ^ in Command line code on line 17
false

Warning: XMLReader::read(): DIR/:2: parser error : Fragment not allowed in Command line code on line 19

Warning: XMLReader::read(): <!DOCTYPE t [<!ENTITY % p SYSTEM "payload.txt#f">]> in Command line code on line 19

Warning: XMLReader::read():                                                 ^ in Command line code on line 19
3 92 2 49 Fragment not allowed
== public-space

Warning: DOMDocument::loadXML(): Invalid URI: pay load.txt in Entity, line: 2 in Command line code on line 15

Warning: DOMDocument::loadXML(): I/O warning : failed to load external entity "-//X//EN" in Command line code on line 15
bool(true)
<?xml version="1.0"?>
<!DOCTYPE t [
<!ENTITY a PUBLIC "-//X//EN" "pay load.txt">
]>
<t/>

Warning: simplexml_load_string(): Entity: line 2: parser error : Invalid URI: pay load.txt in Command line code on line 17

Warning: simplexml_load_string(): <!DOCTYPE t [<!ENTITY a PUBLIC "-//X//EN" "pay load.txt">]> in Command line code on line 17

Warning: simplexml_load_string():                                                         ^ in Command line code on line 17

Warning: simplexml_load_string(): I/O warning : failed to load external entity "-//X//EN" in Command line code on line 17
false

Warning: XMLReader::read(): DIR/:2: parser error : Invalid URI: pay load.txt in Command line code on line 19

Warning: XMLReader::read(): <!DOCTYPE t [<!ENTITY a PUBLIC "-//X//EN" "pay load.txt">]> in Command line code on line 19

Warning: XMLReader::read():                                                         ^ in Command line code on line 19

Warning: XMLReader::read(): I/O warning : failed to load external entity "-//X//EN" in Command line code on line 19
2 91 2 57 Invalid URI: pay load.txt
1 1549 0 0 failed to load external entity "-//X//EN"
== valid
bool(true)
<?xml version="1.0"?>
<!DOCTYPE t [
<!ENTITY a SYSTEM "payload.txt">
]>
<t>SECRET</t>
<?xml version="1.0"?>
<!DOCTYPE t [
<!ENTITY a SYSTEM "payload.txt">
]>
<t>SECRET</t>
"##
    );
}

/// An undeclared general entity in a document with a DTD is an error
/// (code 27), keeps an entity-reference node in content (substituting or
/// not) and adds nothing to an attribute value; without a DTD it is fatal
/// and, when recovering, leaves no reference behind. An external parameter
/// entity that fails to load is no PE reference. A failed external subset or
/// PE load reports the parser's position, and a validating parse whose
/// subset did not load finds "no DTD". As libxml2 2.9.14's
/// xmlParseEntityRef, xmlParsePEReference and xmlSAX2ExternalSubset.
#[test]
fn undeclared_entities_and_failed_dtd_loads_are_reported_as_c_does() {
    let dir = std::env::temp_dir().join(format!("php-ext-dom-undecl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = php(
        r##"chdir(getenv('XXE_DIR'));
$errors = function () {
    foreach (libxml_get_errors() as $e) echo $e->level, ' ', $e->code, ' ', $e->line, ' ', $e->column, ' [', $e->file, '] ', $e->message;
    libxml_clear_errors();
};
libxml_use_internal_errors(true);
$docs = [
    '<!DOCTYPE root SYSTEM "nope.dtd"><root a="x&nope;y">a&nope;b</root>',
    '<!DOCTYPE root [<!ENTITY % p "<!ENTITY q \'1\'>"> %p;]><root a="x&nope;y">a&nope;b</root>',
    '<root a="x&nope;y">a&nope;b</root>',
    '<!DOCTYPE root [<!ENTITY % p SYSTEM "x-not-there"> %p;]><root>a&nope;b</root>',
];
foreach ($docs as $x) {
    foreach ([0, LIBXML_NOENT, LIBXML_DTDLOAD] as $o) {
        foreach ([false, true] as $recover) {
            $d = new DOMDocument; $d->recover = $recover;
            echo var_export($d->loadXML($x, $o), true), ' ', $d->documentElement ? $d->saveXML($d->documentElement) : '', "\n";
            $errors();
        }
    }
}
$d = new DOMDocument; $d->loadXML($docs[0], LIBXML_DTDVALID); $errors();
libxml_use_internal_errors(false);
$x = "<?xml version='1.0'?>\n<!DOCTYPE root SYSTEM \"nope.dtd\">\n<root>a</root>";
$y = "<?xml version='1.0'?>\n<!DOCTYPE root [<!ENTITY % p SYSTEM \"nope.ent\"> %p;]>\n<root>a</root>";
foreach ([$x, $y] as $xml) {
    $d = new DOMDocument; $d->loadXML($xml, LIBXML_DTDLOAD);
    $d = new DOMDocument; $d->loadXML($xml, LIBXML_DTDVALID);
    simplexml_load_string($xml, null, LIBXML_DTDLOAD);
    $r = XMLReader::XML($xml, null, LIBXML_DTDLOAD); while ($r->read());
    libxml_use_internal_errors(true);
    $d = new DOMDocument; $d->loadXML($xml, LIBXML_DTDLOAD);
    $r = XMLReader::XML($xml, null, LIBXML_DTDLOAD); while ($r->read());
    $errors();
    libxml_use_internal_errors(false);
}"##,
        &dir,
    );
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(
        out,
        r##"true <root a="xy">a&nope;b</root>
2 27 1 50 [] Entity 'nope' not defined
2 27 1 60 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
2 27 1 50 [] Entity 'nope' not defined
2 27 1 60 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
2 27 1 50 [] Entity 'nope' not defined
2 27 1 60 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
2 27 1 50 [] Entity 'nope' not defined
2 27 1 60 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
1 1549 1 34 [] failed to load external entity "DIR/nope.dtd"
2 27 1 50 [] Entity 'nope' not defined
2 27 1 60 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
1 1549 1 34 [] failed to load external entity "DIR/nope.dtd"
2 27 1 50 [] Entity 'nope' not defined
2 27 1 60 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
2 27 1 70 [] Entity 'nope' not defined
2 27 1 80 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
2 27 1 70 [] Entity 'nope' not defined
2 27 1 80 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
2 27 1 70 [] Entity 'nope' not defined
2 27 1 80 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
2 27 1 70 [] Entity 'nope' not defined
2 27 1 80 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
2 27 1 70 [] Entity 'nope' not defined
2 27 1 80 [] Entity 'nope' not defined
true <root a="xy">a&nope;b</root>
2 27 1 70 [] Entity 'nope' not defined
2 27 1 80 [] Entity 'nope' not defined
false 
3 26 1 17 [] Entity 'nope' not defined
3 26 1 27 [] Entity 'nope' not defined
true <root a="xy">ab</root>
3 26 1 17 [] Entity 'nope' not defined
3 26 1 27 [] Entity 'nope' not defined
false 
3 26 1 17 [] Entity 'nope' not defined
3 26 1 27 [] Entity 'nope' not defined
true <root a="xy">ab</root>
3 26 1 17 [] Entity 'nope' not defined
3 26 1 27 [] Entity 'nope' not defined
false 
3 26 1 17 [] Entity 'nope' not defined
3 26 1 27 [] Entity 'nope' not defined
true <root a="xy">ab</root>
3 26 1 17 [] Entity 'nope' not defined
3 26 1 27 [] Entity 'nope' not defined
false 
3 26 1 70 [] Entity 'nope' not defined
true <root>ab</root>
3 26 1 70 [] Entity 'nope' not defined
false 
1 1549 1 55 [] failed to load external entity "DIR/x-not-there"
3 26 1 70 [] Entity 'nope' not defined
true <root>ab</root>
1 1549 1 55 [] failed to load external entity "DIR/x-not-there"
3 26 1 70 [] Entity 'nope' not defined
false 
1 1549 1 55 [] failed to load external entity "DIR/x-not-there"
3 26 1 70 [] Entity 'nope' not defined
true <root>ab</root>
1 1549 1 55 [] failed to load external entity "DIR/x-not-there"
3 26 1 70 [] Entity 'nope' not defined
2 1549 1 34 [] failed to load external entity "DIR/nope.dtd"
2 27 1 50 [] Entity 'nope' not defined
2 522 1 52 [] Validation failed: no DTD found !2 27 1 60 [] Entity 'nope' not defined

Notice: DOMDocument::loadXML(): failed to load external entity "DIR/nope.dtd" in Entity, line: 2 in Command line code on line 27

Warning: DOMDocument::loadXML(): failed to load external entity "DIR/nope.dtd" in Entity, line: 2 in Command line code on line 28

Warning: simplexml_load_string(): Validation failed: no DTD found !I/O warning : failed to load external entity "nope.dtd" in Command line code on line 29

Warning: simplexml_load_string(): <!DOCTYPE root SYSTEM "nope.dtd"> in Command line code on line 29

Warning: simplexml_load_string():                                  ^ in Command line code on line 29

Warning: XMLReader::read(): DIR/:2: I/O warning : failed to load external entity "DIR/nope.dtd" in Command line code on line 30

Warning: XMLReader::read(): <!DOCTYPE root SYSTEM "nope.dtd"> in Command line code on line 30

Warning: XMLReader::read():                                  ^ in Command line code on line 30
1 1549 2 34 [] failed to load external entity "DIR/nope.dtd"
1 1549 2 34 [DIR/] failed to load external entity "DIR/nope.dtd"

Notice: DOMDocument::loadXML(): failed to load external entity "DIR/nope.ent" in Entity, line: 2 in Command line code on line 27

Warning: DOMDocument::loadXML(): failed to load external entity "DIR/nope.ent" in Entity, line: 2 in Command line code on line 28

Warning: simplexml_load_string(): Validation failed: no DTD found !I/O warning : failed to load external entity "nope.ent" in Command line code on line 29

Warning: simplexml_load_string(): <!DOCTYPE root [<!ENTITY % p SYSTEM "nope.ent"> %p;]> in Command line code on line 29

Warning: simplexml_load_string():                                                    ^ in Command line code on line 29

Warning: XMLReader::read(): DIR/:2: I/O warning : failed to load external entity "DIR/nope.ent" in Command line code on line 30

Warning: XMLReader::read(): <!DOCTYPE root [<!ENTITY % p SYSTEM "nope.ent"> %p;]> in Command line code on line 30

Warning: XMLReader::read():                                                    ^ in Command line code on line 30
1 1549 2 52 [] failed to load external entity "DIR/nope.ent"
1 1549 2 52 [DIR/] failed to load external entity "DIR/nope.ent"
"##
    );
}
