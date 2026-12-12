// buzzs-rust-php-project - Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// Licensed under the BSD-3-Clause, the license PHP master uses; see LICENSE.
//! Single-file applications: a `php` executable with a phar archive
//! appended runs that archive instead of reading its command line.
//!
//! `php --build <source> [-o <output>]` writes such an executable: a copy
//! of the running binary (or of `--runtime <php>`), the application as a
//! native-format phar, then a 24-byte trailer (the archive's length as a
//! little-endian `u64`, and [`MAGIC`]). With a statically linked runtime
//! (`scripts/build-static.sh`) the result needs nothing installed where
//! it runs: no PHP, no shared libraries.
//!
//! At startup [`detect`] reads the trailer of the process's own image.
//! With one, [`run`] registers the archive under the executable's path,
//! as `Phar::mapPhar()` would have found it there, and executes its stub
//! as the primary script. Every argument goes to the application as
//! `$argv`, and no php.ini is read (as under `-n`).

use std::fs::File;
use std::io::Write;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{FileExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use php_phar::phar_format::Detected;
use php_runtime::ZStr;

use crate::config::{self, Config};
use crate::{sapi, startup, Release};

/// The last 16 bytes of an executable that carries an application.
pub const MAGIC: &[u8; 16] = b"\0BUZZS-PHP-APP1\0";
/// Trailer: payload length (`u64`, little endian), then [`MAGIC`].
const TRAILER: u64 = 24;
/// The alias a built application's stub maps its archive to.
const ALIAS: &str = "app";

/// An application found in the running executable.
pub struct App {
    /// The executable's path: the archive's name, and `__FILE__` of its stub.
    pub exe: Vec<u8>,
    /// The phar archive.
    pub image: Vec<u8>,
}

/// Where the payload of `f` (a file of `len` bytes) starts and how long it
/// is; `None` for a file without the trailer.
fn payload_span(f: &File, len: u64) -> Option<(u64, u64)> {
    let mut tail = [0u8; 24];
    f.read_exact_at(&mut tail, len.checked_sub(TRAILER)?).ok()?;
    let (size, magic) = tail.split_at(8);
    if magic != MAGIC {
        return None;
    }
    let size = u64::from_le_bytes(size.try_into().ok()?);
    let start = len.checked_sub(TRAILER)?.checked_sub(size)?;
    Some((start, size))
}

/// The running executable where `/proc` is not mounted (a bare chroot or
/// container): `argv0` as a path, or looked up in `PATH` like the shell
/// did.
fn find_self(argv0: &[u8]) -> Option<PathBuf> {
    let name = path_of(argv0);
    let found = if argv0.contains(&b'/') {
        name
    } else {
        std::env::split_paths(&std::env::var_os("PATH")?)
            .map(|dir| dir.join(&name))
            .find(|p| p.is_file())?
    };
    Some(found.canonicalize().unwrap_or(found))
}

/// The application appended to the running executable, if any.
pub fn detect(argv0: Option<&[u8]>) -> Option<App> {
    let (f, path) = if let Ok(f) = File::open("/proc/self/exe") {
        (f, std::env::current_exe().ok()?)
    } else {
        let path = find_self(argv0?)?;
        (File::open(&path).ok()?, path)
    };
    let len = f.metadata().ok()?.len();
    let (start, size) = payload_span(&f, len)?;
    let mut image = vec![0u8; usize::try_from(size).ok()?];
    f.read_exact_at(&mut image, start).ok()?;
    Some(App {
        exe: path.into_os_string().into_vec(),
        image,
    })
}

/// The bytes of the php executable at `path`, without an application it
/// may already carry.
fn runtime_image(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut bytes = std::fs::read(path)?;
    let f = File::open(path)?;
    if let Some((start, _)) = payload_span(&f, bytes.len() as u64) {
        bytes.truncate(usize::try_from(start).unwrap_or(usize::MAX));
    }
    Ok(bytes)
}

/// `runtime`, `image` and the trailer, as one executable file's content.
fn assemble(mut runtime: Vec<u8>, image: &[u8]) -> Vec<u8> {
    runtime.reserve(image.len() + 24);
    runtime.extend_from_slice(image);
    runtime.extend_from_slice(&(image.len() as u64).to_le_bytes());
    runtime.extend_from_slice(MAGIC);
    runtime
}

/// The stub of a native-format phar: `image` up to and including its
/// `__HALT_COMPILER();`. Other formats (zip, tar, compressed) keep their
/// stub inside the archive and cannot be embedded.
fn stub_of<'a>(image: &'a [u8], name: &[u8]) -> Result<&'a [u8], String> {
    match php_phar::phar_format::detect(image, name, true)? {
        Detected::Phar(halt) => {
            // `halt` is the offset just past the token.
            let end = usize::try_from(halt).unwrap_or(usize::MAX).min(image.len());
            Ok(&image[..end])
        }
        _ => Err(format!(
            "\"{}\" is not a native-format phar archive (zip, tar and compressed archives cannot be embedded)",
            String::from_utf8_lossy(name)
        )),
    }
}

/// Checks that `image` is a native-format phar that parses, signature
/// included: what [`run`] later trusts.
fn validate(image: &Rc<Vec<u8>>, name: &[u8]) -> Result<(), String> {
    stub_of(image, name)?;
    match php_phar::phar_format::detect(image, name, true)? {
        Detected::Phar(halt) => {
            php_phar::phar_format::parse(Rc::clone(image), name, None, halt, 0, false).map(|_| ())
        }
        _ => Ok(()),
    }
}

/// Whether the file `name` with the content `image` is a phar.
fn is_phar(image: &[u8], name: &[u8]) -> bool {
    validate(&Rc::new(image.to_vec()), name).is_ok()
}

/// Runs the embedded application: the whole of `do_php_cli()` for an
/// executable that carries one.
pub fn run(argv: &[Vec<u8>], app: App) -> i32 {
    php_memlimit::bind_to_current_thread();
    let opts = config::Options {
        binary: Some(PathBuf::from(std::ffi::OsString::from_vec(app.exe.clone()))),
        ignore: true,
        ..config::Options::default()
    };
    let cfg = Config::load(&opts);
    for w in &cfg.warnings {
        crate::err(format!("PHP:  {w}\n").as_bytes());
    }
    if let Err(status) = startup::module_startup(&cfg) {
        return status;
    }
    crate::start_modules(&cfg);
    let mut vm = match crate::new_request_vm(&cfg) {
        Ok(vm) => vm,
        Err(status) => return status,
    };
    let php_self = argv.first().cloned().unwrap_or_else(|| app.exe.clone());
    let mut request_argv = vec![php_self.clone()];
    request_argv.extend(argv.iter().skip(1).cloned());
    vm.set_cli_args(&crate::lossy(&php_self), &request_argv[1..]);
    vm.request_info = php_sapi::RequestInfo {
        path_translated: Some(app.exe.clone()),
        argv: request_argv.clone(),
        ..php_sapi::RequestInfo::default()
    };
    sapi::register_variables(
        &mut vm,
        &sapi::Request {
            php_self: &php_self,
            script_filename: &php_self,
            argv: &request_argv,
        },
    );
    crate::request_startup(&mut vm);
    vm.script_timer();
    // The stub is compiled from a copy; the archive itself moves into the
    // phar registry, which serves `phar://` reads from it. The registry
    // lets go of an archive's image once nothing uses it and reads the
    // file again on the next use, which here would be the whole
    // executable: the reference taken now keeps the image for the request.
    let loaded = stub_of(&app.image, &app.exe)
        .map(<[u8]>::to_vec)
        .and_then(|stub| {
            // Its signature was checked when the executable was built.
            let archive = php_phar::signature::trusted(|| {
                php_phar::registry::open_from_bytes(app.image, &app.exe, None)
            })?;
            php_phar::registry::addref(&archive);
            Ok(stub)
        });
    let status = match loaded {
        Ok(stub) => {
            let r = vm.run_main(&stub, &ZStr::from(app.exe));
            vm.shutdown(r)
        }
        Err(e) => {
            crate::err(format!("Could not load the embedded application: {e}\n").as_bytes());
            vm.shutdown(Ok(())).max(255)
        }
    };
    crate::release(vm, Release::Discard);
    let status = startup::final_status(status);
    if status == 0 && sapi::stdout_failed() {
        255
    } else {
        status
    }
}

const BUILD_USAGE: &str = "\
Usage: php --build <source> [-o <output>] [--entry <file>] [--runtime <php>]

Writes a single executable that runs the application <source>:
  a directory     its files, started at --entry (default: index.php)
  a .phar file    the archive as it is (native phar format), started at its stub
  a script        that one file

  -o <output>     the executable to write (default: <source> without its
                  extension, in the current directory)
  --entry <file>  the script of a directory that starts the application
  --runtime <php> the php executable to copy (default: this one); a
                  statically linked one makes the output dependency-free
";

/// The parsed `--build` command line.
#[derive(Debug, PartialEq, Eq)]
struct BuildArgs {
    source: PathBuf,
    output: Option<PathBuf>,
    entry: Option<Vec<u8>>,
    runtime: Option<PathBuf>,
}

fn path_of(bytes: &[u8]) -> PathBuf {
    PathBuf::from(std::ffi::OsStr::from_bytes(bytes))
}

/// Parses what follows `--build`; `None` asks for the usage text.
fn parse_build(args: &[Vec<u8>]) -> Option<BuildArgs> {
    let mut source = None;
    let mut output = None;
    let mut entry = None;
    let mut runtime = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_slice() {
            b"-o" | b"--output" => output = Some(path_of(it.next()?)),
            b"--entry" => entry = Some(it.next()?.clone()),
            b"--runtime" => runtime = Some(path_of(it.next()?)),
            s if s.starts_with(b"-") || source.is_some() => return None,
            s => source = Some(path_of(s)),
        }
    }
    Some(BuildArgs {
        source: source?,
        output,
        entry,
        runtime,
    })
}

/// The PHP side of `--build`: packs `$argv[1]` (a directory or one script)
/// into the phar `$argv[2]`, whose stub starts `$argv[3]`.
const PACK: &[u8] = br#"<?php
[, $src, $out, $entry, $alias] = $argv;
try {
    $p = new Phar($out);
    $p->startBuffering();
    if (is_dir($src)) {
        $p->buildFromDirectory($src);
    } else {
        $p->addFile($src, $entry);
    }
    if (!isset($p[$entry])) {
        throw new RuntimeException("the entry script \"$entry\" is not in \"$src\"");
    }
    $p->setStub("<?php Phar::mapPhar('$alias'); require 'phar://$alias/"
        . addcslashes($entry, "'\\") . "'; __HALT_COMPILER(); ?>");
    $p->stopBuffering();
} catch (Throwable $e) {
    fwrite(STDERR, "php --build: " . $e->getMessage() . "\n");
    exit(1);
}
"#;

/// Packs a directory or a script into a phar image, through the Phar
/// class of this binary.
fn pack(source: &Path, entry: &[u8], tmp: &Path) -> Result<Vec<u8>, i32> {
    let mut opts = config::Options {
        binary: std::env::current_exe().ok(),
        ignore: true,
        ..config::Options::default()
    };
    opts.defines
        .extend(php_vm::parse_cli_define(b"phar.readonly=0"));
    // The archive is assembled in memory: an application may well be
    // larger than the default limit.
    opts.defines
        .extend(php_vm::parse_cli_define(b"memory_limit=-1"));
    let cfg = Config::load(&opts);
    startup::module_startup(&cfg)?;
    let args = [
        source.as_os_str().as_bytes().to_vec(),
        tmp.as_os_str().as_bytes().to_vec(),
        entry.to_vec(),
        ALIAS.as_bytes().to_vec(),
    ];
    let status = crate::run_snippet(&cfg, PACK, &args, false, Release::Discard);
    let image = std::fs::read(tmp);
    let _ = std::fs::remove_file(tmp);
    match image {
        Ok(image) if status == 0 => Ok(image),
        _ => Err(status.max(1)),
    }
}

/// `php --build ...`: `args` is what follows `--build`.
pub fn build(args: &[Vec<u8>]) -> i32 {
    let Some(b) = parse_build(args) else {
        crate::out(BUILD_USAGE.as_bytes());
        return 1;
    };
    let fail = |what: &str| {
        crate::err(format!("php --build: {what}\n").as_bytes());
        1
    };
    let Ok(meta) = std::fs::metadata(&b.source) else {
        return fail(&format!("cannot read \"{}\"", b.source.display()));
    };
    let output = match &b.output {
        Some(o) => o.clone(),
        None => match b
            .source
            .canonicalize()
            .ok()
            .and_then(|p| p.file_stem().map(PathBuf::from))
        {
            Some(stem) => stem,
            None => return fail("cannot derive an output name; give one with -o"),
        },
    };
    if output.is_dir() {
        return fail(&format!(
            "the output \"{}\" is a directory; give another name with -o",
            output.display()
        ));
    }
    let runtime = match b.runtime.clone().map_or_else(std::env::current_exe, Ok) {
        Ok(p) => p,
        Err(e) => return fail(&format!("cannot find the php executable: {e}")),
    };
    let runtime = match runtime_image(&runtime) {
        Ok(r) => r,
        Err(e) => return fail(&format!("cannot read \"{}\": {e}", runtime.display())),
    };
    // A phar by its name, or by its content (`composer`, installed
    // without the extension).
    let phar = if meta.is_file() {
        match std::fs::read(&b.source) {
            Ok(i)
                if b.source.extension().is_some_and(|e| e == "phar")
                    || is_phar(&i, b.source.as_os_str().as_bytes()) =>
            {
                Some(i)
            }
            Ok(_) => None,
            Err(e) => return fail(&format!("cannot read \"{}\": {e}", b.source.display())),
        }
    } else {
        None
    };
    let image = if let Some(image) = phar {
        image
    } else {
        let entry = match (&b.entry, meta.is_dir()) {
            (Some(e), _) => e.clone(),
            (None, true) => b"index.php".to_vec(),
            (None, false) => match b.source.file_name() {
                Some(n) => n.as_bytes().to_vec(),
                None => return fail("the source has no file name"),
            },
        };
        let mut tmp = output.clone().into_os_string();
        tmp.push(format!(".{}.tmp.phar", std::process::id()));
        match pack(&b.source, &entry, Path::new(&tmp)) {
            Ok(i) => i,
            Err(status) => return status,
        }
    };
    let image = Rc::new(image);
    if let Err(e) = validate(&image, b.source.as_os_str().as_bytes()) {
        return fail(&e);
    }
    let bytes = assemble(runtime, &image);
    let written = File::create(&output).and_then(|mut f| {
        f.write_all(&bytes)?;
        f.set_permissions(std::fs::Permissions::from_mode(0o755))
    });
    if let Err(e) = written {
        return fail(&format!("cannot write \"{}\": {e}", output.display()));
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(a: &[&str]) -> Vec<Vec<u8>> {
        a.iter().map(|s| s.as_bytes().to_vec()).collect()
    }

    #[test]
    fn build_args() {
        assert_eq!(
            parse_build(&args(&["app", "-o", "out", "--entry", "bin/x.php"])),
            Some(BuildArgs {
                source: PathBuf::from("app"),
                output: Some(PathBuf::from("out")),
                entry: Some(b"bin/x.php".to_vec()),
                runtime: None,
            })
        );
        assert_eq!(parse_build(&args(&[])), None);
        assert_eq!(parse_build(&args(&["a", "b"])), None);
        assert_eq!(parse_build(&args(&["a", "-o"])), None);
        assert_eq!(parse_build(&args(&["a", "--nope"])), None);
    }

    #[test]
    fn trailer_round_trip() {
        let dir = std::env::temp_dir().join(format!("php-embedded-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("exe");
        std::fs::write(&path, assemble(b"RUNTIME".to_vec(), b"PAYLOAD!")).unwrap();
        let f = File::open(&path).unwrap();
        let len = f.metadata().unwrap().len();
        assert_eq!(payload_span(&f, len), Some((7, 8)));
        // Building from an executable that carries an application takes
        // the runtime only.
        assert_eq!(runtime_image(&path).unwrap(), b"RUNTIME");
        std::fs::write(&path, b"no trailer here, just an ordinary file").unwrap();
        let f = File::open(&path).unwrap();
        assert_eq!(payload_span(&f, f.metadata().unwrap().len()), None);
        // A length that points before the file's start is not a payload.
        let mut bad = b"x".to_vec();
        bad.extend_from_slice(&1000u64.to_le_bytes());
        bad.extend_from_slice(MAGIC);
        std::fs::write(&path, &bad).unwrap();
        let f = File::open(&path).unwrap();
        assert_eq!(payload_span(&f, bad.len() as u64), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_itself_without_proc() {
        // With a slash: the path itself; without: the first hit in PATH.
        assert_eq!(
            find_self(b"/bin/sh"),
            Path::new("/bin/sh").canonicalize().ok()
        );
        let sh = find_self(b"sh").unwrap();
        assert!(sh.is_file());
        assert_eq!(find_self(b"no-such-program-anywhere"), None);
    }

    #[test]
    fn stub_ends_at_halt() {
        let image = b"<?php echo 1; __HALT_COMPILER(); ?>\r\nbinary";
        assert_eq!(
            stub_of(image, b"x").unwrap(),
            b"<?php echo 1; __HALT_COMPILER();"
        );
        assert!(stub_of(b"PK\x03\x04 a zip archive, long enough to scan", b"x").is_err());
        // A script that merely halts the compiler is not an archive.
        assert!(!is_phar(image, b"x"));
        assert!(!is_phar(b"<?php echo 'an ordinary script';\n", b"x"));
    }
}
