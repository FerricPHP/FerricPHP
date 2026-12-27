//! Access to the Unicode character database. After the UCD macros of
//! pcre2_internal.h and the property tables of pcre2_tables.c. The tables
//! themselves are generated from the Unicode data files.

mod data;
// The values of the Unicode properties, which the names explain.
#[allow(missing_docs)]
mod ucp;
mod ucptables;

pub use data::*;
pub use ucp::*;
pub use ucptables::*;

use crate::internal::{
    MAX_UTF_CODE_POINT, UCD_BIDICLASS_SHIFT, UCD_BLOCK_SIZE, UCD_BPROPS_MASK, UCD_SCRIPTX_MASK,
};

/// An entry of the table that translates the names of properties into
/// types and values, `ucp_type_table`.
#[derive(Debug, PartialEq, Eq)]
pub struct UcpTypeTable {
    /// The offset of the name in `UTT_NAMES`.
    pub name_offset: u16,
    /// One of the `PT_` types.
    pub ptype: u16,
    /// The value of the property, one of the `UCP_` values.
    pub value: u16,
}

impl UcpTypeTable {
    /// The name of the property without the zero byte at its end.
    pub fn name(&self) -> &'static [u8] {
        let name = &UTT_NAMES[usize::from(self.name_offset)..];
        let length = name.iter().position(|&byte| byte == 0);
        &name[..length.unwrap_or(name.len())]
    }
}

/// Finds a property by its name with a binary chop, like `get_ucp` of
/// pcre2_compile.c. The name must be in lower case and without the
/// characters that loose matching ignores.
pub fn utt_search(name: &[u8]) -> Option<&'static UcpTypeTable> {
    UTT.binary_search_by(|entry| entry.name().cmp(name))
        .ok()
        .map(|index| &UTT[index])
}

/// A record of the Unicode character database, `ucd_record`.
#[derive(Debug, PartialEq, Eq)]
pub struct UcdRecord {
    /// The script, such as `UCP_ARABIC`.
    pub script: u8,
    /// The particular category, such as `UCP_CC`.
    pub chartype: u8,
    /// The grapheme break property, such as `UCP_GB_CONTROL`.
    pub gbprop: u8,
    /// The offset in `UCD_CASELESS_SETS` of the other cases of a character
    /// that has more than one, or zero.
    pub caseset: u8,
    /// The offset to the other case, or zero.
    pub other_case: i32,
    /// The offset of the script extensions in 11 bits and the bidi class in
    /// 5 bits.
    pub scriptx_bidiclass: u16,
    /// The offset of the Boolean properties.
    pub bprops: u16,
}

impl UcdRecord {
    /// The offset in `UCD_SCRIPT_SETS` of the script extensions,
    /// `UCD_SCRIPTX_PROP`.
    pub fn scriptx(&self) -> usize {
        usize::from(self.scriptx_bidiclass & UCD_SCRIPTX_MASK)
    }

    /// The bidi class, `UCD_BIDICLASS_PROP`.
    pub fn bidiclass(&self) -> u8 {
        (self.scriptx_bidiclass >> UCD_BIDICLASS_SHIFT) as u8
    }

    /// The offset in `UCD_BOOLPROP_SETS` of the Boolean properties,
    /// `UCD_BPROPS_PROP`.
    pub fn bprops(&self) -> usize {
        usize::from(self.bprops & UCD_BPROPS_MASK)
    }
}

/// The record of the values above the last code point. The original has it
/// in the 32-bit library alone. In the port a string that was not checked
/// can give such a value in UTF-8 as well, and the lookup must stay inside
/// the tables.
static DUMMY_UCD_RECORD: UcdRecord = UcdRecord {
    script: UCP_UNKNOWN,
    chartype: UCP_CN,
    gbprop: UCP_GB_OTHER,
    caseset: 0,
    other_case: 0,
    scriptx_bidiclass: (UCP_BIDI_L as u16) << UCD_BIDICLASS_SHIFT,
    bprops: 0,
};

/// The record of a character, `GET_UCD`.
pub fn get_ucd(ch: u32) -> &'static UcdRecord {
    if ch > MAX_UTF_CODE_POINT {
        return &DUMMY_UCD_RECORD;
    }
    let ch = ch as usize;
    let block = usize::from(UCD_STAGE1[ch / UCD_BLOCK_SIZE]);
    let record = UCD_STAGE2[block * UCD_BLOCK_SIZE + ch % UCD_BLOCK_SIZE];
    &UCD_RECORDS[usize::from(record)]
}

/// The particular category of a character, `UCD_CHARTYPE`.
pub fn ucd_chartype(ch: u32) -> u8 {
    get_ucd(ch).chartype
}

/// The script of a character, `UCD_SCRIPT`.
pub fn ucd_script(ch: u32) -> u8 {
    get_ucd(ch).script
}

/// The general category of a character, `UCD_CATEGORY`.
pub fn ucd_category(ch: u32) -> u8 {
    UCP_GENTYPE[usize::from(ucd_chartype(ch))]
}

/// The grapheme break property of a character, `UCD_GRAPHBREAK`.
pub fn ucd_graphbreak(ch: u32) -> u8 {
    get_ucd(ch).gbprop
}

/// The offset of the caseless set of a character, `UCD_CASESET`.
pub fn ucd_caseset(ch: u32) -> u8 {
    get_ucd(ch).caseset
}

/// The other case of a character, or the character itself,
/// `UCD_OTHERCASE`.
pub fn ucd_othercase(ch: u32) -> u32 {
    ch.wrapping_add_signed(get_ucd(ch).other_case)
}

/// The offset of the script extensions of a character, `UCD_SCRIPTX`.
pub fn ucd_scriptx(ch: u32) -> usize {
    get_ucd(ch).scriptx()
}

/// The offset of the Boolean properties of a character, `UCD_BPROPS`.
pub fn ucd_bprops(ch: u32) -> usize {
    get_ucd(ch).bprops()
}

/// The bidi class of a character, `UCD_BIDICLASS`.
pub fn ucd_bidiclass(ch: u32) -> u8 {
    get_ucd(ch).bidiclass()
}

/// Tells whether a character is one of `i`, `I`, U+0130 and U+0131,
/// `UCD_ANY_I`.
pub fn ucd_any_i(ch: u32) -> bool {
    ch | 0x20 == 0x69 || ch | 1 == 0x0131
}

/// Tells whether a character is `i` or U+0130, `UCD_DOTTED_I`.
pub fn ucd_dotted_i(ch: u32) -> bool {
    ch == 0x69 || ch == 0x0130
}

/// Folds the dotted and the dotless I by the Turkish rules,
/// `UCD_FOLD_I_TURKISH`.
pub fn ucd_fold_i_turkish(ch: u32) -> u32 {
    match ch {
        0x0130 => 0x69,
        0x49 => 0x0131,
        _ => ch,
    }
}

/// Tests a bit of a bitmap of scripts or of Boolean properties by its
/// number, `MAPBIT`. The map starts at the offset that a record has. A
/// number beyond the end of the table is not in the map.
pub fn mapbit(map: &[u32], n: u32) -> bool {
    map.get((n / 32) as usize)
        .is_some_and(|word| word & (1 << (n % 32)) != 0)
}

/// Translates a particular category into its general category, after
/// `ucp_gentype` of pcre2_tables.c.
#[rustfmt::skip]
pub static UCP_GENTYPE: [u8; 30] = [
    UCP_C, UCP_C, UCP_C, UCP_C, UCP_C, // Cc, Cf, Cn, Co, Cs
    UCP_L, UCP_L, UCP_L, UCP_L, UCP_L, // Ll, Lm, Lo, Lt, Lu
    UCP_M, UCP_M, UCP_M, // Mc, Me, Mn
    UCP_N, UCP_N, UCP_N, // Nd, Nl, No
    UCP_P, UCP_P, UCP_P, UCP_P, UCP_P, // Pc, Pd, Pe, Pf, Pi
    UCP_P, UCP_P, // Po, Ps
    UCP_S, UCP_S, UCP_S, UCP_S, // Sc, Sk, Sm, So
    UCP_Z, UCP_Z, UCP_Z, // Zl, Zp, Zs
];

const fn gb(property: u8) -> u32 {
    1 << property
}

/// The properties that never start a new cluster.
const ESZ: u32 = gb(UCP_GB_EXTEND) | gb(UCP_GB_SPACINGMARK) | gb(UCP_GB_ZWJ);

/// The rules for the end of an extended grapheme cluster, after
/// `ucp_gbtable` of pcre2_tables.c. The grapheme break property of the left
/// one of two adjacent characters selects a word, and the property of the
/// right one selects a bit of it. A bit that is set forbids a break between
/// the two.
///
/// The table cannot express two of the rules, and the code that uses it
/// handles them. Extend characters may stand between an Extended
/// Pictographic character with a ZWJ and the next one. Regional indicators
/// join in pairs counted from the start of their run.
#[rustfmt::skip]
pub static UCP_GBTABLE: [u32; 15] = [
    gb(UCP_GB_LF), // CR
    0,             // LF
    0,             // Control
    ESZ,           // Extend
    ESZ | gb(UCP_GB_PREPEND) // Prepend
        | gb(UCP_GB_L)
        | gb(UCP_GB_V)
        | gb(UCP_GB_T)
        | gb(UCP_GB_LV)
        | gb(UCP_GB_LVT)
        | gb(UCP_GB_OTHER)
        | gb(UCP_GB_REGIONAL_INDICATOR),
    ESZ, // SpacingMark
    ESZ | gb(UCP_GB_L) | gb(UCP_GB_V) | gb(UCP_GB_LV) | gb(UCP_GB_LVT), // L
    ESZ | gb(UCP_GB_V) | gb(UCP_GB_T), // V
    ESZ | gb(UCP_GB_T), // T
    ESZ | gb(UCP_GB_V) | gb(UCP_GB_T), // LV
    ESZ | gb(UCP_GB_T), // LVT
    gb(UCP_GB_REGIONAL_INDICATOR), // Regional Indicator
    ESZ, // Other
    ESZ | gb(UCP_GB_EXTENDED_PICTOGRAPHIC), // ZWJ
    ESZ, // Extended Pictographic
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::internal::{NOTACHAR, PT_BOOL, PT_GC, PT_LAMP, PT_PC, PT_SC, PT_SCX};

    #[test]
    fn every_value_has_a_record() {
        for ch in 0..=MAX_UTF_CODE_POINT {
            let record = get_ucd(ch);
            assert!(usize::from(record.script) < UCP_SCRIPT_COUNT);
            assert!(usize::from(record.chartype) < UCP_GENTYPE.len());
            assert!(usize::from(record.gbprop) < UCP_GBTABLE.len());
            assert!(record.scriptx() + UCD_SCRIPT_SETS_ITEM_SIZE <= UCD_SCRIPT_SETS.len());
            assert!(record.bprops() + UCD_BOOLPROP_SETS_ITEM_SIZE <= UCD_BOOLPROP_SETS.len());
            assert!(record.bidiclass() <= UCP_BIDI_WS);
            assert!(usize::from(record.caseset) < UCD_CASELESS_SETS.len());
        }
        for ch in [MAX_UTF_CODE_POINT + 1, 0x7fff_ffff, u32::MAX] {
            assert_eq!(get_ucd(ch), &DUMMY_UCD_RECORD);
            assert_eq!(ucd_othercase(ch), ch);
        }
        assert_eq!(get_ucd(MAX_UTF_CODE_POINT + 1).bidiclass(), UCP_BIDI_L);
    }

    #[test]
    fn properties_of_some_characters() {
        let a = u32::from(b'a');
        assert_eq!(ucd_script(a), UCP_LATIN);
        assert_eq!(ucd_chartype(a), UCP_LL);
        assert_eq!(ucd_category(a), UCP_L);
        assert_eq!(ucd_graphbreak(a), UCP_GB_OTHER);
        assert_eq!(ucd_caseset(a), 0);
        assert_eq!(ucd_othercase(a), u32::from(b'A'));
        assert_eq!(ucd_othercase(u32::from(b'A')), a);
        assert_eq!(ucd_othercase(u32::from(b'1')), u32::from(b'1'));
        assert_eq!(ucd_bidiclass(a), UCP_BIDI_L);
        assert_eq!(ucd_scriptx(a), 0);
        let bools = &UCD_BOOLPROP_SETS[ucd_bprops(a)..];
        assert!(mapbit(bools, u32::from(UCP_ASCII)));
        assert!(mapbit(bools, u32::from(UCP_ALPHABETIC)));
        assert!(mapbit(bools, u32::from(UCP_LOWERCASE)));
        assert!(!mapbit(bools, u32::from(UCP_UPPERCASE)));
        assert!(!mapbit(bools, u32::from(UCP_WHITE_SPACE)));

        // Hiragana letter A.
        assert_eq!(ucd_script(0x3042), UCP_HIRAGANA);
        assert_eq!(ucd_chartype(0x3042), UCP_LO);
        assert_eq!(ucd_othercase(0x3042), 0x3042);

        // Vedic tone karshana is used with four scripts.
        assert_eq!(ucd_script(0x1cd0), UCP_INHERITED);
        assert_eq!(ucd_chartype(0x1cd0), UCP_MN);
        assert_eq!(ucd_category(0x1cd0), UCP_M);
        assert_eq!(ucd_graphbreak(0x1cd0), UCP_GB_EXTEND);
        assert_eq!(ucd_bidiclass(0x1cd0), UCP_BIDI_NSM);
        let scripts = &UCD_SCRIPT_SETS[ucd_scriptx(0x1cd0)..][..UCD_SCRIPT_SETS_ITEM_SIZE];
        let with: Vec<u8> = (0..UCP_UNKNOWN)
            .filter(|&script| mapbit(scripts, u32::from(script)))
            .collect();
        assert_eq!(
            with,
            [UCP_DEVANAGARI, UCP_BENGALI, UCP_KANNADA, UCP_GRANTHA]
        );

        assert_eq!(ucd_graphbreak(0x0d), UCP_GB_CR);
        assert_eq!(ucd_graphbreak(0x200d), UCP_GB_ZWJ);
        assert_eq!(ucd_graphbreak(0x1f600), UCP_GB_EXTENDED_PICTOGRAPHIC);
        assert_eq!(ucd_chartype(0x0378), UCP_CN);
        assert_eq!(ucd_script(0x0378), UCP_UNKNOWN);
        assert_eq!(ucd_bidiclass(0x05d0), UCP_BIDI_R);
        assert_eq!(ucd_chartype(0xd800), UCP_CS);
    }

    /// The members of the caseless set at an offset.
    fn caseless_set(offset: usize) -> Vec<u32> {
        UCD_CASELESS_SETS[offset..]
            .iter()
            .copied()
            .take_while(|&ch| ch != NOTACHAR)
            .collect()
    }

    #[test]
    fn caseless_sets_of_more_than_two_characters() {
        let kelvin = [0x4b, 0x6b, 0x212a];
        for ch in kelvin {
            assert_eq!(caseless_set(usize::from(ucd_caseset(ch))), kelvin);
        }
        // The Kelvin sign has no other case in ASCII any more.
        assert_eq!(ucd_othercase(0x212a), 0x212a);
        assert_eq!(ucd_othercase(0x6b), 0x4b);

        assert_eq!(UCD_CASELESS_SETS[0], NOTACHAR);
        let turkish = UCD_TURKISH_DOTTED_I_CASESET as usize;
        assert_eq!(caseless_set(turkish), [0x69, 0x0130]);
        assert_eq!(caseless_set(turkish + 3), [0x49, 0x0131]);
        assert_eq!(UCD_CASELESS_SETS.len(), turkish + 6);

        // Every character of a set refers to the set.
        let mut offset = 1;
        while offset < turkish {
            let set = caseless_set(offset);
            assert!(set.len() > 2 && set.is_sorted());
            for &ch in &set {
                assert_eq!(usize::from(ucd_caseset(ch)), offset);
            }
            offset += set.len() + 1;
        }
    }

    #[test]
    fn ranges_without_case_have_no_case() {
        let size = UCD_NOCASE_RANGES_SIZE as usize;
        assert_eq!(UCD_NOCASE_RANGES.len(), size + 2);
        assert_eq!(UCD_NOCASE_RANGES[size..], [NOTACHAR, NOTACHAR]);
        for range in UCD_NOCASE_RANGES[..size].chunks(2) {
            assert!(range[1] - range[0] > 8);
            for ch in range[0] + 1..range[1] {
                assert_eq!(ucd_othercase(ch), ch);
                assert!(!ucd_any_i(ch));
            }
        }
    }

    #[test]
    fn digit_sets_end_with_a_nine() {
        assert_eq!(UCD_DIGIT_SETS[0] as usize, UCD_DIGIT_SETS.len() - 1);
        assert_eq!(UCD_DIGIT_SETS[1], u32::from(b'9'));
        assert!(UCD_DIGIT_SETS[1..].is_sorted());
        for &nine in &UCD_DIGIT_SETS[1..] {
            for digit in nine - 9..=nine {
                assert_eq!(ucd_chartype(digit), UCP_ND);
            }
        }
    }

    #[test]
    fn turkish_i() {
        for ch in [0x49, 0x69, 0x0130, 0x0131] {
            assert!(ucd_any_i(ch));
        }
        for ch in [0x48, 0x4a, 0x68, 0x6a, 0x012f, 0x0132, 0x0149, 0x0169] {
            assert!(!ucd_any_i(ch));
        }
        assert!(ucd_dotted_i(0x69) && ucd_dotted_i(0x0130));
        assert!(!ucd_dotted_i(0x49) && !ucd_dotted_i(0x0131));
        assert_eq!(ucd_fold_i_turkish(0x0130), 0x69);
        assert_eq!(ucd_fold_i_turkish(0x49), 0x0131);
        assert_eq!(ucd_fold_i_turkish(0x69), 0x69);
        assert_eq!(ucd_fold_i_turkish(0x0131), 0x0131);
    }

    #[test]
    fn bits_of_a_map() {
        let map = [0x8000_0001, 0x0000_0002];
        assert!(mapbit(&map, 0) && mapbit(&map, 31) && mapbit(&map, 33));
        assert!(!mapbit(&map, 1) && !mapbit(&map, 32) && !mapbit(&map, 63));
        assert!(!mapbit(&map, 64) && !mapbit(&map, u32::MAX));
        assert!(!mapbit(&[], 0));
    }

    #[test]
    fn general_categories_follow_the_first_letter() {
        let starts = [
            (UCP_CC, UCP_C),
            (UCP_LL, UCP_L),
            (UCP_MC, UCP_M),
            (UCP_ND, UCP_N),
            (UCP_PC, UCP_P),
            (UCP_SC, UCP_S),
            (UCP_ZL, UCP_Z),
        ];
        for (index, &general) in UCP_GENTYPE.iter().enumerate() {
            let expected = starts
                .iter()
                .rev()
                .find(|(first, _)| usize::from(*first) <= index)
                .unwrap()
                .1;
            assert_eq!(general, expected, "category {index}");
        }
    }

    #[test]
    fn grapheme_break_rules() {
        let joined = |left: u8, right: u8| UCP_GBTABLE[usize::from(left)] & gb(right) != 0;
        assert!(joined(UCP_GB_CR, UCP_GB_LF));
        assert!(!joined(UCP_GB_LF, UCP_GB_CR));
        assert!(!joined(UCP_GB_CR, UCP_GB_EXTEND));
        assert!(!joined(UCP_GB_CONTROL, UCP_GB_EXTEND));
        assert!(joined(UCP_GB_OTHER, UCP_GB_EXTEND));
        assert!(joined(UCP_GB_OTHER, UCP_GB_SPACINGMARK));
        assert!(joined(UCP_GB_OTHER, UCP_GB_ZWJ));
        assert!(!joined(UCP_GB_OTHER, UCP_GB_OTHER));
        assert!(joined(UCP_GB_PREPEND, UCP_GB_OTHER));
        assert!(!joined(UCP_GB_PREPEND, UCP_GB_CONTROL));
        assert!(!joined(UCP_GB_PREPEND, UCP_GB_EXTENDED_PICTOGRAPHIC));
        assert!(joined(UCP_GB_L, UCP_GB_LVT));
        assert!(!joined(UCP_GB_L, UCP_GB_T));
        assert!(joined(UCP_GB_LV, UCP_GB_T));
        assert!(!joined(UCP_GB_LVT, UCP_GB_V));
        assert!(joined(UCP_GB_REGIONAL_INDICATOR, UCP_GB_REGIONAL_INDICATOR));
        assert!(!joined(UCP_GB_REGIONAL_INDICATOR, UCP_GB_EXTEND));
        assert!(joined(UCP_GB_ZWJ, UCP_GB_EXTENDED_PICTOGRAPHIC));
        assert!(!joined(UCP_GB_EXTEND, UCP_GB_EXTENDED_PICTOGRAPHIC));
    }

    #[test]
    fn properties_are_found_by_name() {
        let found = |name: &[u8]| utt_search(name).map(|entry| (entry.ptype, entry.value));
        let entry = |ptype: u8, value: u8| Some((u16::from(ptype), u16::from(value)));
        assert_eq!(found(b"latin"), entry(PT_SCX, UCP_LATIN));
        assert_eq!(found(b"latn"), entry(PT_SCX, UCP_LATIN));
        assert_eq!(found(b"lu"), entry(PT_PC, UCP_LU));
        assert_eq!(found(b"l"), entry(PT_GC, UCP_L));
        assert_eq!(found(b"l&"), entry(PT_LAMP, 0));
        assert_eq!(found(b"lc"), entry(PT_LAMP, 0));
        assert_eq!(found(b"whitespace"), entry(PT_BOOL, UCP_WHITE_SPACE));
        assert_eq!(found(b"unknown"), entry(PT_SC, UCP_UNKNOWN));
        assert_eq!(found(UTT[0].name()), Some((UTT[0].ptype, UTT[0].value)));
        let last = UTT.last().unwrap();
        assert_eq!(found(last.name()), Some((last.ptype, last.value)));
        for name in [&b""[..], b"Latin", b"lati", b"latinx", b"zzzzz", b"latin\0"] {
            assert_eq!(found(name), None);
        }
    }

    #[test]
    fn names_of_properties_are_in_order() {
        assert!(UTT.windows(2).all(|pair| pair[0].name() < pair[1].name()));
        assert_eq!(UTT_NAMES.last(), Some(&0));
        let last = UTT.last().unwrap();
        assert_eq!(
            usize::from(last.name_offset) + last.name().len() + 1,
            UTT_NAMES.len()
        );
    }

    #[test]
    fn last_code_point_has_its_own_record() {
        // The last code point differs from the record for values above it.
        assert_eq!(ucd_bidiclass(0x10ffff), crate::ucd::ucp::UCP_BIDI_BN);
    }
}
