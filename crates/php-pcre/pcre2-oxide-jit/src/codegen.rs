//! From a program to machine code in executable memory.

use std::cell::RefCell;
use std::panic::{self, AssertUnwindSafe};
use std::sync::OnceLock;

use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::Function;
use cranelift_codegen::isa::OwnedTargetIsa;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use pcre2_oxide::raw::internal::{FirstUnits, NativeCode, Program, RealCode};
use pcre2_oxide::raw::PCRE2_ANCHORED;

use crate::call::JitCode;
use crate::emit::{self, Newline};
use crate::exec::ExecMemory;
use crate::JitError;

/// The code generator for the host, made once. `None` when Cranelift does
/// not know the host.
pub(crate) fn isa() -> Option<&'static OwnedTargetIsa> {
    static ISA: OnceLock<Option<OwnedTargetIsa>> = OnceLock::new();
    ISA.get_or_init(|| {
        let mut flags = settings::builder();
        // The optimizer gave code of the same speed and took 30 to 40
        // percent longer to compile.
        flags.set("opt_level", "none").ok()?;
        // The verifier checks the IR of each function, which debug builds
        // pay for.
        let verify = if cfg!(debug_assertions) {
            "true"
        } else {
            "false"
        };
        flags.set("enable_verifier", verify).ok()?;
        cranelift_native::builder()
            .ok()?
            .finish(settings::Flags::new(flags))
            .ok()
    })
    .as_ref()
}

// php-pcre: the thread keeps one `Context` from a pattern to the next, as
// Cranelift advises, so that the register allocator and the passes before it
// keep their buffers.
thread_local! {
    static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) };
}

/// php-pcre: frees the kept `Context`; whether there was one.
pub(crate) fn release_context() -> bool {
    CONTEXT.with(|cell| {
        cell.try_borrow_mut()
            .is_ok_and(|mut kept| kept.take().is_some())
    })
}

/// Compiles one function into executable memory. The code calls nothing
/// by name, so it has no relocations. Cranelift panics on some invalid IR
/// in place of an error, and a bug of the emitter must leave the pattern
/// on the interpreter, so a panic becomes an error. A build with
/// `panic = "abort"` ends the process there.
pub(crate) fn assemble(isa: &OwnedTargetIsa, func: Function) -> Result<ExecMemory, JitError> {
    // (A panic leaves a new `Context` in the place of the kept one.)
    let compiled = CONTEXT.with(|cell| {
        let mut kept = cell.try_borrow_mut().ok();
        let mut own = None;
        let ctx = match kept.as_deref_mut() {
            Some(ctx) => ctx.get_or_insert_with(Context::new),
            None => own.insert(Context::new()),
        };
        ctx.clear();
        ctx.func = func;
        let compiled = panic::catch_unwind(AssertUnwindSafe(|| {
            let code = ctx
                .compile(&**isa, &mut ControlPlane::default())
                .map_err(|e| JitError::Codegen(format!("{:?}", e.inner)))?;
            if !code.buffer.relocs().is_empty() {
                return Err(JitError::Codegen("the code has relocations".into()));
            }
            Ok(code.code_buffer().to_vec())
        }));
        match compiled {
            Ok(_) => {
                ctx.clear();
                emit::keep_function(std::mem::replace(&mut ctx.func, Function::new()));
            }
            Err(_) => *ctx = Context::new(),
        }
        compiled
    });
    let bytes = compiled.map_err(|_| JitError::Codegen("Cranelift panicked".into()))??;
    ExecMemory::new(&bytes).ok_or(JitError::Memory)
}

/// The native code of `program`, made from `re`. A program with an
/// instruction that the emitter does not cover stays on the interpreter.
#[allow(unsafe_code)]
pub(crate) fn compile(re: RealCode<'_, u8>, program: &Program) -> Result<NativeCode, JitError> {
    let isa = isa().ok_or(JitError::Unsupported)?;
    let convention = u32::from(re.header.newline_convention);
    let newline = Newline::of_convention(convention).ok_or(JitError::Unsupported)?;
    let tables = &re.tables[..];
    // The code of the second scheme runs only on the direct way, so a
    // pattern whose matches never take it gets that of the first one.
    let two = match program.takes_direct_way(re) {
        true => {
            let single = re.overall_options & PCRE2_ANCHORED != 0;
            emit::second(isa, program, newline, tables, single)
        }
        false => None,
    };
    let (func, second) = match two {
        Some(two) => (two.func, Some(two.needs)),
        None => {
            let func = emit::function(isa, program, newline).ok_or(JitError::Unsupported)?;
            (func, None)
        }
    };
    let mem = assemble(isa, func)?;
    let mut maps = program.classes().to_vec();
    if let FirstUnits::Map(map) = program.first() {
        maps.push(map);
    }
    maps.extend_from_slice(program.runs().0);
    // php-pcre: the code reads a map as a bit of a byte for each code unit.
    let tables: Box<[[u8; 256]]> = maps
        .chunks(8)
        .map(|maps| {
            std::array::from_fn(|c| {
                let bits = maps.iter().map(|map| map[c / 8] >> (c % 8) & 1);
                bits.rev().fold(0, |byte, bit| byte << 1 | bit)
            })
        })
        .collect();
    // SAFETY: the emitter made the code from `program`. Its classes, the
    // map of the first code units and those of the runs after them are the
    // maps of the code, and its tests above 255 are the tests of the code.
    let native = unsafe { JitCode::new(mem, tables, program.tests().into(), second) };
    Ok(NativeCode::new(program, Box::new(native)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cranelift_codegen::ir::{types, AbiParam, InstBuilder, Signature, UserFuncName};
    use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};

    /// A function that adds `n` to its argument, as a test of the path to
    /// executable memory.
    pub(crate) fn add(isa: &OwnedTargetIsa, n: i64) -> ExecMemory {
        let mut sig = Signature::new(isa.default_call_conv());
        sig.params.push(AbiParam::new(types::I64));
        sig.returns.push(AbiParam::new(types::I64));
        let mut func = Function::with_name_signature(UserFuncName::default(), sig);
        let mut fctx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut func, &mut fctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let x = b.block_params(entry)[0];
        let sum = b.ins().iadd_imm_s(x, n);
        b.ins().return_(&[sum]);
        b.seal_all_blocks();
        b.finalize(isa.frontend_config());
        assemble(isa, func).unwrap()
    }

    #[test]
    fn the_host_has_a_code_generator() {
        assert!(isa().is_some());
    }

    #[test]
    fn invalid_ir_is_an_error_of_the_code_generator() {
        let isa = isa().unwrap();
        // Cranelift panics on a function with no blocks.
        let mut sig = Signature::new(isa.default_call_conv());
        sig.returns.push(AbiParam::new(types::I64));
        let func = Function::with_name_signature(UserFuncName::default(), sig);
        assert!(matches!(assemble(isa, func), Err(JitError::Codegen(_))));
    }
}
