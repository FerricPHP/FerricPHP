// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! End-to-end tests: PHP scripts run on a VM with the `dom` extension
//! (plus `libxml`, which provides the shared libxml state).

use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

use php_vm::ext::Extension;
use php_vm::{Vm, VmOptions};

/// A `Write` sink shared with the test.
#[derive(Clone, Default)]
struct Sink(Rc<RefCell<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.borrow_mut().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Runs `code` (without `<?php`) and returns its output.
fn run(code: &str) -> String {
    let sink = Sink::default();
    let xml = php_ext_xml::Xml;
    let dom = php_ext_dom::Dom;
    let exts: [&dyn Extension; 2] = [&xml, &dom];
    let mut vm = Vm::with_extensions(&VmOptions::default(), Box::new(sink.clone()), &exts);
    vm.run_script(format!("<?php {code}").as_bytes(), "test.php");
    drop(vm);
    let out = sink.0.borrow().clone();
    String::from_utf8_lossy(&out).into_owned()
}

#[test]
fn load_and_save() {
    assert_eq!(
        run(
            r#"$d = new DOMDocument(); $d->loadXML('<r a="1"><c>x</c></r>'); echo $d->saveXML($d->documentElement);"#
        ),
        r#"<r a="1"><c>x</c></r>"#
    );
}

#[test]
fn node_identity() {
    assert_eq!(
        run(r"$d = new DOMDocument(); $d->loadXML('<r><c/></r>');
              var_dump($d->documentElement === $d->documentElement);
              $c = $d->documentElement->firstChild; @$c->foo = 1;
              echo $d->documentElement->firstChild->foo;"),
        "bool(true)\n1"
    );
}

#[test]
fn live_lists_and_iteration() {
    assert_eq!(
        run(
            r"$d = new DOMDocument(); $d->loadXML('<r><c>1</c><c>2</c></r>');
              $l = $d->getElementsByTagName('c');
              foreach ($l as $k => $n) echo $k, '=', $n->textContent, ' ';
              echo $l->count(), ' ', $l[1]->textContent, ' ', isset($l[5]) ? 'y' : 'n';
              $d->documentElement->appendChild($d->createElement('c', '3'));
              echo ' ', $l->length;"
        ),
        "0=1 1=2 2 2 n 3"
    );
}

#[test]
fn readonly_properties_and_exceptions() {
    assert_eq!(
        run(r#"$d = new DOMDocument();
              try { $d->nodeType = 3; } catch (Error $e) { echo $e->getMessage(), "\n"; }
              try { $d->createElement('1x'); } catch (DOMException $e) { echo $e->getCode(), ' ', $e->getMessage(); }"#),
        "Cannot modify private(set) property DOMNode::$nodeType from global scope\n5 Invalid Character Error"
    );
}

#[test]
fn xpath_with_callbacks() {
    assert_eq!(
        run(
            r#"$d = new DOMDocument(); $d->loadXML('<r><c>a</c><c>b</c></r>');
              $x = new DOMXPath($d);
              $x->registerNamespace('php', 'http://php.net/xpath');
              $x->registerPhpFunctions('strtoupper');
              foreach ($x->query('//c[php:functionString("strtoupper", .) = "B"]') as $n) echo $n->textContent;"#
        ),
        "b"
    );
}

#[test]
fn register_node_class() {
    assert_eq!(
        run(
            r"class MyEl extends DOMElement { function hi() { return 'hi ' . $this->tagName; } }
              $d = new DOMDocument(); $d->registerNodeClass('DOMElement', 'MyEl');
              $d->loadXML('<r/>'); echo get_class($d->documentElement), ' ', $d->documentElement->hi();"
        ),
        "MyEl hi r"
    );
}

#[test]
fn modern_html_document() {
    assert_eq!(
        run(
            r#"$d = Dom\HTMLDocument::createFromString('<p class="a b">x</p>', LIBXML_NOERROR);
              $p = $d->querySelector('p');
              echo $p->classList->length, ' ', $p->classList === $p->classList ? 'same' : 'diff', ' ', $d->saveHTML($p);"#
        ),
        r#"2 same <p class="a b">x</p>"#
    );
}

#[test]
fn serialization_is_refused() {
    assert_eq!(
        run(r"try { serialize(new DOMDocument()); } catch (Exception $e) { echo $e->getMessage(); }"),
        "Serialization of 'DOMDocument' is not allowed, unless serialization methods are implemented in a subclass"
    );
}

/// `dom_token_list_it` has no `curobj`: every `get_current_data` reads the
/// token set at the iterator's position, so a change of the list shows in
/// the next `current()` without a move, and a stale cache tag makes the
/// key the position's index in the new set
/// (ext/dom/tests/modern/token_list/iterator_modification_invalidation.phpt).
#[test]
fn token_list_iterators_read_the_current_set() {
    assert_eq!(
        run(
            r#"$dom = DOM\XMLDocument::createFromString('<root class="A B C D"/>');
$list = $dom->documentElement->classList;
echo "---\n";
$counter = 0;
foreach ($list as $key => $token) {
    var_dump($key, $token);
    if (++$counter === 2) {
        $list->value = 'E F G';
    }
}
echo "---\n";
$iterator = $list->getIterator();
$iterator->next();
$list->value = 'X Y Z';
var_dump($iterator->key());
var_dump($iterator->current());
$iterator->rewind();
var_dump($iterator->key());
var_dump($iterator->current());
$list->value = '';
var_dump($iterator->key());
var_dump($iterator->current());
var_dump($iterator->valid());"#
        ),
        "---\nint(0)\nstring(1) \"A\"\nint(1)\nstring(1) \"B\"\nint(2)\nstring(1) \"G\"\n---\n\
         int(1)\nstring(1) \"Y\"\nint(0)\nstring(1) \"X\"\nint(0)\nNULL\nbool(false)\n"
    );
}

/// `InternalIterator::current()` calls `get_current_data` without `valid`:
/// after the current token is removed it reads the next one while the
/// position stays on the hole, and `dom_token_list_it_move_forward` then
/// only settles on that token (`validated != current`); `remove()`
/// invalidated the cache tag, so the key is recounted (0).
#[test]
fn token_list_current_does_not_move_past_removed_tokens() {
    assert_eq!(
        run(
            r#"$dom = DOM\XMLDocument::createFromString('<root class="A B C"/>');
$list = $dom->documentElement->classList;
$it = $list->getIterator();
var_dump($it->current());
$list->remove('A');
var_dump($it->current());
$it->next();
var_dump($it->key(), $it->current());"#
        ),
        "string(1) \"A\"\nstring(1) \"B\"\nint(0)\nstring(1) \"B\"\n"
    );
}

/// A node collection's iterator has no rewind handler: php-src's
/// `InternalIterator::rewind()` allows it while `iter->index` is 0 (a
/// no-op) and throws once the iterator moved (bug79852.phpt).
#[test]
fn node_list_iterators_rewind_only_before_moving() {
    assert_eq!(
        run(
            r"$d = new DOMDocument(); $d->loadXML('<r><c>1</c><c>2</c></r>');
              $it = $d->getElementsByTagName('c')->getIterator();
              $it->rewind(); $it->rewind();
              echo $it->key(), $it->current()->textContent, ' ';
              $it->next();
              echo $it->key(), $it->current()->textContent, ' ';
              try { $it->rewind(); } catch (Error $e) { echo $e->getMessage(); }"
        ),
        "01 12 Iterator does not support rewinding"
    );
}

/// `hasAttribute()` and `getAttribute()` of a string and `hasChildNodes()`
/// take the direct library call (`methods::direct_method`): legacy and
/// `Dom\\` elements, missing and empty attributes, namespace
/// declarations, prefixed names, text and document nodes, an element
/// outside a document; other argument shapes (an int, a null) and an
/// uninitialized object take the generic path. Expected output: php-src's
/// (PHP 8.5).
#[test]
fn direct_element_reads_match_php_src() {
    assert_eq!(
        run(
            r#"$d = new DOMDocument; $d->loadXML('<r xmlns:p="urn:p" a="1" p:b="2" e=""><c>t</c><x/></r>'); $e = $d->documentElement;
foreach ([1, 2] as $i) {
  foreach (['a', 'p:b', 'b', 'e', 'zz', 'xmlns:p', 'A', ''] as $n) { echo $n, ":", var_export($e->hasAttribute($n), true), "/", var_export($e->getAttribute($n), true), " "; } echo "\n";
  var_dump($e->hasChildNodes(), $e->firstChild->hasChildNodes(), $e->lastChild->hasChildNodes(), $e->firstChild->firstChild->hasChildNodes(), $d->hasChildNodes());
  var_dump($e->getAttribute(1), $e->hasAttribute(1));
  var_dump(@$e->getAttribute(null));
}
$h = Dom\XMLDocument::createFromString('<r a="1"><c/></r>'); $he = $h->documentElement;
for ($i = 0; $i < 2; $i++) { var_dump($he->getAttribute('a'), $he->getAttribute('zz'), $he->hasAttribute('a'), $he->hasChildNodes()); }
$n = new DOMElement('solo', 'v'); for ($i = 0; $i < 2; $i++) { var_dump($n->hasAttribute('x'), $n->getAttribute('x'), $n->hasChildNodes()); }
class MyEl extends DOMElement { function __construct() {} }
try { (new MyEl)->hasAttribute('x'); } catch (Error $err) { echo get_class($err), ": ", $err->getMessage(), "\n"; }
"#
        ),
        r#"a:true/'1' p:b:true/'2' b:false/'' e:true/'' zz:false/'' xmlns:p:true/'urn:p' A:false/'' :false/'' 
bool(true)
bool(true)
bool(false)
bool(false)
bool(true)
string(0) ""
bool(false)
string(0) ""
a:true/'1' p:b:true/'2' b:false/'' e:true/'' zz:false/'' xmlns:p:true/'urn:p' A:false/'' :false/'' 
bool(true)
bool(true)
bool(false)
bool(false)
bool(true)
string(0) ""
bool(false)
string(0) ""
string(1) "1"
NULL
bool(true)
bool(true)
string(1) "1"
NULL
bool(true)
bool(true)
bool(false)
string(0) ""
bool(true)
bool(false)
string(0) ""
bool(true)
Error: Couldn't fetch MyEl
"#
    );
}

// Expected values below: PHP 8.5.13.

#[test]
fn common_methods_and_properties() {
    assert_eq!(
        run(
            r"$d = new DOMDocument(); $r = $d->appendChild($d->createElement('root'));
            $r->setAttribute('a', '1'); $r->setAttribute('a', '2');
            $t = $r->appendChild($d->createTextNode('x & y'));
            foreach ([$r->getAttribute('a'), $r->getAttribute('b'), $r->hasAttribute('a'),
                $r->firstChild === $t, $r->lastChild === $t, $t->parentNode === $r, $t->nextSibling,
                $r->nodeName, $t->nodeValue, $d->documentElement === $r] as $v) { echo $v ?? 'null', ','; }
            echo $d->saveXML($r);"
        ),
        r#"2,,1,1,1,1,null,root,x & y,1,<root a="2">x &amp; y</root>"#
    );
}

#[test]
fn direct_methods_raise_and_respect_overrides() {
    assert_eq!(
        run(
            r"class E1 extends DOMElement { public function getAttribute(string $n): string { return 'own'; } }
            $d = new DOMDocument(); $d->registerNodeClass('DOMElement', 'E1');
            $r = $d->appendChild($d->createElement('root'));
            echo $r->getAttribute('a'), get_class($r), '|';
            try { $r->setAttribute('', 'x'); } catch (ValueError $e) { echo $e->getMessage(), '|'; }
            try { $r->setAttribute('1x', 'x'); } catch (DOMException $e) { echo $e->getMessage(), $e->getCode(), '|'; }
            try { $r->appendChild($r); } catch (DOMException $e) { echo $e->getMessage(), $e->getCode(), '|'; }"
        ),
        "ownE1|DOMElement::setAttribute(): Argument #1 ($qualifiedName) must not be empty|\
         Invalid Character Error5|Hierarchy Request Error3|"
    );
}

#[test]
fn a_node_keeps_its_document() {
    assert_eq!(
        run(
            r"function f() { $d = new DOMDocument(); $d->loadXML('<a><b>t</b></a>'); return $d->documentElement->firstChild; }
            $b = f(); echo $b->parentNode->nodeName, $b->ownerDocument->saveXML($b);"
        ),
        "a<b>t</b>"
    );
}
