#!/usr/bin/env bash
# Builds pre-seeded, size-trimmed SQLite WordPress and MediaWiki .tar.gz bundles
# for client-side execution inside ferricphp.wasm's MEMFS.
#
# Output:
#   site/bundles/wordpress.tar.gz
#   site/bundles/mediawiki.tar.gz
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT_DIR="${1:-$ROOT/site/bundles}"
CACHE_DIR="$ROOT/target/wasm-deps/apps-cache"
STAGE_DIR="$ROOT/target/wasm-deps/apps-stage"

# Prefer explicit PHP_BIN, else system php8.5 / php, else our built php.
if [ -n "${PHP_BIN:-}" ]; then
    :
elif command -v php8.5 >/dev/null 2>&1; then
    PHP_BIN="$(command -v php8.5)"
elif command -v php >/dev/null 2>&1; then
    PHP_BIN="$(command -v php)"
elif [ -x "$ROOT/target/release/php" ]; then
    PHP_BIN="$ROOT/target/release/php"
else
    echo "error: no php binary found for offline SQLite seeding" >&2
    exit 1
fi
echo "Using PHP for offline SQLite seeding: $PHP_BIN"

mkdir -p "$OUT_DIR" "$CACHE_DIR" "$STAGE_DIR"

# ---------------------------------------------------------------------------
# 1. WordPress (with official sqlite-database-integration drop-in)
# ---------------------------------------------------------------------------
build_wordpress() {
    local wp_stage="$STAGE_DIR/wordpress"
    rm -rf "$wp_stage"
    mkdir -p "$wp_stage"

    if [ -d "$ROOT/app-tests/apps/wordpress/wp-includes" ]; then
        echo "Copying local WordPress from app-tests/apps/wordpress..."
        cp -a "$ROOT/app-tests/apps/wordpress/." "$wp_stage/"
    else
        local wp_tar="$CACHE_DIR/wordpress.tar.gz"
        if [ ! -f "$wp_tar" ]; then
            echo "Downloading WordPress..."
            curl -fsSL "https://wordpress.org/latest.tar.gz" -o "$wp_tar"
        fi
        tar -xzf "$wp_tar" --strip-components=1 -C "$wp_stage"
    fi

    local sqlite_zip="$CACHE_DIR/sqlite-database-integration.zip"
    if [ ! -f "$sqlite_zip" ]; then
        echo "Downloading WordPress sqlite-database-integration plugin..."
        curl -fsSL "https://downloads.wordpress.org/plugin/sqlite-database-integration.latest-stable.zip" -o "$sqlite_zip"
    fi
    rm -rf "$wp_stage/wp-content/plugins/sqlite-database-integration"
    unzip -qo "$sqlite_zip" -d "$wp_stage/wp-content/plugins/"

    # Trim extra themes/plugins to keep browser download small.
    rm -rf "$wp_stage/wp-content/themes/twentytwentythree" \
           "$wp_stage/wp-content/themes/twentytwentyfour" \
           "$wp_stage/wp-content/plugins/akismet" \
           "$wp_stage/wp-content/plugins/hello.php" \
           "$wp_stage/readme.html" \
           "$wp_stage/license.txt" \
           "$wp_stage/wp-config.php"
    mkdir -p "$wp_stage/wp-content/database"

    # Install db.php drop-in (db.copy auto-locates __DIR__/plugins/sqlite-database-integration).
    cp "$wp_stage/wp-content/plugins/sqlite-database-integration/db.copy" \
        "$wp_stage/wp-content/db.php"

    cat > "$wp_stage/wp-config.php" <<'WPCONF'
<?php
define('DB_NAME', 'wordpress');
define('DB_USER', 'wasm');
define('DB_PASSWORD', 'wasm');
define('DB_HOST', 'localhost');
define('DB_CHARSET', 'utf8mb4');
define('DB_COLLATE', '');
define('DB_ENGINE', 'sqlite');
define('DB_DIR', __DIR__ . '/wp-content/database/');
define('DB_FILE', '.ht.sqlite');

define('AUTH_KEY',         'ferricphp-wasm-demo-auth-key-01');
define('SECURE_AUTH_KEY',  'ferricphp-wasm-demo-secure-key-02');
define('LOGGED_IN_KEY',    'ferricphp-wasm-demo-logged-key-03');
define('NONCE_KEY',        'ferricphp-wasm-demo-nonce-key-04');
define('AUTH_SALT',        'ferricphp-wasm-demo-auth-salt-05');
define('SECURE_AUTH_SALT', 'ferricphp-wasm-demo-secure-salt-06');
define('LOGGED_IN_SALT',   'ferricphp-wasm-demo-logged-salt-07');
define('NONCE_SALT',       'ferricphp-wasm-demo-nonce-salt-08');

$table_prefix = 'wp_';
define('WP_DEBUG', false);
define('DISABLE_WP_CRON', true);
define('WP_HTTP_BLOCK_EXTERNAL', true);
define('AUTOMATIC_UPDATER_DISABLED', true);

// Dynamically match the Service Worker mount prefix (works on GitHub Pages subpath or localhost).
if (!empty($_SERVER['HTTP_X_WASM_ORIGIN']) && !empty($_SERVER['HTTP_X_WASM_BASE'])) {
    $wasm_url = rtrim($_SERVER['HTTP_X_WASM_ORIGIN'], '/') . rtrim($_SERVER['HTTP_X_WASM_BASE'], '/');
    define('WP_HOME', $wasm_url);
    define('WP_SITEURL', $wasm_url);
}

if (!defined('ABSPATH')) {
    define('ABSPATH', __DIR__ . '/');
}
require_once ABSPATH . 'wp-settings.php';
WPCONF

    echo "Seeding WordPress SQLite database..."
    "$PHP_BIN" -d memory_limit=512M -d error_reporting=22527 -r '
        $dir = $argv[1];
        chdir($dir);
        $_SERVER["HTTP_HOST"] = "wasm.local";
        $_SERVER["SERVER_NAME"] = "wasm.local";
        $_SERVER["REQUEST_URI"] = "/wp-admin/install.php";
        $_SERVER["REQUEST_METHOD"] = "GET";
        $_SERVER["REMOTE_ADDR"] = "127.0.0.1";
        $_SERVER["HTTPS"] = "on";
        $_SERVER["HTTP_X_WASM_ORIGIN"] = "https://wasm.local";
        $_SERVER["HTTP_X_WASM_BASE"] = "/wasm-app/wordpress";
        define("WP_INSTALLING", true);
        require $dir . "/wp-load.php";
        require_once ABSPATH . "wp-admin/includes/upgrade.php";
        wp_install(
            "FerricPHP — Live WordPress in WASM",
            "demo",
            "demo@example.com",
            true,
            "",
            "demo-pass-1234"
        );
        update_option("blogdescription", "Rendered 100% client-side in your browser by FerricPHP (ferricphp.wasm) + SQLite");
        update_option("permalink_structure", "");
        // Update the default Hello World post with an informative demo post.
        wp_update_post([
            "ID" => 1,
            "post_title" => "Hello from FerricPHP (Rust PHP 8.5) running inside WebAssembly!",
            "post_content" => "<!-- wp:paragraph --><p>This entire WordPress site is executing <strong>client-side inside your browser</strong> on <code>FerricPHP</code> (<code>ferricphp.wasm</code>) — our from-scratch Rust implementation of PHP 8.5 with bundled SQLite3, PCRE2, libxml2/DOM, and OPcache.</p><!-- /wp:paragraph --><!-- wp:paragraph --><p>Every page click, search query, and comment runs through a Service Worker straight into a Web Worker running our Rust PHP VM with zero backend server.</p><!-- /wp:paragraph -->",
        ]);
        wp_insert_post([
            "post_title" => "Performance Benchmarks vs C PHP 8.5",
            "post_status" => "publish",
            "post_author" => 1,
            "post_content" => "<!-- wp:paragraph --><p>On native Linux x86-64 (without any JIT), FerricPHP reaches <strong>0.978x C PHP 8.5</strong> across 291 script benchmarks (faster than C overall!), passes <strong>22,161 / 22,161</strong> in-scope php-src PHPT tests with 0 failures, and renders 25 real WordPress and MediaWiki pages at <strong>1.30x first / 1.75x repeat</strong> against C PHP 8.5 with JIT enabled.</p><!-- /wp:paragraph -->",
        ]);
        echo "WordPress SQLite DB seeded OK.\n";
    ' -- "$wp_stage"

    # Quick smoke test rendering front page natively via SQLite.
    "$PHP_BIN" -d memory_limit=512M -d error_reporting=22527 -r '
        $dir = $argv[1];
        chdir($dir);
        $_SERVER["HTTP_HOST"] = "wasm.local";
        $_SERVER["SERVER_NAME"] = "wasm.local";
        $_SERVER["REQUEST_URI"] = "/wasm-app/wordpress/";
        $_SERVER["SCRIPT_NAME"] = "/wasm-app/wordpress/index.php";
        $_SERVER["PHP_SELF"] = "/wasm-app/wordpress/index.php";
        $_SERVER["REQUEST_METHOD"] = "GET";
        $_SERVER["REMOTE_ADDR"] = "127.0.0.1";
        $_SERVER["HTTPS"] = "on";
        $_SERVER["HTTP_X_WASM_ORIGIN"] = "https://wasm.local";
        $_SERVER["HTTP_X_WASM_BASE"] = "/wasm-app/wordpress";
        ob_start();
        require $dir . "/index.php";
        $html = ob_get_clean();
        if (strpos($html, "Hello from FerricPHP") === false) {
            fwrite(STDERR, "WordPress smoke test failed! Len=" . strlen($html) . "\n" . substr($html, 0, 500) . "\n");
            exit(1);
        }
        echo "WordPress smoke render OK (" . strlen($html) . " bytes).\n";
    ' -- "$wp_stage"

    # Remove unneeded large non-essential dev/map/.git files and unminified JS/CSS duplicates.
    rm -rf "$wp_stage/.git" "$wp_stage/wp-content/uploads"
    find "$wp_stage" -name '*.map' -delete || true
    find "$wp_stage/wp-includes" "$wp_stage/wp-admin" -type f \( -name '*.js' -o -name '*.css' \) ! -name '*.min.*' \
        -exec sh -c 'for f; do [ -f "${f%.*}.min.${f##*.}" ] && rm -f "$f"; done' _ {} + || true
    tar -czf "$OUT_DIR/wordpress.tar.gz" -C "$STAGE_DIR" wordpress
    echo "Packed $OUT_DIR/wordpress.tar.gz ($(du -h "$OUT_DIR/wordpress.tar.gz" | cut -f1))"
}

# ---------------------------------------------------------------------------
# 2. MediaWiki (native SQLite3 backend, trimmed skins + English i18n)
# ---------------------------------------------------------------------------
build_mediawiki() {
    local mw_stage="$STAGE_DIR/mediawiki"
    rm -rf "$mw_stage"
    mkdir -p "$mw_stage"

    if [ -d "$ROOT/app-tests/apps/mediawiki/includes" ]; then
        echo "Copying local MediaWiki from app-tests/apps/mediawiki..."
        cp -a "$ROOT/app-tests/apps/mediawiki/." "$mw_stage/"
    else
        local mw_tar="$CACHE_DIR/mediawiki-1.43.12.tar.gz"
        if [ ! -f "$mw_tar" ]; then
            echo "Downloading MediaWiki 1.43.12..."
            curl -fsSL "https://releases.wikimedia.org/mediawiki/1.43/mediawiki-1.43.12.tar.gz" -o "$mw_tar"
        fi
        tar -xzf "$mw_tar" --strip-components=1 -C "$mw_stage"
    fi

    rm -f "$mw_stage/LocalSettings.php"
    mkdir -p "$mw_stage/data" "$mw_stage/cache"

    echo "Installing MediaWiki into SQLite..."
    "$PHP_BIN" -d memory_limit=1G -d error_reporting=22527 \
        "$mw_stage/maintenance/run.php" install \
        --dbtype=sqlite \
        --dbpath="$mw_stage/data" \
        --dbname=mediawiki \
        --scriptpath=/wasm-app/mediawiki \
        --server=https://wasm.local \
        --lang=en \
        --pass=DemoPass1234! \
        "FerricPHP Wiki" \
        "Admin"

    # Seed rich demo pages.
    "$PHP_BIN" -d memory_limit=512M -d error_reporting=22527 \
        "$mw_stage/maintenance/run.php" edit \
        --user=Admin --summary="Seed WASM demo Main Page" "Main_Page" <<'WIKIMAIN'
== Welcome to FerricPHP (Running Live in WebAssembly!) ==

This '''MediaWiki''' instance is rendering '''100% client-side in your web browser''' using <code>FerricPHP</code> (<code>ferricphp.wasm</code>) — our from-scratch Rust implementation of PHP 8.5, backed by an in-memory SQLite database and a browser Service Worker.

=== Highlights ===
* '''22,161 / 22,161''' in-scope php-src PHPT conformance tests passing ('''0 failures''')
* '''0.978x C PHP 8.5''' across 291 script benchmarks (faster than C overall without a JIT)
* '''1.30x first / 1.75x repeat''' across 25 real WordPress and MediaWiki pages vs C PHP 8.5 with JIT
* Full PHP 8.5 VM, parser, opcache optimizer, PCRE2, SQLite3/PDO, libxml2/DOM, and zlib compiled to WebAssembly

=== Explore ===
* [[Architecture]] — How FerricPHP executes in the browser
* [[Special:Version]] — Live PHP & MediaWiki version info rendered by WASM
* [[Special:AllPages]] — Browse all pages stored in the browser's SQLite DB
WIKIMAIN

    "$PHP_BIN" -d memory_limit=512M -d error_reporting=22527 \
        "$mw_stage/maintenance/run.php" edit \
        --user=Admin --summary="Seed Architecture page" "Architecture" <<'WIKIARCH'
== How This Works ==

# Your browser downloads <code>ferricphp.wasm</code> and this trimmed MediaWiki SQLite bundle once.
# A '''Service Worker''' intercepts page navigations, CSS/JS loads, and form submissions under the iframe scope.
# Static files are served directly from memory; PHP requests are forwarded to a '''Web Worker''' running FerricPHP's Rust PHP 8.5 VM over Emscripten MEMFS.
# MediaWiki queries its embedded '''SQLite3''' database, renders wikitext to HTML, and streams the HTTP response back into the iframe.

Return to [[Main Page]].
WIKIARCH

    # FerricPHP's SQLite engine (Turso) has no FTS3 and opens no database with
    # an FTS3 table in it, which the installer makes where PHP's SQLite has the
    # module: the search index becomes MediaWiki's one for an SQLite without.
    "$PHP_BIN" -d memory_limit=512M -d error_reporting=22527 \
        "$mw_stage/maintenance/run.php" sql \
        "$mw_stage/maintenance/sqlite/archives/searchindex-no-fts.sql"

    # Rewrite the baked-in host $wgSQLiteDataDir BEFORE $wgObjectCaches /
    # $wgLocalisationCacheConf copy it so every SQLite DB opens inside MEMFS.
    sed -i "s|\"$mw_stage/data\"|__DIR__ . '/data'|g" "$mw_stage/LocalSettings.php"

    # Append dynamic WASM origin/path overrides.
    cat >> "$mw_stage/LocalSettings.php" <<'MWCONF'

// --- WASM browser runtime overrides ---
$wgSQLiteDataDir = __DIR__ . '/data';
$wgCacheDirectory = false;
$wgMainCacheType = CACHE_NONE;
$wgParserCacheType = CACHE_NONE;
$wgMessageCacheType = CACHE_NONE;
$wgResourceLoaderEnableJSProfiler = false;
$wgEnableUploads = false;
$wgShowExceptionDetails = true;
$wgUsePathInfo = false;
if (!empty($_SERVER['HTTP_X_WASM_ORIGIN']) && !empty($_SERVER['HTTP_X_WASM_BASE'])) {
    $wgServer = rtrim($_SERVER['HTTP_X_WASM_ORIGIN'], '/');
    $wgScriptPath = rtrim($_SERVER['HTTP_X_WASM_BASE'], '/');
    $wgScript = "$wgScriptPath/index.php";
    $wgLoadScript = "$wgScriptPath/load.php";
    $wgResourceBasePath = $wgScriptPath;
    $wgArticlePath = "$wgScript?title=\$1";
    $wgStylePath = "$wgScriptPath/skins";
}
MWCONF

    # Trim MediaWiki dramatically for fast web delivery:
    # - Keep Vector skin only (and remove wfLoadSkin lines for removed skins)
    # - Remove tests, docs, unused bundled extensions, maintenance scripts (no longer needed after install)
    # - Keep English i18n/messages only
    sed -i -E "/wfLoadSkin\s*\(\s*'(MinervaNeue|MonoBook|Timeless)'\s*\)/d" "$mw_stage/LocalSettings.php"
    rm -rf "$mw_stage/.git" \
           "$mw_stage/tests" \
           "$mw_stage/docs" \
           "$mw_stage/extensions" \
           "$mw_stage/maintenance" \
           "$mw_stage/skins/MinervaNeue" \
           "$mw_stage/skins/MonoBook" \
           "$mw_stage/skins/Timeless"
    mkdir -p "$mw_stage/extensions"
    # Keep only en*.json and qqq.json in languages/i18n and MessagesEn*.php.
    find "$mw_stage/languages/i18n" -type f -name '*.json' ! -name 'en.json' ! -name 'en-gb.json' ! -name 'qqq.json' -delete 2>/dev/null || true
    find "$mw_stage/languages/messages" -type f -name 'Messages*.php' ! -name 'MessagesEn.php' ! -name 'MessagesEn_gb.php' -delete 2>/dev/null || true
    find "$mw_stage/skins/Vector/i18n" -type f -name '*.json' ! -name 'en.json' ! -name 'qqq.json' -delete 2>/dev/null || true
    find "$mw_stage" -name '*.map' -delete 2>/dev/null || true
    # Strip big non-PHP vendor test/doc dirs.
    find "$mw_stage/vendor" -type d \( -name tests -o -name Tests -o -name doc -o -name docs -o -name examples \) -exec rm -rf {} + 2>/dev/null || true

    # Smoke test rendering Main_Page after trimming!
    "$PHP_BIN" -d memory_limit=512M -d error_reporting=22527 -r '
        $dir = $argv[1];
        chdir($dir);
        $_SERVER["HTTP_HOST"] = "wasm.local";
        $_SERVER["SERVER_NAME"] = "wasm.local";
        $_SERVER["REQUEST_URI"] = "/wasm-app/mediawiki/index.php?title=Main_Page";
        $_SERVER["SCRIPT_NAME"] = "/wasm-app/mediawiki/index.php";
        $_SERVER["PHP_SELF"] = "/wasm-app/mediawiki/index.php";
        $_SERVER["QUERY_STRING"] = "title=Main_Page";
        $_GET["title"] = "Main_Page";
        $_SERVER["REQUEST_METHOD"] = "GET";
        $_SERVER["REMOTE_ADDR"] = "127.0.0.1";
        $_SERVER["HTTPS"] = "on";
        $_SERVER["HTTP_X_WASM_ORIGIN"] = "https://wasm.local";
        $_SERVER["HTTP_X_WASM_BASE"] = "/wasm-app/mediawiki";
        ob_start();
        require $dir . "/index.php";
        $html = ob_get_clean();
        if (strpos($html, "Welcome to FerricPHP") === false) {
            fwrite(STDERR, "MediaWiki smoke test failed! Len=" . strlen($html) . "\n" . substr($html, 0, 800) . "\n");
            exit(1);
        }
        echo "MediaWiki smoke render OK (" . strlen($html) . " bytes).\n";
    ' -- "$mw_stage"

    tar -czf "$OUT_DIR/mediawiki.tar.gz" -C "$STAGE_DIR" mediawiki
    echo "Packed $OUT_DIR/mediawiki.tar.gz ($(du -h "$OUT_DIR/mediawiki.tar.gz" | cut -f1))"
}

build_wordpress
build_mediawiki
ls -lh "$OUT_DIR/wordpress.tar.gz" "$OUT_DIR/mediawiki.tar.gz"
