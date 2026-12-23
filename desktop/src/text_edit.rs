//! Platform-independent single-line text input editing state.
//!
//! The UI keeps field buffers in `AppModel` (UTF-8 `String`s), while GPUI's
//! input-method protocol speaks UTF-16 code-unit ranges. `FieldEdit` stores
//! the caret/selection/composition state for one focused field and provides
//! the byte-offset conversions and range helpers shared by the macOS
//! NSTextInputClient and Windows IMM32 backends.

use std::ops::Range;

/// Text and selection captured before the active IME composition started.
/// Restored when the application cancels an unconfirmed pre-edit (blur, field
/// switch, workspace switch, or a save/create/query action) so raw composing
/// text never becomes ordinary model text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompositionSnapshot {
    pub(crate) text: String,
    pub(crate) selected_range: Range<usize>,
    pub(crate) reversed: bool,
}

/// Editing state for one single-line text field.
///
/// All offsets are UTF-8 byte offsets into `text` and always lie on character
/// boundaries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FieldEdit {
    /// Snapshot of the field buffer this state was last synchronized with.
    pub(crate) text: String,
    /// Selected range; empty when only the caret is shown.
    pub(crate) selected_range: Range<usize>,
    /// True when the moving end of the selection is `selected_range.start`.
    pub(crate) reversed: bool,
    /// Active IME composition range (marked text), if any.
    pub(crate) marked_range: Option<Range<usize>>,
    /// Pre-composition text/selection snapshot while an IME composition is
    /// active and not yet explicitly committed by the input method.
    composition: Option<CompositionSnapshot>,
}

impl FieldEdit {
    /// Fresh state for a field that just received focus: caret at end.
    pub(crate) fn new(text: &str) -> Self {
        let end = text.len();
        Self {
            text: text.to_string(),
            selected_range: end..end,
            reversed: false,
            marked_range: None,
            composition: None,
        }
    }

    /// Reconcile with an externally changed field buffer (for example the
    /// Profile picker writing the selected profile label). Returns true when
    /// the snapshot changed.
    pub(crate) fn sync(&mut self, current: &str) -> bool {
        if self.text == current {
            self.clamp_to(current);
            return false;
        }
        let old_len = self.text.len();
        let old_end = self.selected_range.end;
        self.text = current.to_string();
        // External updates (profile selection, model reset/response) should
        // keep the caret at the end when it was already at the end.
        if self.selected_range.is_empty() && old_end >= old_len && !self.reversed {
            let end = current.len();
            self.selected_range = end..end;
        }
        self.marked_range = None;
        self.composition = None;
        self.clamp_to(current);
        true
    }

    fn clamp_to(&mut self, current: &str) {
        let clamp_start = clamp_boundary(current, self.selected_range.start);
        let clamp_end = clamp_boundary(current, self.selected_range.end);
        if (clamp_start, clamp_end) != (self.selected_range.start, self.selected_range.end) {
            self.selected_range = clamp_start.min(clamp_end)..clamp_start.max(clamp_end);
            self.reversed = false;
        }
        if let Some(marked) = self.marked_range.take() {
            let clamped = clamp_range(current, marked);
            if !clamped.is_empty() {
                self.marked_range = Some(clamped);
            }
        }
    }

    pub(crate) fn cursor_offset(&self) -> usize {
        if self.reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    pub(crate) fn set_caret(&mut self, offset: usize) {
        let offset = clamp_boundary(&self.text, offset);
        self.selected_range = offset..offset;
        self.reversed = false;
    }

    /// Move the focused end of the selection while keeping the anchor, as
    /// Shift+click / Shift+Arrow does.
    pub(crate) fn select_to(&mut self, offset: usize) {
        let offset = clamp_boundary(&self.text, offset);
        if self.reversed {
            self.selected_range.start = offset;
        } else {
            self.selected_range.end = offset;
        }
        if self.selected_range.end < self.selected_range.start {
            self.reversed = !self.reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
    }

    pub(crate) fn select_all(&mut self) {
        self.selected_range = 0..self.text.len();
        self.reversed = false;
    }

    pub(crate) fn has_marked_text(&self) -> bool {
        self.marked_range.is_some()
    }

    /// Capture the text and selection before a new IME composition starts.
    /// Repeated marked-text updates in the same composition keep the original
    /// snapshot. Returns true when this call created a new snapshot.
    pub(crate) fn begin_composition(&mut self) -> bool {
        if self.composition.is_none() {
            self.composition = Some(CompositionSnapshot {
                text: self.text.clone(),
                selected_range: self.selected_range.clone(),
                reversed: self.reversed,
            });
            true
        } else {
            false
        }
    }

    /// Cancel an active, unconfirmed composition: restore the pre-composition
    /// text and selection and clear the marked range. Returns the restored
    /// snapshot (for syncing the model buffer) when a composition was active.
    pub(crate) fn cancel_composition(&mut self) -> Option<CompositionSnapshot> {
        let snapshot = self.composition.take()?;
        self.marked_range = None;
        self.text = snapshot.text.clone();
        self.selected_range = snapshot.selected_range.clone();
        self.reversed = snapshot.reversed;
        Some(snapshot)
    }

    /// Finish an active composition because the input method explicitly
    /// committed text (or a direct edit replaced it). The current text is kept
    /// and only the composition bookkeeping is cleared.
    pub(crate) fn clear_composition(&mut self) {
        self.marked_range = None;
        self.composition = None;
    }

    pub(crate) fn selected_text(&self) -> Option<&str> {
        if self.selected_range.is_empty() {
            None
        } else {
            self.text.get(self.selected_range.clone())
        }
    }

    pub(crate) fn previous_boundary(&self, offset: usize) -> usize {
        prev_boundary(&self.text, offset)
    }

    pub(crate) fn next_boundary(&self, offset: usize) -> usize {
        next_boundary(&self.text, offset)
    }
}

/// Return the largest character boundary <= `idx`.
pub(crate) fn clamp_boundary(text: &str, idx: usize) -> usize {
    let mut idx = idx.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

/// Clamp both ends onto character boundaries, keeping start <= end.
pub(crate) fn clamp_range(text: &str, range: Range<usize>) -> Range<usize> {
    let start = clamp_boundary(text, range.start);
    let end = clamp_boundary(text, range.end).max(start);
    start..end
}

/// Replace `range` inside `buf`; returns true when the buffer changed.
pub(crate) fn replace_in_string(buf: &mut String, range: Range<usize>, replacement: &str) -> bool {
    let range = clamp_range(buf, range);
    if &buf[range.clone()] == replacement {
        return false;
    }
    buf.replace_range(range, replacement);
    true
}

/// Convert a UTF-16 code-unit offset into a UTF-8 byte offset.
pub(crate) fn utf16_to_byte_offset(text: &str, offset_utf16: usize) -> usize {
    if offset_utf16 == 0 {
        return 0;
    }
    let mut utf16 = 0usize;
    let mut bytes = 0usize;
    for ch in text.chars() {
        let units = ch.len_utf16();
        if utf16 + units > offset_utf16 {
            return bytes;
        }
        utf16 += units;
        bytes += ch.len_utf8();
        if utf16 == offset_utf16 {
            return bytes;
        }
    }
    text.len()
}

/// Convert a UTF-8 byte offset into a UTF-16 code-unit offset.
pub(crate) fn byte_to_utf16_offset(text: &str, offset_utf8: usize) -> usize {
    let offset = clamp_boundary(text, offset_utf8);
    text[..offset].chars().map(char::len_utf16).sum()
}

pub(crate) fn utf16_range_to_byte_range(text: &str, range: Range<usize>) -> Range<usize> {
    let start = utf16_to_byte_offset(text, range.start);
    let end = utf16_to_byte_offset(text, range.end);
    if start <= end {
        start..end
    } else {
        end..start
    }
}

pub(crate) fn byte_range_to_utf16_range(text: &str, range: Range<usize>) -> Range<usize> {
    let range = clamp_range(text, range);
    byte_to_utf16_offset(text, range.start)..byte_to_utf16_offset(text, range.end)
}

/// Byte offset of the previous character boundary before `offset`.
pub(crate) fn prev_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_boundary(text, offset);
    text[..offset]
        .char_indices()
        .next_back()
        .map(|(idx, _)| idx)
        .unwrap_or(0)
}

/// Byte offset of the next character boundary after `offset`.
pub(crate) fn next_boundary(text: &str, offset: usize) -> usize {
    let offset = clamp_boundary(text, offset);
    text[offset..]
        .char_indices()
        .nth(1)
        .map(|(idx, _)| offset + idx)
        .unwrap_or(text.len())
}

/// Single-line display form for editing existing text: malformed CR/LF
/// characters map to spaces one byte for one byte so UTF-8 byte offsets into
/// the model value remain valid.
pub(crate) fn single_line_display_text(text: &str) -> String {
    if text.contains('\n') || text.contains('\r') {
        text.chars()
            .map(|ch| if matches!(ch, '\n' | '\r') { ' ' } else { ch })
            .collect()
    } else {
        text.to_string()
    }
}

/// Normalize input coming from IMEs, clipboard paste, or simulated typing for
/// a single-line field: line breaks and tabs become spaces, other control
/// characters are dropped.
pub(crate) fn sanitize_single_line_input(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push(' ');
            }
            '\n' | '\t' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf16_offsets_handle_multibyte_and_astral_chars() {
        let text = "a中😀b";
        // bytes: a=1, 中=3, 😀=4, b=1
        assert_eq!(utf16_to_byte_offset(text, 0), 0);
        assert_eq!(utf16_to_byte_offset(text, 1), 1);
        assert_eq!(utf16_to_byte_offset(text, 2), 4);
        assert_eq!(utf16_to_byte_offset(text, 4), 8);
        assert_eq!(utf16_to_byte_offset(text, 5), 9);
        assert_eq!(utf16_to_byte_offset(text, 99), 9);
        assert_eq!(byte_to_utf16_offset(text, 4), 2);
        assert_eq!(byte_to_utf16_offset(text, 8), 4);
        assert_eq!(byte_to_utf16_offset(text, 9), 5);
        // Non-boundary byte offsets clamp to the character start.
        assert_eq!(byte_to_utf16_offset(text, 2), 1);
    }

    #[test]
    fn boundaries_move_by_full_char() {
        let text = "你a好";
        assert_eq!(next_boundary(text, 0), 3);
        assert_eq!(next_boundary(text, 3), 4);
        assert_eq!(next_boundary(text, 4), 7);
        assert_eq!(next_boundary(text, 7), 7);
        assert_eq!(prev_boundary(text, 7), 4);
        assert_eq!(prev_boundary(text, 4), 3);
        assert_eq!(prev_boundary(text, 3), 0);
        assert_eq!(prev_boundary(text, 0), 0);
    }

    #[test]
    fn replace_in_middle_preserves_utf8() {
        let mut buf = "你好世界".to_string();
        // Replace 好 with 中
        assert!(replace_in_string(&mut buf, 3..6, "中"));
        assert_eq!(buf, "你中世界");
        // Replacing with identical text reports no change.
        assert!(!replace_in_string(&mut buf, 3..6, "中"));
        // Range ends inside a character are clamped.
        let mut buf = "abc".to_string();
        assert!(replace_in_string(&mut buf, 1..2, "中"));
        assert_eq!(buf, "a中c");
    }

    #[test]
    fn sync_moves_caret_with_external_append_but_keeps_middle_selection() {
        let mut edit = FieldEdit::new("abc");
        assert_eq!(edit.selected_range, 3..3);
        assert!(edit.sync("abcdef"));
        assert_eq!(edit.selected_range, 6..6);

        let mut edit = FieldEdit::new("abcdef");
        edit.set_caret(2);
        assert!(edit.sync("abXcdef"));
        assert_eq!(edit.selected_range, 2..2);
        assert_eq!(edit.text, "abXcdef");

        // Shrinking text clamps a previously out-of-range selection.
        let mut edit = FieldEdit::new("中文");
        edit.select_all();
        edit.sync("中");
        assert_eq!(edit.selected_range, 0..3);
        assert_eq!(edit.cursor_offset(), 3);
    }

    #[test]
    fn sync_clears_stale_composition_on_external_change() {
        let mut edit = FieldEdit::new("ab");
        edit.marked_range = Some(1..2);
        edit.sync("ab");
        assert_eq!(edit.marked_range, Some(1..2));
        edit.sync("abc");
        assert_eq!(edit.marked_range, None);
    }

    #[test]
    fn select_to_tracks_direction() {
        let mut edit = FieldEdit::new("abcd");
        edit.set_caret(3);
        edit.select_to(1);
        assert_eq!(edit.selected_range, 1..3);
        assert!(edit.reversed);
        assert_eq!(edit.cursor_offset(), 1);
        edit.select_to(4);
        assert_eq!(edit.selected_range, 3..4);
        assert!(!edit.reversed);
        assert_eq!(edit.cursor_offset(), 4);
        assert_eq!(edit.selected_text(), Some("d"));
    }

    #[test]
    fn cancel_composition_restores_text_and_selection() {
        let mut edit = FieldEdit::new("navigate");
        edit.selected_range = 4..8;
        edit.begin_composition();
        edit.text = "navishu".to_string();
        edit.marked_range = Some(4..7);
        edit.selected_range = 7..7;
        let snapshot = edit.cancel_composition().expect("active composition");
        assert_eq!(snapshot.text, "navigate");
        assert_eq!(edit.text, "navigate");
        assert_eq!(edit.marked_range, None);
        assert_eq!(edit.selected_range, 4..8);
        assert!(!edit.reversed);
        assert!(edit.cancel_composition().is_none());

        // A reversed selection snapshot is restored verbatim and repeated
        // marked-text updates keep the original pre-composition snapshot.
        let mut edit = FieldEdit::new("abcdef");
        edit.selected_range = 1..4;
        edit.reversed = true;
        edit.begin_composition();
        edit.text = "ashuef".to_string();
        edit.marked_range = Some(1..4);
        edit.begin_composition();
        edit.text = "ashu.xef".to_string();
        edit.marked_range = Some(1..6);
        assert!(edit.cancel_composition().is_some());
        assert_eq!(edit.text, "abcdef");
        assert_eq!(edit.selected_range, 1..4);
        assert!(edit.reversed);
    }

    #[test]
    fn clear_composition_keeps_committed_candidate_and_sync_drops_snapshot() {
        let mut edit = FieldEdit::new("navigate");
        edit.begin_composition();
        edit.text = "navigate书".to_string();
        edit.marked_range = Some(8..11);
        edit.selected_range = 11..11;
        edit.clear_composition();
        assert_eq!(edit.text, "navigate书");
        assert_eq!(edit.marked_range, None);
        assert!(edit.cancel_composition().is_none());

        let mut edit = FieldEdit::new("ab");
        edit.begin_composition();
        edit.marked_range = Some(1..2);
        edit.sync("abc");
        assert!(edit.cancel_composition().is_none());
    }

    #[test]
    fn sanitize_strips_control_and_flattens_newlines() {
        assert_eq!(sanitize_single_line_input("a\nb\r\nc\td\u{0007}"), "a b c d");
        assert_eq!(sanitize_single_line_input("你好"), "你好");
    }
}