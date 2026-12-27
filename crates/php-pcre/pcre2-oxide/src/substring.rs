//! The captured strings of a match, by number and by name. After
//! pcre2_substring.c.
//!
//! The match data of the original points to its pattern and subject. Here
//! the caller passes both, and they must be the ones of the last match.

use crate::code_unit::CodeUnit;
use crate::compile::Compiled;
use crate::consts::*;
use crate::match_data::Results;
use crate::name_table::NameTable;

/// The entries of the name table with a name, as the indexes of the first
/// and the last one, `pcre2_substring_nametable_scan()`. Gives
/// `PCRE2_ERROR_NOSUBSTRING` for a name that is absent.
pub fn substring_nametable_scan<U: CodeUnit, P: Compiled<U> + ?Sized>(
    code: &P,
    name: &[U],
) -> Result<(usize, usize), i32> {
    let table = NameTable::of(code.real_code());
    let count = usize::from(code.real_code().name_count);
    let (mut bot, mut top) = (0, count);
    while top > bot {
        let mid = (top + bot) / 2;
        match name.cmp(table.name(mid)) {
            std::cmp::Ordering::Equal => {
                let mut first = mid;
                while first > 0 && name == table.name(first - 1) {
                    first -= 1;
                }
                let mut last = mid;
                while last + 1 < count && name == table.name(last + 1) {
                    last += 1;
                }
                return Ok((first, last));
            }
            std::cmp::Ordering::Greater => bot = mid + 1,
            std::cmp::Ordering::Less => top = mid,
        }
    }
    Err(PCRE2_ERROR_NOSUBSTRING)
}

/// The number of the group with a name, `pcre2_substring_number_from_name()`.
/// Gives `PCRE2_ERROR_NOUNIQUESUBSTRING` when groups share the name.
pub fn substring_number_from_name<U: CodeUnit, P: Compiled<U> + ?Sized>(
    code: &P,
    name: &[U],
) -> Result<u32, i32> {
    let (first, last) = substring_nametable_scan(code, name)?;
    if first != last {
        return Err(PCRE2_ERROR_NOUNIQUESUBSTRING);
    }
    Ok(NameTable::of(code.real_code()).number(first))
}

/// The length of a captured string, `pcre2_substring_length_bynumber()`.
/// The start of a match can be after its end through `\K` in an
/// assertion, which counts as an empty string.
pub fn substring_length_bynumber<U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    number: u32,
) -> Result<usize, i32> {
    let rc = match_data.rc();
    if rc == PCRE2_ERROR_PARTIAL {
        if number > 0 {
            return Err(PCRE2_ERROR_PARTIAL);
        }
    } else if rc < 0 {
        return Err(rc);
    }
    // After a DFA match the vector has matches, as many as the return
    // code says, or a full vector for a return code of zero.
    if !match_data.matched_by_dfa() && number > u32::from(code.real_code().top_bracket) {
        return Err(PCRE2_ERROR_NOSUBSTRING);
    }
    if number >= pairs_of(match_data) {
        return Err(PCRE2_ERROR_UNAVAILABLE);
    }
    let left = match_data.ovector()[2 * number as usize];
    let right = match_data.ovector()[2 * number as usize + 1];
    let unset = if match_data.matched_by_dfa() {
        rc > 0 && number >= rc as u32
    } else {
        left == PCRE2_UNSET
    };
    if unset {
        return Err(PCRE2_ERROR_UNSET);
    }
    if left > match_data.subject_length() || right > match_data.subject_length() {
        return Err(PCRE2_ERROR_INVALIDOFFSET);
    }
    Ok(right.saturating_sub(left))
}

/// A captured string as a part of the subject, which takes no memory.
pub fn substring_ref_bynumber<'s, U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    subject: &'s [U],
    number: u32,
) -> Result<&'s [U], i32> {
    let size = substring_length_bynumber(match_data, code, number)?;
    let left = match_data.ovector()[2 * number as usize];
    subject
        .get(left..left + size)
        .ok_or(PCRE2_ERROR_INVALIDOFFSET)
}

/// Copies a captured string into a buffer, with a zero after it,
/// `pcre2_substring_copy_bynumber()`. Gives its length.
pub fn substring_copy_bynumber<U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    subject: &[U],
    number: u32,
    buffer: &mut [U],
) -> Result<usize, i32> {
    let string = substring_ref_bynumber(match_data, code, subject, number)?;
    if string.len() + 1 > buffer.len() {
        return Err(PCRE2_ERROR_NOMEMORY);
    }
    buffer[..string.len()].copy_from_slice(string);
    buffer[string.len()] = U::default();
    Ok(string.len())
}

/// A captured string in new memory, `pcre2_substring_get_bynumber()`.
pub fn substring_get_bynumber<U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    subject: &[U],
    number: u32,
) -> Result<Vec<U>, i32> {
    substring_ref_bynumber(match_data, code, subject, number).map(<[U]>::to_vec)
}

/// The number of the first group with a name that is set. Gives
/// `PCRE2_ERROR_UNSET` when the ones in the vector of offsets are unset.
/// A DFA match has no groups to find by name.
pub(crate) fn first_set_number<U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    name: &[U],
) -> Result<u32, i32> {
    if match_data.matched_by_dfa() {
        return Err(PCRE2_ERROR_DFA_UFUNC);
    }
    // A failed match fails before the name is looked up, pcre2_substring.c.
    let rc = match_data.rc();
    if rc < 0 {
        return Err(rc);
    }
    let (first, last) = substring_nametable_scan(code, name)?;
    let mut failure = PCRE2_ERROR_UNAVAILABLE;
    for number in NameTable::of(code.real_code()).numbers(first, last - first + 1) {
        if number < pairs_of(match_data) {
            if match_data.ovector()[2 * number as usize] != PCRE2_UNSET {
                return Ok(number);
            }
            failure = PCRE2_ERROR_UNSET;
        }
    }
    Err(failure)
}

/// `pcre2_substring_length_byname()`. With duplicate names the first group
/// that is set counts.
pub fn substring_length_byname<U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    name: &[U],
) -> Result<usize, i32> {
    let number = first_set_number(match_data, code, name)?;
    substring_length_bynumber(match_data, code, number)
}

/// `pcre2_substring_copy_byname()`.
pub fn substring_copy_byname<U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    subject: &[U],
    name: &[U],
    buffer: &mut [U],
) -> Result<usize, i32> {
    let number = first_set_number(match_data, code, name)?;
    substring_copy_bynumber(match_data, code, subject, number, buffer)
}

/// `pcre2_substring_get_byname()`.
pub fn substring_get_byname<U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    subject: &[U],
    name: &[U],
) -> Result<Vec<U>, i32> {
    substring_ref_byname(match_data, code, subject, name).map(<[U]>::to_vec)
}

/// A captured string by name as a part of the subject, which takes no
/// memory.
pub fn substring_ref_byname<'s, U: CodeUnit, P: Compiled<U> + ?Sized, D: Results<U> + ?Sized>(
    match_data: &D,
    code: &P,
    subject: &'s [U],
    name: &[U],
) -> Result<&'s [U], i32> {
    let number = first_set_number(match_data, code, name)?;
    substring_ref_bynumber(match_data, code, subject, number)
}

/// All captured strings, `pcre2_substring_list_get()`. An unset group gives
/// an empty string. When the vector of offsets was too small, it gives as
/// many as the vector has.
pub fn substring_list_get<U: CodeUnit, D: Results<U> + ?Sized>(
    match_data: &D,
    subject: &[U],
) -> Result<Vec<Vec<U>>, i32> {
    Ok(substring_list_ref(match_data, subject)?
        .map(<[U]>::to_vec)
        .collect())
}

/// The size in bytes of the block of `pcre2_substring_list_get()` for
/// these strings after the memory functions at its start. It has the pointers to the strings with a null after
/// them, their lengths when the caller asks for them, and the strings,
/// each with a zero, `pcre2_substring_list_get()`. The strings of nested groups
/// overlap, so the size can overflow, which gives nothing.
pub fn substring_list_bytes<'a, U: CodeUnit + 'a>(
    strings: impl Iterator<Item = &'a [U]> + Clone,
    lengths: bool,
) -> Option<usize> {
    let header = if lengths { 2 } else { 1 } * size_of::<usize>();
    let mut size = size_of::<usize>();
    for string in strings {
        let units = string.len().checked_add(1)?;
        let bytes = units.checked_mul(size_of::<U>())?.checked_add(header)?;
        size = size.checked_add(bytes)?;
    }
    Some(size)
}

/// The strings of `substring_list_get()` as parts of the subject, which
/// take no memory.
pub fn substring_list_ref<'a, U: CodeUnit, D: Results<U> + ?Sized>(
    match_data: &'a D,
    subject: &'a [U],
) -> Result<impl ExactSizeIterator<Item = &'a [U]> + Clone + 'a, i32> {
    let rc = match_data.rc();
    if rc < 0 {
        return Err(rc);
    }
    let count = if rc == 0 {
        match_data.ovector().len() / 2
    } else {
        rc as usize
    };
    let pairs = match_data.ovector().get(..2 * count).unwrap_or_default();
    Ok(pairs.chunks(2).map(move |pair| {
        let size = pair[1].saturating_sub(pair[0]);
        if size == 0 {
            &[][..]
        } else {
            subject.get(pair[0]..pair[1]).unwrap_or_default()
        }
    }))
}

/// The number of pairs in the vector of offsets of a block.
fn pairs_of<U: CodeUnit, D: Results<U> + ?Sized>(match_data: &D) -> u32 {
    (match_data.ovector().len() / 2) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;
    use crate::compile::Code;
    use crate::context::CompileContext;
    use crate::match_data::MatchData;
    use crate::r#match::match_pattern;

    fn matched(pattern: &[u8], options: u32, subject: &[u8]) -> (Code, MatchData) {
        let code = compile(pattern, options, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        assert!(match_pattern(&code, subject, 0, 0, &mut data, None) >= 0);
        (code, data)
    }

    #[test]
    fn strings_are_found_by_number() {
        let subject = b"xaby";
        let (code, data) = matched(b"(a)(?:(z)|b)(q)?", 0, subject);
        assert_eq!(
            substring_get_bynumber(&data, &code, subject, 0),
            Ok(b"ab".to_vec())
        );
        assert_eq!(substring_length_bynumber(&data, &code, 1), Ok(1));
        assert_eq!(
            substring_get_bynumber(&data, &code, subject, 2),
            Err(PCRE2_ERROR_UNSET)
        );
        assert_eq!(
            substring_length_bynumber(&data, &code, 3),
            Err(PCRE2_ERROR_UNSET)
        );
        assert_eq!(
            substring_length_bynumber(&data, &code, 4),
            Err(PCRE2_ERROR_NOSUBSTRING)
        );

        let mut buffer = [0xff; 3];
        assert_eq!(
            substring_copy_bynumber(&data, &code, subject, 0, &mut buffer),
            Ok(2)
        );
        assert_eq!(buffer, *b"ab\0");
        let mut small = [0; 2];
        assert_eq!(
            substring_copy_bynumber(&data, &code, subject, 0, &mut small),
            Err(PCRE2_ERROR_NOMEMORY)
        );
        assert_eq!(
            substring_list_get(&data, subject),
            Ok(vec![b"ab".to_vec(), b"a".to_vec()])
        );
    }

    #[test]
    fn partial_short_and_failed_matches_limit_the_strings() {
        // A partial match has the string of the whole match only.
        let code = compile(b"(a)bc", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let rc = match_pattern(&code, b"ab", 0, PCRE2_PARTIAL_HARD, &mut data, None);
        assert_eq!(rc, PCRE2_ERROR_PARTIAL);
        assert_eq!(
            substring_get_bynumber(&data, &code, b"ab", 0),
            Ok(b"ab".to_vec())
        );
        assert_eq!(
            substring_length_bynumber(&data, &code, 1),
            Err(PCRE2_ERROR_PARTIAL)
        );

        // A vector too small for the groups gives a return code of zero.
        let code = compile(b"(a)(?<n>b)", 0, None).unwrap();
        let mut data = MatchData::new(1);
        assert_eq!(match_pattern(&code, b"ab", 0, 0, &mut data, None), 0);
        assert_eq!(
            substring_length_bynumber(&data, &code, 1),
            Err(PCRE2_ERROR_UNAVAILABLE)
        );
        assert_eq!(
            substring_length_byname(&data, &code, b"n"),
            Err(PCRE2_ERROR_UNAVAILABLE)
        );
        assert_eq!(substring_list_get(&data, b"ab"), Ok(vec![b"ab".to_vec()]));

        // A failed match passes its error on.
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(
            match_pattern(&code, b"x", 0, 0, &mut data, None),
            PCRE2_ERROR_NOMATCH
        );
        assert_eq!(substring_list_get(&data, b"x"), Err(PCRE2_ERROR_NOMATCH));
        assert_eq!(
            substring_get_byname(&data, &code, b"x", b"n"),
            Err(PCRE2_ERROR_NOMATCH)
        );
        // The error comes before the name is looked up.
        assert_eq!(
            substring_length_byname(&data, &code, b"unknown"),
            Err(PCRE2_ERROR_NOMATCH)
        );

        // A block that no match used says so.
        let data = MatchData::from_pattern(&code);
        assert_eq!(
            substring_length_bynumber(&data, &code, 0),
            Err(PCRE2_ERROR_FRESHMATCHDATA)
        );
        assert_eq!(
            substring_length_byname(&data, &code, b"unknown"),
            Err(PCRE2_ERROR_FRESHMATCHDATA)
        );
        assert_eq!(
            substring_list_get(&data, b"x"),
            Err(PCRE2_ERROR_FRESHMATCHDATA)
        );
    }

    #[test]
    fn a_match_that_starts_after_its_end_is_an_empty_string() {
        let mut context = CompileContext::new();
        context.set_compile_extra_options(PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK);
        let code = compile(b"a(?=b\\K)", 0, Some(&context)).unwrap();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(match_pattern(&code, b"ab", 0, 0, &mut data, None), 1);
        assert_eq!(&data.ovector()[..2], [2, 1]);
        assert_eq!(substring_length_bynumber(&data, &code, 0), Ok(0));
        assert_eq!(
            substring_get_bynumber(&data, &code, b"ab", 0),
            Ok(Vec::new())
        );
        assert_eq!(substring_list_get(&data, b"ab"), Ok(vec![Vec::new()]));
    }

    #[test]
    fn strings_are_copied_by_name() {
        let subject = b"xb";
        let (code, data) = matched(b"(?<n>a)|(?<n>b)", PCRE2_DUPNAMES, subject);
        let mut buffer = [0xff; 2];
        assert_eq!(
            substring_copy_byname(&data, &code, subject, b"n", &mut buffer),
            Ok(1)
        );
        assert_eq!(buffer, *b"b\0");
        assert_eq!(
            substring_copy_byname(&data, &code, subject, b"n", &mut buffer[..1]),
            Err(PCRE2_ERROR_NOMEMORY)
        );
    }

    #[test]
    fn strings_are_found_by_name() {
        let subject = b"b";
        let (code, data) = matched(b"(?<n>a)|(?<n>b)|(?<m>c)", PCRE2_DUPNAMES, subject);
        assert_eq!(
            substring_get_byname(&data, &code, subject, b"n"),
            Ok(b"b".to_vec())
        );
        assert_eq!(
            substring_length_byname(&data, &code, b"m"),
            Err(PCRE2_ERROR_UNSET)
        );
        assert_eq!(
            substring_length_byname(&data, &code, b"x"),
            Err(PCRE2_ERROR_NOSUBSTRING)
        );
        assert_eq!(substring_number_from_name(&code, b"m"), Ok(3));
        assert_eq!(
            substring_number_from_name(&code, b"n"),
            Err(PCRE2_ERROR_NOUNIQUESUBSTRING)
        );
    }
}
