// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! DTD validity errors as libxml2 2.9.14 reports them: each with its
//! `XML_DTD_*` code, at the parser's position while a document is parsed
//! with LIBXML_DTDVALID (by the line of the referring element, column 0,
//! for the IDREF check at the end of the document), by node line in
//! DOMDocument::validate(), and in the streaming form for an XMLReader.
//! Declaration checks and content-model trees are covered too.
//! Expected output: php8.5 -n.

fn php(code: &str) -> String {
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_php"))
        .args(["-n", "-d", "memory_limit=1G", "-r", code])
        .output()
        .expect("spawn php");
    let mut s = String::from_utf8_lossy(&out.stdout).into_owned();
    s.push_str(&String::from_utf8_lossy(&out.stderr));
    s
}

#[test]
fn validity_errors_carry_the_codes_and_positions_c_gives() {
    let out = php(r##"libxml_use_internal_errors(true);
$dtd = '<!ELEMENT root (c*)><!ELEMENT c EMPTY><!ATTLIST root a (x|y) "x" f CDATA #FIXED "F" id ID #IMPLIED><!ATTLIST c id ID #IMPLIED r IDREF #IMPLIED req CDATA #REQUIRED><!ENTITY e "y">';
$d1 = '<!ELEMENT root (c*)><!ELEMENT c EMPTY><!NOTATION gif SYSTEM "gif"><!ENTITY pic SYSTEM "p.gif" NDATA gif><!ENTITY txt "t">';
$docs = [
  "<!DOCTYPE root [$dtd]><root b='1'/>",
  "<!DOCTYPE root [$dtd]><root a='z'/>",
  "<!DOCTYPE root [$dtd]><root a='&e;'/>",
  "<!DOCTYPE root [$dtd]><root f='G'/>",
  "<!DOCTYPE root [$dtd]><root><c id='i1' req='1'/><c id='i1' req='1'/></root>",
  "<!DOCTYPE root [$dtd]><root><c r='nope' req='1'/></root>",
  "<!DOCTYPE root [$dtd]><root><c/></root>",
  "<!DOCTYPE other [$dtd]><root/>",
  "<!DOCTYPE root [$dtd]><root xmlns:p='urn:p'/>",
  "<!DOCTYPE root [$dtd<!ATTLIST root g NOTATION (n1) #IMPLIED>]><root/>",
  "<!DOCTYPE root [$d1<!ATTLIST c e ENTITY #IMPLIED>]><root><c e='pic'/><c e='txt'/><c e='nope'/></root>",
  "<!DOCTYPE root [$d1<!ATTLIST c e ENTITIES #IMPLIED>]><root><c e='pic txt  nope'/></root>",
  "<!DOCTYPE root [$d1<!ATTLIST c n NOTATION (gif|png) #IMPLIED>]><root><c n='gif'/><c n='png'/><c n='jpg'/></root>",
  "<!DOCTYPE root [$d1<!ATTLIST c n NOTATION (gif) 'gif' i ID #IMPLIED r IDREFS #IMPLIED>]><root><c i='a' r='a b  c'/></root>",
  "<!DOCTYPE root [<!ATTLIST root n NOTATION (q) #IMPLIED>]><root/>",
  "<!DOCTYPE root [<!ELEMENT root EMPTY><!ENTITY u SYSTEM 'u' NDATA nonot>]><root/>",
  "<?xml version='1.0' standalone='yes'?><!DOCTYPE root [<!ELEMENT root EMPTY><!ATTLIST root e ENTITY #IMPLIED>]><root e='zz'/>",
  "<!DOCTYPE root [<!ELEMENT root EMPTY><!ATTLIST root xmlns:p CDATA #FIXED 'urn:a' xmlns (a|b) 'a'>]><root xmlns:p='urn:b' xmlns='c'/>",
];
$errs = function () {
  foreach (libxml_get_errors() as $e) echo '  ', $e->level, ' ', $e->code, ' ', $e->line, ' ', $e->column, ' ', $e->message;
  libxml_clear_errors();
};
foreach ($docs as $x) {
  $d = new DOMDocument; $d->loadXML($x, LIBXML_DTDVALID);
  echo strstr($d->saveXML(), "\n", true), "\n"; $errs();
  $d = new DOMDocument; $d->loadXML($x); libxml_clear_errors();
  echo "validate=", var_export($d->validate(), true), "\n"; $errs();
  $r = XMLReader::XML($x, null, LIBXML_DTDVALID); while ($r->read());
  echo "reader valid=", var_export($r->isValid(), true), "\n"; $errs();
}
"##);
    assert_eq!(
        out,
        r##"<?xml version="1.0"?>
  2 533 1 208 No declaration for attribute b of element root
validate=false
  2 533 1 0 No declaration for attribute b of element root
reader valid=false
  2 533 1 208 No declaration for attribute b of element root
<?xml version="1.0"?>
  2 502 1 208 Value "z" for attribute a of root is not among the enumerated set
validate=false
  2 502 1 0 Value "z" for attribute a of root is not among the enumerated set
reader valid=false
  2 502 1 208 Value "z" for attribute a of root is not among the enumerated set
<?xml version="1.0"?>
validate=false
  2 502 1 0 Syntax of value for attribute a of root is not valid
  2 502 1 0 Value "&e;" for attribute a of root is not among the enumerated set
reader valid=true
<?xml version="1.0"?>
  2 500 1 208 Value for attribute f of root is different from default "F"
  2 502 1 208 Value for attribute f of root must be "F"
validate=false
  2 500 1 0 Value for attribute f of root is different from default "F"
  2 502 1 0 Value for attribute f of root must be "F"
reader valid=false
  2 500 1 208 Value for attribute f of root is different from default "F"
  2 502 1 208 Value for attribute f of root must be "F"
<?xml version="1.0"?>
  2 513 1 241 ID i1 already defined
validate=false
  2 513 1 0 ID i1 already defined
reader valid=false
  2 513 1 241 ID i1 already defined
<?xml version="1.0"?>
  2 536 1 0 IDREF attribute r references an unknown ID "nope"
validate=false
  2 536 1 0 IDREF attribute r references an unknown ID "nope"
reader valid=false
  2 536 0 0 attribute r line 1 references an unknown ID "nope"
<?xml version="1.0"?>
  2 518 1 207 Element c does not carry attribute req
validate=false
  2 518 1 0 Element c does not carry attribute req
reader valid=false
  2 518 1 207 Element c does not carry attribute req
<?xml version="1.0"?>
  2 531 1 203 root and DTD name do not match 'root' and 'other'
validate=false
  2 531 1 0 root and DTD name do not match 'root' and 'other'
reader valid=false
  2 531 1 203 root and DTD name do not match 'root' and 'other'
<?xml version="1.0"?>
  2 533 1 218 No declaration for attribute xmlns:p of element root
validate=false
  2 533 1 0 No declaration for attribute xmlns:p of element root
reader valid=false
  2 533 1 218 No declaration for attribute xmlns:p of element root
<?xml version="1.0"?>
  2 537 1 242 NOTATION attribute g reference an unknown notation "n1"
validate=false
  2 537 -1 0 NOTATION attribute g reference an unknown notation "n1"
reader valid=false
  2 537 1 242 NOTATION attribute g reference an unknown notation "n1"
<?xml version="1.0"?>
  2 511 1 198 ENTITY attribute e reference an entity "txt" of wrong type
  2 535 1 211 ENTITY attribute e reference an unknown entity "nope"
validate=false
  2 511 -1 0 ENTITY attribute e reference an entity "txt" of wrong type
  2 535 -1 0 ENTITY attribute e reference an unknown entity "nope"
reader valid=false
  2 511 1 198 ENTITY attribute e reference an entity "txt" of wrong type
  2 535 1 211 ENTITY attribute e reference an unknown entity "nope"
<?xml version="1.0"?>
  2 511 1 198 ENTITIES attribute e reference an entity "txt" of wrong type
  2 535 1 198 ENTITIES attribute e reference an unknown entity "nope"
validate=false
  2 511 -1 0 ENTITIES attribute e reference an entity "txt" of wrong type
  2 535 -1 0 ENTITIES attribute e reference an unknown entity "nope"
reader valid=false
  2 511 1 198 ENTITIES attribute e reference an entity "txt" of wrong type
  2 535 1 198 ENTITIES attribute e reference an unknown entity "nope"
<?xml version="1.0"?>
  2 537 1 187 NOTATION attribute n reference an unknown notation "png"
  2 510 1 187 NOTATION attribute n declared for EMPTY element c
  2 537 1 210 Value "png" for attribute n of c is not a declared Notation
  2 537 1 210 NOTATION attribute n reference an unknown notation "png"
  2 537 1 222 Value "jpg" for attribute n of c is not a declared Notation
  2 527 1 222 Value "jpg" for attribute n of c is not among the enumerated notations
  2 537 1 222 NOTATION attribute n reference an unknown notation "jpg"
validate=false
  2 537 -1 0 NOTATION attribute n reference an unknown notation "png"
  2 510 0 0 NOTATION attribute n declared for EMPTY element c
  2 537 1 0 Value "png" for attribute n of c is not a declared Notation
  2 537 -1 0 NOTATION attribute n reference an unknown notation "png"
  2 537 1 0 Value "jpg" for attribute n of c is not a declared Notation
  2 527 1 0 Value "jpg" for attribute n of c is not among the enumerated notations
  2 537 -1 0 NOTATION attribute n reference an unknown notation "jpg"
reader valid=false
  2 537 1 187 NOTATION attribute n reference an unknown notation "png"
  2 510 1 187 NOTATION attribute n declared for EMPTY element c
  2 537 1 210 Value "png" for attribute n of c is not a declared Notation
  2 537 1 210 NOTATION attribute n reference an unknown notation "png"
  2 537 1 222 Value "jpg" for attribute n of c is not a declared Notation
  2 527 1 222 Value "jpg" for attribute n of c is not among the enumerated notations
  2 537 1 222 NOTATION attribute n reference an unknown notation "jpg"
<?xml version="1.0"?>
  2 510 1 212 NOTATION attribute n declared for EMPTY element c
  2 536 1 0 IDREFS attribute r references an unknown ID "b"
  2 536 1 0 IDREFS attribute r references an unknown ID "c"
validate=false
  2 510 0 0 NOTATION attribute n declared for EMPTY element c
  2 536 1 0 IDREFS attribute r references an unknown ID "b"
  2 536 1 0 IDREFS attribute r references an unknown ID "c"
reader valid=false
  2 510 1 212 NOTATION attribute n declared for EMPTY element c
  2 536 0 0 attribute r line 1 references an unknown ID "b"
  2 536 0 0 attribute r line 1 references an unknown ID "c"
<?xml version="1.0"?>
  2 537 1 63 NOTATION attribute n reference an unknown notation "q"
  2 534 1 65 No declaration for element root
validate=false
  2 537 -1 0 NOTATION attribute n reference an unknown notation "q"
  2 534 1 0 No declaration for element root
reader valid=false
  2 537 1 63 NOTATION attribute n reference an unknown notation "q"
  2 534 1 65 No declaration for element root
<?xml version="1.0"?>
  2 537 1 79 NOTATION nonot is not declared
validate=false
  2 537 -1 0 NOTATION nonot is not declared
reader valid=false
  2 537 1 79 NOTATION nonot is not declared
<?xml version="1.0" standalone="no"?>
  2 535 1 123 ENTITY attribute e reference an unknown entity "zz"
validate=false
  2 535 -1 0 ENTITY attribute e reference an unknown entity "zz"
reader valid=false
  2 535 1 123 ENTITY attribute e reference an unknown entity "zz"
<?xml version="1.0"?>
  1 100 1 131 xmlns: URI c is not absolute
  2 500 1 131 Value for attribute xmlns:p of root is different from default "urn:a"
  2 508 1 131 Value for attribute xmlns:p of root must be "urn:a"
  2 502 1 131 Value "c" for attribute xmlns of root is not among the enumerated set
  2 508 1 133 Element root namespace name for p does not match the DTD
validate=false
  2 508 1 0 Element root namespace name for p does not match the DTD
  2 500 1 0 Value for attribute xmlns:p of root is different from default "urn:a"
  2 508 1 0 Value for attribute xmlns:p of root must be "urn:a"
  2 502 1 0 Value "c" for attribute xmlns of root is not among the enumerated set
reader valid=false
  1 100 1 131 xmlns: URI c is not absolute
  2 500 1 131 Value for attribute xmlns:p of root is different from default "urn:a"
  2 508 1 131 Value for attribute xmlns:p of root must be "urn:a"
  2 502 1 131 Value "c" for attribute xmlns of root is not among the enumerated set
  2 508 1 133 Element root namespace name for p does not match the DTD
"##
    );
}

/// The declaration checks of xmlSAX2ElementDecl, xmlSAX2AttributeDecl and
/// xmlAddNotationDecl, and content models built as parser.c builds them:
/// right-leaning connector chains, occurrences combined and normalized, as
/// the DTD dump and the "expecting" text of a content error show them.
#[test]
fn declarations_and_content_models_are_checked_as_c_checks_them() {
    let out = php(r##"libxml_use_internal_errors(true);
$errs = function () {
  foreach (libxml_get_errors() as $e) echo '  ', $e->level, ' ', $e->code, ' ', $e->line, ' ', $e->column, ' ', $e->message;
  libxml_clear_errors();
};
$decls = [
  "<!ELEMENT root EMPTY><!ATTLIST root a NMTOKEN '#bad'>",
  "<!ELEMENT root EMPTY><!ATTLIST root i ID 'x'>",
  "<!ELEMENT root EMPTY><!ATTLIST root i ID #IMPLIED j ID #IMPLIED>",
  "<!ELEMENT root EMPTY><!ATTLIST root a (x|y) 'z'>",
  "<!ELEMENT root EMPTY><!ELEMENT root ANY>",
  "<!ELEMENT root (#PCDATA|a|a)*><!ELEMENT a EMPTY>",
  "<!ELEMENT root EMPTY><!NOTATION n SYSTEM 'x'><!NOTATION n SYSTEM 'y'>",
  "<!ELEMENT root EMPTY><!ATTLIST root a CDATA #IMPLIED><!ATTLIST root a CDATA #REQUIRED>",
];
foreach ($decls as $dtd) {
  $x = "<!DOCTYPE root [$dtd]><root/>";
  $d = new DOMDocument; echo var_export($d->loadXML($x, LIBXML_DTDVALID), true), "\n"; $errs();
  $d = new DOMDocument; $d->loadXML($x); $errs();
  echo "validate=", var_export($d->validate(), true), "\n"; $errs();
}
foreach (["(a,b,c)", "(a|b|c)", "(a,(b|c),d)", "((a,b),c)", "(a,b?,c*)", "(a|(b,c)|d)+",
  "(#PCDATA|a|b)*", "((a|b),(c|d))", "(a|b*)+", "(a*|b|c)+", "(a|b|c?)+", "(a?)+", "(a+)?",
  "(a|b?|c*)*", "((a,b))*", "(a)", "((a|b)+)?", "(a,(b|c?)*)", "(a|(b|c)*|d)", "((a|b?)+,c)",
  "(#PCDATA)*", "(a,b,c,d)?", "((a,b)|c)", "(a,(b,c))"] as $m) {
  $x = "<!DOCTYPE root [<!ELEMENT root $m><!ELEMENT a EMPTY><!ELEMENT b EMPTY><!ELEMENT c EMPTY><!ELEMENT d EMPTY>]><root><d/></root>";
  $d = new DOMDocument; $d->loadXML($x, LIBXML_DTDVALID);
  echo explode("\n", $d->saveXML())[2], "\n"; $errs();
}
"##);
    assert_eq!(
        out,
        r##"true
  2 500 1 69 Attribute root of a: invalid default value
  2 500 1 69 Attribute root of a: invalid default value
validate=true
true
  2 512 1 61 ID attribute i of root is not valid must be #IMPLIED or #REQUIRED
validate=true
true
  2 520 1 80 Element root has too may ID attributes defined : j
  2 514 1 80 Element root has 2 ID attribute defined in the internal subset : j
  2 520 1 80 Element root has too may ID attributes defined : j
validate=true
true
  2 502 1 64 Default value "z" for attribute a of root is not among the enumerated set
validate=true
true
  2 509 1 57 Redefinition of element root
  2 509 1 57 Redefinition of element root
validate=true
true
  2 503 1 47 Definition of root has duplicate references of a
validate=true
true
  2 526 0 0 xmlAddNotationDecl: n already defined
  2 526 0 0 xmlAddNotationDecl: n already defined
validate=true
true
  1 501 1 102 Attribute a of element root: already defined
  1 501 1 102 Attribute a of element root: already defined
validate=true
<!ELEMENT root (a , b , c)>
  2 504 1 131 Element root content does not follow the DTD, expecting (a , b , c), got (d)
<!ELEMENT root (a | b | c)>
  2 504 1 131 Element root content does not follow the DTD, expecting (a | b | c), got (d)
<!ELEMENT root (a , (b | c) , d)>
  2 504 1 135 Element root content does not follow the DTD, expecting (a , (b | c) , d), got (d)
<!ELEMENT root (a , b , c)>
  2 504 1 133 Element root content does not follow the DTD, expecting ((a , b) , c), got (d)
<!ELEMENT root (a , b? , c*)>
  2 504 1 133 Element root content does not follow the DTD, expecting (a , b? , c*), got (d)
<!ELEMENT root (a | (b , c) | d)+>
<!ELEMENT root (#PCDATA | a | b)*>
  2 515 1 138 Element d is not declared in root list of possible children
<!ELEMENT root ((a | b) , (c | d))>
  2 504 1 137 Element root content does not follow the DTD, expecting ((a | b) , (c | d)), got (d)
<!ELEMENT root (a | b)*>
  2 504 1 131 Element root content does not follow the DTD, expecting (a | b)*, got (d)
<!ELEMENT root (a* | b | c)+>
  2 504 1 133 Element root content does not follow the DTD, expecting (a* | b | c)+, got (d)
<!ELEMENT root (a | b | c)*>
  2 504 1 133 Element root content does not follow the DTD, expecting (a | b | c)*, got (d)
<!ELEMENT root (a)*>
  2 504 1 129 Element root content does not follow the DTD, expecting (a)*, got (d)
<!ELEMENT root (a)*>
  2 504 1 129 Element root content does not follow the DTD, expecting (a)*, got (d)
<!ELEMENT root (a | b | c)*>
  2 504 1 134 Element root content does not follow the DTD, expecting (a | b | c)*, got (d)
<!ELEMENT root (a , b)*>
  2 504 1 132 Element root content does not follow the DTD, expecting (a , b)*, got (d)
<!ELEMENT root (a)>
  2 504 1 127 Element root content does not follow the DTD, expecting (a), got (d)
<!ELEMENT root (a | b)*>
  2 504 1 133 Element root content does not follow the DTD, expecting (a | b)*, got (d)
<!ELEMENT root (a , (b | c)*)>
  2 504 1 135 Element root content does not follow the DTD, expecting (a , (b | c)*), got (d)
<!ELEMENT root (a | (b | c)* | d)>
<!ELEMENT root ((a | b)* , c)>
  2 504 1 135 Element root content does not follow the DTD, expecting ((a | b)* , c), got (d)
<!ELEMENT root (#PCDATA)*>
  2 529 1 134 Element root was declared #PCDATA but contains non text nodes
<!ELEMENT root (a , b , c , d)?>
  2 504 1 134 Element root content does not follow the DTD, expecting (a , b , c , d)?, got (d)
<!ELEMENT root ((a , b) | c)>
  2 504 1 133 Element root content does not follow the DTD, expecting ((a , b) | c), got (d)
<!ELEMENT root (a , b , c)>
  2 504 1 133 Element root content does not follow the DTD, expecting (a , b , c), got (d)
"##
    );
}

/// XMLReader validates the stream as the cursor moves (xmlTextReaderValidatePush,
/// ValidateCData, ValidatePop and ValidateEntity): each error is raised by the
/// read that reaches or leaves the node, entity replacements are walked, a
/// next() over a subtree validates it, and a content model that already
/// failed reports no "Expecting more child".
#[test]
fn the_reader_validates_the_stream_as_c_does() {
    let out = php(r##"libxml_use_internal_errors(true);
$errs = function ($tag = '') {
  foreach (libxml_get_errors() as $e) echo "  $tag", $e->level, ' ', $e->code, ' ', $e->line, ' ', $e->column, ' ', $e->message;
  libxml_clear_errors();
};
$dtd = "<!ELEMENT root (a,b)><!ELEMENT a (#PCDATA)><!ELEMENT b EMPTY><!ELEMENT p:c EMPTY><!ENTITY e '<b/>'><!ENTITY t 'txt'><!ENTITY n '&e;'>";
$docs = [
  "<root><b/><a/>text</root>",
  "<root><a>x</a></root>",
  "<root>&n;<a/></root>",
  "<root><a/>&e;&e;</root>",
  "<root>\n  <a>1</a>\n  <b/>\n  <c/>\n</root>\n",
  "<root><a><b/></a><b></b></root>",
];
foreach ($docs as $body) {
  $x = "<!DOCTYPE root [$dtd]>$body";
  echo json_encode($body), "\n";
  $r = XMLReader::XML($x, null, LIBXML_DTDVALID); $i = 0;
  while ($r->read()) { $errs("r$i " . $r->nodeType . " "); $i++; }
  $errs("end "); echo "valid=", var_export($r->isValid(), true), "\n";
  $r = XMLReader::XML($x, null, LIBXML_DTDVALID); $r->read(); $errs("n0 "); $r->next(); $errs("n1 "); $r->next(); $errs("n2 ");
  echo "valid=", var_export($r->isValid(), true), "\n";
  $r = XMLReader::XML($x, null, LIBXML_DTDVALID|LIBXML_NOENT); while ($r->read()); $errs("noent ");
}
"##);
    assert_eq!(
        out,
        r##""<root><b\/><a\/>text<\/root>"
  r0 10 2 504 1 177 Element root content does not follow the DTD, expecting (a , b), got (b a CDATA)
  r2 1 2 504 1 177 Element root content does not follow the DTD, Misplaced b
  r3 1 2 504 1 177 Element root content does not follow the DTD, Misplaced a
  r4 3 2 504 1 177 Element root content does not follow the DTD, Text not allowed
valid=false
  n0 2 504 1 177 Element root content does not follow the DTD, expecting (a , b), got (b a CDATA)
  n2 2 504 1 177 Element root content does not follow the DTD, Misplaced b
  n2 2 504 1 177 Element root content does not follow the DTD, Misplaced a
  n2 2 504 1 177 Element root content does not follow the DTD, Text not allowed
valid=false
  noent 2 504 1 177 Element root content does not follow the DTD, expecting (a , b), got (b a CDATA)
  noent 2 504 1 177 Element root content does not follow the DTD, Misplaced b
  noent 2 504 1 177 Element root content does not follow the DTD, Misplaced a
  noent 2 504 1 177 Element root content does not follow the DTD, Text not allowed
"<root><a>x<\/a><\/root>"
  r0 10 2 504 1 173 Element root content does not follow the DTD, expecting (a , b), got (a)
  end 2 504 1 173 Element root content does not follow the DTD, Expecting more child
valid=false
  n0 2 504 1 173 Element root content does not follow the DTD, expecting (a , b), got (a)
  n2 2 504 1 173 Element root content does not follow the DTD, Expecting more child
valid=false
  noent 2 504 1 173 Element root content does not follow the DTD, expecting (a , b), got (a)
  noent 2 504 1 173 Element root content does not follow the DTD, Expecting more child
"<root>&n;<a\/><\/root>"
  r0 10 2 504 1 172 Element root content does not follow the DTD, expecting (a , b), got (CDATA a)
  r2 5 2 504 1 172 Element root content does not follow the DTD, Misplaced b
  r3 1 2 504 1 172 Element root content does not follow the DTD, Misplaced a
valid=false
  n0 2 504 1 172 Element root content does not follow the DTD, expecting (a , b), got (CDATA a)
  n2 2 504 1 172 Element root content does not follow the DTD, Misplaced b
  n2 2 504 1 172 Element root content does not follow the DTD, Misplaced a
valid=false
  noent 2 504 1 172 Element root content does not follow the DTD, expecting (a , b), got (b a)
  noent 2 504 1 172 Element root content does not follow the DTD, Misplaced b
  noent 2 504 1 172 Element root content does not follow the DTD, Misplaced a
"<root><a\/>&e;&e;<\/root>"
  r0 10 2 504 1 175 Element root content does not follow the DTD, expecting (a , b), got (a CDATA CDATA)
  r4 5 2 504 1 175 Element root content does not follow the DTD, Misplaced b
valid=false
  n0 2 504 1 175 Element root content does not follow the DTD, expecting (a , b), got (a CDATA CDATA)
  n2 2 504 1 175 Element root content does not follow the DTD, Misplaced b
valid=false
  noent 2 504 1 175 Element root content does not follow the DTD, expecting (a , b), got (a b b)
  noent 2 504 1 175 Element root content does not follow the DTD, Misplaced b
"<root>\n  <a>1<\/a>\n  <b\/>\n  <c\/>\n<\/root>\n"
  r0 10 2 534 4 7 No declaration for element c
  r0 10 2 504 5 8 Element root content does not follow the DTD, expecting (a , b), got (a b c )
  r9 1 2 504 6 1 Element root content does not follow the DTD, Misplaced c
  r9 1 2 534 6 1 No declaration for element c
valid=false
  n0 2 534 4 7 No declaration for element c
  n0 2 504 5 8 Element root content does not follow the DTD, expecting (a , b), got (a b c )
  n2 2 504 6 1 Element root content does not follow the DTD, Misplaced c
  n2 2 534 6 1 No declaration for element c
valid=false
  noent 2 534 4 7 No declaration for element c
  noent 2 504 5 8 Element root content does not follow the DTD, expecting (a , b), got (a b c )
  noent 2 504 6 1 Element root content does not follow the DTD, Misplaced c
  noent 2 534 6 1 No declaration for element c
"<root><a><b\/><\/a><b><\/b><\/root>"
  r0 10 2 529 1 169 Element a was declared #PCDATA but contains non text nodes
  r3 1 2 529 1 183 Element a was declared #PCDATA but contains non text nodes
valid=false
  n0 2 529 1 169 Element a was declared #PCDATA but contains non text nodes
  n2 2 529 1 183 Element a was declared #PCDATA but contains non text nodes
valid=false
  noent 2 529 1 169 Element a was declared #PCDATA but contains non text nodes
  noent 2 529 1 183 Element a was declared #PCDATA but contains non text nodes
"##
    );
}
