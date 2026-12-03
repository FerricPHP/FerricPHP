#!/usr/bin/env python3
"""Dynamic virtual micro-benchmarks for PHP internal functions.

Discovers all internal PHP functions available in both the reference C PHP
and the candidate binary, synthesizes a virtual micro-op benchmark for each
testable pure function (using the same loop/hrtime format as perf/bench/*.php),
screens them in-process to find every function where the candidate is slower
than C by >= THRESHOLD (default 1.10, i.e. 10% or more), and provides virtual
benchmark scripts for timing.py without needing a .php file per function on disk.

Can also be run directly:
  python3 perf/bench/timing_funcs.py [<candidate-php>] [--ref PHP] [--threshold 1.10]
"""
import json
import os
import subprocess
import sys
import tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, '..', '..'))
COMMON = ['-d', 'memory_limit=1G', '-d', 'opcache.enable_cli=0']
DEFAULT_THRESHOLD = 1.10

ORDERED_FUNCS = [
    'current', 'next', 'preg_replace_callback', 'mb_check_encoding', 'end', 'function_exists',
    'mysqli_fetch_object', 'file_exists', 'realpath', 'key', 'define', 'strtr',
    'hasChildren', '__toString', 'accept', 'usort', 'valid', 'file_get_contents',
    'compact', 'mysqli_real_escape_string', 'constant', '__construct', 'mysqli_query', 'defined',
    'format', 'mysqli_error', 'mysqli_errno', 'mysqli_more_results', 'mysqli_free_result', 'is_readable',
    'class_exists', 'reset', 'is_dir', 'property_exists', 'setTimezone', 'min',
    'method_exists', 'printf', 'ini_get', 'glob', 'filesize', 'header',
    'substr', 'array_walk_recursive', 'getChildren', 'random_int', 'headers_sent', 'mysqli_get_server_info',
    'getTimestamp', 'extension_loaded', 'is_file', 'ob_start', 'ob_get_clean', 'iterator_to_array',
    'rewind', 'register_shutdown_function', 'spl_autoload_register', 'error_reporting', 'strtotime', 'readdir',
    'strtok', 'clamp', 'error_get_last', 'setcookie', 'uniqid', 'mysqli_select_db',
    'ini_get_all', 'mysqli_set_charset', 'ob_end_flush', 'date_default_timezone_set', 'mysqli_real_connect', 'ob_get_level',
    'mysqli_fetch_array', 'mysqli_init', 'mysqli_report', 'mb_internal_encoding', 'header_remove', 'scandir',
    'mysqli_affected_rows', 'imagetypes', 'uksort', 'strtolower', 'getOffset', 'exit',
    'array_walk', 'strval', 'fileowner', 'curl_version', 'opendir', 'closedir',
    'uasort', 'fclose', 'fopen', 'max', 'getenv', 'timezone_identifiers_list',
    'unlink', 'extract', 'mysqli_insert_id', 'password_needs_rehash', 'ob_end_clean', 'password_verify',
    'modify', 'func_get_args', 'call_user_func', 'real_escape_string', 'call_user_func_array', 'query',
    'fetch_array', 'registerNodeClass', 'filemtime', 'class_alias', 'ignore_user_abort', 'getrusage',
    'prev', 'hasAttribute', 'insertBefore', 'createElement', 'createFromFormat', 'normalizer_normalize',
    'getTraceAsString', 'strlen', 'gmp_strval', 'gmp_init', 'fetch_object', 'is_a',
    'func_num_args', 'ini_set', 'data_seek', 'setAttribute', 'getMessage', 'session_id',
    'getSeverity', 'options', 'bind', 'set_error_handler', 'getAttribute', 'gzinflate',
    'random_bytes', 'session_write_close', 'real_connect', 'restore_error_handler', 'mysqli_close', 'getDeclaringClass',
    'debug_backtrace', 'settype', 'getName', 'ob_get_contents', 'getallheaders', 'get_loaded_extensions',
    'putenv', 'session_set_save_handler', 'fastcgi_finish_request', 'spl_autoload_unregister', 'header_register_callback', 'set_include_path',
    'set_exception_handler', 'setlocale', 'sys_get_temp_dir', 'is_writable', 'flush', 'session_cache_limiter',
    'headers_list', 'interface_exists', 'session_register_shutdown', 'ob_get_length', 'session_name', 'gzdeflate',
    'posix_geteuid', 'ob_clean', 'get', 'shuffle', 'dirname', 'append',
    'create', 'hexdec', 'fwrite',
    'intltz_create_enumeration', 'get_current_user', 'intltz_create_default', 'date_timestamp_get', 'get_cfg_var', 'mb_chr',
    'mb_strpos', 'substr_compare', 'nl2br', 'unpack', 'stripos', 'substr_count',
    'strncasecmp', 'intltz_get_unknown', 'unixtojd', 'timezone_name_get', 'mb_str_pad', 'is_callable',
    'chop', 'array_all', 'strripos', 'easter_days', 'get_mangled_object_vars', 'strncmp',
    'array_push', 'addslashes', 'strrpos', 'array_sum', 'pack', 'mb_strcut',
    'array_product', 'get_debug_type', 'ctype_upper', 'strchr', 'basename', 'checkdate',
    'pow', 'mb_ord', 'ctype_lower', 'date_timezone_get', 'krsort', 'ctype_cntrl',
    'array_search', 'array_replace', 'date_default_timezone_get', 'array_pop', 'strpbrk', 'stristr',
    'array_shift', 'get_object_vars', 'array_pad', 'intltz_get_gmt', 'ctype_space', 'date_offset_get',
    'ctype_punct', 'array_diff', 'iptcparse', 'ctype_xdigit', 'array_filter', 'ctype_digit',
    'ctype_alpha', 'array_column', 'date_diff', 'strrchr', 'date_get_last_errors', 'quoted_printable_decode',
    'range', 'gettimeofday', 'array_replace_recursive', 'ip2long', 'timezone_offset_get', 'decbin',
    'str_word_count', 'ctype_alnum', 'mb_strwidth', 'str_repeat', 'ksort', 'strrev',
    'mb_substr_count', 'bin2hex', 'stripcslashes', 'array_map', 'is_subclass_of', 'mb_scrub',
    'get_include_path', 'base64_encode', 'bcpow', 'json_encode', 'decoct', 'http_build_query',
    'base64_decode', 'array_any', 'json_last_error_msg', 'array_reduce', 'preg_split', 'chunk_split',
    'preg_last_error', 'soundex', 'mb_encoding_aliases', 'array_fill', 'ctype_graph', 'stripslashes',
    'mb_preferred_mime_name', 'get_class_methods', 'array_slice', 'urldecode', 'mb_convert_encoding', 'strnatcmp',
    'array_intersect_assoc', 'clone', 'array_merge_recursive', 'ctype_print', 'preg_match', 'timezone_location_get',
    'array_splice', 'phpversion', 'hebrev', 'mb_decode_mimeheader', 'mb_strimwidth', 'mb_strrpos',
    'array_unshift', 'gmp_random_bits', 'str_rot13', 'mb_strrchr', 'rawurldecode', 'mb_substr',
    'easter_date', 'array_find', 'http_get_last_response_headers', 'bcdiv', 'intltz_get_tz_data_version', 'array_diff_key',
    'mb_strstr', 'array_diff_assoc', 'filter_has_var', 'parse_str', 'mt_rand', 'ucwords',
    'http_clear_last_response_headers', 'iconv_get_encoding', 'preg_match_all', 'get_exception_handler', 'inet_pton', 'mb_strtoupper',
    'quotemeta', 'array_fill_keys', 'getrandmax', 'mt_getrandmax', 'mb_list_encodings', 'vsprintf',
    'timezone_abbreviations_list', 'get_error_handler', 'urlencode', 'token_name', 'json_last_error', 'bcmul',
    'str_ireplace', 'array_intersect_key', 'array_chunk', 'hex2bin', 'mb_convert_case', 'mb_strtolower',
    'rawurlencode', 'floatval', 'unserialize', 'strspn', 'html_entity_decode', 'bccomp',
    'natsort', 'asort', 'join', 'strcasecmp', 'wordwrap', 'mb_strlen',
    'convert_uuencode', 'bcadd', 'bcsub', 'array_count_values', 'substr_replace', 'rand',
    'array_change_key_case', 'arsort', 'array_merge', 'parse_url', 'natcasesort', 'array_multisort',
    'implode', 'addcslashes', 'array_flip', 'htmlentities', 'date_timezone_set', 'intlcal_from_date_time',
    'explode', 'array_values', 'bcmod', 'strip_tags', 'intltz_from_date_time_zone', 'array_find_key',
    'jddayofweek', 'password_algos', 'mb_ucfirst', 'mb_encode_mimeheader', 'localtime', 'base_convert',
    'serialize', 'strcmp', 'array_reverse', 'mb_stripos', 'strcspn', 'preg_replace',
    'mb_convert_kana', 'strstr', 'is_soap_fault', 'array_combine', 'hash_hmac_algos', 'strnatcasecmp',
    'pi', 'rsort', 'array_keys', 'hash_equals', 'intltz_create_time_zone', 'mb_strripos',
    'getopt', 'date_date_set', 'mb_stristr', 'sort', 'getdate', 'gmp_import',
    'fnmatch', 'preg_quote', 'str_replace', 'version_compare', 'gmmktime', 'array_last',
    'array_unique', 'lcfirst', 'htmlspecialchars', 'frenchtojd', 'intlcal_create_instance', 'date_create_from_format',
    'sscanf', 'str_pad', 'juliantojd', 'mb_strrichr', 'mb_parse_str', 'mb_lcfirst',
    'date_create_immutable', 'intlcal_get_now', 'quoted_printable_encode', 'hrtime', 'date_create_immutable_from_format', 'gregoriantojd',
    'date_isodate_set', 'ucfirst', 'sha1', 'array_first', 'array_key_last', 'bcsqrt',
    'gmdate', 'array_intersect', 'array_key_first', 'fmod', 'mb_detect_encoding', 'jewishtojd',
    'preg_last_error_msg', 'timezone_version_get', 'intltz_get_id_for_windows_id', 'date_time_set', 'password_get_info', 'mb_str_split',
    'timezone_transitions_get', 'fdiv', 'md5', 'jdtojulian', 'is_numeric', 'jdtogregorian',
    'inet_ntop', 'pathinfo', 'date_create', 'crc32', 'date_parse_from_format', 'hypot',
    'fpow', 'atan2', 'hash_algos', 'levenshtein', 'date', 'jdtojewish',
    'jdmonthname', 'mktime', 'mb_get_info', 'date_timestamp_set', 'jdtofrench', 'time',
    'htmlspecialchars_decode', 'filter_var_array', 'iconv', 'str_split', 'intdiv', 'get_html_translation_table',
    'hash', 'idate', 'iconv_strlen', 'long2ip', 'iconv_mime_decode', 'iconv_mime_encode',
    'iconv_mime_decode_headers', 'intltz_get_region', 'date_format', 'date_parse', 'sprintf', 'intltz_count_equivalent_ids',
    'iconv_strpos', 'gethostname', 'localeconv', 'filter_id', 'number_format', 'iconv_strrpos',
    'microtime', 'intltz_get_iana_id', 'iconv_substr', 'similar_text', 'intltz_get_canonical_id', 'intltz_get_windows_id',
    'intltz_get_equivalent_id', 'mb_ltrim', 'gettype', 'key_exists', 'hash_hmac', 'json_decode',
    'date_sun_info', 'mb_trim', 'strpos', 'str_contains', 'mb_rtrim', 'boolval',
    'ltrim', 'str_starts_with', 'rtrim', 'str_ends_with', 'sys_getloadavg', 'strtoupper',
    'trim', 'intval', 'acosh', 'is_countable', 'sin', 'acos',
    'is_string', 'is_infinite', 'is_finite', 'rad2deg', 'is_nan', 'is_array',
    'is_float', 'exp', 'log', 'is_iterable', 'array_key_exists', 'asin',
    'is_scalar', 'array_is_list', 'deg2rad', 'cosh', 'ceil', 'dechex',
    'is_null', 'abs', 'tan', 'is_resource', 'cos', 'sqrt',
    'is_bool', 'is_int', 'in_array', 'count_chars', 'is_object', 'floor',
    'log10', 'expm1',
]
_ORDER_INDEX = {name: i for i, name in enumerate(ORDERED_FUNCS)}


# PHP script run once under C and once under candidate.
# Mode "discover": outputs JSON list of testable function specs
#   [{name, setup, call, target_n}, ...]
# Mode "screen": reads JSON specs from argv[2], runs each in a short calibrated
#   tight loop (exact same hrtime(true) + for-loop structure as perf/bench/*.php),
#   and outputs JSON {name: ns_per_op, ...}.
PROBE_PHP = r'''<?php
$mode = $argv[1] ?? 'discover';

// Prefixes and exact names of functions that have side effects, perform I/O,
// sleep, terminate the process, mutate global/engine state, or are not meaningful
// to call in a tight micro-benchmark loop.
$skip_prefixes = [
    'pcntl_', 'posix_', 'proc_', 'curl_', 'ftp_', 'socket_', 'stream_', 'mysqli_',
    'pdo_', 'sqlite_', 'pg_', 'dba_', 'shmop_', 'shm_', 'sem_', 'msg_', 'sysv', 'opcache_',
    'gc_', 'ob_', 'session_', 'header', 'http_response', 'setcookie', 'setrawcookie',
    'spl_autoload', 'libxml_', 'xml_', 'xmlwriter_', 'simplexml_', 'dom_', 'zip_',
    'gz', 'bz', 'deflate_', 'inflate_', 'zlib_', 'phar_', 'finfo_', 'mime_',
    'image', 'gd_', 'exif_', 'openssl_', 'sodium_', 'ldap_', 'imap_', 'snmp',
    'odbc_', 'oci_', 'sqlsrv_', 'mongodb_', 'redis_', 'memcached_', 'apcu_',
    'intl_', 'collator_', 'numfmt_', 'msgfmt_', 'datefmt_', 'grapheme_', 'idn_',
    'locale_', 'normalizer_', 'resourcebundle_', 'transliterator_', 'timezone_open',
    'file', 'fget', 'fput', 'fread', 'fwrite', 'fopen', 'fclose', 'fseek', 'ftell',
    'fstat', 'ftruncate', 'flock', 'fflush', 'feof', 'fpassthru', 'fscanf', 'fcsv',
    'fputcsv', 'fgetcsv', 'dir', 'opendir', 'readdir', 'closedir', 'rewinddir',
    'scandir', 'glob', 'is_file', 'is_dir', 'is_link', 'is_readable', 'is_writable',
    'is_writeable', 'is_executable', 'is_uploaded_file', 'stat', 'lstat', 'chmod',
    'chown', 'chgrp', 'lchown', 'lchgrp', 'touch', 'unlink', 'rmdir', 'mkdir',
    'rename', 'copy', 'link', 'symlink', 'readlink', 'realpath', 'umask', 'chdir',
    'chroot', 'getcwd', 'disk_', 'tempnam', 'tmpfile', 'sys_get_temp_dir',
    'move_uploaded_file', 'parse_ini_', 'readfile', 'highlight_', 'show_source',
    'php_strip_whitespace', 'ini_', 'dl', 'extension_loaded', 'get_loaded_extensions',
    'get_extension_funcs', 'assert', 'error_', 'set_error_', 'restore_error_',
    'set_exception_', 'restore_exception_', 'trigger_error', 'user_error',
    'register_', 'unregister_', 'cli_', 'sapi_', 'apache_', 'fastcgi_', 'fpm_',
    'syslog', 'openlog', 'closelog', 'mail', 'mb_internal_encoding', 'mb_language',
    'mb_http_', 'mb_regex_encoding', 'mb_substitute_character', 'mb_detect_order',
    'iconv_set_encoding', 'date_default_timezone_set', 'putenv', 'getenv',
    'setlocale', 'set_include_path', 'restore_include_path', 'set_time_limit',
    'ignore_user_abort', 'connection_', 'sleep', 'usleep', 'time_nanosleep',
    'time_sleep_until', 'exec', 'shell_exec', 'system', 'passthru', 'popen', 'pclose',
    'escapeshell', 'fsockopen', 'pfsockopen', 'gethostby', 'dns_', 'checkdnsrr',
    'getmxrr', 'getservby', 'getprotoby', 'net_get_interfaces', 'var_dump',
    'var_export', 'print_r', 'debug_', 'printf', 'vprintf', 'flush', 'phpinfo',
    'phpcredits', 'zend_version', 'php_sapi_name', 'php_uname', 'memory_',
    'getrusage', 'getmypid', 'getmyuid', 'getmygid', 'getmyinode', 'getlastmod',
    'clearstatcache', 'define', 'constant', 'class_alias', 'class_exists',
    'interface_exists', 'trait_exists', 'enum_exists', 'function_exists',
    'method_exists', 'property_exists', 'get_defined_', 'get_declared_',
    'get_included_files', 'get_required_files', 'get_resources', 'filter_input',
    'password_hash', 'password_verify', 'password_needs_rehash', 'crypt',
    'hash_file', 'hash_hmac_file', 'hash_pbkdf2', 'hash_hkdf', 'md5_file',
    'sha1_file', 'crc32_file', 'gettext', 'dgettext', 'dcgettext', 'ngettext',
    'dngettext', 'dcngettext', 'bindtextdomain', 'bind_textdomain_codeset',
    'textdomain', 'token_get_all', 'php_check_syntax', 'output_',
    'readline', 'get_browser', 'get_meta_tags', 'getimagesize',
    'xmlrpc_', 'soap_', 'pspell_', 'enchant_', 'tidy_', 'xsl_',
    'zend_', 'mb_send_mail', 'ezmlm_', 'mailparse_',
];

$skip_exact = array_flip([
    'exit', 'die', 'eval', 'echo', 'print', 'unset', 'isset', 'empty',
    'call_user_func', 'call_user_func_array', 'forward_static_call',
    'forward_static_call_array', 'extract', 'compact', 'func_get_args',
    'func_get_arg', 'func_num_args', 'get_called_class', 'get_class',
    'get_parent_class', 'sleep', 'usleep', 'flush', 'chdir', 'chroot',
    'umask', 'putenv', 'setlocale', 'header', 'headers_sent', 'headers_list',
    'header_remove', 'header_register_callback', 'show_source', 'php_ini_loaded_file',
    'php_ini_scanned_files', 'config_get_hash', 'random_bytes', 'random_int',
    'mt_srand', 'srand', 'str_shuffle', 'shuffle', 'array_rand',
    'iterator_to_array', 'iterator_count', 'iterator_apply',
    'spl_object_id', 'spl_object_hash', '_', 'bcscale',
    'use_soap_error_handler', 'mb_output_handler',
]);

// Explicit idiomatic benchmark setups for common functions whose generic
// synthesized arguments would either fail or not match real usage.
$overrides = [
    'date'             => ['', "date('Y')"],
    'gmdate'           => ['', "gmdate('Y')"],
    'idate'            => ['', "idate('Y')"],
    'strtotime'        => ['', "strtotime('2026-01-15 12:30:00')"],
    'mktime'           => ['', "mktime(12, 30, 0, 1, 15, 2026)"],
    'gmmktime'         => ['', "gmmktime(12, 30, 0, 1, 15, 2026)"],
    'checkdate'        => ['', "checkdate(2, 28, 2026)"],
    'date_parse'       => ['', "date_parse('2026-01-15 12:30:00')"],
    'preg_match'       => ['$m = null;', "preg_match('/a(b+)c/', 'xxabbbcyy', \$m)"],
    'preg_match_all'   => ['$m = null;', "preg_match_all('/a(b+)c/', 'xxabbbcyyabbc', \$m)"],
    'preg_replace'     => ['', "preg_replace('/a(b+)c/', 'X', 'xxabbbcyy')"],
    'preg_split'       => ['', "preg_split('/,+/', 'a,b,,c,d')"],
    'preg_quote'       => ['', "preg_quote('a.b+c*d?', '/')"],
    'sprintf'          => ['', "sprintf('%d-%s', \$i, 'x')"],
    'vsprintf'         => ['$a = [42, "x"];', "vsprintf('%d-%s', \$a)"],
    'sscanf'           => ['', "sscanf('42-hello', '%d-%s')"],
    'str_repeat'       => ['$s = "ab";', "str_repeat(\$s, 10)"],
    'strlen'           => ['$s = "Hello, World";', "strlen(\$s)"],
    'count'            => ['$a = [1, 2, 3, 4, 5];', "count(\$a)"],
    'sizeof'           => ['$a = [1, 2, 3, 4, 5];', "sizeof(\$a)"],
    'abs'              => ['', "abs(-\$i)"],
    'substr'           => ['$s = "Hello, World";', "substr(\$s, 2, 5)"],
    'strpos'           => ['$s = "Hello, World";', "strpos(\$s, 'W')"],
    'stripos'          => ['$s = "Hello, World";', "stripos(\$s, 'w')"],
    'strrpos'          => ['$s = "Hello, World";', "strrpos(\$s, 'o')"],
    'strripos'         => ['$s = "Hello, World";', "strripos(\$s, 'O')"],
    'str_contains'     => ['$s = "Hello, World";', "str_contains(\$s, 'World')"],
    'str_starts_with'  => ['$s = "Hello, World";', "str_starts_with(\$s, 'Hello')"],
    'str_ends_with'    => ['$s = "Hello, World";', "str_ends_with(\$s, 'World')"],
    'str_replace'      => ['$s = "Hello, World";', "str_replace('World', 'PHP', \$s)"],
    'str_ireplace'     => ['$s = "Hello, World";', "str_ireplace('world', 'PHP', \$s)"],
    'explode'          => ['$s = "a,b,c,d,e";', "explode(',', \$s)"],
    'implode'          => ['$a = ["a", "b", "c", "d", "e"];', "implode(',', \$a)"],
    'join'             => ['$a = ["a", "b", "c", "d", "e"];', "join(',', \$a)"],
    'json_encode'      => ['$a = ["a" => 1, "b" => [2, 3], "c" => "hello"];', "json_encode(\$a)"],
    'json_decode'      => ['$s = "{\"a\":1,\"b\":[2,3],\"c\":\"hello\"}";', "json_decode(\$s, true)"],
    'json_validate'    => ['$s = "{\"a\":1,\"b\":[2,3],\"c\":\"hello\"}";', "json_validate(\$s)"],
    'serialize'        => ['$a = ["a" => 1, "b" => [2, 3]];', "serialize(\$a)"],
    'unserialize'      => ['$s = serialize(["a" => 1, "b" => [2, 3]]);', "unserialize(\$s)"],
    'base64_encode'    => ['$s = "Hello, World!";', "base64_encode(\$s)"],
    'base64_decode'    => ['$s = "SGVsbG8sIFdvcmxkIQ==";', "base64_decode(\$s)"],
    'bin2hex'          => ['$s = "Hello, World";', "bin2hex(\$s)"],
    'hex2bin'          => ['$s = "48656c6c6f";', "hex2bin(\$s)"],
    'pack'             => ['', "pack('N', 42)"],
    'unpack'           => ['$s = "\x00\x00\x00\x2a";', "unpack('N', \$s)"],
    'hash'             => ['$s = "Hello, World";', "hash('sha256', \$s)"],
    'hash_hmac'        => ['$s = "Hello, World";', "hash_hmac('sha256', \$s, 'secret')"],
    'md5'              => ['$s = "Hello, World";', "md5(\$s)"],
    'sha1'             => ['$s = "Hello, World";', "sha1(\$s)"],
    'crc32'            => ['$s = "Hello, World";', "crc32(\$s)"],
    'parse_url'        => ['', "parse_url('https://example.com/a/b?x=1&y=2#top')"],
    'http_build_query' => ['$a = ["a" => "1", "b" => "hello world"];', "http_build_query(\$a)"],
    'parse_str'        => ['$out = [];', "parse_str('a=1&b=hello', \$out)"],
    'urlencode'        => ['', "urlencode('hello world & more')"],
    'urldecode'        => ['', "urldecode('hello+world+%26+more')"],
    'rawurlencode'     => ['', "rawurlencode('hello world & more')"],
    'rawurldecode'     => ['', "rawurldecode('hello%20world%20%26%20more')"],
    'htmlspecialchars' => ['', "htmlspecialchars('<a href=\"x\">y & z</a>')"],
    'htmlentities'     => ['', "htmlentities('<a href=\"x\">y & z</a>')"],
    'html_entity_decode' => ['', "html_entity_decode('&lt;a&gt;&amp;&quot;')"],
    'htmlspecialchars_decode' => ['', "htmlspecialchars_decode('&lt;a&gt;&amp;&quot;')"],
    'strip_tags'       => ['', "strip_tags('<p>Hello <b>World</b></p>')"],
    'in_array'         => ['$a = [3, 1, 2];', "in_array(2, \$a, true)"],
    'array_search'     => ['$a = [3, 1, 2];', "array_search(2, \$a, true)"],
    'array_key_exists' => ['$a = ["a" => 1, "b" => 2];', "array_key_exists('b', \$a)"],
    'array_keys'       => ['$a = ["a" => 1, "b" => 2, "c" => 3];', "array_keys(\$a)"],
    'array_values'     => ['$a = ["a" => 1, "b" => 2, "c" => 3];', "array_values(\$a)"],
    'array_merge'      => ['$a = [1, 2]; $b = [3, 4];', "array_merge(\$a, \$b)"],
    'array_slice'      => ['$a = [1, 2, 3, 4, 5];', "array_slice(\$a, 1, 3)"],
    'array_map'        => ['$a = [1, 2, 3]; $cb = static fn($x) => $x + 1;', "array_map(\$cb, \$a)"],
    'array_filter'     => ['$a = [1, 2, 3, 4]; $cb = static fn($x) => ($x & 1) === 0;', "array_filter(\$a, \$cb)"],
    'array_reduce'     => ['$a = [1, 2, 3]; $cb = static fn($c, $x) => $c + $x;', "array_reduce(\$a, \$cb, 0)"],
    'array_push'       => ['', "\$a = [1, 2, 3]; array_push(\$a, 4)"],
    'array_pop'        => ['', "\$a = [1, 2, 3]; array_pop(\$a)"],
    'array_shift'      => ['', "\$a = [1, 2, 3]; array_shift(\$a)"],
    'array_unshift'    => ['', "\$a = [1, 2, 3]; array_unshift(\$a, 0)"],
    'array_splice'     => ['', "\$a = [1, 2, 3, 4]; array_splice(\$a, 1, 2)"],
    'sort'             => ['', "\$a = [3, 1, 2]; sort(\$a)"],
    'rsort'            => ['', "\$a = [3, 1, 2]; rsort(\$a)"],
    'asort'            => ['', "\$a = [3, 1, 2]; asort(\$a)"],
    'arsort'           => ['', "\$a = [3, 1, 2]; arsort(\$a)"],
    'ksort'            => ['', "\$a = ['b' => 1, 'a' => 2]; ksort(\$a)"],
    'krsort'           => ['', "\$a = ['a' => 1, 'b' => 2]; krsort(\$a)"],
    'natsort'          => ['', "\$a = ['img12', 'img2', 'img1']; natsort(\$a)"],
    'natcasesort'      => ['', "\$a = ['Img12', 'img2', 'img1']; natcasesort(\$a)"],
    'array_multisort'  => ['', "\$a = [3, 1, 2]; array_multisort(\$a)"],
    'inet_pton'        => ['', "inet_pton('127.0.0.1')"],
    'inet_ntop'        => ['$s = "\x7f\x00\x00\x01";', "inet_ntop(\$s)"],
    'ip2long'          => ['', "ip2long('127.0.0.1')"],
    'long2ip'          => ['', "long2ip(2130706433)"],
    'version_compare'  => ['', "version_compare('8.5.0', '8.4.1')"],
    'bcadd'            => ['', "bcadd('12345.67', '89.12', 2)"],
    'bcsub'            => ['', "bcsub('12345.67', '89.12', 2)"],
    'bcmul'            => ['', "bcmul('123.45', '67.89', 2)"],
    'bcdiv'            => ['', "bcdiv('12345.67', '89.12', 4)"],
    'bcmod'            => ['', "bcmod('12345', '89')"],
    'bcpow'            => ['', "bcpow('12', '5')"],
    'bcsqrt'           => ['', "bcsqrt('12345.67', 4)"],
    'bccomp'           => ['', "bccomp('12345.67', '89.12', 2)"],
    'iconv'            => ['', "iconv('UTF-8', 'ASCII//IGNORE', 'Hello, World')"],
    'mb_convert_encoding' => ['', "mb_convert_encoding('Hello, World', 'UTF-8', 'ASCII')"],
    'mb_strlen'        => ['$s = "Hello, World";', "mb_strlen(\$s, 'UTF-8')"],
    'mb_substr'        => ['$s = "Hello, World";', "mb_substr(\$s, 2, 5, 'UTF-8')"],
    'mb_strpos'        => ['$s = "Hello, World";', "mb_strpos(\$s, 'W', 0, 'UTF-8')"],
    'mb_strtolower'    => ['$s = "Hello, World";', "mb_strtolower(\$s, 'UTF-8')"],
    'mb_strtoupper'    => ['$s = "Hello, World";', "mb_strtoupper(\$s, 'UTF-8')"],
    'filter_var'       => ['', "filter_var('user@example.com', FILTER_VALIDATE_EMAIL)"],
    'range'            => ['', "range(1, 10)"],
    'array_fill'       => ['', "array_fill(0, 10, 'x')"],
    'str_pad'          => ['', "str_pad('hi', 10, '.')"],
    'chunk_split'      => ['', "chunk_split('Hello, World', 4, '-')"],
    'wordwrap'         => ['', "wordwrap('The quick brown fox jumps over the lazy dog', 15)"],
    'number_format'    => ['', "number_format(1234567.89, 2, '.', ',')"],
    'intdiv'           => ['', "intdiv(100, 7)"],
    'fdiv'             => ['', "fdiv(100.0, 7.0)"],
    'fmod'             => ['', "fmod(100.5, 7.0)"],
    'hypot'            => ['', "hypot(3.0, 4.0)"],
    'pow'              => ['', "pow(2, 10)"],
    'base_convert'     => ['', "base_convert('ff', 16, 10)"],
    'intval'           => ['', "intval('12345')"],
    'floatval'         => ['', "floatval('123.45')"],
    'strval'           => ['', "strval(12345)"],
    'boolval'          => ['', "boolval(1)"],
];

function should_skip(string $name, array $skip_prefixes, array $skip_exact): bool {
    if (isset($skip_exact[$name])) return true;
    if (str_contains($name, '\\')) return true; // namespaced internal funcs
    foreach ($skip_prefixes as $p) {
        if (str_starts_with($name, $p)) return true;
    }
    return false;
}

function synth_arg(ReflectionParameter $p, int $idx, array &$setup_lines): ?string {
    $pname = strtolower($p->getName());
    $type = $p->getType();
    $tname = null;
    if ($type instanceof ReflectionNamedType) {
        $tname = $type->getName();
    } elseif ($type instanceof ReflectionUnionType) {
        foreach ($type->getTypes() as $sub) {
            if ($sub instanceof ReflectionNamedType && $sub->getName() !== 'null') {
                $tname = $sub->getName();
                break;
            }
        }
    }

    $expr = null;
    if ($tname === 'int') {
        $expr = ($pname === 'base' || $pname === 'from_base' || $pname === 'to_base') ? '10' : '5';
    } elseif ($tname === 'float') {
        $expr = '0.5';
    } elseif ($tname === 'bool') {
        $expr = 'true';
    } elseif ($tname === 'string') {
        if (in_array($pname, ['separator', 'delimiter', 'needle', 'characters', 'char'], true)) {
            $expr = "','";
        } elseif ($pname === 'encoding' || $pname === 'charset') {
            $expr = "'UTF-8'";
        } else {
            $expr = "'Hello, World'";
        }
    } elseif ($tname === 'array') {
        $expr = '[3, 1, 2]';
    } elseif ($tname === 'callable') {
        $expr = 'static fn($a = 0, $b = 0) => 0';
    } elseif ($tname === 'object' || $tname === 'stdClass') {
        $expr = 'new stdClass()';
    } elseif ($tname === 'DateTimeInterface' || $tname === 'DateTime') {
        $expr = "new DateTime('2026-01-15 12:30:00', new DateTimeZone('UTC'))";
    } elseif ($tname === 'DateTimeZone') {
        $expr = "new DateTimeZone('UTC')";
    } elseif ($tname === 'mixed' || $tname === null) {
        if (str_contains($pname, 'array') || str_contains($pname, 'arr') || $pname === 'haystack' || $pname === 'values') {
            $expr = '[3, 1, 2]';
        } elseif (in_array($pname, ['num', 'n', 'x', 'y', 'min', 'max', 'length', 'offset', 'count', 'codepoint', 'timestamp', 'value'], true)) {
            $expr = '5';
        } else {
            $expr = "'Hello, World'";
        }
    } else {
        return null; // specialized class/resource type
    }

    if ($p->isPassedByReference()) {
        $var = '$r' . $idx;
        $setup_lines[] = "$var = $expr;";
        return $var;
    }
    if (str_starts_with($expr, '[') || str_starts_with($expr, 'new ') || str_starts_with($expr, 'static fn')) {
        $var = '$v' . $idx;
        $setup_lines[] = "$var = $expr;";
        return $var;
    }
    return $expr;
}

function build_spec(string $name, array $overrides): ?array {
    if (isset($overrides[$name])) {
        return ['name' => $name, 'setup' => $overrides[$name][0], 'call' => $overrides[$name][1]];
    }
    try {
        $rf = new ReflectionFunction($name);
    } catch (Throwable) {
        return null;
    }
    if ($rf->isDeprecated()) {
        return null;
    }
    $req = $rf->getNumberOfRequiredParameters();
    $params = $rf->getParameters();
    $setup_lines = [];
    $args = [];
    for ($i = 0; $i < $req; $i++) {
        $arg = synth_arg($params[$i], $i, $setup_lines);
        if ($arg === null) {
            return null;
        }
        $args[] = $arg;
    }
    $call = $name . '(' . implode(', ', $args) . ')';
    return ['name' => $name, 'setup' => implode(' ', $setup_lines), 'call' => $call];
}

if ($mode === 'discover') {
    $funcs = get_defined_functions()['internal'];
    sort($funcs);
    $ok = [];
    $had_error = false;
    set_error_handler(static function () use (&$had_error) {
        $had_error = true;
        return true;
    });
    foreach ($funcs as $name) {
        if (!isset($overrides[$name]) && should_skip($name, $skip_prefixes, $skip_exact)) {
            continue;
        }
        $spec = build_spec($name, $overrides);
        if ($spec === null) {
            continue;
        }
        $had_error = false;
        $code = $spec['setup'] . ' $i = 1; ' . $spec['call'] . ';';
        ob_start();
        try {
            eval($code);
        } catch (Throwable) {
            $had_error = true;
        }
        $out = ob_get_clean();
        if (!$had_error && $out === '') {
            $ok[] = $spec;
        }
    }
    restore_error_handler();
    echo json_encode($ok), "\n";
    exit(0);
}

if ($mode === 'screen') {
    $specs = json_decode(file_get_contents($argv[2]), true);
    $results = [];
    $had_error = false;
    set_error_handler(static function () use (&$had_error) {
        $had_error = true;
        return true;
    });
    foreach ($specs as $spec) {
        $name = $spec['name'];
        $setup = $spec['setup'];
        $call = $spec['call'];
        // Build a closure running the exact tight loop so eval overhead is outside timing.
        $fn_code = "return static function(int \$n): float { $setup \$t = hrtime(true); for (\$i = 0; \$i < \$n; \$i++) { $call; } return (hrtime(true) - \$t) / \$n; };";
        $had_error = false;
        ob_start();
        try {
            $runner = eval($fn_code);
            // Warmup (enough iterations for JIT compilation) / quick check
            $ns1 = $runner(1500);
            if ($had_error) {
                ob_end_clean();
                continue;
            }
            // Calibrate to ~2ms per function (between 500 and 50,000 iters)
            $iters = (int)max(500, min(50000, (int)(2_000_000 / max(10.0, $ns1))));
            // Best of 3 quick rounds to cancel noise (zero repeats if > 5ms)
            $best = INF;
            for ($r = 0; $r < 3; $r++) {
                $ns = $runner($iters);
                if ($ns < $best) $best = $ns;
                if ($ns * $iters > 5_000_000) break;
            }
            $out = ob_get_clean();
            if (!$had_error && $out === '') {
                $results[$name] = $best;
            }
        } catch (Throwable) {
            ob_end_clean();
        }
    }
    restore_error_handler();
    echo json_encode($results), "\n";
    exit(0);
}
'''


def _run_probe(binary, mode, extra_args=(), cores=''):
    with tempfile.NamedTemporaryFile('w', suffix='.php', delete=False) as tf:
        tf.write(PROBE_PHP)
        probe_path = tf.name
    try:
        cmd = (['taskset', '-c', str(cores)] if cores else []) + [binary] + COMMON + [probe_path, mode] + list(extra_args)
        p = subprocess.run(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, timeout=60)
        if p.returncode != 0:
            raise RuntimeError(f'probe ({mode}) failed for {binary} (exit {p.returncode})')
        return json.loads(p.stdout)
    finally:
        try:
            os.unlink(probe_path)
        except OSError:
            pass


def make_virtual_script(spec, target_ns_total=60_000_000, max_ours_ns_total=150_000_000):
    """Build a virtual PHP micro-op script with the same format as perf/bench/*.php."""
    name = spec['name']
    setup = spec['setup']
    call = spec['call']
    c_ns = max(5.0, float(spec.get('c_ns', 100.0)))
    ours_ns = max(c_ns, float(spec.get('ours_ns', c_ns)))
    # Choose default $n so C takes ~60ms and candidate stays <= ~150ms.
    n_c = int(target_ns_total / c_ns)
    n_o = int(max_ours_ns_total / ours_ns)
    default_n = max(1_000, min(1_000_000, min(n_c, n_o)))
    # Round to a clean step.
    if default_n >= 100_000:
        default_n = (default_n // 50_000) * 50_000
    elif default_n >= 10_000:
        default_n = (default_n // 10_000) * 10_000
    else:
        default_n = (default_n // 1_000) * 1_000
    setup_line = f'{setup}\n' if setup else ''
    return (
        '<?php\n'
        f'$n = (int)($argv[1] ?? {default_n});\n'
        f'{setup_line}'
        '$t = hrtime(true);\n'
        f'for ($i = 0; $i < $n; $i++) {{ {call}; }}\n'
        '$e = hrtime(true) - $t;\n'
        f"printf(\"%-14s %10.1f ns/op\\n\", '{name}', $e / $n);\n"
    )


def discover_slow_funcs(cand, ref='/usr/bin/php8.5', cores='', threshold=DEFAULT_THRESHOLD):
    """Discover all testable PHP internal functions and return only those where
    candidate is slower than C by >= threshold (default 1.10x).

    Returns (slow_specs, total_testable_count) where each spec is a dict with:
      name, setup, call, c_ns, ours_ns, screen_ratio
    """
    ref_specs = _run_probe(ref, 'discover', cores=cores)
    cand_specs = _run_probe(cand, 'discover', cores=cores)
    cand_names = {s['name'] for s in cand_specs}
    common_specs = [s for s in ref_specs if s['name'] in cand_names]

    with tempfile.NamedTemporaryFile('w', suffix='.json', delete=False) as tf:
        json.dump(common_specs, tf)
        specs_path = tf.name
    try:
        ref_times = _run_probe(ref, 'screen', [specs_path], cores=cores)
        cand_times = _run_probe(cand, 'screen', [specs_path], cores=cores)
    finally:
        try:
            os.unlink(specs_path)
        except OSError:
            pass

    slow = []
    tested = 0
    for spec in common_specs:
        name = spec['name']
        if name not in ref_times or name not in cand_times:
            continue
        tested += 1
        c_ns = ref_times[name]
        o_ns = cand_times[name]
        if c_ns <= 0:
            continue
        ratio = o_ns / c_ns
        if ratio >= threshold:
            entry = dict(spec)
            entry['c_ns'] = c_ns
            entry['ours_ns'] = o_ns
            entry['screen_ratio'] = ratio
            slow.append(entry)

    slow.sort(key=lambda s: (_ORDER_INDEX.get(s['name'], len(ORDERED_FUNCS)), -s['screen_ratio']))
    return slow, tested


def main():
    args = sys.argv[1:]
    cand = None
    ref = '/usr/bin/php8.5'
    threshold = DEFAULT_THRESHOLD
    while args:
        a = args.pop(0)
        if a == '--ref':
            ref = args.pop(0)
        elif a == '--threshold':
            threshold = float(args.pop(0))
        elif not a.startswith('-') and cand is None:
            cand = os.path.abspath(a)
        else:
            print(f'timing_funcs.py: unknown argument {a}', file=sys.stderr)
            return 2
    if cand is None:
        target = os.environ.get('CARGO_TARGET_DIR') or os.path.join(ROOT, 'target')
        cand = os.path.join(os.path.abspath(target), 'release', 'php')
    ncpu = os.cpu_count() or 1
    cores = os.environ.get('CORES', f'{ncpu - 3}-{ncpu - 1}' if ncpu >= 8 else '')
    slow, tested = discover_slow_funcs(cand, ref, cores, threshold)
    names = [s['name'] for s in slow]
    print(f'# screened {tested} testable internal PHP functions; {len(slow)} slower than C by >= {threshold:.2f}x')
    print(f'SLOW_FUNCS = {names!r}\n')
    print(f"{'function':<28} {'C ns/op':>10} {'ours ns/op':>11} {'ratio':>7}")
    for s in slow:
        print(f"{s['name']:<28} {s['c_ns']:10.1f} {s['ours_ns']:11.1f} {s['screen_ratio']:7.2f}")
    return 0


if __name__ == '__main__':
    sys.exit(main())
