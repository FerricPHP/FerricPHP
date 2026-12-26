// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.

// The recursion cases of variables_tests.rs with /usr/bin/php8.5's
// results: the stylesheet run through XSLTProcessor over the source
// given, with $maxTemplateDepth set to 10, each case at the deepest
// nesting that still runs and one past it, and a template whose match
// pattern holds printf directives, which the stack dump prints as text.

/// (name, source, stylesheet, php8.5's result, its messages).
const DEPTH: &[(&str, &str, &str, Want, &[&str])] = &[
    (
        "if recursion 4",
        "<r/>",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"text\"/><xsl:template match=\"/\"><xsl:call-template name=\"t\"><xsl:with-param name=\"n\" select=\"4\"/></xsl:call-template></xsl:template><xsl:template name=\"t\"><xsl:param name=\"n\"/><xsl:value-of select=\"$n\"/><xsl:if test=\"$n &gt; 0\"><xsl:call-template name=\"t\"><xsl:with-param name=\"n\" select=\"$n - 1\"/></xsl:call-template></xsl:if></xsl:template></xsl:stylesheet>",
        Want::Out("43210"),
        &[],
    ),
    (
        "if recursion 5",
        "<r/>",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"text\"/><xsl:template match=\"/\"><xsl:call-template name=\"t\"><xsl:with-param name=\"n\" select=\"5\"/></xsl:call-template></xsl:template><xsl:template name=\"t\"><xsl:param name=\"n\"/><xsl:value-of select=\"$n\"/><xsl:if test=\"$n &gt; 0\"><xsl:call-template name=\"t\"><xsl:with-param name=\"n\" select=\"$n - 1\"/></xsl:call-template></xsl:if></xsl:template></xsl:stylesheet>",
        Want::Fail,
        &["xsltApplySequenceConstructor: A potential infinite template recursion was detected.\nYou can adjust xsltMaxDepth (--maxdepth) in order to raise the maximum number of nested template calls and variables/params (currently set to 10).", "Templates:", "#0 name t ", "#1 name t ", "#2 name t ", "#3 name t ", "#4 name t ", "#5 name / ", "Variables:", "#0", "n ", "#1", "n ", "#2", "n ", "#3", "n ", "#4", "n "],
    ),
    (
        "if recursion in literal elements 4",
        "<r/>",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"text\"/><xsl:template match=\"/\"><xsl:call-template name=\"t\"><xsl:with-param name=\"n\" select=\"4\"/></xsl:call-template></xsl:template><xsl:template name=\"t\"><xsl:param name=\"n\"/><w><xsl:value-of select=\"$n\"/><xsl:if test=\"$n &gt; 0\"><xsl:call-template name=\"t\"><xsl:with-param name=\"n\" select=\"$n - 1\"/></xsl:call-template></xsl:if></w></xsl:template></xsl:stylesheet>",
        Want::Out("43210"),
        &[],
    ),
    (
        "if recursion in literal elements 5",
        "<r/>",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"text\"/><xsl:template match=\"/\"><xsl:call-template name=\"t\"><xsl:with-param name=\"n\" select=\"5\"/></xsl:call-template></xsl:template><xsl:template name=\"t\"><xsl:param name=\"n\"/><w><xsl:value-of select=\"$n\"/><xsl:if test=\"$n &gt; 0\"><xsl:call-template name=\"t\"><xsl:with-param name=\"n\" select=\"$n - 1\"/></xsl:call-template></xsl:if></w></xsl:template></xsl:stylesheet>",
        Want::Fail,
        &["xsltApplySequenceConstructor: A potential infinite template recursion was detected.\nYou can adjust xsltMaxDepth (--maxdepth) in order to raise the maximum number of nested template calls and variables/params (currently set to 10).", "Templates:", "#0 name t ", "#1 name t ", "#2 name t ", "#3 name t ", "#4 name t ", "#5 name / ", "Variables:", "#0", "n ", "#1", "n ", "#2", "n ", "#3", "n ", "#4", "n "],
    ),
    (
        "nested source 10",
        "<a><a><a><a><a><a><a><a><a><a>x</a></a></a></a></a></a></a></a></a></a>",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"text\"/></xsl:stylesheet>",
        Want::Out("x"),
        &[],
    ),
    (
        "nested source 11",
        "<a><a><a><a><a><a><a><a><a><a><a>x</a></a></a></a></a></a></a></a></a></a></a>",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"text\"/></xsl:stylesheet>",
        Want::Fail,
        &["xsltDefaultProcessOneNode: Maximum template depth exceeded.\nYou can adjust xsltMaxDepth (--maxdepth) in order to raise the maximum number of nested template calls and variables/params (currently set to 10)."],
    ),
    (
        "for-each bodies 9",
        "<r><i/></r>",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"text\"/><xsl:template match=\"/\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\">x</xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:template></xsl:stylesheet>",
        Want::Out("x"),
        &[],
    ),
    (
        "for-each bodies 10",
        "<r><i/></r>",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"text\"/><xsl:template match=\"/\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\"><xsl:for-each select=\".\">x</xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:for-each></xsl:template></xsl:stylesheet>",
        Want::Fail,
        &["xsltApplySequenceConstructor: A potential infinite template recursion was detected.\nYou can adjust xsltMaxDepth (--maxdepth) in order to raise the maximum number of nested template calls and variables/params (currently set to 10).", "Templates:", "#0 name / ", "Variables:"],
    ),
    (
        "recursion in a template matching %n%s",
        "<r/>",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"><xsl:output method=\"text\"/><xsl:template match=\"r[not(contains(., '%n%s'))]\"><xsl:apply-templates select=\".\"/></xsl:template></xsl:stylesheet>",
        Want::Fail,
        &["xsltApplySequenceConstructor: A potential infinite template recursion was detected.\nYou can adjust xsltMaxDepth (--maxdepth) in order to raise the maximum number of nested template calls and variables/params (currently set to 10).", "Templates:", "#0 name r[not(contains(., '%n%s'))] ", "#1 name r[not(contains(., '%n%s'))] ", "#2 name r[not(contains(., '%n%s'))] ", "#3 name r[not(contains(., '%n%s'))] ", "#4 name r[not(contains(., '%n%s'))] ", "#5 name r[not(contains(., '%n%s'))] ", "#6 name r[not(contains(., '%n%s'))] ", "#7 name r[not(contains(., '%n%s'))] ", "#8 name r[not(contains(., '%n%s'))] ", "#9 name r[not(contains(., '%n%s'))] ", "Variables:"],
    ),
];
