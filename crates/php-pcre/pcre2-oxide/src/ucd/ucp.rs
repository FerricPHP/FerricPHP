//! The values of the Unicode properties, after pcre2_ucp.h.
//
// php-pcre: converted from php-src ext/pcre/pcre2lib/pcre2_ucp.h, which is
// PCRE2 10.44 with Unicode 15.0.0 (the tables of the published crate are
// Unicode 17.0.0's). See PATCHES.md.

// The general character categories.

pub const UCP_C: u8 = 0;
pub const UCP_L: u8 = 1;
pub const UCP_M: u8 = 2;
pub const UCP_N: u8 = 3;
pub const UCP_P: u8 = 4;
pub const UCP_S: u8 = 5;
pub const UCP_Z: u8 = 6;

// The particular character categories. The table of auto-possessification
// depends on the values of these two groups.

/// Control
pub const UCP_CC: u8 = 0;
/// Format
pub const UCP_CF: u8 = 1;
/// Unassigned
pub const UCP_CN: u8 = 2;
/// Private use
pub const UCP_CO: u8 = 3;
/// Surrogate
pub const UCP_CS: u8 = 4;
/// Lower case letter
pub const UCP_LL: u8 = 5;
/// Modifier letter
pub const UCP_LM: u8 = 6;
/// Other letter
pub const UCP_LO: u8 = 7;
/// Title case letter
pub const UCP_LT: u8 = 8;
/// Upper case letter
pub const UCP_LU: u8 = 9;
/// Spacing mark
pub const UCP_MC: u8 = 10;
/// Enclosing mark
pub const UCP_ME: u8 = 11;
/// Non-spacing mark
pub const UCP_MN: u8 = 12;
/// Decimal number
pub const UCP_ND: u8 = 13;
/// Letter number
pub const UCP_NL: u8 = 14;
/// Other number
pub const UCP_NO: u8 = 15;
/// Connector punctuation
pub const UCP_PC: u8 = 16;
/// Dash punctuation
pub const UCP_PD: u8 = 17;
/// Close punctuation
pub const UCP_PE: u8 = 18;
/// Final punctuation
pub const UCP_PF: u8 = 19;
/// Initial punctuation
pub const UCP_PI: u8 = 20;
/// Other punctuation
pub const UCP_PO: u8 = 21;
/// Open punctuation
pub const UCP_PS: u8 = 22;
/// Currency symbol
pub const UCP_SC: u8 = 23;
/// Modifier symbol
pub const UCP_SK: u8 = 24;
/// Mathematical symbol
pub const UCP_SM: u8 = 25;
/// Other symbol
pub const UCP_SO: u8 = 26;
/// Line separator
pub const UCP_ZL: u8 = 27;
/// Paragraph separator
pub const UCP_ZP: u8 = 28;
/// Space separator
pub const UCP_ZS: u8 = 29;

// The Boolean properties.

pub const UCP_ASCII: u8 = 0;
pub const UCP_ASCII_HEX_DIGIT: u8 = 1;
pub const UCP_ALPHABETIC: u8 = 2;
pub const UCP_BIDI_CONTROL: u8 = 3;
pub const UCP_BIDI_MIRRORED: u8 = 4;
pub const UCP_CASE_IGNORABLE: u8 = 5;
pub const UCP_CASED: u8 = 6;
pub const UCP_CHANGES_WHEN_CASEFOLDED: u8 = 7;
pub const UCP_CHANGES_WHEN_CASEMAPPED: u8 = 8;
pub const UCP_CHANGES_WHEN_LOWERCASED: u8 = 9;
pub const UCP_CHANGES_WHEN_TITLECASED: u8 = 10;
pub const UCP_CHANGES_WHEN_UPPERCASED: u8 = 11;
pub const UCP_DASH: u8 = 12;
pub const UCP_DEFAULT_IGNORABLE_CODE_POINT: u8 = 13;
pub const UCP_DEPRECATED: u8 = 14;
pub const UCP_DIACRITIC: u8 = 15;
pub const UCP_EMOJI: u8 = 16;
pub const UCP_EMOJI_COMPONENT: u8 = 17;
pub const UCP_EMOJI_MODIFIER: u8 = 18;
pub const UCP_EMOJI_MODIFIER_BASE: u8 = 19;
pub const UCP_EMOJI_PRESENTATION: u8 = 20;
pub const UCP_EXTENDED_PICTOGRAPHIC: u8 = 21;
pub const UCP_EXTENDER: u8 = 22;
pub const UCP_GRAPHEME_BASE: u8 = 23;
pub const UCP_GRAPHEME_EXTEND: u8 = 24;
pub const UCP_GRAPHEME_LINK: u8 = 25;
pub const UCP_HEX_DIGIT: u8 = 26;
pub const UCP_IDS_BINARY_OPERATOR: u8 = 27;
pub const UCP_IDS_TRINARY_OPERATOR: u8 = 28;
pub const UCP_ID_CONTINUE: u8 = 29;
pub const UCP_ID_START: u8 = 30;
pub const UCP_IDEOGRAPHIC: u8 = 31;
pub const UCP_JOIN_CONTROL: u8 = 32;
pub const UCP_LOGICAL_ORDER_EXCEPTION: u8 = 33;
pub const UCP_LOWERCASE: u8 = 34;
pub const UCP_MATH: u8 = 35;
pub const UCP_NONCHARACTER_CODE_POINT: u8 = 36;
pub const UCP_PATTERN_SYNTAX: u8 = 37;
pub const UCP_PATTERN_WHITE_SPACE: u8 = 38;
pub const UCP_PREPENDED_CONCATENATION_MARK: u8 = 39;
pub const UCP_QUOTATION_MARK: u8 = 40;
pub const UCP_RADICAL: u8 = 41;
pub const UCP_REGIONAL_INDICATOR: u8 = 42;
pub const UCP_SENTENCE_TERMINAL: u8 = 43;
pub const UCP_SOFT_DOTTED: u8 = 44;
pub const UCP_TERMINAL_PUNCTUATION: u8 = 45;
pub const UCP_UNIFIED_IDEOGRAPH: u8 = 46;
pub const UCP_UPPERCASE: u8 = 47;
pub const UCP_VARIATION_SELECTOR: u8 = 48;
pub const UCP_WHITE_SPACE: u8 = 49;
pub const UCP_XID_CONTINUE: u8 = 50;
pub const UCP_XID_START: u8 = 51;

/// The number of Boolean properties.
pub const UCP_BPROP_COUNT: usize = 52;

/// The number of words in an entry of `UCD_BOOLPROP_SETS`.
pub const UCD_BOOLPROP_SETS_ITEM_SIZE: usize = 2;

// The bidi classes.

/// Arabic_Letter
pub const UCP_BIDI_AL: u8 = 0;
/// Arabic_Number
pub const UCP_BIDI_AN: u8 = 1;
/// Paragraph_Separator
pub const UCP_BIDI_B: u8 = 2;
/// Boundary_Neutral
pub const UCP_BIDI_BN: u8 = 3;
/// Common_Separator
pub const UCP_BIDI_CS: u8 = 4;
/// European_Number
pub const UCP_BIDI_EN: u8 = 5;
/// European_Separator
pub const UCP_BIDI_ES: u8 = 6;
/// European_Terminator
pub const UCP_BIDI_ET: u8 = 7;
/// First_Strong_Isolate
pub const UCP_BIDI_FSI: u8 = 8;
/// Left_To_Right
pub const UCP_BIDI_L: u8 = 9;
/// Left_To_Right_Embedding
pub const UCP_BIDI_LRE: u8 = 10;
/// Left_To_Right_Isolate
pub const UCP_BIDI_LRI: u8 = 11;
/// Left_To_Right_Override
pub const UCP_BIDI_LRO: u8 = 12;
/// Nonspacing_Mark
pub const UCP_BIDI_NSM: u8 = 13;
/// Other_Neutral
pub const UCP_BIDI_ON: u8 = 14;
/// Pop_Directional_Format
pub const UCP_BIDI_PDF: u8 = 15;
/// Pop_Directional_Isolate
pub const UCP_BIDI_PDI: u8 = 16;
/// Right_To_Left
pub const UCP_BIDI_R: u8 = 17;
/// Right_To_Left_Embedding
pub const UCP_BIDI_RLE: u8 = 18;
/// Right_To_Left_Isolate
pub const UCP_BIDI_RLI: u8 = 19;
/// Right_To_Left_Override
pub const UCP_BIDI_RLO: u8 = 20;
/// Segment_Separator
pub const UCP_BIDI_S: u8 = 21;
/// White_Space
pub const UCP_BIDI_WS: u8 = 22;

// The grapheme break properties. Extended_Pictographic comes from the
// file emoji-data.txt.

pub const UCP_GB_CR: u8 = 0;
pub const UCP_GB_LF: u8 = 1;
pub const UCP_GB_CONTROL: u8 = 2;
pub const UCP_GB_EXTEND: u8 = 3;
pub const UCP_GB_PREPEND: u8 = 4;
pub const UCP_GB_SPACINGMARK: u8 = 5;
/// Hangul syllable type L
pub const UCP_GB_L: u8 = 6;
/// Hangul syllable type V
pub const UCP_GB_V: u8 = 7;
/// Hangul syllable type T
pub const UCP_GB_T: u8 = 8;
/// Hangul syllable type LV
pub const UCP_GB_LV: u8 = 9;
/// Hangul syllable type LVT
pub const UCP_GB_LVT: u8 = 10;
pub const UCP_GB_REGIONAL_INDICATOR: u8 = 11;
pub const UCP_GB_OTHER: u8 = 12;
pub const UCP_GB_ZWJ: u8 = 13;
pub const UCP_GB_EXTENDED_PICTOGRAPHIC: u8 = 14;

// The scripts. The ones that have characters in other scripts come first.

pub const UCP_LATIN: u8 = 0;
pub const UCP_GREEK: u8 = 1;
pub const UCP_CYRILLIC: u8 = 2;
pub const UCP_ARABIC: u8 = 3;
pub const UCP_SYRIAC: u8 = 4;
pub const UCP_THAANA: u8 = 5;
pub const UCP_DEVANAGARI: u8 = 6;
pub const UCP_BENGALI: u8 = 7;
pub const UCP_GURMUKHI: u8 = 8;
pub const UCP_GUJARATI: u8 = 9;
pub const UCP_ORIYA: u8 = 10;
pub const UCP_TAMIL: u8 = 11;
pub const UCP_TELUGU: u8 = 12;
pub const UCP_KANNADA: u8 = 13;
pub const UCP_MALAYALAM: u8 = 14;
pub const UCP_SINHALA: u8 = 15;
pub const UCP_MYANMAR: u8 = 16;
pub const UCP_GEORGIAN: u8 = 17;
pub const UCP_HANGUL: u8 = 18;
pub const UCP_MONGOLIAN: u8 = 19;
pub const UCP_HIRAGANA: u8 = 20;
pub const UCP_KATAKANA: u8 = 21;
pub const UCP_BOPOMOFO: u8 = 22;
pub const UCP_HAN: u8 = 23;
pub const UCP_YI: u8 = 24;
pub const UCP_TAGALOG: u8 = 25;
pub const UCP_HANUNOO: u8 = 26;
pub const UCP_BUHID: u8 = 27;
pub const UCP_TAGBANWA: u8 = 28;
pub const UCP_LIMBU: u8 = 29;
pub const UCP_TAI_LE: u8 = 30;
pub const UCP_LINEAR_B: u8 = 31;
pub const UCP_CYPRIOT: u8 = 32;
pub const UCP_BUGINESE: u8 = 33;
pub const UCP_COPTIC: u8 = 34;
pub const UCP_GLAGOLITIC: u8 = 35;
pub const UCP_SYLOTI_NAGRI: u8 = 36;
pub const UCP_PHAGS_PA: u8 = 37;
pub const UCP_NKO: u8 = 38;
pub const UCP_KAYAH_LI: u8 = 39;
pub const UCP_JAVANESE: u8 = 40;
pub const UCP_KAITHI: u8 = 41;
pub const UCP_MANDAIC: u8 = 42;
pub const UCP_CHAKMA: u8 = 43;
pub const UCP_SHARADA: u8 = 44;
pub const UCP_TAKRI: u8 = 45;
pub const UCP_DUPLOYAN: u8 = 46;
pub const UCP_GRANTHA: u8 = 47;
pub const UCP_KHOJKI: u8 = 48;
pub const UCP_LINEAR_A: u8 = 49;
pub const UCP_MAHAJANI: u8 = 50;
pub const UCP_MANICHAEAN: u8 = 51;
pub const UCP_MODI: u8 = 52;
pub const UCP_OLD_PERMIC: u8 = 53;
pub const UCP_PSALTER_PAHLAVI: u8 = 54;
pub const UCP_KHUDAWADI: u8 = 55;
pub const UCP_TIRHUTA: u8 = 56;
pub const UCP_MULTANI: u8 = 57;
pub const UCP_ADLAM: u8 = 58;
pub const UCP_MASARAM_GONDI: u8 = 59;
pub const UCP_DOGRA: u8 = 60;
pub const UCP_GUNJALA_GONDI: u8 = 61;
pub const UCP_HANIFI_ROHINGYA: u8 = 62;
pub const UCP_SOGDIAN: u8 = 63;
pub const UCP_NANDINAGARI: u8 = 64;
pub const UCP_YEZIDI: u8 = 65;
pub const UCP_CYPRO_MINOAN: u8 = 66;
pub const UCP_OLD_UYGHUR: u8 = 67;

// The scripts without characters in other scripts.

pub const UCP_UNKNOWN: u8 = 68;
pub const UCP_COMMON: u8 = 69;
pub const UCP_ARMENIAN: u8 = 70;
pub const UCP_HEBREW: u8 = 71;
pub const UCP_THAI: u8 = 72;
pub const UCP_LAO: u8 = 73;
pub const UCP_TIBETAN: u8 = 74;
pub const UCP_ETHIOPIC: u8 = 75;
pub const UCP_CHEROKEE: u8 = 76;
pub const UCP_CANADIAN_ABORIGINAL: u8 = 77;
pub const UCP_OGHAM: u8 = 78;
pub const UCP_RUNIC: u8 = 79;
pub const UCP_KHMER: u8 = 80;
pub const UCP_OLD_ITALIC: u8 = 81;
pub const UCP_GOTHIC: u8 = 82;
pub const UCP_DESERET: u8 = 83;
pub const UCP_INHERITED: u8 = 84;
pub const UCP_UGARITIC: u8 = 85;
pub const UCP_SHAVIAN: u8 = 86;
pub const UCP_OSMANYA: u8 = 87;
pub const UCP_BRAILLE: u8 = 88;
pub const UCP_NEW_TAI_LUE: u8 = 89;
pub const UCP_TIFINAGH: u8 = 90;
pub const UCP_OLD_PERSIAN: u8 = 91;
pub const UCP_KHAROSHTHI: u8 = 92;
pub const UCP_BALINESE: u8 = 93;
pub const UCP_CUNEIFORM: u8 = 94;
pub const UCP_PHOENICIAN: u8 = 95;
pub const UCP_SUNDANESE: u8 = 96;
pub const UCP_LEPCHA: u8 = 97;
pub const UCP_OL_CHIKI: u8 = 98;
pub const UCP_VAI: u8 = 99;
pub const UCP_SAURASHTRA: u8 = 100;
pub const UCP_REJANG: u8 = 101;
pub const UCP_LYCIAN: u8 = 102;
pub const UCP_CARIAN: u8 = 103;
pub const UCP_LYDIAN: u8 = 104;
pub const UCP_CHAM: u8 = 105;
pub const UCP_TAI_THAM: u8 = 106;
pub const UCP_TAI_VIET: u8 = 107;
pub const UCP_AVESTAN: u8 = 108;
pub const UCP_EGYPTIAN_HIEROGLYPHS: u8 = 109;
pub const UCP_SAMARITAN: u8 = 110;
pub const UCP_LISU: u8 = 111;
pub const UCP_BAMUM: u8 = 112;
pub const UCP_MEETEI_MAYEK: u8 = 113;
pub const UCP_IMPERIAL_ARAMAIC: u8 = 114;
pub const UCP_OLD_SOUTH_ARABIAN: u8 = 115;
pub const UCP_INSCRIPTIONAL_PARTHIAN: u8 = 116;
pub const UCP_INSCRIPTIONAL_PAHLAVI: u8 = 117;
pub const UCP_OLD_TURKIC: u8 = 118;
pub const UCP_BATAK: u8 = 119;
pub const UCP_BRAHMI: u8 = 120;
pub const UCP_MEROITIC_CURSIVE: u8 = 121;
pub const UCP_MEROITIC_HIEROGLYPHS: u8 = 122;
pub const UCP_MIAO: u8 = 123;
pub const UCP_SORA_SOMPENG: u8 = 124;
pub const UCP_CAUCASIAN_ALBANIAN: u8 = 125;
pub const UCP_BASSA_VAH: u8 = 126;
pub const UCP_ELBASAN: u8 = 127;
pub const UCP_PAHAWH_HMONG: u8 = 128;
pub const UCP_MENDE_KIKAKUI: u8 = 129;
pub const UCP_MRO: u8 = 130;
pub const UCP_OLD_NORTH_ARABIAN: u8 = 131;
pub const UCP_NABATAEAN: u8 = 132;
pub const UCP_PALMYRENE: u8 = 133;
pub const UCP_PAU_CIN_HAU: u8 = 134;
pub const UCP_SIDDHAM: u8 = 135;
pub const UCP_WARANG_CITI: u8 = 136;
pub const UCP_AHOM: u8 = 137;
pub const UCP_ANATOLIAN_HIEROGLYPHS: u8 = 138;
pub const UCP_HATRAN: u8 = 139;
pub const UCP_OLD_HUNGARIAN: u8 = 140;
pub const UCP_SIGNWRITING: u8 = 141;
pub const UCP_BHAIKSUKI: u8 = 142;
pub const UCP_MARCHEN: u8 = 143;
pub const UCP_NEWA: u8 = 144;
pub const UCP_OSAGE: u8 = 145;
pub const UCP_TANGUT: u8 = 146;
pub const UCP_NUSHU: u8 = 147;
pub const UCP_SOYOMBO: u8 = 148;
pub const UCP_ZANABAZAR_SQUARE: u8 = 149;
pub const UCP_MAKASAR: u8 = 150;
pub const UCP_MEDEFAIDRIN: u8 = 151;
pub const UCP_OLD_SOGDIAN: u8 = 152;
pub const UCP_ELYMAIC: u8 = 153;
pub const UCP_NYIAKENG_PUACHUE_HMONG: u8 = 154;
pub const UCP_WANCHO: u8 = 155;
pub const UCP_CHORASMIAN: u8 = 156;
pub const UCP_DIVES_AKURU: u8 = 157;
pub const UCP_KHITAN_SMALL_SCRIPT: u8 = 158;
pub const UCP_TANGSA: u8 = 159;
pub const UCP_TOTO: u8 = 160;
pub const UCP_VITHKUQI: u8 = 161;
pub const UCP_KAWI: u8 = 162;
pub const UCP_NAG_MUNDARI: u8 = 163;

/// The number of scripts.
pub const UCP_SCRIPT_COUNT: usize = 164;

/// The number of words in an entry of `UCD_SCRIPT_SETS`.
pub const UCD_SCRIPT_SETS_ITEM_SIZE: usize = 3;
