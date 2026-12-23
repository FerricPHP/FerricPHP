// Derived from php-src Zend/zend_vm_opcodes.h, Zend/zend_vm_opcodes.c, Zend/zend_compile.h. Similarity metric to original: 77%
//   Copyright © Zend Technologies Ltd., a subsidiary company of Perforce Software, Inc., and Contributors.
//   Authors: Andi Gutmans <andi@php.net>, Zeev Suraski <zeev@php.net>, Dmitry Stogov <dmitry@php.net>
// Rust port: Copyright (c) 2025-2026 David Buzz <davidbuzz@gmail.com>
// SPDX-License-Identifier: BSD-3-Clause

//! The op as C lays it out (`struct _zend_op`), its operand types
//! (`IS_UNUSED` .. `IS_CV`) and the opcode numbers of
//! `Zend/zend_vm_opcodes.h` (ALIGNING_DATA.md, step 3).

/// `znode_op` on x86-64 (`ZEND_USE_ABS_CONST_ADDR` and
/// `ZEND_USE_ABS_JMP_ADDR` 0): one 32-bit word, read as the operand kind
/// says: `constant` (a byte offset from the op to its literal,
/// `RT_CONSTANT`), `var` (a byte offset from the frame to its slot,
/// `EX_VAR`), `num`, or `jmp_offset` (a byte offset from the op).
pub type ZnodeOp = u32;

/// `struct _zend_op`: 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ZendOp {
    /// `handler`: the specialised handler the op runs.
    pub handler: usize,
    /// `op1`.
    pub op1: ZnodeOp,
    /// `op2`.
    pub op2: ZnodeOp,
    /// `result`.
    pub result: ZnodeOp,
    /// `extended_value`.
    pub extended_value: u32,
    /// `lineno`.
    pub lineno: u32,
    /// `opcode` (`ZEND_*` below).
    pub opcode: u8,
    /// `op1_type` (`IS_*` below).
    pub op1_type: u8,
    /// `op2_type`.
    pub op2_type: u8,
    /// `result_type`.
    pub result_type: u8,
}

// `struct _zend_op` as `scripts/c_layout.c` measures it on x86-64.
#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(size_of::<ZendOp>() == 32);
    assert!(std::mem::offset_of!(ZendOp, handler) == 0);
    assert!(std::mem::offset_of!(ZendOp, op1) == 8);
    assert!(std::mem::offset_of!(ZendOp, op2) == 12);
    assert!(std::mem::offset_of!(ZendOp, result) == 16);
    assert!(std::mem::offset_of!(ZendOp, extended_value) == 20);
    assert!(std::mem::offset_of!(ZendOp, lineno) == 24);
    assert!(std::mem::offset_of!(ZendOp, opcode) == 28);
    assert!(std::mem::offset_of!(ZendOp, op1_type) == 29);
    assert!(std::mem::offset_of!(ZendOp, op2_type) == 30);
    assert!(std::mem::offset_of!(ZendOp, result_type) == 31);
};

/// `IS_UNUSED`: no operand.
pub const IS_UNUSED: u8 = 0;
/// `IS_CONST`: a literal.
pub const IS_CONST: u8 = 1 << 0;
/// `IS_TMP_VAR`: a temporary.
pub const IS_TMP_VAR: u8 = 1 << 1;
/// `IS_VAR`: a temporary that may hold an indirection.
pub const IS_VAR: u8 = 1 << 2;
/// `IS_CV`: a compiled variable.
pub const IS_CV: u8 = 1 << 3;
/// `IS_SMART_BRANCH_JMPZ`: a comparison's result consumed by the
/// `ZEND_JMPZ` after it, which the comparison makes itself.
pub const IS_SMART_BRANCH_JMPZ: u8 = 1 << 4;
/// `IS_SMART_BRANCH_JMPNZ`: likewise for a `ZEND_JMPNZ`.
pub const IS_SMART_BRANCH_JMPNZ: u8 = 1 << 5;

/// The opcode numbers (`Zend/zend_vm_opcodes.h`).
#[allow(missing_docs)]
pub mod op {
    pub const NOP: u8 = 0;
    pub const ADD: u8 = 1;
    pub const SUB: u8 = 2;
    pub const MUL: u8 = 3;
    pub const DIV: u8 = 4;
    pub const MOD: u8 = 5;
    pub const SL: u8 = 6;
    pub const SR: u8 = 7;
    pub const CONCAT: u8 = 8;
    pub const BW_OR: u8 = 9;
    pub const BW_AND: u8 = 10;
    pub const BW_XOR: u8 = 11;
    pub const POW: u8 = 12;
    pub const BW_NOT: u8 = 13;
    pub const BOOL_NOT: u8 = 14;
    pub const BOOL_XOR: u8 = 15;
    pub const IS_IDENTICAL: u8 = 16;
    pub const IS_NOT_IDENTICAL: u8 = 17;
    pub const IS_EQUAL: u8 = 18;
    pub const IS_NOT_EQUAL: u8 = 19;
    pub const IS_SMALLER: u8 = 20;
    pub const IS_SMALLER_OR_EQUAL: u8 = 21;
    pub const ASSIGN: u8 = 22;
    pub const ASSIGN_DIM: u8 = 23;
    pub const ASSIGN_OBJ: u8 = 24;
    pub const ASSIGN_STATIC_PROP: u8 = 25;
    pub const ASSIGN_OP: u8 = 26;
    pub const ASSIGN_DIM_OP: u8 = 27;
    pub const ASSIGN_OBJ_OP: u8 = 28;
    pub const ASSIGN_STATIC_PROP_OP: u8 = 29;
    pub const ASSIGN_REF: u8 = 30;
    pub const QM_ASSIGN: u8 = 31;
    pub const ASSIGN_OBJ_REF: u8 = 32;
    pub const ASSIGN_STATIC_PROP_REF: u8 = 33;
    pub const PRE_INC: u8 = 34;
    pub const PRE_DEC: u8 = 35;
    pub const POST_INC: u8 = 36;
    pub const POST_DEC: u8 = 37;
    pub const PRE_INC_STATIC_PROP: u8 = 38;
    pub const PRE_DEC_STATIC_PROP: u8 = 39;
    pub const POST_INC_STATIC_PROP: u8 = 40;
    pub const POST_DEC_STATIC_PROP: u8 = 41;
    pub const JMP: u8 = 42;
    pub const JMPZ: u8 = 43;
    pub const JMPNZ: u8 = 44;
    pub const JMPZ_EX: u8 = 46;
    pub const JMPNZ_EX: u8 = 47;
    pub const CASE: u8 = 48;
    pub const CHECK_VAR: u8 = 49;
    pub const SEND_VAR_NO_REF_EX: u8 = 50;
    pub const CAST: u8 = 51;
    pub const BOOL: u8 = 52;
    pub const FAST_CONCAT: u8 = 53;
    pub const ROPE_INIT: u8 = 54;
    pub const ROPE_ADD: u8 = 55;
    pub const ROPE_END: u8 = 56;
    pub const BEGIN_SILENCE: u8 = 57;
    pub const END_SILENCE: u8 = 58;
    pub const INIT_FCALL_BY_NAME: u8 = 59;
    pub const DO_FCALL: u8 = 60;
    pub const INIT_FCALL: u8 = 61;
    pub const RETURN: u8 = 62;
    pub const RECV: u8 = 63;
    pub const RECV_INIT: u8 = 64;
    pub const SEND_VAL: u8 = 65;
    pub const SEND_VAR_EX: u8 = 66;
    pub const SEND_REF: u8 = 67;
    pub const NEW: u8 = 68;
    pub const INIT_NS_FCALL_BY_NAME: u8 = 69;
    pub const FREE: u8 = 70;
    pub const INIT_ARRAY: u8 = 71;
    pub const ADD_ARRAY_ELEMENT: u8 = 72;
    pub const INCLUDE_OR_EVAL: u8 = 73;
    pub const UNSET_VAR: u8 = 74;
    pub const UNSET_DIM: u8 = 75;
    pub const UNSET_OBJ: u8 = 76;
    pub const FE_RESET_R: u8 = 77;
    pub const FE_FETCH_R: u8 = 78;
    pub const FETCH_R: u8 = 80;
    pub const FETCH_DIM_R: u8 = 81;
    pub const FETCH_OBJ_R: u8 = 82;
    pub const FETCH_W: u8 = 83;
    pub const FETCH_DIM_W: u8 = 84;
    pub const FETCH_OBJ_W: u8 = 85;
    pub const FETCH_RW: u8 = 86;
    pub const FETCH_DIM_RW: u8 = 87;
    pub const FETCH_OBJ_RW: u8 = 88;
    pub const FETCH_IS: u8 = 89;
    pub const FETCH_DIM_IS: u8 = 90;
    pub const FETCH_OBJ_IS: u8 = 91;
    pub const FETCH_FUNC_ARG: u8 = 92;
    pub const FETCH_DIM_FUNC_ARG: u8 = 93;
    pub const FETCH_OBJ_FUNC_ARG: u8 = 94;
    pub const FETCH_UNSET: u8 = 95;
    pub const FETCH_DIM_UNSET: u8 = 96;
    pub const FETCH_OBJ_UNSET: u8 = 97;
    pub const FETCH_LIST_R: u8 = 98;
    pub const FETCH_CONSTANT: u8 = 99;
    pub const CHECK_FUNC_ARG: u8 = 100;
    pub const EXT_STMT: u8 = 101;
    pub const EXT_FCALL_BEGIN: u8 = 102;
    pub const EXT_FCALL_END: u8 = 103;
    pub const EXT_NOP: u8 = 104;
    pub const TICKS: u8 = 105;
    pub const SEND_VAR_NO_REF: u8 = 106;
    pub const CATCH: u8 = 107;
    pub const THROW: u8 = 108;
    pub const FETCH_CLASS: u8 = 109;
    pub const CLONE: u8 = 110;
    pub const RETURN_BY_REF: u8 = 111;
    pub const INIT_METHOD_CALL: u8 = 112;
    pub const INIT_STATIC_METHOD_CALL: u8 = 113;
    pub const ISSET_ISEMPTY_VAR: u8 = 114;
    pub const ISSET_ISEMPTY_DIM_OBJ: u8 = 115;
    pub const SEND_VAL_EX: u8 = 116;
    pub const SEND_VAR: u8 = 117;
    pub const INIT_USER_CALL: u8 = 118;
    pub const SEND_ARRAY: u8 = 119;
    pub const SEND_USER: u8 = 120;
    pub const STRLEN: u8 = 121;
    pub const DEFINED: u8 = 122;
    pub const TYPE_CHECK: u8 = 123;
    pub const VERIFY_RETURN_TYPE: u8 = 124;
    pub const FE_RESET_RW: u8 = 125;
    pub const FE_FETCH_RW: u8 = 126;
    pub const FE_FREE: u8 = 127;
    pub const INIT_DYNAMIC_CALL: u8 = 128;
    pub const DO_ICALL: u8 = 129;
    pub const DO_UCALL: u8 = 130;
    pub const DO_FCALL_BY_NAME: u8 = 131;
    pub const PRE_INC_OBJ: u8 = 132;
    pub const PRE_DEC_OBJ: u8 = 133;
    pub const POST_INC_OBJ: u8 = 134;
    pub const POST_DEC_OBJ: u8 = 135;
    pub const ECHO: u8 = 136;
    pub const OP_DATA: u8 = 137;
    pub const INSTANCEOF: u8 = 138;
    pub const GENERATOR_CREATE: u8 = 139;
    pub const MAKE_REF: u8 = 140;
    pub const DECLARE_FUNCTION: u8 = 141;
    pub const DECLARE_LAMBDA_FUNCTION: u8 = 142;
    pub const DECLARE_CONST: u8 = 143;
    pub const DECLARE_CLASS: u8 = 144;
    pub const DECLARE_CLASS_DELAYED: u8 = 145;
    pub const DECLARE_ANON_CLASS: u8 = 146;
    pub const ADD_ARRAY_UNPACK: u8 = 147;
    pub const ISSET_ISEMPTY_PROP_OBJ: u8 = 148;
    pub const HANDLE_EXCEPTION: u8 = 149;
    pub const USER_OPCODE: u8 = 150;
    pub const ASSERT_CHECK: u8 = 151;
    pub const JMP_SET: u8 = 152;
    pub const UNSET_CV: u8 = 153;
    pub const ISSET_ISEMPTY_CV: u8 = 154;
    pub const FETCH_LIST_W: u8 = 155;
    pub const SEPARATE: u8 = 156;
    pub const FETCH_CLASS_NAME: u8 = 157;
    pub const CALL_TRAMPOLINE: u8 = 158;
    pub const DISCARD_EXCEPTION: u8 = 159;
    pub const YIELD: u8 = 160;
    pub const GENERATOR_RETURN: u8 = 161;
    pub const FAST_CALL: u8 = 162;
    pub const FAST_RET: u8 = 163;
    pub const RECV_VARIADIC: u8 = 164;
    pub const SEND_UNPACK: u8 = 165;
    pub const YIELD_FROM: u8 = 166;
    pub const COPY_TMP: u8 = 167;
    pub const BIND_GLOBAL: u8 = 168;
    pub const COALESCE: u8 = 169;
    pub const SPACESHIP: u8 = 170;
    pub const FUNC_NUM_ARGS: u8 = 171;
    pub const FUNC_GET_ARGS: u8 = 172;
    pub const FETCH_STATIC_PROP_R: u8 = 173;
    pub const FETCH_STATIC_PROP_W: u8 = 174;
    pub const FETCH_STATIC_PROP_RW: u8 = 175;
    pub const FETCH_STATIC_PROP_IS: u8 = 176;
    pub const FETCH_STATIC_PROP_FUNC_ARG: u8 = 177;
    pub const FETCH_STATIC_PROP_UNSET: u8 = 178;
    pub const UNSET_STATIC_PROP: u8 = 179;
    pub const ISSET_ISEMPTY_STATIC_PROP: u8 = 180;
    pub const FETCH_CLASS_CONSTANT: u8 = 181;
    pub const BIND_LEXICAL: u8 = 182;
    pub const BIND_STATIC: u8 = 183;
    pub const FETCH_THIS: u8 = 184;
    pub const SEND_FUNC_ARG: u8 = 185;
    pub const ISSET_ISEMPTY_THIS: u8 = 186;
    pub const SWITCH_LONG: u8 = 187;
    pub const SWITCH_STRING: u8 = 188;
    pub const IN_ARRAY: u8 = 189;
    pub const COUNT: u8 = 190;
    pub const GET_CLASS: u8 = 191;
    pub const GET_CALLED_CLASS: u8 = 192;
    pub const GET_TYPE: u8 = 193;
    pub const ARRAY_KEY_EXISTS: u8 = 194;
    pub const MATCH: u8 = 195;
    pub const CASE_STRICT: u8 = 196;
    pub const MATCH_ERROR: u8 = 197;
    pub const JMP_NULL: u8 = 198;
    pub const CHECK_UNDEF_ARGS: u8 = 199;
    pub const FETCH_GLOBALS: u8 = 200;
    pub const VERIFY_NEVER_TYPE: u8 = 201;
    pub const CALLABLE_CONVERT: u8 = 202;
    pub const BIND_INIT_STATIC_OR_JMP: u8 = 203;
    pub const FRAMELESS_ICALL_0: u8 = 204;
    pub const FRAMELESS_ICALL_1: u8 = 205;
    pub const FRAMELESS_ICALL_2: u8 = 206;
    pub const FRAMELESS_ICALL_3: u8 = 207;
    pub const JMP_FRAMELESS: u8 = 208;
    pub const INIT_PARENT_PROPERTY_HOOK_CALL: u8 = 209;
    pub const DECLARE_ATTRIBUTED_CONST: u8 = 210;
    pub const TYPE_ASSERT: u8 = 211;
    pub const CALLABLE_CONVERT_PARTIAL: u8 = 212;
    pub const SEND_PLACEHOLDER: u8 = 213;
    /// Internal optimizer superinstruction: fused `FETCH_DIM_IS(CV, k1) -> T0`
    /// + `ISSET_ISEMPTY_DIM_OBJ(T0, k2)` with `k2` in the following `OP_DATA`.
    /// Never emitted when `opcache.opt_debug_level != 0`.
    pub const ISSET_ISEMPTY_DIM2: u8 = 214;
}

/// `ZEND_VM_LAST_OPCODE`.
pub const LAST_OPCODE: u8 = 213;

use crate::vm_stack::{ExecuteData, CALL_FRAME_SLOT};
use php_runtime::Value;

/// `EX_NUM_TO_VAR(n)`: the byte offset from the frame of its `n`th slot
/// (a compiled variable's, then a temporary's: `ZEND_CALL_VAR_NUM`).
#[must_use]
pub const fn ex_num_to_var(n: u32) -> u32 {
    // (A frame's slots are a few thousand at most: the offset fits.)
    #[allow(clippy::cast_possible_truncation)]
    {
        ((CALL_FRAME_SLOT as u32) + n) * (size_of::<Value>() as u32)
    }
}

/// `EX_VAR_TO_NUM(var)`: the slot number of a byte offset from the frame.
#[must_use]
pub const fn ex_var_to_num(var: u32) -> u32 {
    #[allow(clippy::cast_possible_truncation)]
    {
        var / (size_of::<Value>() as u32) - (CALL_FRAME_SLOT as u32)
    }
}

/// `ZEND_CALL_VAR(ex, var)` (`EX_VAR`): the slot at byte offset `var` from
/// the frame.
///
/// # Safety
/// `ex` is a frame whose block holds the slot `var` names.
#[inline(always)]
#[allow(clippy::inline_always)] // one add, every operand read
#[allow(clippy::cast_ptr_alignment)] // slots are 16-byte aligned in the block
#[must_use]
pub unsafe fn ex_var(ex: *mut ExecuteData, var: u32) -> *mut Value {
    // SAFETY: the caller's.
    unsafe { ex.cast::<u8>().add(var as usize).cast::<Value>() }
}

/// `RT_CONSTANT(opline, node)`: the literal at signed byte offset `node`
/// from the op (`pass_two` lays the literals out after the ops).
///
/// # Safety
/// `opline` is an op of an op array whose literal `node` addresses.
#[inline(always)]
#[allow(clippy::inline_always)] // one add, every literal read
#[allow(clippy::cast_ptr_alignment)] // literals are 16-byte aligned after the ops
#[allow(clippy::cast_possible_wrap)] // the offset is signed, as C reads it
#[must_use]
pub unsafe fn rt_constant(opline: *const ZendOp, node: ZnodeOp) -> *const Value {
    // SAFETY: the caller's.
    unsafe {
        opline
            .cast::<u8>()
            .offset(node as i32 as isize)
            .cast::<Value>()
    }
}

/// `OP_JMP_ADDR(opline, node)` (`ZEND_OFFSET_TO_OPLINE`): the op at signed
/// byte offset `node` from `opline`.
///
/// # Safety
/// `opline` is an op of an op array whose op `node` addresses.
#[inline(always)]
#[allow(clippy::inline_always)] // one add, every jump
#[allow(clippy::cast_possible_wrap)] // the offset is signed, as C reads it
#[must_use]
pub unsafe fn op_jmp_addr(opline: *const ZendOp, node: ZnodeOp) -> *const ZendOp {
    // SAFETY: the caller's.
    unsafe {
        opline
            .cast::<u8>()
            .offset(node as i32 as isize)
            .cast::<ZendOp>()
    }
}

/// The value operand `node` of type `T` names, for reading
/// (`_get_zval_ptr(op_type, node, BP_VAR_R)`, as `zend_vm_gen.php`
/// specialises it per type: a literal, a temporary's slot, a compiled
/// variable's slot). `None` for a compiled variable that is undefined: the
/// handler then raises `zval_undefined_cv`'s warning (it needs the VM)
/// and reads `EG(uninitialized_zval)`, `null`. `IS_UNUSED` has no value.
///
/// # Safety
/// `ex` is the frame `opline` runs in, and `node` an operand of `opline`
/// of type `T`.
#[inline(always)]
#[allow(clippy::inline_always)] // specialised away per operand type
#[must_use]
pub unsafe fn get_zval_ptr_r<const T: u8>(
    ex: *mut ExecuteData,
    opline: *const ZendOp,
    node: ZnodeOp,
) -> Option<*const Value> {
    // SAFETY: the caller's.
    unsafe {
        match T {
            IS_CONST => Some(rt_constant(opline, node)),
            IS_TMP_VAR | IS_VAR => Some(ex_var(ex, node)),
            IS_CV => {
                let v = ex_var(ex, node);
                if (*v).is_undef() {
                    std::hint::cold_path();
                    None
                } else {
                    Some(v)
                }
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vm_stack::VmStack;

    /// An op and, 16-byte aligned after it, its literals: `pass_two`'s
    /// layout, which `RT_CONSTANT` reads relative to the op.
    #[repr(C, align(16))]
    struct OpsAndLiterals {
        ops: [ZendOp; 2],
        literals: [Value; 2],
    }

    fn op(opcode: u8) -> ZendOp {
        ZendOp {
            handler: 0,
            op1: 0,
            op2: 0,
            result: 0,
            extended_value: 0,
            lineno: 1,
            opcode,
            op1_type: IS_UNUSED,
            op2_type: IS_UNUSED,
            result_type: IS_UNUSED,
        }
    }

    #[test]
    fn opcode_numbers_are_cs() {
        // `Zend/zend_vm_opcodes.h`.
        assert_eq!(op::NOP, 0);
        assert_eq!(op::ADD, 1);
        assert_eq!(op::JMP, 42);
        assert_eq!(op::INIT_FCALL, 61);
        assert_eq!(op::RETURN, 62);
        assert_eq!(op::DO_UCALL, 130);
        assert_eq!(LAST_OPCODE, 213);
    }

    #[test]
    fn slot_offsets_are_cs() {
        // `EX_NUM_TO_VAR`: the header is 5 slots, each 16 bytes.
        assert_eq!(ex_num_to_var(0), 80);
        assert_eq!(ex_num_to_var(3), 128);
        assert_eq!(ex_var_to_num(128), 3);
    }

    #[test]
    fn constants_jumps_and_slots_are_read_as_c_reads_them() {
        let mut block = Box::new(OpsAndLiterals {
            ops: [op(op::QM_ASSIGN), op(op::JMP)],
            literals: [Value::Int(42), Value::Int(7)],
        });
        let base = std::ptr::addr_of!(block.ops[0]);
        let lit1 = std::ptr::addr_of!(block.literals[1]);
        // The second op's constant: its literal's byte offset from it.
        let second = std::ptr::addr_of!(block.ops[1]);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        // SAFETY: both point into `block`.
        let off = unsafe { lit1.cast::<u8>().offset_from(second.cast::<u8>()) } as u32;
        block.ops[1].op1 = off;
        block.ops[1].op1_type = IS_CONST;
        // A jump back from the second op to the first.
        block.ops[1].op2 = (-32i32).cast_unsigned();
        let second = std::ptr::addr_of!(block.ops[1]);
        // SAFETY: the op and what its operands name are in `block`.
        unsafe {
            assert_eq!((*rt_constant(second, off)).as_int(), Some(7));
            assert_eq!(op_jmp_addr(second, block.ops[1].op2), base);
        }
        // A frame with a defined and an undefined compiled variable.
        let mut stack = VmStack::new();
        let ex = stack.push_call_frame(CALL_FRAME_SLOT + 2, 0, std::ptr::null(), 0, 0);
        // SAFETY: the frame has room for two variables, written before they
        // are read; it is freed once, last.
        unsafe {
            std::ptr::write(ex_var(ex, ex_num_to_var(0)), Value::Int(5));
            std::ptr::write(ex_var(ex, ex_num_to_var(1)), Value::UNDEF);
            let cv0 = get_zval_ptr_r::<IS_CV>(ex, second, ex_num_to_var(0));
            assert_eq!(cv0.and_then(|p| (*p).as_int()), Some(5));
            assert!(get_zval_ptr_r::<IS_CV>(ex, second, ex_num_to_var(1)).is_none());
            let k = get_zval_ptr_r::<IS_CONST>(ex, second, off);
            assert_eq!(k.and_then(|p| (*p).as_int()), Some(7));
            stack.free_call_frame(ex);
        }
    }
}

/// `zend_vm_opcodes_names` (`Zend/zend_vm_opcodes.c`): each opcode's name,
/// `None` for a number without an opcode.
pub const OPCODE_NAMES: [Option<&str>; 214] = [
    Some("ZEND_NOP"),
    Some("ZEND_ADD"),
    Some("ZEND_SUB"),
    Some("ZEND_MUL"),
    Some("ZEND_DIV"),
    Some("ZEND_MOD"),
    Some("ZEND_SL"),
    Some("ZEND_SR"),
    Some("ZEND_CONCAT"),
    Some("ZEND_BW_OR"),
    Some("ZEND_BW_AND"),
    Some("ZEND_BW_XOR"),
    Some("ZEND_POW"),
    Some("ZEND_BW_NOT"),
    Some("ZEND_BOOL_NOT"),
    Some("ZEND_BOOL_XOR"),
    Some("ZEND_IS_IDENTICAL"),
    Some("ZEND_IS_NOT_IDENTICAL"),
    Some("ZEND_IS_EQUAL"),
    Some("ZEND_IS_NOT_EQUAL"),
    Some("ZEND_IS_SMALLER"),
    Some("ZEND_IS_SMALLER_OR_EQUAL"),
    Some("ZEND_ASSIGN"),
    Some("ZEND_ASSIGN_DIM"),
    Some("ZEND_ASSIGN_OBJ"),
    Some("ZEND_ASSIGN_STATIC_PROP"),
    Some("ZEND_ASSIGN_OP"),
    Some("ZEND_ASSIGN_DIM_OP"),
    Some("ZEND_ASSIGN_OBJ_OP"),
    Some("ZEND_ASSIGN_STATIC_PROP_OP"),
    Some("ZEND_ASSIGN_REF"),
    Some("ZEND_QM_ASSIGN"),
    Some("ZEND_ASSIGN_OBJ_REF"),
    Some("ZEND_ASSIGN_STATIC_PROP_REF"),
    Some("ZEND_PRE_INC"),
    Some("ZEND_PRE_DEC"),
    Some("ZEND_POST_INC"),
    Some("ZEND_POST_DEC"),
    Some("ZEND_PRE_INC_STATIC_PROP"),
    Some("ZEND_PRE_DEC_STATIC_PROP"),
    Some("ZEND_POST_INC_STATIC_PROP"),
    Some("ZEND_POST_DEC_STATIC_PROP"),
    Some("ZEND_JMP"),
    Some("ZEND_JMPZ"),
    Some("ZEND_JMPNZ"),
    None,
    Some("ZEND_JMPZ_EX"),
    Some("ZEND_JMPNZ_EX"),
    Some("ZEND_CASE"),
    Some("ZEND_CHECK_VAR"),
    Some("ZEND_SEND_VAR_NO_REF_EX"),
    Some("ZEND_CAST"),
    Some("ZEND_BOOL"),
    Some("ZEND_FAST_CONCAT"),
    Some("ZEND_ROPE_INIT"),
    Some("ZEND_ROPE_ADD"),
    Some("ZEND_ROPE_END"),
    Some("ZEND_BEGIN_SILENCE"),
    Some("ZEND_END_SILENCE"),
    Some("ZEND_INIT_FCALL_BY_NAME"),
    Some("ZEND_DO_FCALL"),
    Some("ZEND_INIT_FCALL"),
    Some("ZEND_RETURN"),
    Some("ZEND_RECV"),
    Some("ZEND_RECV_INIT"),
    Some("ZEND_SEND_VAL"),
    Some("ZEND_SEND_VAR_EX"),
    Some("ZEND_SEND_REF"),
    Some("ZEND_NEW"),
    Some("ZEND_INIT_NS_FCALL_BY_NAME"),
    Some("ZEND_FREE"),
    Some("ZEND_INIT_ARRAY"),
    Some("ZEND_ADD_ARRAY_ELEMENT"),
    Some("ZEND_INCLUDE_OR_EVAL"),
    Some("ZEND_UNSET_VAR"),
    Some("ZEND_UNSET_DIM"),
    Some("ZEND_UNSET_OBJ"),
    Some("ZEND_FE_RESET_R"),
    Some("ZEND_FE_FETCH_R"),
    None,
    Some("ZEND_FETCH_R"),
    Some("ZEND_FETCH_DIM_R"),
    Some("ZEND_FETCH_OBJ_R"),
    Some("ZEND_FETCH_W"),
    Some("ZEND_FETCH_DIM_W"),
    Some("ZEND_FETCH_OBJ_W"),
    Some("ZEND_FETCH_RW"),
    Some("ZEND_FETCH_DIM_RW"),
    Some("ZEND_FETCH_OBJ_RW"),
    Some("ZEND_FETCH_IS"),
    Some("ZEND_FETCH_DIM_IS"),
    Some("ZEND_FETCH_OBJ_IS"),
    Some("ZEND_FETCH_FUNC_ARG"),
    Some("ZEND_FETCH_DIM_FUNC_ARG"),
    Some("ZEND_FETCH_OBJ_FUNC_ARG"),
    Some("ZEND_FETCH_UNSET"),
    Some("ZEND_FETCH_DIM_UNSET"),
    Some("ZEND_FETCH_OBJ_UNSET"),
    Some("ZEND_FETCH_LIST_R"),
    Some("ZEND_FETCH_CONSTANT"),
    Some("ZEND_CHECK_FUNC_ARG"),
    Some("ZEND_EXT_STMT"),
    Some("ZEND_EXT_FCALL_BEGIN"),
    Some("ZEND_EXT_FCALL_END"),
    Some("ZEND_EXT_NOP"),
    Some("ZEND_TICKS"),
    Some("ZEND_SEND_VAR_NO_REF"),
    Some("ZEND_CATCH"),
    Some("ZEND_THROW"),
    Some("ZEND_FETCH_CLASS"),
    Some("ZEND_CLONE"),
    Some("ZEND_RETURN_BY_REF"),
    Some("ZEND_INIT_METHOD_CALL"),
    Some("ZEND_INIT_STATIC_METHOD_CALL"),
    Some("ZEND_ISSET_ISEMPTY_VAR"),
    Some("ZEND_ISSET_ISEMPTY_DIM_OBJ"),
    Some("ZEND_SEND_VAL_EX"),
    Some("ZEND_SEND_VAR"),
    Some("ZEND_INIT_USER_CALL"),
    Some("ZEND_SEND_ARRAY"),
    Some("ZEND_SEND_USER"),
    Some("ZEND_STRLEN"),
    Some("ZEND_DEFINED"),
    Some("ZEND_TYPE_CHECK"),
    Some("ZEND_VERIFY_RETURN_TYPE"),
    Some("ZEND_FE_RESET_RW"),
    Some("ZEND_FE_FETCH_RW"),
    Some("ZEND_FE_FREE"),
    Some("ZEND_INIT_DYNAMIC_CALL"),
    Some("ZEND_DO_ICALL"),
    Some("ZEND_DO_UCALL"),
    Some("ZEND_DO_FCALL_BY_NAME"),
    Some("ZEND_PRE_INC_OBJ"),
    Some("ZEND_PRE_DEC_OBJ"),
    Some("ZEND_POST_INC_OBJ"),
    Some("ZEND_POST_DEC_OBJ"),
    Some("ZEND_ECHO"),
    Some("ZEND_OP_DATA"),
    Some("ZEND_INSTANCEOF"),
    Some("ZEND_GENERATOR_CREATE"),
    Some("ZEND_MAKE_REF"),
    Some("ZEND_DECLARE_FUNCTION"),
    Some("ZEND_DECLARE_LAMBDA_FUNCTION"),
    Some("ZEND_DECLARE_CONST"),
    Some("ZEND_DECLARE_CLASS"),
    Some("ZEND_DECLARE_CLASS_DELAYED"),
    Some("ZEND_DECLARE_ANON_CLASS"),
    Some("ZEND_ADD_ARRAY_UNPACK"),
    Some("ZEND_ISSET_ISEMPTY_PROP_OBJ"),
    Some("ZEND_HANDLE_EXCEPTION"),
    Some("ZEND_USER_OPCODE"),
    Some("ZEND_ASSERT_CHECK"),
    Some("ZEND_JMP_SET"),
    Some("ZEND_UNSET_CV"),
    Some("ZEND_ISSET_ISEMPTY_CV"),
    Some("ZEND_FETCH_LIST_W"),
    Some("ZEND_SEPARATE"),
    Some("ZEND_FETCH_CLASS_NAME"),
    Some("ZEND_CALL_TRAMPOLINE"),
    Some("ZEND_DISCARD_EXCEPTION"),
    Some("ZEND_YIELD"),
    Some("ZEND_GENERATOR_RETURN"),
    Some("ZEND_FAST_CALL"),
    Some("ZEND_FAST_RET"),
    Some("ZEND_RECV_VARIADIC"),
    Some("ZEND_SEND_UNPACK"),
    Some("ZEND_YIELD_FROM"),
    Some("ZEND_COPY_TMP"),
    Some("ZEND_BIND_GLOBAL"),
    Some("ZEND_COALESCE"),
    Some("ZEND_SPACESHIP"),
    Some("ZEND_FUNC_NUM_ARGS"),
    Some("ZEND_FUNC_GET_ARGS"),
    Some("ZEND_FETCH_STATIC_PROP_R"),
    Some("ZEND_FETCH_STATIC_PROP_W"),
    Some("ZEND_FETCH_STATIC_PROP_RW"),
    Some("ZEND_FETCH_STATIC_PROP_IS"),
    Some("ZEND_FETCH_STATIC_PROP_FUNC_ARG"),
    Some("ZEND_FETCH_STATIC_PROP_UNSET"),
    Some("ZEND_UNSET_STATIC_PROP"),
    Some("ZEND_ISSET_ISEMPTY_STATIC_PROP"),
    Some("ZEND_FETCH_CLASS_CONSTANT"),
    Some("ZEND_BIND_LEXICAL"),
    Some("ZEND_BIND_STATIC"),
    Some("ZEND_FETCH_THIS"),
    Some("ZEND_SEND_FUNC_ARG"),
    Some("ZEND_ISSET_ISEMPTY_THIS"),
    Some("ZEND_SWITCH_LONG"),
    Some("ZEND_SWITCH_STRING"),
    Some("ZEND_IN_ARRAY"),
    Some("ZEND_COUNT"),
    Some("ZEND_GET_CLASS"),
    Some("ZEND_GET_CALLED_CLASS"),
    Some("ZEND_GET_TYPE"),
    Some("ZEND_ARRAY_KEY_EXISTS"),
    Some("ZEND_MATCH"),
    Some("ZEND_CASE_STRICT"),
    Some("ZEND_MATCH_ERROR"),
    Some("ZEND_JMP_NULL"),
    Some("ZEND_CHECK_UNDEF_ARGS"),
    Some("ZEND_FETCH_GLOBALS"),
    Some("ZEND_VERIFY_NEVER_TYPE"),
    Some("ZEND_CALLABLE_CONVERT"),
    Some("ZEND_BIND_INIT_STATIC_OR_JMP"),
    Some("ZEND_FRAMELESS_ICALL_0"),
    Some("ZEND_FRAMELESS_ICALL_1"),
    Some("ZEND_FRAMELESS_ICALL_2"),
    Some("ZEND_FRAMELESS_ICALL_3"),
    Some("ZEND_JMP_FRAMELESS"),
    Some("ZEND_INIT_PARENT_PROPERTY_HOOK_CALL"),
    Some("ZEND_DECLARE_ATTRIBUTED_CONST"),
    Some("ZEND_TYPE_ASSERT"),
    Some("ZEND_CALLABLE_CONVERT_PARTIAL"),
    Some("ZEND_SEND_PLACEHOLDER"),
];

/// `zend_get_opcode_name`.
#[must_use]
pub fn zend_get_opcode_name(opcode: u8) -> Option<&'static str> {
    OPCODE_NAMES.get(usize::from(opcode)).copied().flatten()
}

/// `zend_get_opcode_id`: the first opcode whose name starts with `name`
/// (`strncmp` over the given length); `None` for C's
/// `ZEND_VM_LAST_OPCODE + 1`.
#[must_use]
pub fn zend_get_opcode_id(name: &[u8]) -> Option<u8> {
    OPCODE_NAMES[..OPCODE_NAMES.len() - 1]
        .iter()
        .position(|n| n.is_some_and(|n| n.as_bytes().starts_with(name)))
        .and_then(|i| u8::try_from(i).ok())
}

/// `zend_vm_opcodes_flags`: what each opcode's operands and
/// `extended_value` hold (`ZEND_VM_OP_*`, `ZEND_VM_EXT_*` below).
pub const OPCODE_FLAGS: [u32; 214] = [
    0x0000_0000,
    0x0000_0b0b,
    0x0000_0b0b,
    0x8000_0b0b,
    0x0000_0303,
    0x0000_0b0b,
    0x0000_0b0b,
    0x0000_0b0b,
    0x4000_0303,
    0x8000_0b0b,
    0x8000_0b0b,
    0x8000_0b0b,
    0x0000_0303,
    0x0000_000b,
    0x0000_0003,
    0x8000_0303,
    0x8000_0303,
    0x8000_0303,
    0x8000_0303,
    0x8000_0303,
    0x0000_0b0b,
    0x0000_0b0b,
    0x0000_0301,
    0x0000_6301,
    0x0004_0351,
    0x0004_0000,
    0x0400_0301,
    0x0400_6301,
    0x0400_0351,
    0x0400_0000,
    0x0b00_0101,
    0x0000_0003,
    0x0b04_0351,
    0x0b04_0000,
    0x0000_0001,
    0x0000_0001,
    0x0000_0001,
    0x0000_0001,
    0x0004_0000,
    0x0004_0000,
    0x0004_0000,
    0x0004_0000,
    0x0000_0020,
    0x0000_2003,
    0x0000_2003,
    0x0000_0000,
    0x0000_2003,
    0x0000_2003,
    0x0000_0301,
    0x0000_0101,
    0x0000_1301,
    0x0700_0003,
    0x0000_0003,
    0x0000_0303,
    0x0100_0301,
    0x0100_0301,
    0x0100_0301,
    0x0000_0000,
    0x0000_0001,
    0x0104_0300,
    0x0000_0000,
    0x0104_0310,
    0x0000_0003,
    0x0000_0110,
    0x0000_0310,
    0x0000_1307,
    0x0000_1301,
    0x0000_1301,
    0x0100_a173,
    0x0104_0300,
    0x0000_4005,
    0x0018_6303,
    0x0010_6303,
    0x0800_0003,
    0x0001_0107,
    0x0000_0301,
    0x0004_0351,
    0x0000_2003,
    0x0300_0001,
    0x0000_0000,
    0x0001_0103,
    0x0000_0307,
    0x0004_0357,
    0x0001_0103,
    0x0000_6301,
    0x0064_0351,
    0x0001_0103,
    0x0000_6301,
    0x0004_0351,
    0x0001_0103,
    0x0000_0307,
    0x0004_0357,
    0x0001_0103,
    0x0000_6303,
    0x0024_0353,
    0x0001_0103,
    0x0000_0301,
    0x0004_0351,
    0x0000_030b,
    0x0004_0391,
    0x0000_1301,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x0100_0000,
    0x0000_1301,
    0x0204_2003,
    0x0000_0003,
    0x0004_0371,
    0x0000_0053,
    0x0b00_0003,
    0x0104_0353,
    0x0104_8373,
    0x0003_0103,
    0x0002_0303,
    0x0000_1303,
    0x0000_1301,
    0x0100_0303,
    0x0100_0000,
    0x0000_1003,
    0x0000_0003,
    0x0004_0003,
    0x0900_0003,
    0x0000_0103,
    0x0000_2003,
    0x0300_0001,
    0x0000_4005,
    0x0100_0300,
    0x0000_0000,
    0x0000_0000,
    0x0000_0000,
    0x0004_0351,
    0x0004_0351,
    0x0004_0351,
    0x0004_0351,
    0x0000_0003,
    0x0000_0000,
    0x0004_7301,
    0x0000_0000,
    0x0000_0101,
    0x0000_1000,
    0x0104_1001,
    0x0000_0303,
    0x0000_0003,
    0x0000_0303,
    0x0004_0000,
    0x0000_0000,
    0x0006_0353,
    0x0000_0000,
    0x0000_0000,
    0x0000_2000,
    0x0000_2003,
    0x0000_0101,
    0x0002_0101,
    0x0000_0301,
    0x0000_0101,
    0x0000_0071,
    0x0000_0000,
    0x0000_0000,
    0x0b00_0303,
    0x0000_0003,
    0x0000_0020,
    0x0000_3000,
    0x0000_0110,
    0x0000_0000,
    0x0000_0003,
    0x0000_0105,
    0x0004_0301,
    0x0000_2003,
    0x0000_0303,
    0x0000_0101,
    0x0000_0103,
    0x0004_7000,
    0x0064_7000,
    0x0004_7000,
    0x0004_7000,
    0x0024_7000,
    0x0004_7000,
    0x0004_0000,
    0x0006_7000,
    0x0004_0b73,
    0x0010_0101,
    0x0010_0001,
    0x0000_0101,
    0x0000_1301,
    0x0000_0101,
    0x0300_030b,
    0x0300_030b,
    0x0100_0303,
    0x0000_0103,
    0x0000_0103,
    0x0000_0101,
    0x0000_0103,
    0x0000_0303,
    0x0300_030b,
    0x0000_0301,
    0x0000_010b,
    0x0000_2003,
    0x0000_0101,
    0x0000_0101,
    0x0000_0101,
    0x0104_0101,
    0x0000_2001,
    0x0000_0101,
    0x0000_0100,
    0x0000_0000,
    0x0000_0000,
    0x0104_2003,
    0x0100_1103,
    0x0100_0303,
    0x0100_0003,
    0x0100_0303,
    0x0000_1301,
];

/// `zend_get_opcode_flags` (0 past `ZEND_VM_LAST_OPCODE`, where C
/// answers for `ZEND_NOP`).
#[must_use]
pub fn zend_get_opcode_flags(opcode: u8) -> u32 {
    OPCODE_FLAGS.get(usize::from(opcode)).copied().unwrap_or(0)
}

/// `ZEND_VM_OP_SPEC`.
pub const ZEND_VM_OP_SPEC: u32 = 0x0000_0001;
/// `ZEND_VM_OP_CONST`.
pub const ZEND_VM_OP_CONST: u32 = 0x0000_0002;
/// `ZEND_VM_OP_TMPVAR`.
pub const ZEND_VM_OP_TMPVAR: u32 = 0x0000_0004;
/// `ZEND_VM_OP_TMPVARCV`.
pub const ZEND_VM_OP_TMPVARCV: u32 = 0x0000_0008;
/// `ZEND_VM_OP_MASK`.
pub const ZEND_VM_OP_MASK: u32 = 0x0000_00f0;
/// `ZEND_VM_OP_NUM`.
pub const ZEND_VM_OP_NUM: u32 = 0x0000_0010;
/// `ZEND_VM_OP_JMP_ADDR`.
pub const ZEND_VM_OP_JMP_ADDR: u32 = 0x0000_0020;
/// `ZEND_VM_OP_TRY_CATCH`.
pub const ZEND_VM_OP_TRY_CATCH: u32 = 0x0000_0030;
/// `ZEND_VM_OP_LOOP_END`.
pub const ZEND_VM_OP_LOOP_END: u32 = 0x0000_0040;
/// `ZEND_VM_OP_THIS`.
pub const ZEND_VM_OP_THIS: u32 = 0x0000_0050;
/// `ZEND_VM_OP_NEXT`.
pub const ZEND_VM_OP_NEXT: u32 = 0x0000_0060;
/// `ZEND_VM_OP_CLASS_FETCH`.
pub const ZEND_VM_OP_CLASS_FETCH: u32 = 0x0000_0070;
/// `ZEND_VM_OP_CONSTRUCTOR`.
pub const ZEND_VM_OP_CONSTRUCTOR: u32 = 0x0000_0080;
/// `ZEND_VM_OP_CONST_FETCH`.
pub const ZEND_VM_OP_CONST_FETCH: u32 = 0x0000_0090;
/// `ZEND_VM_OP_CACHE_SLOT`.
pub const ZEND_VM_OP_CACHE_SLOT: u32 = 0x0000_00a0;
/// `ZEND_VM_EXT_VAR_FETCH`.
pub const ZEND_VM_EXT_VAR_FETCH: u32 = 0x0001_0000;
/// `ZEND_VM_EXT_ISSET`.
pub const ZEND_VM_EXT_ISSET: u32 = 0x0002_0000;
/// `ZEND_VM_EXT_CACHE_SLOT`.
pub const ZEND_VM_EXT_CACHE_SLOT: u32 = 0x0004_0000;
/// `ZEND_VM_EXT_ARRAY_INIT`.
pub const ZEND_VM_EXT_ARRAY_INIT: u32 = 0x0008_0000;
/// `ZEND_VM_EXT_REF`.
pub const ZEND_VM_EXT_REF: u32 = 0x0010_0000;
/// `ZEND_VM_EXT_FETCH_REF`.
pub const ZEND_VM_EXT_FETCH_REF: u32 = 0x0020_0000;
/// `ZEND_VM_EXT_DIM_WRITE`.
pub const ZEND_VM_EXT_DIM_WRITE: u32 = 0x0040_0000;
/// `ZEND_VM_EXT_MASK`.
pub const ZEND_VM_EXT_MASK: u32 = 0x0f00_0000;
/// `ZEND_VM_EXT_NUM`.
pub const ZEND_VM_EXT_NUM: u32 = 0x0100_0000;
/// `ZEND_VM_EXT_LAST_CATCH`.
pub const ZEND_VM_EXT_LAST_CATCH: u32 = 0x0200_0000;
/// `ZEND_VM_EXT_JMP_ADDR`.
pub const ZEND_VM_EXT_JMP_ADDR: u32 = 0x0300_0000;
/// `ZEND_VM_EXT_OP`.
pub const ZEND_VM_EXT_OP: u32 = 0x0400_0000;
/// `ZEND_VM_EXT_TYPE`.
pub const ZEND_VM_EXT_TYPE: u32 = 0x0700_0000;
/// `ZEND_VM_EXT_EVAL`.
pub const ZEND_VM_EXT_EVAL: u32 = 0x0800_0000;
/// `ZEND_VM_EXT_TYPE_MASK`.
pub const ZEND_VM_EXT_TYPE_MASK: u32 = 0x0900_0000;
/// `ZEND_VM_EXT_SRC`.
pub const ZEND_VM_EXT_SRC: u32 = 0x0b00_0000;
/// `ZEND_VM_NO_CONST_CONST`.
pub const ZEND_VM_NO_CONST_CONST: u32 = 0x4000_0000;
/// `ZEND_VM_COMMUTATIVE`.
pub const ZEND_VM_COMMUTATIVE: u32 = 0x8000_0000;

/// `ZEND_VM_OP1_FLAGS`.
#[must_use]
pub const fn zend_vm_op1_flags(flags: u32) -> u32 {
    flags & 0xff
}

/// `ZEND_VM_OP2_FLAGS`.
#[must_use]
pub const fn zend_vm_op2_flags(flags: u32) -> u32 {
    (flags >> 8) & 0xff
}
