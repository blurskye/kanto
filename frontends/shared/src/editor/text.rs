//! Persistent piece table. Undo shares immutable chunks, never copies a file per key.
use std::{borrow::Cow, ops::Range, sync::Arc};
use unicode_segmentation::{GraphemeCursor, GraphemeIncomplete};

const GRAPHEME_WINDOW_BYTES: usize = 64;

#[derive(Clone, Debug)]
struct Piece {
    text: Arc<str>,
    range: Range<usize>,
}
#[derive(Clone, Debug)]
pub(super) struct Text {
    pieces: Vec<Piece>,
    len: usize,
    // UTF-8 byte offsets. Updated at the edit, not reparsed during rendering.
    lines: Vec<usize>,
}
impl Text {
    pub fn new(text: String) -> Self {
        let len = text.len();
        let mut lines = vec![0];
        lines.extend(
            text.bytes()
                .enumerate()
                .filter_map(|(i, b)| (b == b'\n').then_some(i + 1)),
        );
        let pieces = if len == 0 {
            vec![]
        } else {
            vec![Piece {
                text: text.into(),
                range: 0..len,
            }]
        };
        Self { pieces, len, lines }
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }
    pub fn boundary(&self, byte: usize) -> bool {
        if byte > self.len {
            return false;
        }
        let mut offset = 0;
        for piece in &self.pieces {
            let end = offset + piece.range.len();
            if byte <= end {
                return piece
                    .text
                    .is_char_boundary(piece.range.start + byte - offset);
            }
            offset = end;
        }
        byte == self.len
    }
    fn byte(&self, byte: usize) -> Option<u8> {
        let mut offset = 0;
        for piece in &self.pieces {
            if byte < offset + piece.range.len() {
                return Some(piece.text.as_bytes()[piece.range.start + byte - offset]);
            }
            offset += piece.range.len();
        }
        None
    }
    fn fragments(&self, range: Range<usize>) -> Vec<Piece> {
        let mut out = Vec::new();
        let mut offset = 0;
        for piece in &self.pieces {
            let end = offset + piece.range.len();
            let from = range.start.max(offset);
            let through = range.end.min(end);
            if from < through {
                out.push(Piece {
                    text: piece.text.clone(),
                    range: (piece.range.start + from - offset)
                        ..(piece.range.start + through - offset),
                });
            }
            offset = end;
            if offset >= range.end {
                break;
            }
        }
        out
    }
    fn chunks(&self, range: Range<usize>) -> impl Iterator<Item = &str> {
        let from = range.start;
        let through = range.end;
        self.pieces
            .iter()
            .scan(0, |offset, piece| {
                let start = *offset;
                *offset += piece.range.len();
                Some((start, piece))
            })
            .take_while(move |(start, _)| *start < through)
            .filter_map(move |(start, piece)| {
                let from = from.max(start);
                let end = through.min(start + piece.range.len());
                (from < end).then(|| {
                    &piece.text
                        [(piece.range.start + from - start)..(piece.range.start + end - start)]
                })
            })
    }
    pub fn slice(&self, range: Range<usize>) -> String {
        let mut out = String::with_capacity(range.len());
        for chunk in self.chunks(range) {
            out.push_str(chunk);
        }
        out
    }
    fn window(&self, range: Range<usize>) -> Cow<'_, str> {
        if range.is_empty() {
            return Cow::Borrowed("");
        }
        let mut offset = 0;
        for piece in &self.pieces {
            let end = offset + piece.range.len();
            if range.start >= offset && range.end <= end {
                return Cow::Borrowed(
                    &piece.text[(piece.range.start + range.start - offset)
                        ..(piece.range.start + range.end - offset)],
                );
            }
            if range.start < end {
                break;
            }
            offset = end;
        }
        Cow::Owned(self.slice(range))
    }
    pub fn source(&self) -> String {
        self.slice(0..self.len)
    }
    pub fn line_range(&self, line: usize) -> Range<usize> {
        let line = line.min(self.lines.len() - 1);
        let start = self.lines[line];
        let mut end = self.lines.get(line + 1).copied().unwrap_or(self.len);
        if end > start && self.byte(end - 1) == Some(b'\n') {
            end -= 1;
            if end > start && self.byte(end - 1) == Some(b'\r') {
                end -= 1;
            }
        }
        start..end
    }
    pub fn position(&self, byte: usize) -> (usize, usize) {
        let line = self
            .lines
            .partition_point(|start| *start <= byte)
            .saturating_sub(1);
        let range = self.line_range(line);
        (
            line,
            self.chunks(range.start..byte.min(range.end))
                .map(|chunk| chunk.chars().count())
                .sum(),
        )
    }
    pub fn byte_at(&self, line: usize, column: usize) -> usize {
        let range = self.line_range(line);
        let mut remaining = column;
        let mut byte = range.start;
        for chunk in self.chunks(range.clone()) {
            for (offset, _) in chunk.char_indices() {
                if remaining == 0 {
                    return byte + offset;
                }
                remaining -= 1;
            }
            byte += chunk.len();
        }
        range.end
    }
    /// User geometry only. `boundary`, `position` and `byte_at` stay scalar/byte exact.
    fn grapheme_query<T>(
        &self,
        byte: usize,
        mut query: impl FnMut(&mut GraphemeCursor, &str, usize) -> Result<T, GraphemeIncomplete>,
    ) -> T {
        assert!(
            self.boundary(byte),
            "grapheme query requires a validated scalar offset"
        );
        let mut width = GRAPHEME_WINDOW_BYTES;
        let mut start = byte.saturating_sub(width);
        let mut end = byte.saturating_add(width).min(self.len);
        loop {
            while !self.boundary(start) {
                start -= 1;
            }
            while !self.boundary(end) {
                end += 1;
            }
            let chunk = self.window(start..end);
            // Retry against a larger contiguous window rather than feeding split
            // lookbehind to the cursor: ZWJ/Indic/RI context can span many pieces.
            // Borrow a single piece; copy only this window when it crosses a seam.
            let mut cursor = GraphemeCursor::new(byte, self.len, true);
            match query(&mut cursor, &chunk, start) {
                Ok(result) => return result,
                Err(GraphemeIncomplete::PreContext(_) | GraphemeIncomplete::PrevChunk) => {
                    assert!(start > 0, "grapheme cursor requested context before source");
                    start = start.saturating_sub(width);
                }
                Err(GraphemeIncomplete::NextChunk) => {
                    assert!(
                        end < self.len,
                        "grapheme cursor requested context after source"
                    );
                    end = end.saturating_add(width).min(self.len);
                }
                Err(GraphemeIncomplete::InvalidOffset) => {
                    unreachable!("validated contiguous grapheme window")
                }
            }
            // Unicode has no fixed cluster/context limit. Grow only as requested,
            // bounded by the actual source, never guess a boundary at a cutoff.
            width = width
                .saturating_mul(2)
                .min(self.len.max(GRAPHEME_WINDOW_BYTES));
        }
    }
    pub fn previous(&self, byte: usize) -> usize {
        self.grapheme_query(byte, |cursor, chunk, start| {
            cursor.prev_boundary(chunk, start)
        })
        .unwrap_or(0)
    }
    pub fn next(&self, byte: usize) -> usize {
        self.grapheme_query(byte, |cursor, chunk, start| {
            cursor.next_boundary(chunk, start)
        })
        .unwrap_or(self.len)
    }
    pub fn grapheme_floor(&self, byte: usize) -> usize {
        if self.grapheme_query(byte, |cursor, chunk, start| {
            cursor.is_boundary(chunk, start)
        }) {
            byte
        } else {
            self.previous(byte)
        }
    }
    pub fn grapheme_ceil(&self, byte: usize) -> usize {
        if self.grapheme_query(byte, |cursor, chunk, start| {
            cursor.is_boundary(chunk, start)
        }) {
            byte
        } else {
            self.next(byte)
        }
    }
    /// The caller validates bounds/boundaries and applies a batch right-to-left.
    pub fn replace(&mut self, range: Range<usize>, inserted: &str) {
        let mut pieces = self.fragments(0..range.start);
        if !inserted.is_empty() {
            pieces.push(Piece {
                text: Arc::from(inserted),
                range: 0..inserted.len(),
            });
        }
        pieces.extend(self.fragments(range.end..self.len));
        // Coalesce adjacent fragments of the same immutable allocation.
        let mut merged: Vec<Piece> = Vec::with_capacity(pieces.len());
        for piece in pieces {
            if let Some(last) = merged.last_mut() {
                if Arc::ptr_eq(&last.text, &piece.text) && last.range.end == piece.range.start {
                    last.range.end = piece.range.end;
                    continue;
                }
            }
            merged.push(piece);
        }
        let shift = inserted.len() as isize - range.len() as isize;
        let mut lines: Vec<_> = self
            .lines
            .iter()
            .copied()
            .take_while(|start| *start <= range.start)
            .collect();
        lines.extend(
            inserted
                .bytes()
                .enumerate()
                .filter_map(|(i, b)| (b == b'\n').then_some(range.start + i + 1)),
        );
        lines.extend(
            self.lines
                .iter()
                .copied()
                .filter(|start| *start > range.end)
                .map(|start| {
                    start
                        .checked_add_signed(shift)
                        .expect("validated text length")
                }),
        );
        self.len = self
            .len
            .checked_add_signed(shift)
            .expect("validated text length");
        self.pieces = merged;
        self.lines = lines;
    }
}
