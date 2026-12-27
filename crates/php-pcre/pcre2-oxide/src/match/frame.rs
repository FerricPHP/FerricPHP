//! The backtracking frame, `heapframe` of pcre2_intmodedep.h, and the
//! views through which the engine reads and writes it.
//!
//! The opcodes reach a frame through the methods of a view alone, as the
//! original reaches it through its `F` and `L` macros. Where the frames
//! and their vectors of offsets live is the business of this file.
//!
//! The frames lie one after another in one buffer of words of eight
//! bytes, with the layout of the 64-bit build of the original. A frame is
//! fifteen words of fields and then its vector of offsets, two words for
//! each capture group. A frame is known by the offset of its first word in
//! the buffer, as the original knows it by its offset in bytes.
//!
//! The state that an opcode keeps over `RMATCH` is the union `fields` of
//! the original, four words. Each opcode sees them through an overlay
//! with the name and the order of fields of its member of the union. A
//! pair of `uint32_t` shares a word, each in its half, so that a count or
//! a character is read and written on its own, without the other half.

use crate::match_data::Word;
use std::ops::{Deref, DerefMut, Range};

/// The count of words of a frame before its vector of offsets,
/// `offsetof(heapframe, ovector)` in words.
pub(crate) const HEADER_WORDS: usize = 15;
/// The first word of the union `fields`.
const FIELDS: usize = 4;
/// The first word of the part that a new frame starts with as a copy,
/// `offsetof(heapframe, eptr)` in words. The fields from `eptr` on and the
/// vector of offsets lie together and are copied as one block, as the
/// original copies them.
const TAIL: usize = 8;
/// The word of the mark, a position in the code. No mark is zero, the
/// null pointer of the original, where no name can start.
const MARK: usize = 10;

/// The words of a backtracking frame before its vector of offsets: 0
/// `ecode`, 1 `back_frame`, 2 `rdepth` and `group_frame_type`, 3
/// `return_id`, `op`, `byte1`, `byte2` and `extra`, which the original
/// does not have, 4 to 7 the union `fields`, 8 `eptr`, 9 `start_match`,
/// 10 `mark`, 11 `recurse_last_used`, 12 `current_recurse` and
/// `capture_last`, 13 `last_group_offset`, 14 `offset_top`.
pub(crate) type Frame = [Word; HEADER_WORDS];

/// A view of a frame. `F` is a shared borrow for reading or a unique one
/// for writing as well.
#[derive(Clone, Copy)]
pub(crate) struct View<F>(F);

/// A frame for reading.
pub(crate) type FrameRef<'a> = View<&'a Frame>;
/// A frame for reading and writing.
pub(crate) type FrameMut<'a> = View<&'a mut Frame>;

/// Makes the methods that read and write the fields of a frame outside the
/// union. A field is the number of its word, its part of the word and the
/// names of the two methods.
macro_rules! frame_fields {
    ($($(#[$doc:meta])* $word:literal $part:ty, $get:ident, $set:ident;)*) => {
        impl<F: Deref<Target = Frame>> View<F> {
            $(
                $(#[$doc])*
                #[inline(always)]
                pub(crate) fn $get(&self) -> <$part as Part>::Value {
                    <$part as Part>::get(&self.0[$word])
                }
            )*
        }

        impl<F: DerefMut<Target = Frame>> View<F> {
            $(
                #[inline(always)]
                pub(crate) fn $set(&mut self, value: <$part as Part>::Value) {
                    <$part as Part>::put(&mut self.0[$word], value);
                }
            )*
        }
    };
}

frame_fields! {
    /// The position in the code.
    0 Whole, ecode, set_ecode;
    /// The distance to the frame to go back to on `RRETURN`, in words.
    1 Whole, back_frame, set_back_frame;
    /// The count of frames before this one in the original. A group that
    /// the frame runs in place adds one, for the frame of its branch.
    2 Low, rdepth, set_rdepth;
    /// The kind of group that this frame starts, or 0.
    2 High, group_frame_type, set_group_frame_type;
    /// Where this frame resumes after `RMATCH`.
    3 Byte<0>, return_id, set_return_id;
    /// The opcode that this frame works on.
    3 Byte<1>, op, set_op;
    /// A small value of an opcode, such as the length of a character.
    3 Byte<2>, byte1, set_byte1;
    /// Another small value, such as the length of the other case.
    3 Byte<3>, byte2, set_byte2;
    /// The count of words after this frame that are the places of the
    /// groups which the frame runs in place, one frame of words for each.
    /// The original has the frame of the branch of such a group there. The
    /// half of the word is padding in the original.
    3 High, extra, set_extra;
    /// The position in the subject.
    8 Whole, eptr, set_eptr;
    /// The start of the match, which `\K` can move.
    9 Whole, start_match, set_start_match;
    /// The last character used when a recursion started.
    11 Whole, recurse_last_used, set_recurse_last_used;
    /// The number of the group of the innermost recursion.
    12 Low, current_recurse, set_current_recurse;
    /// The number of the most recent capture.
    12 High, capture_last, set_capture_last;
    /// The offset of the frame that started the innermost open group in
    /// the buffer, or `PCRE2_UNSET`.
    13 Whole, last_group_offset, set_last_group_offset;
    /// The count of offsets in the vector of this frame that are in use.
    14 Whole, offset_top, set_offset_top;
}

impl<F: Deref<Target = Frame>> View<F> {
    /// The position of the name of the most recent mark in the code.
    #[inline(always)]
    pub(crate) fn mark(&self) -> Option<usize> {
        match self.0[MARK].whole() {
            0 => None,
            at => Some(at),
        }
    }
}

impl<F: DerefMut<Target = Frame>> View<F> {
    #[inline(always)]
    pub(crate) fn set_mark(&mut self, mark: Option<usize>) {
        self.0[MARK].set_whole(mark.unwrap_or(0));
    }

    /// Moves the code position forward.
    #[inline(always)]
    pub(crate) fn add_ecode(&mut self, count: usize) {
        let ecode = self.ecode();
        self.set_ecode(ecode + count);
    }

    /// Moves the subject position forward.
    #[inline(always)]
    pub(crate) fn add_eptr(&mut self, count: usize) {
        let eptr = self.eptr();
        self.set_eptr(eptr + count);
    }

    /// Moves the subject position back.
    #[inline(always)]
    pub(crate) fn sub_eptr(&mut self, count: usize) {
        let eptr = self.eptr();
        self.set_eptr(eptr - count);
    }
}

/// A place in a word of a frame.
pub(crate) trait Part {
    type Value;
    fn get(word: &Word) -> Self::Value;
    fn put(word: &mut Word, value: Self::Value);
}

/// A whole word, a position or a length.
pub(crate) struct Whole;
/// The first `uint32_t` of a pair in a word.
pub(crate) struct Low;
/// The second `uint32_t` of a pair in a word.
pub(crate) struct High;
/// One of the first four bytes of a word.
pub(crate) struct Byte<const N: usize>;

impl Part for Whole {
    type Value = usize;

    #[inline(always)]
    fn get(word: &Word) -> usize {
        word.whole()
    }

    #[inline(always)]
    fn put(word: &mut Word, value: usize) {
        word.set_whole(value);
    }
}

impl Part for Low {
    type Value = u32;

    #[inline(always)]
    fn get(word: &Word) -> u32 {
        word.low()
    }

    #[inline(always)]
    fn put(word: &mut Word, value: u32) {
        word.set_low(value);
    }
}

impl Part for High {
    type Value = u32;

    #[inline(always)]
    fn get(word: &Word) -> u32 {
        word.high()
    }

    #[inline(always)]
    fn put(word: &mut Word, value: u32) {
        word.set_high(value);
    }
}

impl<const N: usize> Part for Byte<N> {
    type Value = u8;

    #[inline(always)]
    fn get(word: &Word) -> u8 {
        word.byte::<N>()
    }

    #[inline(always)]
    fn put(word: &mut Word, value: u8) {
        word.set_byte::<N>(value);
    }
}

/// Makes an overlay of the union: its type, the method of a view that
/// gives it, and the methods that read and write its fields. A field is
/// the number of its word, its part of the word and the names of the two
/// methods.
macro_rules! overlay {
    (
        $(#[$doc:meta])*
        $method:ident -> $name:ident {
            $($(#[$field_doc:meta])* $word:literal $part:ident $get:ident $set:ident,)*
        }
    ) => {
        $(#[$doc])*
        pub(crate) struct $name<F>(F);

        impl<F: Deref<Target = Frame>> View<F> {
            $(#[$doc])*
            #[inline(always)]
            pub(crate) fn $method(self) -> $name<F> {
                $name(self.0)
            }
        }

        // Some opcodes only write a field, or read it through another
        // method of the overlay.
        #[allow(dead_code)]
        impl<F: Deref<Target = Frame>> $name<F> {
            $(
                $(#[$field_doc])*
                #[inline(always)]
                pub(crate) fn $get(&self) -> <$part as Part>::Value {
                    <$part as Part>::get(&self.0[FIELDS + $word])
                }
            )*
        }

        impl<F: DerefMut<Target = Frame>> $name<F> {
            $(
                #[inline(always)]
                pub(crate) fn $set(&mut self, value: <$part as Part>::Value) {
                    <$part as Part>::put(&mut self.0[FIELDS + $word], value);
                }
            )*
        }

        #[cfg(test)]
        impl $name<&mut Frame> {
            /// Writes another value to each field and reads them all back,
            /// which fails when two fields share a place.
            fn check_fields() {
                let mut frame = Frame::default();
                let mut view = $name(&mut frame);
                let mut number = 0u32;
                $(
                    number += 1;
                    view.$set(number.try_into().unwrap());
                )*
                let mut number = 0u32;
                $(
                    number += 1;
                    assert_eq!(u64::from(number), view.$get() as u64, stringify!($name $get));
                )*
            }
        }
    };
}

/// Gives the overlay of a repeat the step of a minimizing repeat. The
/// counts are the two halves of the word with the given number.
macro_rules! count_up {
    ($($name:ident $word:literal,)*) => {
        $(
            impl<F: DerefMut<Target = Frame>> $name<F> {
                /// One more item for a minimizing repeat, `Lmin++ >= Lmax`
                /// of the original. False when the greatest count is
                /// reached.
                #[inline(always)]
                pub(crate) fn count_up(&mut self) -> bool {
                    let word = &mut self.0[FIELDS + $word];
                    let count = word.low();
                    if count >= word.high() {
                        return false;
                    }
                    word.set_low(count + 1);
                    true
                }
            }
        )*
    };
}

overlay! {
    /// The state of a repeat of one character, `char_repeat`. The frame
    /// has the lengths of the character and of its other case in `byte1`
    /// and `byte2`.
    char_repeat -> CharRepeat {
        /// The position in the subject where the repeat started.
        0 Whole start_eptr set_start_eptr,
        /// The position of a character of several code units in the code.
        1 Whole charptr set_charptr,
        /// The least and the greatest count. A minimizing repeat counts up
        /// in `min`.
        2 Low min set_min,
        2 High max set_max,
        /// The character and its other case.
        3 Low c set_c,
        3 High oc set_oc,
    }
}

overlay! {
    /// The state of a repeat of a character that must not match,
    /// `charnot_repeat`.
    charnot_repeat -> CharnotRepeat {
        0 Whole start_eptr set_start_eptr,
        1 Low min set_min,
        1 High max set_max,
        /// The character and its other case.
        2 Low c set_c,
        2 High oc set_oc,
    }
}

overlay! {
    /// The state of a repeat of a class. One overlay serves the three
    /// kinds of classes, which share their code here. It is
    /// `eclass_repeat` of the original, which has the length that
    /// `class_repeat` and `xclass_repeat` lack.
    class_repeat -> ClassRepeat {
        0 Whole start_eptr set_start_eptr,
        /// The position of the data of the class in the code and its
        /// length.
        1 Whole data set_data,
        2 Whole length set_length,
        3 Low min set_min,
        3 High max set_max,
    }
}

overlay! {
    /// The state of a repeat of a character type, of a property or of
    /// `\X`, `type_repeat`. The frame has the type of a property in
    /// `byte1`, where the original has a resume point for each type.
    type_repeat -> TypeRepeat {
        0 Whole start_eptr set_start_eptr,
        1 Low min set_min,
        1 High max set_max,
        /// The opcode of the type and the value of a property.
        2 Low ctype set_ctype,
        2 High propvalue set_propvalue,
    }
}

overlay! {
    /// The state of a repeat of a back reference, `ref_repeat`. The frame
    /// has the caseless flag and the case options in `byte1` and `byte2`.
    ref_repeat -> RefRepeat {
        /// The position in the subject where the repeat started.
        0 Whole start set_start,
        /// The index of the group in the vector of offsets and the length
        /// of its string.
        1 Whole offset set_offset,
        2 Whole length set_length,
        3 Low min set_min,
        3 High max set_max,
    }
}

count_up! {
    CharRepeat 2,
    CharnotRepeat 1,
    ClassRepeat 3,
    TypeRepeat 1,
    RefRepeat 3,
}

overlay! {
    /// The state of a group loop, `op_bra`.
    op_bra -> OpBra {
        /// The kind of frame that the loop gives to the frames of its
        /// branches.
        0 Low frame_type set_frame_type,
    }
}

overlay! {
    /// The state of a possessive group with an unlimited repeat,
    /// `op_brapos`. The frame has in `byte1` whether the group matched
    /// once and in `byte2` whether it may match zero times.
    op_brapos -> OpBrapos {
        /// The position in the subject where the repetition started.
        0 Whole start_eptr set_start_eptr,
        /// The position of the group in the code.
        1 Whole start_group set_start_group,
        2 Low frame_type set_frame_type,
    }
}

overlay! {
    /// The state of a call of a group, `op_recurse`.
    op_recurse -> OpRecurse {
        /// The position of the branch that runs in the code.
        0 Whole start_branch set_start_branch,
        1 Low frame_type set_frame_type,
    }
}

overlay! {
    /// The state of a scan of a substring, `op_assert_scs`: the end of the
    /// subject, the position, the distance to the true end of the subject
    /// and the options of the match from outside the scan.
    op_assert_scs -> OpAssertScs {
        0 Whole saved_end_subject set_saved_end_subject,
        1 Whole saved_eptr set_saved_eptr,
        2 Whole true_end_extra set_true_end_extra,
        3 Low saved_moptions set_saved_moptions,
    }
}

overlay! {
    /// The state of a conditional group whose condition is an assertion,
    /// `op_cond`. The frame has in `byte1` whether the assertion is a
    /// positive one.
    op_cond -> OpCond {
        /// The position of the branch of the assertion that runs.
        0 Whole start_branch set_start_branch,
        /// The way to the second branch of the group.
        1 Whole length set_length,
    }
}

overlay! {
    /// The state of a lookbehind of varying length, `op_vreverse`.
    op_vreverse -> OpVreverse {
        /// The least and the greatest count of characters to move back.
        0 Low min set_min,
        0 High max set_max,
    }
}

/// The fields of the frame at an offset in the buffer.
#[inline(always)]
fn header(words: &[Word], at: usize) -> &Frame {
    match words.get(at..).and_then(<[Word]>::first_chunk) {
        Some(frame) => frame,
        None => no_frame(),
    }
}

#[inline(always)]
fn header_mut(words: &mut [Word], at: usize) -> &mut Frame {
    match words.get_mut(at..).and_then(<[Word]>::first_chunk_mut) {
        Some(frame) => frame,
        None => no_frame(),
    }
}

/// The engine makes the room for a frame before it goes to it.
#[cold]
#[inline(never)]
fn no_frame() -> ! {
    panic!("a frame outside the buffer of frames")
}

/// The frames as an opcode sees them. The loop of the engine splits the
/// ready words of the buffer at the current frame each time it comes to a
/// frame, and the opcodes work on the parts until the frame changes. A
/// field of the current frame is one instruction away, as it is through
/// the pointer `F` of the original.
pub(crate) struct Stack<'b> {
    /// The frames before the current one.
    below: &'b mut [Word],
    /// The fields of the current frame.
    head: &'b mut Frame,
    /// The vector of offsets of the current frame, `Fovector`.
    ovec: &'b mut [Word],
    /// The words after the current frame: the places of the groups that
    /// it runs in place, then the room for the next frame, or the frames
    /// that returned to this one.
    above: &'b mut [Word],
}

impl<'b> Stack<'b> {
    /// Splits the words of the buffer at the frame at `f`, which has
    /// `frame_words` words. Nothing when the frame is not in the buffer.
    #[inline(always)]
    pub(crate) fn at(words: &'b mut [Word], f: usize, frame_words: usize) -> Option<Self> {
        let (below, rest) = words.split_at_mut_checked(f)?;
        let (frame, above) = rest.split_at_mut_checked(frame_words)?;
        let (head, ovec) = frame.split_first_chunk_mut::<HEADER_WORDS>()?;
        Some(Stack {
            below,
            head,
            ovec,
            above,
        })
    }

    /// The offset of the current frame in the buffer.
    #[inline(always)]
    pub(crate) fn f(&self) -> usize {
        self.below.len()
    }

    /// The current frame, for reading.
    #[inline(always)]
    pub(crate) fn fr(&self) -> FrameRef<'_> {
        View(&*self.head)
    }

    /// The current frame, for writing.
    #[inline(always)]
    pub(crate) fn fm(&mut self) -> FrameMut<'_> {
        View(&mut *self.head)
    }

    /// The frame at an offset in the buffer, for reading. It is the current
    /// one or a frame before it, the start of a group, as a rule. A frame
    /// after the current one is read as well, as the original reads any
    /// frame of its heap.
    #[inline(always)]
    pub(crate) fn frame(&self, at: usize) -> FrameRef<'_> {
        let f = self.below.len();
        if at < f {
            View(header(self.below, at))
        } else if at == f {
            View(&*self.head)
        } else {
            View(header(self.above, self.index_above(at)))
        }
    }

    /// The frame at an offset in the buffer, for writing.
    #[inline(always)]
    pub(crate) fn frame_mut(&mut self, at: usize) -> FrameMut<'_> {
        let f = self.below.len();
        if at < f {
            View(header_mut(self.below, at))
        } else if at == f {
            View(&mut *self.head)
        } else {
            let at = self.index_above(at);
            View(header_mut(self.above, at))
        }
    }

    /// The offset of a frame after the current one in the words after it.
    /// An offset that is no such frame gives one outside the words.
    #[inline(always)]
    fn index_above(&self, at: usize) -> usize {
        at.wrapping_sub(self.below.len() + HEADER_WORDS + self.ovec.len())
    }

    /// The frame of an (*ACCEPT) in an assertion. The match comes back to
    /// the assertion by going down from it, so it is always after the
    /// current one. Nothing for an offset outside the ready words after it.
    pub(crate) fn accepted_frame(&self, at: usize) -> Option<FrameRef<'_>> {
        let frame = self.above.get(self.index_above(at)..)?.first_chunk()?;
        Some(View(frame))
    }

    /// The place of a group that the current frame runs in place, `extra`
    /// words after the frame. The original has the frame of the branch of
    /// the group there. The place has the fields that the closing of the
    /// group reads: the kind of the group, the position at its start and
    /// the open groups around it. Nothing when the words are not ready.
    #[inline(always)]
    pub(crate) fn place(&self, extra: usize) -> Option<FrameRef<'_>> {
        self.above.get(extra..)?.first_chunk().map(View)
    }

    /// The place `extra` words after the current frame, for writing.
    #[inline(always)]
    pub(crate) fn place_mut(&mut self, extra: usize) -> Option<FrameMut<'_>> {
        self.above.get_mut(extra..)?.first_chunk_mut().map(View)
    }

    /// The vector of offsets of the current frame, `Fovector`.
    #[inline(always)]
    pub(crate) fn offsets(&self) -> &[Word] {
        self.ovec
    }

    /// The offset at an index of the vector of the current frame.
    #[inline(always)]
    pub(crate) fn offset(&self, index: usize) -> usize {
        self.ovec[index].whole()
    }

    /// Sets the pair of offsets at `at` in the vector of the current
    /// frame. False when the vector has no such pair, which only damaged
    /// code asks for.
    #[inline(always)]
    pub(crate) fn set_offset_pair(&mut self, at: usize, start: usize, end: usize) -> bool {
        match self
            .ovec
            .get_mut(at..)
            .and_then(<[Word]>::first_chunk_mut::<2>)
        {
            Some(pair) => {
                pair[0].set_whole(start);
                pair[1].set_whole(end);
                true
            }
            None => false,
        }
    }

    /// Copies the first `count` offsets of the current frame to the vector
    /// of an earlier one, as far as the vectors go.
    pub(crate) fn give_offsets_back(&mut self, to: usize, count: usize) {
        let from = &self.ovec[..count.min(self.ovec.len())];
        if let Some(vector) = self.below.get_mut(to.saturating_add(HEADER_WORDS)..) {
            for (to, from) in vector.iter_mut().zip(from) {
                *to = *from;
            }
        }
    }

    /// Copies the offsets in `range` of the current frame to the same places
    /// in the vector of an earlier one, when both vectors have them.
    pub(crate) fn give_offsets(&mut self, to: usize, range: Range<usize>) {
        let vector = self
            .below
            .get_mut(to.saturating_add(HEADER_WORDS)..)
            .unwrap_or_default();
        if let (Some(to), Some(from)) = (vector.get_mut(range.clone()), self.ovec.get(range)) {
            to.copy_from_slice(from);
        }
    }

    /// Copies the offsets in `range` from the vector of an earlier frame
    /// to the same places in the vector of the current one.
    pub(crate) fn take_offsets(&mut self, from: usize, range: Range<usize>) {
        let vector = self
            .below
            .get(from.saturating_add(HEADER_WORDS)..)
            .unwrap_or_default();
        if let (Some(from), Some(to)) = (vector.get(range.clone()), self.ovec.get_mut(range)) {
            to.copy_from_slice(from);
        }
    }

    /// Copies the offsets in `range` from the vector of the frame of an
    /// (*ACCEPT), which is after the current one, to the same places in the
    /// vector of the current one.
    pub(crate) fn take_accepted_offsets(&mut self, from: usize, range: Range<usize>) {
        let vector = self
            .above
            .get(self.index_above(from).saturating_add(HEADER_WORDS)..)
            .unwrap_or_default();
        if let (Some(from), Some(to)) = (vector.get(range.clone()), self.ovec.get_mut(range)) {
            to.copy_from_slice(from);
        }
    }

    /// Copies the part of a frame that a new frame takes over, the fields
    /// from `eptr` on and the vector of offsets, from the current frame to
    /// an earlier one.
    pub(crate) fn copy_tail_back(&mut self, to: usize) {
        let Some(place) = self.below.get_mut(to..) else {
            return;
        };
        if let Some((head, vector)) = place.split_first_chunk_mut::<HEADER_WORDS>() {
            head[TAIL..].copy_from_slice(&self.head[TAIL..]);
            for (to, from) in vector.iter_mut().zip(self.ovec.iter()) {
                *to = *from;
            }
        }
    }

    /// Makes the frame after the current one, with the part of the current
    /// one that the original copies in `RMATCH`, the fields from `eptr` on
    /// and the vector of offsets. Gives the new frame, or nothing when the
    /// buffer has no room for it. It is a function of its own so that the
    /// loop of the engine stays free of the code of the copy.
    #[inline(never)]
    pub(super) fn new_frame(&mut self) -> Option<FrameMut<'_>> {
        copy_frame(self.head, self.ovec, self.above)
    }

    /// `new_frame()` for a frame that runs groups in place. The new frame
    /// comes after the `extra` words of their places, where the original
    /// has it. It is a function of its own so that a frame without such
    /// groups does not pay for the step over them.
    #[inline(never)]
    pub(super) fn new_frame_after(&mut self, extra: usize) -> Option<FrameMut<'_>> {
        copy_frame(self.head, self.ovec, self.above.get_mut(extra..)?)
    }
}

/// Copies the part of a frame that a new frame starts with, the fields
/// from `eptr` on and the vector of offsets, to the start of the words
/// `above`, and gives the new frame. Nothing when the words have no room
/// for it.
#[inline(always)]
fn copy_frame<'a>(from: &Frame, ovec: &[Word], above: &'a mut [Word]) -> Option<FrameMut<'a>> {
    let words = HEADER_WORDS + ovec.len();
    let (frame, _) = above.split_at_mut_checked(words)?;
    let (head, vector) = frame.split_first_chunk_mut::<HEADER_WORDS>()?;
    head[TAIL..].copy_from_slice(&from[TAIL..]);
    // A vector has two words for each group. The pairs are copied one
    // by one, which is shorter than a call of memcpy() for the few
    // groups that most patterns have.
    let (pairs, _) = vector.as_chunks_mut::<2>();
    for (to, from) in pairs.iter_mut().zip(ovec.as_chunks::<2>().0) {
        *to = *from;
    }
    Some(View(head))
}

/// The first frame of the buffer, where a match starts. Nothing when the
/// buffer has no room for its fields.
#[inline(always)]
pub(super) fn first_frame(words: &mut [Word]) -> Option<FrameMut<'_>> {
    words.first_chunk_mut().map(View)
}

/// The first place of the first frame, which has `frame_words` words, as
/// `Stack::place_mut()` gives it.
#[inline(always)]
pub(super) fn first_place(words: &mut [Word], frame_words: usize) -> Option<FrameMut<'_>> {
    words.get_mut(frame_words..)?.first_chunk_mut().map(View)
}

/// Unsets the captures of a frame, the `memset()` of
/// `pcre2_match()` for the first frame. They are pairs of offsets. A pattern
/// with up to three groups has its pairs written here, which takes less
/// than the call.
#[inline(always)]
pub(crate) fn unset_captures(captures: &mut [Word]) {
    // A function of its own, or the compiler joins the stores of the short
    // vectors with this fill into one call.
    #[inline(never)]
    fn fill(captures: &mut [Word]) {
        captures.fill(Word::UNSET);
    }
    const PAIR: [Word; 2] = [Word::UNSET; 2];
    debug_assert!(captures.len().is_multiple_of(2));
    match captures.as_chunks_mut::<2>().0 {
        [] => {}
        [first] => *first = PAIR,
        [first, second] => {
            *first = PAIR;
            *second = PAIR;
        }
        [first, second, third] => {
            *first = PAIR;
            *second = PAIR;
            *third = PAIR;
        }
        _ => fill(captures),
    }
}

/// The words that a callout gets as its vector of offsets, of the frame
/// at `f` with `frame_words` words. They start two words before the vector
/// of the frame, where the pair of the whole match would be, as in
/// `do_callout()` of the original. Those two words are the last fields of
/// the frame.
pub(super) fn callout_words(
    words: &mut [Word],
    f: usize,
    frame_words: usize,
) -> Option<&mut [Word]> {
    let start = f.checked_add(HEADER_WORDS - 2)?;
    let end = f.checked_add(frame_words)?;
    words.get_mut(start..end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fields_of_an_overlay_have_places_of_their_own() {
        CharRepeat::check_fields();
        CharnotRepeat::check_fields();
        ClassRepeat::check_fields();
        TypeRepeat::check_fields();
        RefRepeat::check_fields();
        OpBra::check_fields();
        OpBrapos::check_fields();
        OpRecurse::check_fields();
        OpAssertScs::check_fields();
        OpCond::check_fields();
        OpVreverse::check_fields();
    }

    #[test]
    fn captures_are_unset_for_any_count_of_groups() {
        for groups in 0..6 {
            let mut captures = vec![Word::default(); 2 * groups];
            unset_captures(&mut captures);
            assert!(
                captures
                    .iter()
                    .all(|word| word.whole() == crate::consts::PCRE2_UNSET),
                "{groups}"
            );
        }
    }

    /// Three frames of `HEADER_WORDS` and four offsets, the offsets of
    /// each frame set to its number times ten and up.
    fn three_frames() -> (Vec<Word>, usize) {
        let words = HEADER_WORDS + 4;
        let mut buffer = vec![Word::default(); 3 * words];
        for (n, frame) in buffer.chunks_mut(words).enumerate() {
            for (i, word) in frame[HEADER_WORDS..].iter_mut().enumerate() {
                word.set_whole(10 * n + i);
            }
            frame[14].set_whole(n);
        }
        (buffer, words)
    }

    fn offsets(st: &Stack<'_>) -> Vec<usize> {
        st.offsets().iter().map(Word::whole).collect()
    }

    #[test]
    fn a_view_outside_the_buffer_is_none() {
        let (mut buffer, words) = three_frames();
        assert!(Stack::at(&mut buffer, 3 * words, words).is_none());
        assert!(Stack::at(&mut buffer, 2 * words + 1, words).is_none());
        assert!(Stack::at(&mut buffer, usize::MAX, words).is_none());
        assert!(Stack::at(&mut buffer, 0, HEADER_WORDS - 1).is_none());
        let mut st = Stack::at(&mut buffer, 2 * words, words).unwrap();
        assert_eq!(st.f(), 2 * words);
        // The last frame has no room after it.
        assert!(st.new_frame().is_none());
    }

    #[test]
    fn the_frame_of_an_accept_is_read_after_the_current_one() {
        let (mut buffer, words) = three_frames();
        let mut st = Stack::at(&mut buffer, words, words).unwrap();
        assert_eq!(st.accepted_frame(2 * words).unwrap().offset_top(), 2);
        for at in [0, words, 3 * words, usize::MAX] {
            assert!(st.accepted_frame(at).is_none(), "{at}");
        }
        st.take_accepted_offsets(2 * words, 1..3);
        assert_eq!(offsets(&st), [10, 21, 22, 13]);
        // The frames up to the current one and places outside change nothing.
        for from in [0, words, usize::MAX] {
            st.take_accepted_offsets(from, 0..4);
        }
        st.take_accepted_offsets(2 * words, 3..9);
        assert_eq!(offsets(&st), [10, 21, 22, 13]);
    }

    #[test]
    fn copies_outside_the_buffer_do_nothing() {
        let (mut buffer, words) = three_frames();
        let before = buffer.clone();
        let mut st = Stack::at(&mut buffer, words, words).unwrap();
        st.take_offsets(usize::MAX, 0..4);
        st.take_offsets(0, 2..9);
        st.take_offsets(0, usize::MAX..usize::MAX);
        st.give_offsets_back(usize::MAX, 4);
        st.give_offsets_back(words, usize::MAX);
        st.copy_tail_back(usize::MAX);
        st.copy_tail_back(words);
        assert!(!st.set_offset_pair(3, 1, 2));
        assert!(!st.set_offset_pair(usize::MAX, 1, 2));
        assert!(buffer == before);

        // Copies inside go as far as the vectors go.
        let mut st = Stack::at(&mut buffer, words, words).unwrap();
        st.give_offsets_back(0, usize::MAX);
        st.take_offsets(0, 0..2);
        assert_eq!(offsets(&st), [10, 11, 12, 13]);
        let mut st = Stack::at(&mut buffer, words, words).unwrap();
        let mut frame = st.new_frame().unwrap();
        frame.set_offset_top(9);
        assert_eq!(buffer[2 * words + HEADER_WORDS].whole(), 10);
    }

    #[test]
    fn a_place_is_in_the_words_after_the_frame() {
        // Four frames of words after the first frame: two places and the
        // room for one frame after them.
        let words = HEADER_WORDS + 4;
        let mut buffer = vec![Word::default(); 4 * words];
        for (n, word) in buffer.iter_mut().enumerate() {
            word.set_whole(n);
        }
        let mut st = Stack::at(&mut buffer, 0, words).unwrap();
        // A place starts where the original has the frame of the branch.
        for extra in [0, words, 2 * words] {
            assert_eq!(st.place(extra).unwrap().ecode(), words + extra);
            assert_eq!(st.frame(words + extra).ecode(), words + extra);
        }
        // The last place that fits ends with the buffer.
        let last = 3 * words - HEADER_WORDS;
        assert_eq!(st.place(last).unwrap().offset_top(), 4 * words - 1);
        for outside in [last + 1, 3 * words, usize::MAX] {
            assert!(st.place(outside).is_none());
            assert!(st.place_mut(outside).is_none());
        }

        // A place takes the fields of the start of a group, and the words
        // around them stay as they are.
        let mut place = st.place_mut(words).unwrap();
        place.set_back_frame(0);
        place.set_eptr(7);
        assert_eq!(st.frame(2 * words).eptr(), 7);
        assert_eq!(st.place(0).unwrap().eptr(), words + TAIL);

        // The new frame comes after the places, with the tail of the
        // current frame, and leaves them alone.
        assert!(st.new_frame_after(2 * words + 1).is_none());
        assert!(st.new_frame_after(usize::MAX).is_none());
        st.new_frame_after(2 * words).unwrap().set_ecode(99);
        let whole = |at: usize| buffer[at].whole();
        assert_eq!(whole(3 * words), 99);
        assert_eq!(whole(3 * words + TAIL), TAIL);
        assert_eq!(whole(4 * words - 1), words - 1);
        assert_eq!(whole(2 * words + TAIL), 7);
        assert_eq!(whole(2 * words + 1), 0);
        assert_eq!(whole(3 * words - 1), 3 * words - 1);
        assert_eq!(whole(words), words);
    }

    /// A pair of `uint32_t` as the word that has them in the order of
    /// their addresses.
    fn pair(first: u32, second: u32) -> u64 {
        let mut bytes = [0; 8];
        bytes[..4].copy_from_slice(&first.to_ne_bytes());
        bytes[4..].copy_from_slice(&second.to_ne_bytes());
        u64::from_ne_bytes(bytes)
    }

    #[test]
    fn an_overlay_has_the_words_of_the_original() {
        // `char_repeat` of pcre2_intmodedep.h: two pointers, then `min`
        // and `max` in one word and `c` and `oc` in the next.
        let mut frame = Frame::default();
        let mut repeat = View(&mut frame).char_repeat();
        repeat.set_start_eptr(7);
        repeat.set_charptr(8);
        repeat.set_min(1);
        repeat.set_max(u32::MAX);
        repeat.set_c(0x10ffff);
        repeat.set_oc(3);
        // The union is the four words before the part that a new frame
        // copies.
        let words = |frame: &Frame| -> Vec<u64> {
            frame[FIELDS..TAIL]
                .iter()
                .map(|word| pair(word.low(), word.high()))
                .collect()
        };
        assert_eq!(words(&frame), [7, 8, pair(1, u32::MAX), pair(0x10ffff, 3)]);

        // `type_repeat`: one pointer, then the counts and the type with
        // the value of a property.
        let mut repeat = View(&mut frame).type_repeat();
        repeat.set_min(2);
        repeat.set_max(5);
        repeat.set_ctype(9);
        repeat.set_propvalue(4);
        assert_eq!(words(&frame)[1..3], [pair(2, 5), pair(9, 4)]);

        // The halves of a word do not disturb each other.
        let mut counts = View(&mut frame).op_vreverse();
        counts.set_max(6);
        counts.set_min(u32::MAX);
        counts.set_max(0);
        assert_eq!((counts.min(), counts.max()), (u32::MAX, 0));
    }

    #[test]
    fn the_fields_of_a_frame_have_the_words_of_the_original() {
        // `heapframe` of pcre2_intmodedep.h in the 64-bit build. Each
        // field gets a value of its own, and the words show their places.
        let mut frame = Frame::default();
        let mut view = View(&mut frame);
        view.set_ecode(1);
        view.set_back_frame(2);
        view.set_rdepth(3);
        view.set_group_frame_type(4);
        view.set_return_id(5);
        view.set_op(6);
        view.set_byte1(7);
        view.set_byte2(8);
        view.set_eptr(9);
        view.set_start_match(10);
        view.set_mark(Some(11));
        view.set_recurse_last_used(12);
        view.set_current_recurse(13);
        view.set_capture_last(14);
        view.set_last_group_offset(15);
        view.set_offset_top(16);
        // The count of words of the places is in the half of word 3 that
        // is padding in the original.
        view.set_extra(17);
        let words: Vec<u64> = frame
            .iter()
            .map(|word| pair(word.low(), word.high()))
            .collect();
        let bytes = u64::from(u32::from_ne_bytes([5, 6, 7, 8]));
        assert_eq!(words[..FIELDS], [1, 2, pair(3, 4), pair(bytes as u32, 17)]);
        assert_eq!(words[FIELDS..TAIL], [0; 4]);
        assert_eq!(words[TAIL..], [9, 10, 11, 12, pair(13, 14), 15, 16]);

        let view = View(&frame);
        assert_eq!(
            (view.return_id(), view.op(), view.byte1(), view.byte2()),
            (5, 6, 7, 8)
        );
        assert_eq!((view.rdepth(), view.group_frame_type()), (3, 4));
        assert_eq!((view.current_recurse(), view.capture_last()), (13, 14));
        assert_eq!(view.extra(), 17);
        // The bytes beside the count keep their values.
        View(&mut frame).set_extra(u32::MAX);
        let view = View(&frame);
        assert_eq!(
            (view.return_id(), view.op(), view.byte1(), view.byte2()),
            (5, 6, 7, 8)
        );
        assert_eq!(view.extra(), u32::MAX);

        // A frame without a mark has the null pointer of the original.
        assert_eq!(view.mark(), Some(11));
        View(&mut frame).set_mark(None);
        assert_eq!((View(&frame).mark(), frame[MARK].whole()), (None, 0));
    }

    #[test]
    fn a_minimizing_repeat_counts_up_to_its_greatest_count() {
        // The step works on the word that has the counts of the overlay.
        macro_rules! check {
            ($($overlay:ident)*) => {
                $(
                    let mut frame = Frame::default();
                    let mut repeat = View(&mut frame).$overlay();
                    repeat.set_min(1);
                    repeat.set_max(3);
                    assert!(repeat.count_up());
                    assert!(repeat.count_up());
                    assert!(!repeat.count_up());
                    assert_eq!((repeat.min(), repeat.max()), (3, 3));
                )*
            };
        }
        check!(char_repeat charnot_repeat class_repeat type_repeat ref_repeat);
    }
}
