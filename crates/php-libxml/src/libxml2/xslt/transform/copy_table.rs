// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

//! `xsl:copy-of` and `xsl:copy` of nodes in namespaces: the case, the
//! stylesheet, the document, and php8.5's result (libxslt 1.1.45).

use crate::libxml2::xslt::php_run::Want;

pub(super) const TABLE: &[(&str, &str, &str, Want)] = &[
    (
        "copy-of: the root",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='/*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><r xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused"><p:a p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a><!--c--><?pi x?>text&lt;cd&gt;</r></out>
"#,
        ),
    ),
    (
        "copy-of: the document",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='/'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><r xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused"><p:a p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a><!--c--><?pi x?>text&lt;cd&gt;</r></out>
"#,
        ),
    ),
    (
        "copy-of: an element inside: all namespaces in scope",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='/*/*[1]'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><p:a xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused" p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a></out>
"#,
        ),
    ),
    (
        "copy-of: several elements",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='//*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><r xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused"><p:a p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a><!--c--><?pi x?>text&lt;cd&gt;</r><p:a xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused" p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a><b xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused"/><c xmlns="" xmlns:p="urn:p" xmlns:u="urn:unused"><d/></c><d xmlns="" xmlns:p="urn:p" xmlns:u="urn:unused"/><p:e xmlns:p="urn:p2" xmlns="urn:d" xmlns:u="urn:unused" p:z="3"/></out>
"#,
        ),
    ),
    (
        "copy-of: deeper ones",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='//*[local-name()="e" or local-name()="d"]'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><d xmlns="" xmlns:p="urn:p" xmlns:u="urn:unused"/><p:e xmlns:p="urn:p2" xmlns="urn:d" xmlns:u="urn:unused" p:z="3"/></out>
"#,
        ),
    ),
    (
        "copy-of: attributes",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='//@*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:p="urn:p" xmlns:p_1="urn:p2" p:x="1" y="2" p_1:z="3"/>
"#,
        ),
    ),
    (
        "copy-of: attributes after a child",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><k/><xsl:copy-of select='//@*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Fail,
    ),
    (
        "copy-of: namespace nodes",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='/*/namespace::*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:u="urn:unused" xmlns:p="urn:p"/>
"#,
        ),
    ),
    (
        "copy-of: namespace nodes after a child",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><k/><xsl:copy-of select='/*/namespace::*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Fail,
    ),
    (
        "copy-of: namespace nodes on an element in one",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><q:out xmlns:q='urn:q' xmlns='urn:other' xmlns:p='urn:mine'><in><xsl:copy-of select='/*/namespace::*'/></in></q:out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<q:out xmlns:q="urn:q" xmlns="urn:other" xmlns:p="urn:mine" xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><in xmlns:u="urn:unused" xmlns:p="urn:p" xmlns="urn:d"/></q:out>
"#,
        ),
    ),
    (
        "copy-of: text, comment, pi",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='/*/node()[position()>1]'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><!--c--><?pi x?>text&lt;cd&gt;</out>
"#,
        ),
    ),
    (
        "copy-of: one prefix, two namespaces",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out xmlns:p='urn:other' p:o='1'><xsl:copy-of select='/*/*[1]'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:p="urn:other" xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" p:o="1"><p:a xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused" p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a></out>
"#,
        ),
    ),
    (
        "copy-of: one default, two namespaces",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out xmlns='urn:other'><xsl:copy-of select='/*/*[1]'/><xsl:copy-of select='//*[local-name()="c"]'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns="urn:other" xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><p:a xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused" p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a><c xmlns="" xmlns:p="urn:p" xmlns:u="urn:unused"><d/></c></out>
"#,
        ),
    ),
    (
        "copy-of: same namespace, other prefix",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out xmlns:o='urn:p'><xsl:copy-of select='/*/*[1]'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:o="urn:p" xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><p:a xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused" p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a></out>
"#,
        ),
    ),
    (
        "copy-of: no namespace at all",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='/*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r a='1'><b c='2'>t<d/></b></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><r a="1"><b c="2">t<d/></b></r></out>
"#,
        ),
    ),
    (
        "copy-of: at the top",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><xsl:copy-of select='/*/*[1]'/></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' xmlns:u='urn:unused'><p:a p:x='1' y='2'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<p:a xmlns="urn:d" xmlns:p="urn:p" xmlns:u="urn:unused" p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a>
"#,
        ),
    ),
    (
        "copy-of: xml:lang",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='/*'/><xsl:copy-of select='//@*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xml:lang='de' xml:space='preserve'><b xml:id='i'/></r>"#,
        Want::Fail,
    ),
    (
        "copy-of: entities",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='/*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<!DOCTYPE r [<!ENTITY e 'ent'><!ATTLIST r d CDATA 'def'>]><r a='x&e;y'>1&e;2</r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><r a="xenty">1&e;2</r></out>
"#,
        ),
    ),
    (
        "copy-of: empty default",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='//n'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<a xmlns='urn:a'><n xmlns=''><m/></n></a>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><n xmlns=""><m/></n></out>
"#,
        ),
    ),
    (
        "fragments: global variable",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:variable name='v'><a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text</xsl:variable><xsl:template match='/'><out><xsl:copy-of select='$v'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a"><a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>text</out>
"#,
        ),
    ),
    (
        "fragments: local variable",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:variable name='v'><a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text</xsl:variable><xsl:copy-of select='$v'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a"><a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>text</out>
"#,
        ),
    ),
    (
        "fragments: variable in a variable",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:variable name='v'><a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text</xsl:variable><xsl:variable name='w'><w><xsl:copy-of select='$v'/></w></xsl:variable><xsl:template match='/'><out><xsl:copy-of select='$w'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a"><w><a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>text</w></out>
"#,
        ),
    ),
    (
        "fragments: local in an inner scope",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:for-each select='//i'><xsl:variable name='v'><a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text</xsl:variable><xsl:copy-of select='$v'/></xsl:for-each></out></xsl:template></xsl:stylesheet>"#,
        r#"<r><i/><i/></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a"><a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>text<a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>text</out>
"#,
        ),
    ),
    (
        "fragments: param default",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:param name='v'><a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text</xsl:param><xsl:template match='/'><out><xsl:copy-of select='$v'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a"><a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>text</out>
"#,
        ),
    ),
    (
        "fragments: with-param",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:template name='n'><xsl:param name='v'/><xsl:copy-of select='$v'/></xsl:template><xsl:template match='/'><out><xsl:call-template name='n'><xsl:with-param name='v'><a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text</xsl:with-param></xsl:call-template></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a"><a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>text</out>
"#,
        ),
    ),
    (
        "fragments: result of a template in a variable",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:template name='n'><a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text</xsl:template><xsl:template match='/'><out><xsl:variable name='v'><xsl:call-template name='n'/></xsl:variable><xsl:copy-of select='$v'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a"><a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>text</out>
"#,
        ),
    ),
    (
        "fragments: node-set",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:variable name='v'><a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text</xsl:variable><xsl:template match='/'><out><xsl:copy-of select='exsl:node-set($v)'/>|<xsl:copy-of select='exsl:node-set($v)/*'/>|<xsl:copy-of select='exsl:node-set($v)/*/*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a"><a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>text|<a:n xmlns:b="urn:b" a:x="1" y="2"><b:m b:z="3"/><plain/></a:n><a:n2/>|<b:m xmlns:b="urn:b" b:z="3"/><plain xmlns:b="urn:b"/></out>
"#,
        ),
    ),
    (
        "fragments: attributes of a node-set",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:variable name='v'><a:n a:x='1' y='2' xmlns:b='urn:b'><b:m b:z='3'/><plain/></a:n><a:n2/>text</xsl:variable><xsl:template match='/'><out><xsl:copy-of select='exsl:node-set($v)//@*'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a" xmlns:b="urn:b" a:x="1" y="2" b:z="3"/>
"#,
        ),
    ),
    (
        "fragments: aliased",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:namespace-alias stylesheet-prefix='a' result-prefix='xsl'/><xsl:variable name='v'><a:n a:x='1'/></xsl:variable><xsl:template match='/'><out><xsl:copy-of select='$v'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="http://www.w3.org/1999/XSL/Transform"><a:n a:x="1"/></out>
"#,
        ),
    ),
    (
        "fragments: xsl:element and xsl:attribute",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:variable name='v'><xsl:element name='q:e' namespace='urn:q'><xsl:attribute name='w:at' namespace='urn:w'>1</xsl:attribute></xsl:element></xsl:variable><xsl:template match='/'><out><xsl:copy-of select='$v'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><q:e xmlns:q="urn:q" xmlns:w="urn:w" w:at="1"/></out>
"#,
        ),
    ),
    (
        "fragments: copy of a source element in a variable",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:variable name='v'><xsl:copy-of select='//*[2]'/></xsl:variable><xsl:template match='/'><out><xsl:copy-of select='$v'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<s:r xmlns:s='urn:s' xmlns:t='urn:t'><t:x/><t:y s:a='1'><z/></t:y></s:r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><t:y xmlns:s="urn:s" xmlns:t="urn:t" s:a="1"><z/></t:y></out>
"#,
        ),
    ),
    (
        "keys: key()",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:f='urn:f'><xsl:output omit-xml-declaration='yes'/><xsl:key name='k' match='f:l | f:k' use='@id'/><xsl:template match='/'><out><xsl:copy-of select='key("k", "1")'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<f:r xmlns:f='urn:f' xmlns:g='urn:g'><f:l id='1' g:a='x'><g:m/></f:l><f:k id='1'/></f:r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:f="urn:f"><f:l xmlns:g="urn:g" id="1" g:a="x"><g:m/></f:l><f:k xmlns:g="urn:g" id="1"/></out>
"#,
        ),
    ),
    (
        "keys: key() in a fragment",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:f='urn:f'><xsl:output omit-xml-declaration='yes'/><xsl:variable name='v'><f:l id='1' f:b='2'/></xsl:variable><xsl:key name='k' match='f:l | f:k' use='@id'/><xsl:template match='/'><out><xsl:for-each select='exsl:node-set($v)'><xsl:copy-of select='key("k", "1")'/></xsl:for-each></out></xsl:template></xsl:stylesheet>"#,
        r#"<f:r xmlns:f='urn:f' xmlns:g='urn:g'><f:l id='1' g:a='x'><g:m/></f:l><f:k id='1'/></f:r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:f="urn:f"><f:l id="1" f:b="2"/></out>
"#,
        ),
    ),
    (
        "copy: identity",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='@*|node()'><xsl:copy><xsl:apply-templates select='@*|node()'/></xsl:copy></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' p:o='0'><p:a p:x='1' y='2' xmlns:p='urn:p'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<r xmlns="urn:d" xmlns:p="urn:p" p:o="0"><p:a p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a><!--c--><?pi x?>text&lt;cd&gt;</r>
"#,
        ),
    ),
    (
        "copy: identity in a variable",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:variable name='v'><xsl:apply-templates select='/' mode='m'/></xsl:variable><xsl:template match='@*|node()' mode='m'><xsl:copy><xsl:apply-templates select='@*|node()' mode='m'/></xsl:copy></xsl:template><xsl:template match='/'><out><xsl:copy-of select='$v'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' p:o='0'><p:a p:x='1' y='2' xmlns:p='urn:p'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><r xmlns="urn:d" xmlns:p="urn:p" p:o="0"><p:a p:x="1" y="2"><b/><c xmlns=""><d/></c><p:e xmlns:p="urn:p2" p:z="3"/></p:a><!--c--><?pi x?>text&lt;cd&gt;</r></out>
"#,
        ),
    ),
    (
        "copy: identity of a fragment",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:a='urn:a'><xsl:output omit-xml-declaration='yes'/><xsl:variable name='v'><a:n a:x='1'><m/></a:n></xsl:variable><xsl:template match='@*|node()'><xsl:copy><xsl:apply-templates select='@*|node()'/></xsl:copy></xsl:template><xsl:template match='/'><out><xsl:apply-templates select='exsl:node-set($v)/node()'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:a="urn:a"><a:n a:x="1"><m/></a:n></out>
"#,
        ),
    ),
    (
        "copy: one element",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:for-each select='//*'><xsl:copy/></xsl:for-each></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' p:o='0'><p:a p:x='1' y='2' xmlns:p='urn:p'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><r xmlns="urn:d" xmlns:p="urn:p"/><p:a xmlns:p="urn:p"/><b xmlns="urn:d"/><c xmlns=""/><d/><p:e xmlns:p="urn:p2"/></out>
"#,
        ),
    ),
    (
        "copy: into another default",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out xmlns='urn:other' xmlns:p='urn:mine'><xsl:for-each select='//*'><xsl:copy><xsl:copy-of select='@*'/></xsl:copy></xsl:for-each></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' p:o='0'><p:a p:x='1' y='2' xmlns:p='urn:p'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns="urn:other" xmlns:p="urn:mine" xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><r xmlns="urn:d" xmlns:p="urn:p" p:o="0"/><p:a xmlns:p="urn:p" p:x="1" y="2"/><b xmlns="urn:d"/><c xmlns=""/><d xmlns=""/><p:e xmlns:p="urn:p2" p:z="3"/></out>
"#,
        ),
    ),
    (
        "copy: namespace nodes",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:for-each select='/*/namespace::*'><xsl:copy/></xsl:for-each></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' p:o='0'><p:a p:x='1' y='2' xmlns:p='urn:p'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:p="urn:p"/>
"#,
        ),
    ),
    (
        "copy: content below an attribute or a text",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:for-each select='//@*'><xsl:copy>content</xsl:copy></xsl:for-each><xsl:for-each select='//text()|//comment()'><xsl:copy>content</xsl:copy></xsl:for-each></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' p:o='0'><p:a p:x='1' y='2' xmlns:p='urn:p'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:p="urn:p" xmlns:p_1="urn:p2" p:o="0" p:x="1" y="2" p_1:z="3"><!--c-->text&lt;cd&gt;</out>
"#,
        ),
    ),
    (
        "copy: the document node",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><xsl:copy><q/></xsl:copy></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' p:o='0'><p:a p:x='1' y='2' xmlns:p='urn:p'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<q/>
"#,
        ),
    ),
    (
        "copy: attribute sets",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:p='urn:p'><xsl:output omit-xml-declaration='yes'/><xsl:attribute-set name='s'><xsl:attribute name='p:s'>1</xsl:attribute></xsl:attribute-set><xsl:template match='/'><out><xsl:for-each select='//*'><xsl:copy xsl:use-attribute-sets='s' use-attribute-sets='s'/></xsl:for-each></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns='urn:d' xmlns:p='urn:p' p:o='0'><p:a p:x='1' y='2' xmlns:p='urn:p'><b/><c xmlns=''><d/></c><p:e xmlns:p='urn:p2' p:z='3'/></p:a><!--c--><?pi x?>text<![CDATA[<cd>]]></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:p="urn:p"><r xmlns="urn:d" p:s="1"/><p:a p:s="1"/><b xmlns="urn:d" p:s="1"/><c xmlns="" p:s="1"/><d p:s="1"/><p:e xmlns:p="urn:p2" xmlns:p_1="urn:p" p_1:s="1"/></out>
"#,
        ),
    ),
    (
        "copy: literal attributes",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:p='urn:p' xmlns:q='urn:q'><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out p:a='1' q:b='2'><p:in q:b='{1+1}'/><in xmlns:p='urn:p3' p:c='1'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r/>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:p="urn:p" xmlns:q="urn:q" p:a="1" q:b="2"><p:in q:b="2"/><in xmlns:p="urn:p3" p:c="1"/></out>
"#,
        ),
    ),
    (
        "exslt: set:distinct",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:str='http://exslt.org/strings' xmlns:set='http://exslt.org/sets' xmlns:func='http://exslt.org/functions' xmlns:dyn='http://exslt.org/dynamic' xmlns:m='urn:m' extension-element-prefixes='func str set dyn'><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='set:distinct(//m:i)'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns:m='urn:m' xmlns:n='urn:n'><m:i n:a='1'>a b</m:i><m:i n:a='2'><n:j/></m:i><m:i>a b</m:i></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:m="urn:m"><m:i xmlns:n="urn:n" n:a="1">a b</m:i><m:i xmlns:n="urn:n" n:a="2"><n:j/></m:i></out>
"#,
        ),
    ),
    (
        "exslt: fragments of fragments",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:str='http://exslt.org/strings' xmlns:set='http://exslt.org/sets' xmlns:func='http://exslt.org/functions' xmlns:dyn='http://exslt.org/dynamic' xmlns:m='urn:m' extension-element-prefixes='func str set dyn'><xsl:output omit-xml-declaration='yes'/><xsl:variable name='a'><m:x m:y='1'><n:z xmlns:n='urn:n2'/></m:x></xsl:variable><xsl:variable name='b'><xsl:for-each select='exsl:node-set($a)/*/*'><xsl:copy-of select='.'/><xsl:copy/></xsl:for-each></xsl:variable><xsl:template match='/'><out><xsl:copy-of select='exsl:node-set($b)/*'/><xsl:copy-of select='$a'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns:m='urn:m' xmlns:n='urn:n'><m:i n:a='1'>a b</m:i><m:i n:a='2'><n:j/></m:i><m:i>a b</m:i></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:m="urn:m"><n:z xmlns:n="urn:n2"/><n:z xmlns:n="urn:n2"/><m:x m:y="1"><n:z xmlns:n="urn:n2"/></m:x></out>
"#,
        ),
    ),
    (
        "exslt: sorted copies",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:str='http://exslt.org/strings' xmlns:set='http://exslt.org/sets' xmlns:func='http://exslt.org/functions' xmlns:dyn='http://exslt.org/dynamic' xmlns:m='urn:m' extension-element-prefixes='func str set dyn'><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:for-each select='//m:i'><xsl:sort select='@n:a' order='descending' xmlns:n='urn:n'/><xsl:copy-of select='.'/></xsl:for-each></out></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns:m='urn:m' xmlns:n='urn:n'><m:i n:a='1'>a b</m:i><m:i n:a='2'><n:j/></m:i><m:i>a b</m:i></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:m="urn:m"><m:i xmlns:n="urn:n" n:a="2"><n:j/></m:i><m:i xmlns:n="urn:n" n:a="1">a b</m:i><m:i xmlns:n="urn:n">a b</m:i></out>
"#,
        ),
    ),
    (
        "exslt: html output",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' xmlns:str='http://exslt.org/strings' xmlns:set='http://exslt.org/sets' xmlns:func='http://exslt.org/functions' xmlns:dyn='http://exslt.org/dynamic' xmlns:m='urn:m' extension-element-prefixes='func str set dyn'><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><html><body xmlns='urn:h'><xsl:copy-of select='//m:i[2]'/></body></html></xsl:template></xsl:stylesheet>"#,
        r#"<r xmlns:m='urn:m' xmlns:n='urn:n'><m:i n:a='1'>a b</m:i><m:i n:a='2'><n:j/></m:i><m:i>a b</m:i></r>"#,
        Want::Out(
            r#"<html xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common" xmlns:m="urn:m"><body xmlns="urn:h"><m:i xmlns:n="urn:n" n:a="2"><n:j></n:j></m:i></body></html>
"#,
        ),
    ),
    (
        "exslt: xml:id",
        r#"<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform' xmlns:php='http://php.net/xsl' xmlns:exsl='http://exslt.org/common' ><xsl:output omit-xml-declaration='yes'/><xsl:template match='/'><out><xsl:copy-of select='//*[@xml:id]'/></out></xsl:template></xsl:stylesheet>"#,
        r#"<r><i xml:id='k'/></r>"#,
        Want::Out(
            r#"<out xmlns:php="http://php.net/xsl" xmlns:exsl="http://exslt.org/common"><i xml:id="k"/></out>
"#,
        ),
    ),
];
