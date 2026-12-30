#!/bin/bash
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
#
# Tries the Docker image: a page of a mounted directory, the libraries PHP loads when they
# are first used, a file PHP writes, a document root below the directory, and a script.
#
# Usage: docker/test.sh IMAGE
set -euo pipefail
image=$1
dir=$(mktemp -d)
ids=()
trap '[ ${#ids[@]} = 0 ] || docker rm -f "${ids[@]}" >/dev/null; rm -rf "$dir"' EXIT
chmod 755 "$dir"
mkdir "$dir/public"
cat > "$dir/index.php" <<'P'
<?php
$gd = imagecreatetruecolor(8, 8);
ob_start();
$ok = [imagepng($gd), imagejpeg($gd), imagewebp($gd)];
ob_end_clean();
$zip = new ZipArchive;
$ok[] = $zip->open('/tmp/t.zip', ZipArchive::CREATE) === true && $zip->addFromString('a', 'b') && $zip->close();
$ok[] = is_string(curl_version()['version']) && curl_init('http://localhost') !== false;
$ok[] = strlen((string) openssl_encrypt('a', 'aes-128-cbc', 'k', 0, str_repeat('i', 16))) > 0;
$db = new PDO('sqlite:/app/t.db');
$db->exec('CREATE TABLE t (x)');
$ok[] = $db->exec('INSERT INTO t VALUES (1)') === 1;
echo json_encode($ok);
P
echo '<?php echo "public ", $_SERVER["REQUEST_URI"];' > "$dir/public/index.php"

fail() { echo "docker/test.sh: $1" >&2; [ ${#ids[@]} = 0 ] || docker logs "${ids[-1]}" >&2; exit 1; }
# serve WANTED PATH [ARGUMENT...]: starts the image with the arguments, asks for the path.
serve() {
    local want=$1 path=$2 got="" port
    shift 2
    ids+=("$(docker run -d -p 127.0.0.1::8080 -v "$dir:/app" "$image" "$@")")
    port=$(docker port "${ids[-1]}" 8080 | head -1)
    for _ in $(seq 50); do
        got=$(curl -s "http://$port$path") && break
        sleep 0.2
    done
    [ "$got" = "$want" ] || fail "$path: '$got' instead of '$want'"
}
serve '[true,true,true,true,true,true,true]' /
[ "$(stat -c %u "$dir/t.db")" = "$(stat -c %u "$dir")" ] || fail "t.db is not the directory owner's"
serve 'public /some/route' /some/route -t public
got=$(docker run --rm -v "$dir:/app" "$image" php -r 'echo getcwd(), PHP_SAPI;')
[ "$got" = /appcli ] || fail "php -r: '$got'"
echo "docker/test.sh: $image works"
