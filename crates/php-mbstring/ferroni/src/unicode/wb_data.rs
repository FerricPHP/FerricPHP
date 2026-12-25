// Word Break data of Oniguruma 6.9.9 (Unicode 15.1.0, unicode_wb_data.c), written by
// crates/php-mbstring/gen/gen_ferroni_unicode.py; do not edit.
// (PATCH (php-mbstring, PATCHES.md 3): ferroni's own tables are Unicode 18.0.0.)
//   Copyright (c) 2016-2023  K.Kosako (unicode_property_data.c, unicode_fold_data.c,
//   unicode_egcb_data.c, unicode_wb_data.c)
//   All rights reserved.
// SPDX-License-Identifier: BSD-2-Clause

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum WbType {
    Any = 0,
    ALetter = 1,
    CR = 2,
    DoubleQuote = 3,
    Extend = 4,
    ExtendNumLet = 5,
    Format = 6,
    HebrewLetter = 7,
    Katakana = 8,
    LF = 9,
    MidLetter = 10,
    MidNum = 11,
    MidNumLet = 12,
    Newline = 13,
    Numeric = 14,
    RegionalIndicator = 15,
    SingleQuote = 16,
    WSegSpace = 17,
    ZWJ = 18,
}

pub struct WbRange {
    pub start: u32,
    pub end: u32,
    pub prop: WbType,
}

pub static WB_RANGES: [WbRange; 1052] = [
    WbRange {
        start: 0x00000a,
        end: 0x00000a,
        prop: WbType::LF,
    },
    WbRange {
        start: 0x00000b,
        end: 0x00000c,
        prop: WbType::Newline,
    },
    WbRange {
        start: 0x00000d,
        end: 0x00000d,
        prop: WbType::CR,
    },
    WbRange {
        start: 0x000020,
        end: 0x000020,
        prop: WbType::WSegSpace,
    },
    WbRange {
        start: 0x000022,
        end: 0x000022,
        prop: WbType::DoubleQuote,
    },
    WbRange {
        start: 0x000027,
        end: 0x000027,
        prop: WbType::SingleQuote,
    },
    WbRange {
        start: 0x00002c,
        end: 0x00002c,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00002e,
        end: 0x00002e,
        prop: WbType::MidNumLet,
    },
    WbRange {
        start: 0x000030,
        end: 0x000039,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00003a,
        end: 0x00003a,
        prop: WbType::MidLetter,
    },
    WbRange {
        start: 0x00003b,
        end: 0x00003b,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x000041,
        end: 0x00005a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00005f,
        end: 0x00005f,
        prop: WbType::ExtendNumLet,
    },
    WbRange {
        start: 0x000061,
        end: 0x00007a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000085,
        end: 0x000085,
        prop: WbType::Newline,
    },
    WbRange {
        start: 0x0000aa,
        end: 0x0000aa,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0000ad,
        end: 0x0000ad,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x0000b5,
        end: 0x0000b5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0000b7,
        end: 0x0000b7,
        prop: WbType::MidLetter,
    },
    WbRange {
        start: 0x0000ba,
        end: 0x0000ba,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0000c0,
        end: 0x0000d6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0000d8,
        end: 0x0000f6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0000f8,
        end: 0x0002d7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0002de,
        end: 0x0002ff,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000300,
        end: 0x00036f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000370,
        end: 0x000374,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000376,
        end: 0x000377,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00037a,
        end: 0x00037d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00037e,
        end: 0x00037e,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00037f,
        end: 0x00037f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000386,
        end: 0x000386,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000387,
        end: 0x000387,
        prop: WbType::MidLetter,
    },
    WbRange {
        start: 0x000388,
        end: 0x00038a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00038c,
        end: 0x00038c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00038e,
        end: 0x0003a1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0003a3,
        end: 0x0003f5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0003f7,
        end: 0x000481,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000483,
        end: 0x000489,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00048a,
        end: 0x00052f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000531,
        end: 0x000556,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000559,
        end: 0x00055c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00055e,
        end: 0x00055e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00055f,
        end: 0x00055f,
        prop: WbType::MidLetter,
    },
    WbRange {
        start: 0x000560,
        end: 0x000588,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000589,
        end: 0x000589,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00058a,
        end: 0x00058a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000591,
        end: 0x0005bd,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0005bf,
        end: 0x0005bf,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0005c1,
        end: 0x0005c2,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0005c4,
        end: 0x0005c5,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0005c7,
        end: 0x0005c7,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0005d0,
        end: 0x0005ea,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x0005ef,
        end: 0x0005f2,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x0005f3,
        end: 0x0005f3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0005f4,
        end: 0x0005f4,
        prop: WbType::MidLetter,
    },
    WbRange {
        start: 0x000600,
        end: 0x000605,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00060c,
        end: 0x00060d,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x000610,
        end: 0x00061a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00061c,
        end: 0x00061c,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x000620,
        end: 0x00064a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00064b,
        end: 0x00065f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000660,
        end: 0x000669,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00066b,
        end: 0x00066b,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00066c,
        end: 0x00066c,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00066e,
        end: 0x00066f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000670,
        end: 0x000670,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000671,
        end: 0x0006d3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0006d5,
        end: 0x0006d5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0006d6,
        end: 0x0006dc,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0006dd,
        end: 0x0006dd,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0006df,
        end: 0x0006e4,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0006e5,
        end: 0x0006e6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0006e7,
        end: 0x0006e8,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0006ea,
        end: 0x0006ed,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0006ee,
        end: 0x0006ef,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0006f0,
        end: 0x0006f9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0006fa,
        end: 0x0006fc,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0006ff,
        end: 0x0006ff,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00070f,
        end: 0x000710,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000711,
        end: 0x000711,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000712,
        end: 0x00072f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000730,
        end: 0x00074a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00074d,
        end: 0x0007a5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0007a6,
        end: 0x0007b0,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0007b1,
        end: 0x0007b1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0007c0,
        end: 0x0007c9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0007ca,
        end: 0x0007ea,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0007eb,
        end: 0x0007f3,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0007f4,
        end: 0x0007f5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0007f8,
        end: 0x0007f8,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x0007fa,
        end: 0x0007fa,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0007fd,
        end: 0x0007fd,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000800,
        end: 0x000815,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000816,
        end: 0x000819,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00081a,
        end: 0x00081a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00081b,
        end: 0x000823,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000824,
        end: 0x000824,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000825,
        end: 0x000827,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000828,
        end: 0x000828,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000829,
        end: 0x00082d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000840,
        end: 0x000858,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000859,
        end: 0x00085b,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000860,
        end: 0x00086a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000870,
        end: 0x000887,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000889,
        end: 0x00088e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000890,
        end: 0x000891,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000898,
        end: 0x00089f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0008a0,
        end: 0x0008c9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0008ca,
        end: 0x0008e1,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0008e2,
        end: 0x0008e2,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0008e3,
        end: 0x000903,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000904,
        end: 0x000939,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00093a,
        end: 0x00093c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00093d,
        end: 0x00093d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00093e,
        end: 0x00094f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000950,
        end: 0x000950,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000951,
        end: 0x000957,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000958,
        end: 0x000961,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000962,
        end: 0x000963,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000966,
        end: 0x00096f,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000971,
        end: 0x000980,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000981,
        end: 0x000983,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000985,
        end: 0x00098c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00098f,
        end: 0x000990,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000993,
        end: 0x0009a8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009aa,
        end: 0x0009b0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009b2,
        end: 0x0009b2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009b6,
        end: 0x0009b9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009bc,
        end: 0x0009bc,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0009bd,
        end: 0x0009bd,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009be,
        end: 0x0009c4,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0009c7,
        end: 0x0009c8,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0009cb,
        end: 0x0009cd,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0009ce,
        end: 0x0009ce,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009d7,
        end: 0x0009d7,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0009dc,
        end: 0x0009dd,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009df,
        end: 0x0009e1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009e2,
        end: 0x0009e3,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0009e6,
        end: 0x0009ef,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0009f0,
        end: 0x0009f1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009fc,
        end: 0x0009fc,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0009fe,
        end: 0x0009fe,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a01,
        end: 0x000a03,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a05,
        end: 0x000a0a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a0f,
        end: 0x000a10,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a13,
        end: 0x000a28,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a2a,
        end: 0x000a30,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a32,
        end: 0x000a33,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a35,
        end: 0x000a36,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a38,
        end: 0x000a39,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a3c,
        end: 0x000a3c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a3e,
        end: 0x000a42,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a47,
        end: 0x000a48,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a4b,
        end: 0x000a4d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a51,
        end: 0x000a51,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a59,
        end: 0x000a5c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a5e,
        end: 0x000a5e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a66,
        end: 0x000a6f,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000a70,
        end: 0x000a71,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a72,
        end: 0x000a74,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a75,
        end: 0x000a75,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a81,
        end: 0x000a83,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000a85,
        end: 0x000a8d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a8f,
        end: 0x000a91,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000a93,
        end: 0x000aa8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000aaa,
        end: 0x000ab0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000ab2,
        end: 0x000ab3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000ab5,
        end: 0x000ab9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000abc,
        end: 0x000abc,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000abd,
        end: 0x000abd,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000abe,
        end: 0x000ac5,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000ac7,
        end: 0x000ac9,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000acb,
        end: 0x000acd,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000ad0,
        end: 0x000ad0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000ae0,
        end: 0x000ae1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000ae2,
        end: 0x000ae3,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000ae6,
        end: 0x000aef,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000af9,
        end: 0x000af9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000afa,
        end: 0x000aff,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000b01,
        end: 0x000b03,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000b05,
        end: 0x000b0c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b0f,
        end: 0x000b10,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b13,
        end: 0x000b28,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b2a,
        end: 0x000b30,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b32,
        end: 0x000b33,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b35,
        end: 0x000b39,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b3c,
        end: 0x000b3c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000b3d,
        end: 0x000b3d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b3e,
        end: 0x000b44,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000b47,
        end: 0x000b48,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000b4b,
        end: 0x000b4d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000b55,
        end: 0x000b57,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000b5c,
        end: 0x000b5d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b5f,
        end: 0x000b61,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b62,
        end: 0x000b63,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000b66,
        end: 0x000b6f,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000b71,
        end: 0x000b71,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b82,
        end: 0x000b82,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000b83,
        end: 0x000b83,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b85,
        end: 0x000b8a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b8e,
        end: 0x000b90,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b92,
        end: 0x000b95,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b99,
        end: 0x000b9a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b9c,
        end: 0x000b9c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000b9e,
        end: 0x000b9f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000ba3,
        end: 0x000ba4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000ba8,
        end: 0x000baa,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000bae,
        end: 0x000bb9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000bbe,
        end: 0x000bc2,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000bc6,
        end: 0x000bc8,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000bca,
        end: 0x000bcd,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000bd0,
        end: 0x000bd0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000bd7,
        end: 0x000bd7,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000be6,
        end: 0x000bef,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000c00,
        end: 0x000c04,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000c05,
        end: 0x000c0c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c0e,
        end: 0x000c10,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c12,
        end: 0x000c28,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c2a,
        end: 0x000c39,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c3c,
        end: 0x000c3c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000c3d,
        end: 0x000c3d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c3e,
        end: 0x000c44,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000c46,
        end: 0x000c48,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000c4a,
        end: 0x000c4d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000c55,
        end: 0x000c56,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000c58,
        end: 0x000c5a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c5d,
        end: 0x000c5d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c60,
        end: 0x000c61,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c62,
        end: 0x000c63,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000c66,
        end: 0x000c6f,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000c80,
        end: 0x000c80,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c81,
        end: 0x000c83,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000c85,
        end: 0x000c8c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c8e,
        end: 0x000c90,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000c92,
        end: 0x000ca8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000caa,
        end: 0x000cb3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000cb5,
        end: 0x000cb9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000cbc,
        end: 0x000cbc,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000cbd,
        end: 0x000cbd,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000cbe,
        end: 0x000cc4,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000cc6,
        end: 0x000cc8,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000cca,
        end: 0x000ccd,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000cd5,
        end: 0x000cd6,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000cdd,
        end: 0x000cde,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000ce0,
        end: 0x000ce1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000ce2,
        end: 0x000ce3,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000ce6,
        end: 0x000cef,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000cf1,
        end: 0x000cf2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000cf3,
        end: 0x000cf3,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000d00,
        end: 0x000d03,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000d04,
        end: 0x000d0c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000d0e,
        end: 0x000d10,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000d12,
        end: 0x000d3a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000d3b,
        end: 0x000d3c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000d3d,
        end: 0x000d3d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000d3e,
        end: 0x000d44,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000d46,
        end: 0x000d48,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000d4a,
        end: 0x000d4d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000d4e,
        end: 0x000d4e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000d54,
        end: 0x000d56,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000d57,
        end: 0x000d57,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000d5f,
        end: 0x000d61,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000d62,
        end: 0x000d63,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000d66,
        end: 0x000d6f,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000d7a,
        end: 0x000d7f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000d81,
        end: 0x000d83,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000d85,
        end: 0x000d96,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000d9a,
        end: 0x000db1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000db3,
        end: 0x000dbb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000dbd,
        end: 0x000dbd,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000dc0,
        end: 0x000dc6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000dca,
        end: 0x000dca,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000dcf,
        end: 0x000dd4,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000dd6,
        end: 0x000dd6,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000dd8,
        end: 0x000ddf,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000de6,
        end: 0x000def,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000df2,
        end: 0x000df3,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000e31,
        end: 0x000e31,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000e34,
        end: 0x000e3a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000e47,
        end: 0x000e4e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000e50,
        end: 0x000e59,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000eb1,
        end: 0x000eb1,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000eb4,
        end: 0x000ebc,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000ec8,
        end: 0x000ece,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000ed0,
        end: 0x000ed9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000f00,
        end: 0x000f00,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000f18,
        end: 0x000f19,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000f20,
        end: 0x000f29,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x000f35,
        end: 0x000f35,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000f37,
        end: 0x000f37,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000f39,
        end: 0x000f39,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000f3e,
        end: 0x000f3f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000f40,
        end: 0x000f47,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000f49,
        end: 0x000f6c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000f71,
        end: 0x000f84,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000f86,
        end: 0x000f87,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000f88,
        end: 0x000f8c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x000f8d,
        end: 0x000f97,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000f99,
        end: 0x000fbc,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x000fc6,
        end: 0x000fc6,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00102b,
        end: 0x00103e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001040,
        end: 0x001049,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x001056,
        end: 0x001059,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00105e,
        end: 0x001060,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001062,
        end: 0x001064,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001067,
        end: 0x00106d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001071,
        end: 0x001074,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001082,
        end: 0x00108d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00108f,
        end: 0x00108f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001090,
        end: 0x001099,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00109a,
        end: 0x00109d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0010a0,
        end: 0x0010c5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0010c7,
        end: 0x0010c7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0010cd,
        end: 0x0010cd,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0010d0,
        end: 0x0010fa,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0010fc,
        end: 0x001248,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00124a,
        end: 0x00124d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001250,
        end: 0x001256,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001258,
        end: 0x001258,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00125a,
        end: 0x00125d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001260,
        end: 0x001288,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00128a,
        end: 0x00128d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001290,
        end: 0x0012b0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0012b2,
        end: 0x0012b5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0012b8,
        end: 0x0012be,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0012c0,
        end: 0x0012c0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0012c2,
        end: 0x0012c5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0012c8,
        end: 0x0012d6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0012d8,
        end: 0x001310,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001312,
        end: 0x001315,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001318,
        end: 0x00135a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00135d,
        end: 0x00135f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001380,
        end: 0x00138f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0013a0,
        end: 0x0013f5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0013f8,
        end: 0x0013fd,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001401,
        end: 0x00166c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00166f,
        end: 0x00167f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001680,
        end: 0x001680,
        prop: WbType::WSegSpace,
    },
    WbRange {
        start: 0x001681,
        end: 0x00169a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0016a0,
        end: 0x0016ea,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0016ee,
        end: 0x0016f8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001700,
        end: 0x001711,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001712,
        end: 0x001715,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00171f,
        end: 0x001731,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001732,
        end: 0x001734,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001740,
        end: 0x001751,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001752,
        end: 0x001753,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001760,
        end: 0x00176c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00176e,
        end: 0x001770,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001772,
        end: 0x001773,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0017b4,
        end: 0x0017d3,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0017dd,
        end: 0x0017dd,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0017e0,
        end: 0x0017e9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00180b,
        end: 0x00180d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00180e,
        end: 0x00180e,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x00180f,
        end: 0x00180f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001810,
        end: 0x001819,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x001820,
        end: 0x001878,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001880,
        end: 0x001884,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001885,
        end: 0x001886,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001887,
        end: 0x0018a8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0018a9,
        end: 0x0018a9,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0018aa,
        end: 0x0018aa,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0018b0,
        end: 0x0018f5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001900,
        end: 0x00191e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001920,
        end: 0x00192b,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001930,
        end: 0x00193b,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001946,
        end: 0x00194f,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0019d0,
        end: 0x0019d9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x001a00,
        end: 0x001a16,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001a17,
        end: 0x001a1b,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001a55,
        end: 0x001a5e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001a60,
        end: 0x001a7c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001a7f,
        end: 0x001a7f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001a80,
        end: 0x001a89,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x001a90,
        end: 0x001a99,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x001ab0,
        end: 0x001ace,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001b00,
        end: 0x001b04,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001b05,
        end: 0x001b33,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001b34,
        end: 0x001b44,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001b45,
        end: 0x001b4c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001b50,
        end: 0x001b59,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x001b6b,
        end: 0x001b73,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001b80,
        end: 0x001b82,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001b83,
        end: 0x001ba0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001ba1,
        end: 0x001bad,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001bae,
        end: 0x001baf,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001bb0,
        end: 0x001bb9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x001bba,
        end: 0x001be5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001be6,
        end: 0x001bf3,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001c00,
        end: 0x001c23,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001c24,
        end: 0x001c37,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001c40,
        end: 0x001c49,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x001c4d,
        end: 0x001c4f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001c50,
        end: 0x001c59,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x001c5a,
        end: 0x001c7d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001c80,
        end: 0x001c88,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001c90,
        end: 0x001cba,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001cbd,
        end: 0x001cbf,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001cd0,
        end: 0x001cd2,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001cd4,
        end: 0x001ce8,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001ce9,
        end: 0x001cec,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001ced,
        end: 0x001ced,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001cee,
        end: 0x001cf3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001cf4,
        end: 0x001cf4,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001cf5,
        end: 0x001cf6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001cf7,
        end: 0x001cf9,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001cfa,
        end: 0x001cfa,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001d00,
        end: 0x001dbf,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001dc0,
        end: 0x001dff,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x001e00,
        end: 0x001f15,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001f18,
        end: 0x001f1d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001f20,
        end: 0x001f45,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001f48,
        end: 0x001f4d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001f50,
        end: 0x001f57,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001f59,
        end: 0x001f59,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001f5b,
        end: 0x001f5b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001f5d,
        end: 0x001f5d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001f5f,
        end: 0x001f7d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001f80,
        end: 0x001fb4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001fb6,
        end: 0x001fbc,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001fbe,
        end: 0x001fbe,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001fc2,
        end: 0x001fc4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001fc6,
        end: 0x001fcc,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001fd0,
        end: 0x001fd3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001fd6,
        end: 0x001fdb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001fe0,
        end: 0x001fec,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001ff2,
        end: 0x001ff4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x001ff6,
        end: 0x001ffc,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002000,
        end: 0x002006,
        prop: WbType::WSegSpace,
    },
    WbRange {
        start: 0x002008,
        end: 0x00200a,
        prop: WbType::WSegSpace,
    },
    WbRange {
        start: 0x00200c,
        end: 0x00200c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00200d,
        end: 0x00200d,
        prop: WbType::ZWJ,
    },
    WbRange {
        start: 0x00200e,
        end: 0x00200f,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x002018,
        end: 0x002019,
        prop: WbType::MidNumLet,
    },
    WbRange {
        start: 0x002024,
        end: 0x002024,
        prop: WbType::MidNumLet,
    },
    WbRange {
        start: 0x002027,
        end: 0x002027,
        prop: WbType::MidLetter,
    },
    WbRange {
        start: 0x002028,
        end: 0x002029,
        prop: WbType::Newline,
    },
    WbRange {
        start: 0x00202a,
        end: 0x00202e,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x00202f,
        end: 0x00202f,
        prop: WbType::ExtendNumLet,
    },
    WbRange {
        start: 0x00203f,
        end: 0x002040,
        prop: WbType::ExtendNumLet,
    },
    WbRange {
        start: 0x002044,
        end: 0x002044,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x002054,
        end: 0x002054,
        prop: WbType::ExtendNumLet,
    },
    WbRange {
        start: 0x00205f,
        end: 0x00205f,
        prop: WbType::WSegSpace,
    },
    WbRange {
        start: 0x002060,
        end: 0x002064,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x002066,
        end: 0x00206f,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x002071,
        end: 0x002071,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00207f,
        end: 0x00207f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002090,
        end: 0x00209c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0020d0,
        end: 0x0020f0,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x002102,
        end: 0x002102,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002107,
        end: 0x002107,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00210a,
        end: 0x002113,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002115,
        end: 0x002115,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002119,
        end: 0x00211d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002124,
        end: 0x002124,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002126,
        end: 0x002126,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002128,
        end: 0x002128,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00212a,
        end: 0x00212d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00212f,
        end: 0x002139,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00213c,
        end: 0x00213f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002145,
        end: 0x002149,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00214e,
        end: 0x00214e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002160,
        end: 0x002188,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0024b6,
        end: 0x0024e9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002c00,
        end: 0x002ce4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002ceb,
        end: 0x002cee,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002cef,
        end: 0x002cf1,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x002cf2,
        end: 0x002cf3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002d00,
        end: 0x002d25,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002d27,
        end: 0x002d27,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002d2d,
        end: 0x002d2d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002d30,
        end: 0x002d67,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002d6f,
        end: 0x002d6f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002d7f,
        end: 0x002d7f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x002d80,
        end: 0x002d96,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002da0,
        end: 0x002da6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002da8,
        end: 0x002dae,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002db0,
        end: 0x002db6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002db8,
        end: 0x002dbe,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002dc0,
        end: 0x002dc6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002dc8,
        end: 0x002dce,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002dd0,
        end: 0x002dd6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002dd8,
        end: 0x002dde,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x002de0,
        end: 0x002dff,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x002e2f,
        end: 0x002e2f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x003000,
        end: 0x003000,
        prop: WbType::WSegSpace,
    },
    WbRange {
        start: 0x003005,
        end: 0x003005,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00302a,
        end: 0x00302f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x003031,
        end: 0x003035,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x00303b,
        end: 0x00303c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x003099,
        end: 0x00309a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00309b,
        end: 0x00309c,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x0030a0,
        end: 0x0030fa,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x0030fc,
        end: 0x0030ff,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x003105,
        end: 0x00312f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x003131,
        end: 0x00318e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0031a0,
        end: 0x0031bf,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0031f0,
        end: 0x0031ff,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x0032d0,
        end: 0x0032fe,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x003300,
        end: 0x003357,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x00a000,
        end: 0x00a48c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a4d0,
        end: 0x00a4fd,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a500,
        end: 0x00a60c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a610,
        end: 0x00a61f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a620,
        end: 0x00a629,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00a62a,
        end: 0x00a62b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a640,
        end: 0x00a66e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a66f,
        end: 0x00a672,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a674,
        end: 0x00a67d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a67f,
        end: 0x00a69d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a69e,
        end: 0x00a69f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a6a0,
        end: 0x00a6ef,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a6f0,
        end: 0x00a6f1,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a708,
        end: 0x00a7ca,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a7d0,
        end: 0x00a7d1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a7d3,
        end: 0x00a7d3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a7d5,
        end: 0x00a7d9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a7f2,
        end: 0x00a801,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a802,
        end: 0x00a802,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a803,
        end: 0x00a805,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a806,
        end: 0x00a806,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a807,
        end: 0x00a80a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a80b,
        end: 0x00a80b,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a80c,
        end: 0x00a822,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a823,
        end: 0x00a827,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a82c,
        end: 0x00a82c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a840,
        end: 0x00a873,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a880,
        end: 0x00a881,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a882,
        end: 0x00a8b3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a8b4,
        end: 0x00a8c5,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a8d0,
        end: 0x00a8d9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00a8e0,
        end: 0x00a8f1,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a8f2,
        end: 0x00a8f7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a8fb,
        end: 0x00a8fb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a8fd,
        end: 0x00a8fe,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a8ff,
        end: 0x00a8ff,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a900,
        end: 0x00a909,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00a90a,
        end: 0x00a925,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a926,
        end: 0x00a92d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a930,
        end: 0x00a946,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a947,
        end: 0x00a953,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a960,
        end: 0x00a97c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a980,
        end: 0x00a983,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a984,
        end: 0x00a9b2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a9b3,
        end: 0x00a9c0,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a9cf,
        end: 0x00a9cf,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00a9d0,
        end: 0x00a9d9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00a9e5,
        end: 0x00a9e5,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00a9f0,
        end: 0x00a9f9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00aa00,
        end: 0x00aa28,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00aa29,
        end: 0x00aa36,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aa40,
        end: 0x00aa42,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00aa43,
        end: 0x00aa43,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aa44,
        end: 0x00aa4b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00aa4c,
        end: 0x00aa4d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aa50,
        end: 0x00aa59,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00aa7b,
        end: 0x00aa7d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aab0,
        end: 0x00aab0,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aab2,
        end: 0x00aab4,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aab7,
        end: 0x00aab8,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aabe,
        end: 0x00aabf,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aac1,
        end: 0x00aac1,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aae0,
        end: 0x00aaea,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00aaeb,
        end: 0x00aaef,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00aaf2,
        end: 0x00aaf4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00aaf5,
        end: 0x00aaf6,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00ab01,
        end: 0x00ab06,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ab09,
        end: 0x00ab0e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ab11,
        end: 0x00ab16,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ab20,
        end: 0x00ab26,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ab28,
        end: 0x00ab2e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ab30,
        end: 0x00ab69,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ab70,
        end: 0x00abe2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00abe3,
        end: 0x00abea,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00abec,
        end: 0x00abed,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00abf0,
        end: 0x00abf9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00ac00,
        end: 0x00d7a3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00d7b0,
        end: 0x00d7c6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00d7cb,
        end: 0x00d7fb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fb00,
        end: 0x00fb06,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fb13,
        end: 0x00fb17,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fb1d,
        end: 0x00fb1d,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x00fb1e,
        end: 0x00fb1e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00fb1f,
        end: 0x00fb28,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x00fb2a,
        end: 0x00fb36,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x00fb38,
        end: 0x00fb3c,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x00fb3e,
        end: 0x00fb3e,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x00fb40,
        end: 0x00fb41,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x00fb43,
        end: 0x00fb44,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x00fb46,
        end: 0x00fb4f,
        prop: WbType::HebrewLetter,
    },
    WbRange {
        start: 0x00fb50,
        end: 0x00fbb1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fbd3,
        end: 0x00fd3d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fd50,
        end: 0x00fd8f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fd92,
        end: 0x00fdc7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fdf0,
        end: 0x00fdfb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fe00,
        end: 0x00fe0f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00fe10,
        end: 0x00fe10,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00fe13,
        end: 0x00fe13,
        prop: WbType::MidLetter,
    },
    WbRange {
        start: 0x00fe14,
        end: 0x00fe14,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00fe20,
        end: 0x00fe2f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00fe33,
        end: 0x00fe34,
        prop: WbType::ExtendNumLet,
    },
    WbRange {
        start: 0x00fe4d,
        end: 0x00fe4f,
        prop: WbType::ExtendNumLet,
    },
    WbRange {
        start: 0x00fe50,
        end: 0x00fe50,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00fe52,
        end: 0x00fe52,
        prop: WbType::MidNumLet,
    },
    WbRange {
        start: 0x00fe54,
        end: 0x00fe54,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00fe55,
        end: 0x00fe55,
        prop: WbType::MidLetter,
    },
    WbRange {
        start: 0x00fe70,
        end: 0x00fe74,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fe76,
        end: 0x00fefc,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00feff,
        end: 0x00feff,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x00ff07,
        end: 0x00ff07,
        prop: WbType::MidNumLet,
    },
    WbRange {
        start: 0x00ff0c,
        end: 0x00ff0c,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00ff0e,
        end: 0x00ff0e,
        prop: WbType::MidNumLet,
    },
    WbRange {
        start: 0x00ff10,
        end: 0x00ff19,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x00ff1a,
        end: 0x00ff1a,
        prop: WbType::MidLetter,
    },
    WbRange {
        start: 0x00ff1b,
        end: 0x00ff1b,
        prop: WbType::MidNum,
    },
    WbRange {
        start: 0x00ff21,
        end: 0x00ff3a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ff3f,
        end: 0x00ff3f,
        prop: WbType::ExtendNumLet,
    },
    WbRange {
        start: 0x00ff41,
        end: 0x00ff5a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ff66,
        end: 0x00ff9d,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x00ff9e,
        end: 0x00ff9f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x00ffa0,
        end: 0x00ffbe,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ffc2,
        end: 0x00ffc7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ffca,
        end: 0x00ffcf,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ffd2,
        end: 0x00ffd7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00ffda,
        end: 0x00ffdc,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x00fff9,
        end: 0x00fffb,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x010000,
        end: 0x01000b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01000d,
        end: 0x010026,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010028,
        end: 0x01003a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01003c,
        end: 0x01003d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01003f,
        end: 0x01004d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010050,
        end: 0x01005d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010080,
        end: 0x0100fa,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010140,
        end: 0x010174,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0101fd,
        end: 0x0101fd,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010280,
        end: 0x01029c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0102a0,
        end: 0x0102d0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0102e0,
        end: 0x0102e0,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010300,
        end: 0x01031f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01032d,
        end: 0x01034a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010350,
        end: 0x010375,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010376,
        end: 0x01037a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010380,
        end: 0x01039d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0103a0,
        end: 0x0103c3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0103c8,
        end: 0x0103cf,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0103d1,
        end: 0x0103d5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010400,
        end: 0x01049d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0104a0,
        end: 0x0104a9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0104b0,
        end: 0x0104d3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0104d8,
        end: 0x0104fb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010500,
        end: 0x010527,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010530,
        end: 0x010563,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010570,
        end: 0x01057a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01057c,
        end: 0x01058a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01058c,
        end: 0x010592,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010594,
        end: 0x010595,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010597,
        end: 0x0105a1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0105a3,
        end: 0x0105b1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0105b3,
        end: 0x0105b9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0105bb,
        end: 0x0105bc,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010600,
        end: 0x010736,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010740,
        end: 0x010755,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010760,
        end: 0x010767,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010780,
        end: 0x010785,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010787,
        end: 0x0107b0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0107b2,
        end: 0x0107ba,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010800,
        end: 0x010805,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010808,
        end: 0x010808,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01080a,
        end: 0x010835,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010837,
        end: 0x010838,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01083c,
        end: 0x01083c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01083f,
        end: 0x010855,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010860,
        end: 0x010876,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010880,
        end: 0x01089e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0108e0,
        end: 0x0108f2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0108f4,
        end: 0x0108f5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010900,
        end: 0x010915,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010920,
        end: 0x010939,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010980,
        end: 0x0109b7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0109be,
        end: 0x0109bf,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010a00,
        end: 0x010a00,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010a01,
        end: 0x010a03,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010a05,
        end: 0x010a06,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010a0c,
        end: 0x010a0f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010a10,
        end: 0x010a13,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010a15,
        end: 0x010a17,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010a19,
        end: 0x010a35,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010a38,
        end: 0x010a3a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010a3f,
        end: 0x010a3f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010a60,
        end: 0x010a7c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010a80,
        end: 0x010a9c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010ac0,
        end: 0x010ac7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010ac9,
        end: 0x010ae4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010ae5,
        end: 0x010ae6,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010b00,
        end: 0x010b35,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010b40,
        end: 0x010b55,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010b60,
        end: 0x010b72,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010b80,
        end: 0x010b91,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010c00,
        end: 0x010c48,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010c80,
        end: 0x010cb2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010cc0,
        end: 0x010cf2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010d00,
        end: 0x010d23,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010d24,
        end: 0x010d27,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010d30,
        end: 0x010d39,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x010e80,
        end: 0x010ea9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010eab,
        end: 0x010eac,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010eb0,
        end: 0x010eb1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010efd,
        end: 0x010eff,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010f00,
        end: 0x010f1c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010f27,
        end: 0x010f27,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010f30,
        end: 0x010f45,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010f46,
        end: 0x010f50,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010f70,
        end: 0x010f81,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010f82,
        end: 0x010f85,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x010fb0,
        end: 0x010fc4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x010fe0,
        end: 0x010ff6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011000,
        end: 0x011002,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011003,
        end: 0x011037,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011038,
        end: 0x011046,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011066,
        end: 0x01106f,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011070,
        end: 0x011070,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011071,
        end: 0x011072,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011073,
        end: 0x011074,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011075,
        end: 0x011075,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01107f,
        end: 0x011082,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011083,
        end: 0x0110af,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0110b0,
        end: 0x0110ba,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0110bd,
        end: 0x0110bd,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0110c2,
        end: 0x0110c2,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0110cd,
        end: 0x0110cd,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0110d0,
        end: 0x0110e8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0110f0,
        end: 0x0110f9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011100,
        end: 0x011102,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011103,
        end: 0x011126,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011127,
        end: 0x011134,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011136,
        end: 0x01113f,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011144,
        end: 0x011144,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011145,
        end: 0x011146,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011147,
        end: 0x011147,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011150,
        end: 0x011172,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011173,
        end: 0x011173,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011176,
        end: 0x011176,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011180,
        end: 0x011182,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011183,
        end: 0x0111b2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0111b3,
        end: 0x0111c0,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0111c1,
        end: 0x0111c4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0111c9,
        end: 0x0111cc,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0111ce,
        end: 0x0111cf,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0111d0,
        end: 0x0111d9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0111da,
        end: 0x0111da,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0111dc,
        end: 0x0111dc,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011200,
        end: 0x011211,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011213,
        end: 0x01122b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01122c,
        end: 0x011237,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01123e,
        end: 0x01123e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01123f,
        end: 0x011240,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011241,
        end: 0x011241,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011280,
        end: 0x011286,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011288,
        end: 0x011288,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01128a,
        end: 0x01128d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01128f,
        end: 0x01129d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01129f,
        end: 0x0112a8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0112b0,
        end: 0x0112de,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0112df,
        end: 0x0112ea,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0112f0,
        end: 0x0112f9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011300,
        end: 0x011303,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011305,
        end: 0x01130c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01130f,
        end: 0x011310,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011313,
        end: 0x011328,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01132a,
        end: 0x011330,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011332,
        end: 0x011333,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011335,
        end: 0x011339,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01133b,
        end: 0x01133c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01133d,
        end: 0x01133d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01133e,
        end: 0x011344,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011347,
        end: 0x011348,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01134b,
        end: 0x01134d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011350,
        end: 0x011350,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011357,
        end: 0x011357,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01135d,
        end: 0x011361,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011362,
        end: 0x011363,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011366,
        end: 0x01136c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011370,
        end: 0x011374,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011400,
        end: 0x011434,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011435,
        end: 0x011446,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011447,
        end: 0x01144a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011450,
        end: 0x011459,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x01145e,
        end: 0x01145e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01145f,
        end: 0x011461,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011480,
        end: 0x0114af,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0114b0,
        end: 0x0114c3,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0114c4,
        end: 0x0114c5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0114c7,
        end: 0x0114c7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0114d0,
        end: 0x0114d9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011580,
        end: 0x0115ae,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0115af,
        end: 0x0115b5,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0115b8,
        end: 0x0115c0,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0115d8,
        end: 0x0115db,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0115dc,
        end: 0x0115dd,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011600,
        end: 0x01162f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011630,
        end: 0x011640,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011644,
        end: 0x011644,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011650,
        end: 0x011659,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011680,
        end: 0x0116aa,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0116ab,
        end: 0x0116b7,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0116b8,
        end: 0x0116b8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0116c0,
        end: 0x0116c9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x01171d,
        end: 0x01172b,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011730,
        end: 0x011739,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011800,
        end: 0x01182b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01182c,
        end: 0x01183a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0118a0,
        end: 0x0118df,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0118e0,
        end: 0x0118e9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0118ff,
        end: 0x011906,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011909,
        end: 0x011909,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01190c,
        end: 0x011913,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011915,
        end: 0x011916,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011918,
        end: 0x01192f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011930,
        end: 0x011935,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011937,
        end: 0x011938,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01193b,
        end: 0x01193e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01193f,
        end: 0x01193f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011940,
        end: 0x011940,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011941,
        end: 0x011941,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011942,
        end: 0x011943,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011950,
        end: 0x011959,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0119a0,
        end: 0x0119a7,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0119aa,
        end: 0x0119d0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0119d1,
        end: 0x0119d7,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0119da,
        end: 0x0119e0,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0119e1,
        end: 0x0119e1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0119e3,
        end: 0x0119e3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x0119e4,
        end: 0x0119e4,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011a00,
        end: 0x011a00,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011a01,
        end: 0x011a0a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011a0b,
        end: 0x011a32,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011a33,
        end: 0x011a39,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011a3a,
        end: 0x011a3a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011a3b,
        end: 0x011a3e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011a47,
        end: 0x011a47,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011a50,
        end: 0x011a50,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011a51,
        end: 0x011a5b,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011a5c,
        end: 0x011a89,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011a8a,
        end: 0x011a99,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011a9d,
        end: 0x011a9d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011ab0,
        end: 0x011af8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011c00,
        end: 0x011c08,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011c0a,
        end: 0x011c2e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011c2f,
        end: 0x011c36,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011c38,
        end: 0x011c3f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011c40,
        end: 0x011c40,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011c50,
        end: 0x011c59,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011c72,
        end: 0x011c8f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011c92,
        end: 0x011ca7,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011ca9,
        end: 0x011cb6,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011d00,
        end: 0x011d06,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011d08,
        end: 0x011d09,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011d0b,
        end: 0x011d30,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011d31,
        end: 0x011d36,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011d3a,
        end: 0x011d3a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011d3c,
        end: 0x011d3d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011d3f,
        end: 0x011d45,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011d46,
        end: 0x011d46,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011d47,
        end: 0x011d47,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011d50,
        end: 0x011d59,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011d60,
        end: 0x011d65,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011d67,
        end: 0x011d68,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011d6a,
        end: 0x011d89,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011d8a,
        end: 0x011d8e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011d90,
        end: 0x011d91,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011d93,
        end: 0x011d97,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011d98,
        end: 0x011d98,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011da0,
        end: 0x011da9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011ee0,
        end: 0x011ef2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011ef3,
        end: 0x011ef6,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011f00,
        end: 0x011f01,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011f02,
        end: 0x011f02,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011f03,
        end: 0x011f03,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011f04,
        end: 0x011f10,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011f12,
        end: 0x011f33,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x011f34,
        end: 0x011f3a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011f3e,
        end: 0x011f42,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x011f50,
        end: 0x011f59,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x011fb0,
        end: 0x011fb0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x012000,
        end: 0x012399,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x012400,
        end: 0x01246e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x012480,
        end: 0x012543,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x012f90,
        end: 0x012ff0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x013000,
        end: 0x01342f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x013430,
        end: 0x01343f,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x013440,
        end: 0x013440,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x013441,
        end: 0x013446,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x013447,
        end: 0x013455,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x014400,
        end: 0x014646,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016800,
        end: 0x016a38,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016a40,
        end: 0x016a5e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016a60,
        end: 0x016a69,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x016a70,
        end: 0x016abe,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016ac0,
        end: 0x016ac9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x016ad0,
        end: 0x016aed,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016af0,
        end: 0x016af4,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x016b00,
        end: 0x016b2f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016b30,
        end: 0x016b36,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x016b40,
        end: 0x016b43,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016b50,
        end: 0x016b59,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x016b63,
        end: 0x016b77,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016b7d,
        end: 0x016b8f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016e40,
        end: 0x016e7f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016f00,
        end: 0x016f4a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016f4f,
        end: 0x016f4f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x016f50,
        end: 0x016f50,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016f51,
        end: 0x016f87,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x016f8f,
        end: 0x016f92,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x016f93,
        end: 0x016f9f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016fe0,
        end: 0x016fe1,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016fe3,
        end: 0x016fe3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x016fe4,
        end: 0x016fe4,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x016ff0,
        end: 0x016ff1,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01aff0,
        end: 0x01aff3,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x01aff5,
        end: 0x01affb,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x01affd,
        end: 0x01affe,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x01b000,
        end: 0x01b000,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x01b120,
        end: 0x01b122,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x01b155,
        end: 0x01b155,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x01b164,
        end: 0x01b167,
        prop: WbType::Katakana,
    },
    WbRange {
        start: 0x01bc00,
        end: 0x01bc6a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01bc70,
        end: 0x01bc7c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01bc80,
        end: 0x01bc88,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01bc90,
        end: 0x01bc99,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01bc9d,
        end: 0x01bc9e,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01bca0,
        end: 0x01bca3,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x01cf00,
        end: 0x01cf2d,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01cf30,
        end: 0x01cf46,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01d165,
        end: 0x01d169,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01d16d,
        end: 0x01d172,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01d173,
        end: 0x01d17a,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x01d17b,
        end: 0x01d182,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01d185,
        end: 0x01d18b,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01d1aa,
        end: 0x01d1ad,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01d242,
        end: 0x01d244,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01d400,
        end: 0x01d454,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d456,
        end: 0x01d49c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d49e,
        end: 0x01d49f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d4a2,
        end: 0x01d4a2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d4a5,
        end: 0x01d4a6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d4a9,
        end: 0x01d4ac,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d4ae,
        end: 0x01d4b9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d4bb,
        end: 0x01d4bb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d4bd,
        end: 0x01d4c3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d4c5,
        end: 0x01d505,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d507,
        end: 0x01d50a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d50d,
        end: 0x01d514,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d516,
        end: 0x01d51c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d51e,
        end: 0x01d539,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d53b,
        end: 0x01d53e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d540,
        end: 0x01d544,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d546,
        end: 0x01d546,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d54a,
        end: 0x01d550,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d552,
        end: 0x01d6a5,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d6a8,
        end: 0x01d6c0,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d6c2,
        end: 0x01d6da,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d6dc,
        end: 0x01d6fa,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d6fc,
        end: 0x01d714,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d716,
        end: 0x01d734,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d736,
        end: 0x01d74e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d750,
        end: 0x01d76e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d770,
        end: 0x01d788,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d78a,
        end: 0x01d7a8,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d7aa,
        end: 0x01d7c2,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d7c4,
        end: 0x01d7cb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01d7ce,
        end: 0x01d7ff,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x01da00,
        end: 0x01da36,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01da3b,
        end: 0x01da6c,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01da75,
        end: 0x01da75,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01da84,
        end: 0x01da84,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01da9b,
        end: 0x01da9f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01daa1,
        end: 0x01daaf,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01df00,
        end: 0x01df1e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01df25,
        end: 0x01df2a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e000,
        end: 0x01e006,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e008,
        end: 0x01e018,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e01b,
        end: 0x01e021,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e023,
        end: 0x01e024,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e026,
        end: 0x01e02a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e030,
        end: 0x01e06d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e08f,
        end: 0x01e08f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e100,
        end: 0x01e12c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e130,
        end: 0x01e136,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e137,
        end: 0x01e13d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e140,
        end: 0x01e149,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x01e14e,
        end: 0x01e14e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e290,
        end: 0x01e2ad,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e2ae,
        end: 0x01e2ae,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e2c0,
        end: 0x01e2eb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e2ec,
        end: 0x01e2ef,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e2f0,
        end: 0x01e2f9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x01e4d0,
        end: 0x01e4eb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e4ec,
        end: 0x01e4ef,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e4f0,
        end: 0x01e4f9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x01e7e0,
        end: 0x01e7e6,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e7e8,
        end: 0x01e7eb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e7ed,
        end: 0x01e7ee,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e7f0,
        end: 0x01e7fe,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e800,
        end: 0x01e8c4,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e8d0,
        end: 0x01e8d6,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e900,
        end: 0x01e943,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e944,
        end: 0x01e94a,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01e94b,
        end: 0x01e94b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01e950,
        end: 0x01e959,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x01ee00,
        end: 0x01ee03,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee05,
        end: 0x01ee1f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee21,
        end: 0x01ee22,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee24,
        end: 0x01ee24,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee27,
        end: 0x01ee27,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee29,
        end: 0x01ee32,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee34,
        end: 0x01ee37,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee39,
        end: 0x01ee39,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee3b,
        end: 0x01ee3b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee42,
        end: 0x01ee42,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee47,
        end: 0x01ee47,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee49,
        end: 0x01ee49,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee4b,
        end: 0x01ee4b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee4d,
        end: 0x01ee4f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee51,
        end: 0x01ee52,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee54,
        end: 0x01ee54,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee57,
        end: 0x01ee57,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee59,
        end: 0x01ee59,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee5b,
        end: 0x01ee5b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee5d,
        end: 0x01ee5d,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee5f,
        end: 0x01ee5f,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee61,
        end: 0x01ee62,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee64,
        end: 0x01ee64,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee67,
        end: 0x01ee6a,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee6c,
        end: 0x01ee72,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee74,
        end: 0x01ee77,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee79,
        end: 0x01ee7c,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee7e,
        end: 0x01ee7e,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee80,
        end: 0x01ee89,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01ee8b,
        end: 0x01ee9b,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01eea1,
        end: 0x01eea3,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01eea5,
        end: 0x01eea9,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01eeab,
        end: 0x01eebb,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01f130,
        end: 0x01f149,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01f150,
        end: 0x01f169,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01f170,
        end: 0x01f189,
        prop: WbType::ALetter,
    },
    WbRange {
        start: 0x01f1e6,
        end: 0x01f1ff,
        prop: WbType::RegionalIndicator,
    },
    WbRange {
        start: 0x01f3fb,
        end: 0x01f3ff,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x01fbf0,
        end: 0x01fbf9,
        prop: WbType::Numeric,
    },
    WbRange {
        start: 0x0e0001,
        end: 0x0e0001,
        prop: WbType::Format,
    },
    WbRange {
        start: 0x0e0020,
        end: 0x0e007f,
        prop: WbType::Extend,
    },
    WbRange {
        start: 0x0e0100,
        end: 0x0e01ef,
        prop: WbType::Extend,
    },
];
