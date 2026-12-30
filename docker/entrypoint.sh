#!/bin/sh
# buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
# SPDX-License-Identifier: BSD-3-Clause
#
# Options alone are php-server's (`docker run ... ferricphp -t public`); anything else is
# the command to run (`docker run ... ferricphp php script.php`).
set -e
case "${1-}" in
    -*) set -- php-server -l 0.0.0.0:8080 "$@" ;;
esac
# As the owner of the mounted directory, so that PHP can write there and what it writes
# belongs to the user on the host; php-server alone would go from root to `nobody`. Root
# stays root when the directory is root's, and `docker run --user` is left as it is.
if [ "$(id -u)" = 0 ]; then
    uid=$(stat -c %u .) gid=$(stat -c %g .)
    if [ "$uid" != 0 ]; then
        export HOME=/tmp
        exec setpriv --reuid "$uid" --regid "$gid" --clear-groups "$@"
    fi
fi
exec "$@"
