// Consolidated memlimit integration test suite (all 20 php_memlimit allocator tests in 1 binary).
#![allow(
    dead_code,
    unused_imports,
    unused_macros,
    clippy::all,
    clippy::pedantic
)]

php_memlimit::install_global_allocator!();

static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

thread_local! {
    static HELD: std::cell::OnceCell<std::sync::MutexGuard<'static, ()>> =
        const { std::cell::OnceCell::new() };
}

/// Lets no other test run beside the calling one, until its thread has ended:
/// what the tables of the thread free then would show in the figures of the
/// next test. To be called before anything else.
pub(crate) fn lock() {
    HELD.with(|held| {
        held.get_or_init(|| LOCK.lock().unwrap_or_else(|e| e.into_inner()));
    });
}

#[path = "../../php-ext-pcre/tests"]
mod php_ext_pcre_tests {
    mod memory;
}

#[path = "../../php-ext-streams/tests"]
mod php_ext_streams_tests {
    mod memory_stream_usage;
    mod stream_resource_usage;
}

#[path = "../../php-memlimit/tests"]
mod php_memlimit_tests {
    mod global;
    mod hard_ceiling;
    mod huge_pages;
    mod kept;
    mod threads;
}

#[path = "../../php-vm/tests"]
mod php_vm_tests {
    #[macro_use]
    pub(crate) mod common;
    mod array_literals;
    mod builtin_arg_differential;
    mod builtin_args_pool;
    mod call_memory;
    mod compile_footprint;
    mod delayed_oom;
    mod lazy_memory;
    mod native_call_protocol;
    mod object_reuse;
    mod oom_line;
    mod oom_output;
    mod serialize_memory;
    mod string_append_memory;
}
