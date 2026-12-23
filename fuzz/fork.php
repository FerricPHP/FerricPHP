<?php
// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//
// Fork server of fuzz/engine.py: runs each numbered script of a folder in a
// child of its own, so that start-up is paid once per batch. The script's
// output goes to N.out, stderr (panics) to N.err, the wait status to N.st.
[, $fz_dir, $fz_n] = $argv;
for ($fz_i = 0; $fz_i < (int) $fz_n; $fz_i++) {
    $fz_pid = pcntl_fork();
    if ($fz_pid === 0) {
        // The lowest free descriptor is the one just closed.
        fclose(STDOUT);
        $fz_out = fopen("$fz_dir/$fz_i.out", 'w');
        fclose(STDERR);
        $fz_err = fopen("$fz_dir/$fz_i.err", 'w');
        pcntl_alarm(8);
        chdir('/tmp');
        include "$fz_dir/$fz_i.php";
        exit(0);
    }
    pcntl_waitpid($fz_pid, $fz_st);
    file_put_contents("$fz_dir/$fz_i.st", (string) $fz_st);
}
