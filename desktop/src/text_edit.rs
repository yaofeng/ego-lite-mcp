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

/// Caret blink half-period in milliseconds (530 ms on, 530 ms off).
pub(crate) const CARET_BLINK_HALF_PERIOD_MS: u64 = 530;

/// Whether the caret is in its visible half of the blink cycle.
pub(crate) fn caret_blink_bright(reset_at_ms: u64, now_ms: u64) -> bool {
    let elapsed = now_ms.saturating_sub(reset_at_ms);
    (elapsed / CARET_BLINK_HALF_PERIOD_MS) % 2 == 0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SegmentKind {
    Word,
    HanWord,
    Gap,
}

fn is_han(ch: char) -> bool {
    matches!(
        ch as u32,
        0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xF900..=0xFAFF
            | 0x20000..=0x2FFFF
            | 0x30000..=0x323AF
    )
}

fn classify_segment_chunk(chunk: &str) -> SegmentKind {
    let mut has_word = false;
    let mut all_han = true;
    for ch in chunk.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            has_word = true;
            if !is_han(ch) {
                all_han = false;
            }
        } else {
            all_han = false;
        }
    }
    if !has_word {
        SegmentKind::Gap
    } else if all_han {
        SegmentKind::HanWord
    } else {
        SegmentKind::Word
    }
}

/// Split text into contiguous word/gap segments. Word chunks follow Unicode
/// word boundaries; consecutive gaps merge into one segment, and adjacent
/// Han-only word chunks merge without a dictionary.
pub(crate) fn segments(text: &str) -> Vec<Range<usize>> {
    use unicode_segmentation::UnicodeSegmentation;

    let mut out: Vec<Range<usize>> = Vec::new();
    let mut kinds: Vec<SegmentKind> = Vec::new();
    let mut offset = 0;
    for chunk in text.split_word_bounds() {
        let end = offset + chunk.len();
        let kind = classify_segment_chunk(chunk);
        let merge = kinds.last().is_some_and(|prev| {
            (*prev == SegmentKind::Gap && kind == SegmentKind::Gap)
                || (*prev == SegmentKind::HanWord && kind == SegmentKind::HanWord)
        });
        if merge {
            if let Some(last) = out.last_mut() {
                last.end = end;
            }
        } else {
            out.push(offset..end);
            kinds.push(kind);
        }
        offset = end;
    }
    out
}

fn normalized_char_byte(text: &str, byte: usize) -> usize {
    let byte = clamp_boundary(text, byte);
    if byte >= text.len() && !text.is_empty() {
        prev_boundary(text, text.len())
    } else {
        byte
    }
}

/// The segment containing the character starting at `byte_start`.
/// `byte_start` is clamped to a character boundary; past-the-end resolves to
/// the final character.
pub(crate) fn segment_for_char_start(text: &str, byte_start: usize) -> Option<Range<usize>> {
    if text.is_empty() {
        return None;
    }
    let byte = normalized_char_byte(text, byte_start);
    segments(text)
        .into_iter()
        .find(|range| range.start <= byte && byte < range.end)
}

/// Segment target for Option/Ctrl+Arrow and Option/Ctrl-delete.
/// `forward` moves to the end of the first segment ending after `cursor`, or
/// the start of the last segment starting before `cursor` when moving
/// backward.
pub(crate) fn segment_move_target(text: &str, cursor: usize, forward: bool) -> usize {
    let cursor = clamp_boundary(text, cursor);
    let segs = segments(text);
    if forward {
        segs.into_iter()
            .find(|range| range.end > cursor)
            .map(|range| range.end)
            .unwrap_or(text.len())
    } else {
        segs.into_iter()
            .rev()
            .find(|range| range.start < cursor)
            .map(|range| range.start)
            .unwrap_or(0)
    }
}

/// Range deleted by Option/Ctrl+Backspace (`backward = true`) or
/// Option/Ctrl+Delete. At a boundary this deletes the adjacent whole segment;
/// inside a segment it deletes only the part up to the boundary.
pub(crate) fn segment_delete_range(text: &str, cursor: usize, backward: bool) -> Range<usize> {
    let cursor = clamp_boundary(text, cursor);
    let segs = segments(text);
    if backward {
        segs.into_iter()
            .rev()
            .find(|range| range.start < cursor)
            .map(|range| range.start..cursor)
            .unwrap_or(0..0)
    } else {
        segs.into_iter()
            .find(|range| range.end > cursor)
            .map(|range| cursor..range.end)
            .unwrap_or(text.len()..text.len())
    }
}

/// Selection produced by dragging after a double-click. `anchor_start` is the
/// start of the double-clicked whole segment; `target_byte` identifies the
/// segment currently under the pointer. Dragging left of the anchor flips the
/// selection so its active end is the left edge of the target segment.
pub(crate) fn segment_drag_selection(
    text: &str,
    anchor_start: usize,
    target_byte: usize,
) -> Option<(Range<usize>, bool)> {
    let segs = segments(text);
    if segs.is_empty() {
        return None;
    }
    let anchor_byte = normalized_char_byte(text, anchor_start);
    let anchor_idx = segs
        .iter()
        .position(|range| range.start <= anchor_byte && anchor_byte < range.end)?;
    let target_byte = normalized_char_byte(text, target_byte);
    let target_idx = segs
        .iter()
        .position(|range| range.start <= target_byte && target_byte < range.end)?;
    if target_idx >= anchor_idx {
        Some((segs[anchor_idx].start..segs[target_idx].end, false))
    } else {
        Some((segs[target_idx].start..segs[anchor_idx].end, true))
    }
}

/// Convert an auto-scroll edge boundary into a character-start target for
/// whole-segment dragging. Moving forward uses the last character ending at or
/// before the boundary; moving backward uses the character starting at it.
pub(crate) fn segment_edge_target(text: &str, boundary: usize, forward: bool) -> usize {
    if text.is_empty() {
        return 0;
    }
    let boundary = clamp_boundary(text, boundary);
    if forward {
        if boundary == 0 {
            0
        } else {
            prev_boundary(text, boundary)
        }
    } else if boundary < text.len() {
        boundary
    } else {
        prev_boundary(text, text.len())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditPlatform {
    MacOs,
    #[cfg_attr(not(any(target_os = "windows", test)), allow(dead_code))]
    Windows,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EditModifiers {
    pub(crate) shift: bool,
    pub(crate) control: bool,
    pub(crate) alt: bool,
    pub(crate) platform: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MoveKind {
    Char,
    Line,
    Segment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditAction {
    Move {
        kind: MoveKind,
        direction: Direction,
        extend: bool,
    },
    SelectAll,
    Copy,
    Cut,
    Paste,
    DeleteChar(Direction),
    DeleteSegment(Direction),
}

/// Map an editing key plus platform-specific modifiers to an editing action.
/// Keeping this platform-parametric lets macOS tests cover Windows rules.
pub(crate) fn map_edit_key(
    platform: EditPlatform,
    key: &str,
    modifiers: EditModifiers,
) -> Option<EditAction> {
    let command = modifiers.platform || (modifiers.control && !modifiers.alt);
    match key {
        "left" | "right" => {
            let direction = if key == "left" {
                Direction::Left
            } else {
                Direction::Right
            };
            let kind = match platform {
                EditPlatform::MacOs => {
                    if modifiers.alt {
                        MoveKind::Segment
                    } else if command {
                        MoveKind::Line
                    } else {
                        MoveKind::Char
                    }
                }
                EditPlatform::Windows => {
                    if modifiers.platform {
                        MoveKind::Line
                    } else if modifiers.control && !modifiers.alt {
                        MoveKind::Segment
                    } else {
                        MoveKind::Char
                    }
                }
            };
            Some(EditAction::Move {
                kind,
                direction,
                extend: modifiers.shift,
            })
        }
        "home" | "end" => Some(EditAction::Move {
            kind: MoveKind::Line,
            direction: if key == "home" {
                Direction::Left
            } else {
                Direction::Right
            },
            extend: modifiers.shift,
        }),
        "backspace" | "delete" => {
            let direction = if key == "backspace" {
                Direction::Left
            } else {
                Direction::Right
            };
            let segment = match platform {
                EditPlatform::MacOs => modifiers.alt,
                EditPlatform::Windows => modifiers.control && !modifiers.alt,
            };
            Some(if segment {
                EditAction::DeleteSegment(direction)
            } else {
                EditAction::DeleteChar(direction)
            })
        }
        "a" | "c" | "x" | "v" if command && !modifiers.shift => Some(match key {
            "a" => EditAction::SelectAll,
            "c" => EditAction::Copy,
            "x" => EditAction::Cut,
            _ => EditAction::Paste,
        }),
        _ => None,
    }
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

    fn segment_texts(text: &str) -> Vec<String> {
        segments(text)
            .into_iter()
            .map(|range| text[range].to_string())
            .collect()
    }

    #[test]
    fn segments_match_design_examples() {
        assert_eq!(
            segment_texts("https://example.com:8080/x-y_z"),
            ["https", "://", "example.com", ":", "8080", "/", "x", "-", "y_z"]
        );
        assert_eq!(segment_texts("192.168.1.100"), ["192.168.1.100"]);
        assert_eq!(
            segment_texts("fe80::1%en0"),
            ["fe80", "::", "1", "%", "en0"]
        );
        assert_eq!(
            segment_texts("key-v2.json"),
            ["key", "-", "v2", ".", "json"]
        );
        assert_eq!(
            segment_texts("/Users/me/a b/"),
            ["/", "Users", "/", "me", "/", "a", " ", "b", "/"]
        );
        assert_eq!(
            segment_texts("输入法预编辑test测试"),
            ["输入法预编辑", "test", "测试"]
        );
        assert_eq!(
            segment_texts("中文，标点。"),
            ["中文", "，", "标点", "。"]
        );
    }

    #[test]
    fn segments_cover_emoji_mixed_empty_and_punctuation() {
        assert!(segments("").is_empty());
        assert_eq!(segment_texts("，。！  "), ["，。！  "]);
        assert_eq!(
            segment_texts("hello_world a'b c,d e..f 😀abc你好"),
            [
                "hello_world",
                " ",
                "a'b",
                " ",
                "c",
                ",",
                "d",
                " ",
                "e",
                "..",
                "f",
                " 😀",
                "abc",
                "你好",
            ]
        );
        assert_eq!(
            segment_texts("前😀后"),
            ["前", "😀", "后"]
        );
        assert_eq!(
            segment_texts("…中A文…"),
            ["…", "中", "A", "文", "…"]
        );
    }

    #[test]
    fn segment_move_targets_cover_inside_boundaries_and_selection_edges() {
        let text = "https://example.com:8080/x-y_z";
        // Boundaries between segments: right takes the next segment end,
        // left takes the previous segment start.
        assert_eq!(segment_move_target(text, 0, true), 5); // https
        assert_eq!(segment_move_target(text, 5, true), 8); // ://
        assert_eq!(segment_move_target(text, 8, true), 19); // example.com
        assert_eq!(segment_move_target(text, 5, false), 0);
        assert_eq!(segment_move_target(text, 8, false), 5);
        // Inside a segment moves to its edge.
        assert_eq!(segment_move_target(text, 3, true), 5);
        assert_eq!(segment_move_target(text, 12, true), 19);
        assert_eq!(segment_move_target(text, 12, false), 8);
        // At the ends it stays at the edge.
        assert_eq!(segment_move_target(text, text.len(), true), text.len());
        assert_eq!(segment_move_target(text, text.len(), false), 27);
        assert_eq!(segment_move_target(text, 0, false), 0);
        assert_eq!(segment_move_target("中文，标点。", 0, true), 6);
        assert_eq!(segment_move_target("中文，标点。", 6, true), 9);
        assert_eq!(segment_move_target("中文，标点。", 9, false), 6);
        assert_eq!(segment_move_target("中文，标点。", 6, false), 0);
        assert_eq!(segment_move_target("", 0, true), 0);
        assert_eq!(segment_move_target("", 0, false), 0);
    }

    #[test]
    fn segment_delete_ranges_cover_whole_partial_and_empty_cases() {
        let text = "key-v2.json";
        // At a boundary delete the adjacent whole segment.
        assert_eq!(segment_delete_range(text, 3, true), 0..3); // key
        assert_eq!(segment_delete_range(text, 3, false), 3..4); // -
        assert_eq!(segment_delete_range(text, 4, false), 4..6); // v2
        assert_eq!(segment_delete_range(text, 6, false), 6..7); // .
        // Inside a segment delete only the part up to the boundary.
        assert_eq!(segment_delete_range(text, 1, true), 0..1);
        assert_eq!(segment_delete_range(text, 1, false), 1..3);
        assert_eq!(segment_delete_range(text, 5, false), 5..6);
        // At ends there is nothing to delete.
        assert_eq!(segment_delete_range(text, 0, true), 0..0);
        assert_eq!(segment_delete_range(text, text.len(), false), 11..11);
        // Selection-based deletion is handled by the caller; empty text and
        // out-of-range cursors clamp safely.
        assert_eq!(segment_delete_range("", 0, true), 0..0);
        assert_eq!(segment_delete_range("中文", 99, true), 0..6);
        assert_eq!(segment_delete_range("中文", 99, false), 6..6);
    }

    #[test]
    fn segment_drag_selection_expands_by_whole_segments_and_flips() {
        let text = "输入法预编辑test测试";
        let anchor = segment_for_char_start(text, 0).unwrap();
        assert_eq!(anchor, 0..18);
        let (range, reversed) = segment_drag_selection(text, anchor.start, 18).unwrap();
        assert_eq!(range, 0..22); // through test
        assert!(!reversed);
        let (range, reversed) = segment_drag_selection(text, anchor.start, 22).unwrap();
        assert_eq!(range, 0..28); // through 测试
        assert!(!reversed);

        // Anchor in a later segment and drag left flips the active end.
        let anchor = segment_for_char_start(text, 18).unwrap();
        assert_eq!(anchor, 18..22);
        let (range, reversed) = segment_drag_selection(text, anchor.start, 0).unwrap();
        assert_eq!(range, 0..22);
        assert!(reversed);
        // Moving back onto the anchor restores the forward whole-segment range.
        let (range, reversed) = segment_drag_selection(text, anchor.start, 19).unwrap();
        assert_eq!(range, 18..22);
        assert!(!reversed);
        assert!(segment_drag_selection("", 0, 0).is_none());
        assert_eq!(segment_for_char_start("abc", 99), Some(0..3));
        assert_eq!(segment_for_char_start("", 0), None);
    }

    #[test]
    fn segment_edge_target_maps_visible_boundaries_to_character_starts() {
        let text = "abc-def";
        assert_eq!(segment_edge_target(text, 3, true), 2); // 'c' before '-'
        assert_eq!(segment_edge_target(text, 4, true), 3); // '-' before 'd'
        assert_eq!(segment_edge_target(text, 0, true), 0);
        assert_eq!(segment_edge_target(text, text.len(), true), 6); // 'f'
        assert_eq!(segment_edge_target(text, 4, false), 4); // 'd'
        assert_eq!(segment_edge_target(text, text.len(), false), 6); // 'f'
        assert_eq!(segment_edge_target("", 0, false), 0);
    }

    #[test]
    fn blink_alternates_every_530ms_and_resets_bright() {
        assert!(caret_blink_bright(0, 0));
        assert!(caret_blink_bright(0, 400));
        assert!(caret_blink_bright(0, 529));
        assert!(!caret_blink_bright(0, 530));
        assert!(!caret_blink_bright(0, 1059));
        assert!(caret_blink_bright(0, 1060));
        assert!(!caret_blink_bright(0, 1590));
        assert!(caret_blink_bright(0, 2120));
        // Reset at a later instant starts a fresh bright interval.
        assert!(caret_blink_bright(1060, 1100));
        assert!(!caret_blink_bright(1060, 1590));
        // Clock values before the reset clamp to bright, never panic.
        assert!(caret_blink_bright(1000, 500));
    }

    fn mods(shift: bool, control: bool, alt: bool, platform: bool) -> EditModifiers {
        EditModifiers {
            shift,
            control,
            alt,
            platform,
        }
    }

    #[test]
    fn mac_keymap_uses_option_for_segments_and_command_for_lines() {
        use Direction::*;
        use EditAction::*;
        let m = |shift, control, alt, platform| mods(shift, control, alt, platform);
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "left", m(false, false, true, false)),
            Some(Move {
                kind: MoveKind::Segment,
                direction: Left,
                extend: false
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "right", m(true, false, true, false)),
            Some(Move {
                kind: MoveKind::Segment,
                direction: Right,
                extend: true
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "left", m(false, false, false, true)),
            Some(Move {
                kind: MoveKind::Line,
                direction: Left,
                extend: false
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "right", m(false, true, false, false)),
            Some(Move {
                kind: MoveKind::Line,
                direction: Right,
                extend: false
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "left", m(false, false, false, false)),
            Some(Move {
                kind: MoveKind::Char,
                direction: Left,
                extend: false
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "home", m(true, false, false, false)),
            Some(Move {
                kind: MoveKind::Line,
                direction: Left,
                extend: true
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "end", m(false, false, false, false)),
            Some(Move {
                kind: MoveKind::Line,
                direction: Right,
                extend: false
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "backspace", m(false, false, true, false)),
            Some(DeleteSegment(Left))
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "delete", m(false, false, true, false)),
            Some(DeleteSegment(Right))
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "backspace", m(false, false, false, true)),
            Some(DeleteChar(Left))
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "backspace", m(false, false, false, false)),
            Some(DeleteChar(Left))
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "a", m(false, false, false, true)),
            Some(SelectAll)
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "c", m(false, true, false, false)),
            Some(Copy)
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "x", m(false, false, false, true)),
            Some(Cut)
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "v", m(false, false, false, true)),
            Some(Paste)
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "a", m(true, false, false, true)),
            None
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "a", m(false, false, true, false)),
            None
        );
        assert_eq!(
            map_edit_key(EditPlatform::MacOs, "enter", m(false, false, false, false)),
            None
        );
    }

    #[test]
    fn windows_keymap_uses_ctrl_for_segments_and_win_for_lines() {
        use Direction::*;
        use EditAction::*;
        let m = |shift, control, alt, platform| mods(shift, control, alt, platform);
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "left", m(false, true, false, false)),
            Some(Move {
                kind: MoveKind::Segment,
                direction: Left,
                extend: false
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "right", m(true, true, false, false)),
            Some(Move {
                kind: MoveKind::Segment,
                direction: Right,
                extend: true
            })
        );
        // Windows Ctrl+Left is no longer line start.
        assert_ne!(
            map_edit_key(EditPlatform::Windows, "left", m(false, true, false, false)),
            Some(Move {
                kind: MoveKind::Line,
                direction: Left,
                extend: false
            })
        );
        // Win+Arrow retains Windows' original line navigation.
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "left", m(false, false, false, true)),
            Some(Move {
                kind: MoveKind::Line,
                direction: Left,
                extend: false
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "right", m(false, false, false, false)),
            Some(Move {
                kind: MoveKind::Char,
                direction: Right,
                extend: false
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "home", m(false, false, false, false)),
            Some(Move {
                kind: MoveKind::Line,
                direction: Left,
                extend: false
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "end", m(true, false, false, false)),
            Some(Move {
                kind: MoveKind::Line,
                direction: Right,
                extend: true
            })
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "backspace", m(false, true, false, false)),
            Some(DeleteSegment(Left))
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "delete", m(false, true, false, false)),
            Some(DeleteSegment(Right))
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "backspace", m(false, false, false, false)),
            Some(DeleteChar(Left))
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "delete", m(false, true, true, false)),
            Some(DeleteChar(Right))
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "a", m(false, true, false, false)),
            Some(SelectAll)
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "v", m(false, true, false, false)),
            Some(Paste)
        );
        // Ctrl+Alt is AltGr text input on Windows, not a command shortcut.
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "a", m(false, true, true, false)),
            None
        );
        assert_eq!(
            map_edit_key(EditPlatform::Windows, "left", m(false, true, true, false)),
            Some(Move {
                kind: MoveKind::Char,
                direction: Left,
                extend: false
            })
        );
    }
}
