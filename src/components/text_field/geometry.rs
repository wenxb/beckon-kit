use std::{ops::Range, sync::Arc};

use gpui::{Bounds, Pixels, Point, TextAlign, WrappedLine, point, px, size};

use super::display::DisplayText;

pub struct LayoutLine {
    pub line: WrappedLine,
    pub y: Pixels,
    pub start: usize,
}

struct VisualRow {
    start: usize,
    end: usize,
    y: Pixels,
    start_x: Pixels,
    width: Pixels,
    line: usize,
}

/// Snapshot of a single wrapped visual row passed to extension painters.
pub struct VisualRowSlice<'a> {
    pub row_range: Range<usize>,
    pub line_start: usize,
    pub row_start_x: Pixels,
    pub align_x: Pixels,
    pub row_y: Pixels,
    pub line: &'a WrappedLine,
}

/// Shaped and wrapped visual line geometry of a [`super::TextField`].
#[derive(Clone)]
pub struct FieldGeometry {
    pub bounds: Bounds<Pixels>,
    pub origin: Point<Pixels>,
    pub(super) lines: Arc<Vec<LayoutLine>>,
    rows: Arc<Vec<VisualRow>>,
    pub(super) display: DisplayText,
    pub line_height: Pixels,
    pub text_align: TextAlign,
    max_width: Pixels,
}

impl FieldGeometry {
    pub(super) fn new(
        bounds: Bounds<Pixels>,
        lines: impl IntoIterator<Item = WrappedLine>,
        display: DisplayText,
        line_height: Pixels,
        text_align: TextAlign,
    ) -> Self {
        let mut layouts = Vec::new();
        let mut rows = Vec::new();
        let mut start = 0;
        let mut y = px(0.0);
        let mut max_width = px(0.0);
        for line in lines {
            let line_ix = layouts.len();
            let mut row_start = 0;
            let first_row = rows.len();
            max_width = max_width.max(line.width());
            for end in line
                .wrap_boundaries
                .iter()
                .map(|boundary| line.runs()[boundary.run_ix].glyphs[boundary.glyph_ix].index)
                .chain([line.len()])
            {
                let start_x = line.unwrapped_layout.x_for_index(row_start);
                let end_x = line.unwrapped_layout.x_for_index(end);
                rows.push(VisualRow {
                    start: start + row_start,
                    end: start + end,
                    y: y + line_height * (rows.len() - first_row),
                    start_x,
                    width: (end_x - start_x).max(px(0.0)),
                    line: line_ix,
                });
                row_start = end;
            }
            let height = line.size(line_height).height;
            let line_len = line.len();
            layouts.push(LayoutLine { line, y, start });
            start += line_len + 1;
            y += height;
        }
        Self {
            bounds,
            origin: bounds.origin,
            lines: Arc::new(layouts),
            rows: Arc::new(rows),
            display,
            line_height,
            text_align,
            max_width,
        }
    }

    pub fn height(&self) -> Pixels {
        self.line_height * self.rows.len().max(1)
    }

    pub fn width(&self) -> Pixels {
        self.max_width
    }

    fn align_offset_x(&self, row: &VisualRow) -> Pixels {
        let avail = self.bounds.size.width;
        match self.text_align {
            TextAlign::Left => px(0.0),
            TextAlign::Center => ((avail - row.width) * 0.5).max(px(0.0)),
            TextAlign::Right => (avail - row.width).max(px(0.0)),
        }
    }

    fn row_for_index(&self, index: usize) -> usize {
        if self.rows.is_empty() {
            return 0;
        }
        let mut ix = self.rows.partition_point(|row| row.end < index);
        if ix >= self.rows.len() {
            return self.rows.len() - 1;
        }
        while ix + 1 < self.rows.len() && self.rows[ix + 1].start == index {
            ix += 1;
        }
        ix
    }

    pub fn display_to_source(&self, disp_idx: usize) -> usize {
        self.display.source_index(disp_idx)
    }

    pub fn source_to_display(&self, source_idx: usize) -> usize {
        self.display.display_index(source_idx)
    }

    pub fn source_range_to_display(&self, range: Range<usize>) -> Range<usize> {
        self.display.range(range)
    }

    pub fn disp_position(&self, disp_idx: usize) -> Option<Point<Pixels>> {
        if self.rows.is_empty() {
            return None;
        }
        let row = &self.rows[self.row_for_index(disp_idx)];
        let line = &self.lines[row.line];
        let x = line
            .line
            .unwrapped_layout
            .x_for_index(disp_idx.min(row.end).saturating_sub(line.start))
            - row.start_x
            + self.align_offset_x(row);
        Some(self.origin + point(x, row.y))
    }

    pub fn position(&self, source: usize) -> Point<Pixels> {
        if self.rows.is_empty() {
            return self.origin;
        }
        let index = self.display.display_index(source);
        let row = &self.rows[self.row_for_index(index)];
        let line = &self.lines[row.line];
        let x = line
            .line
            .unwrapped_layout
            .x_for_index(index.min(row.end).saturating_sub(line.start))
            - row.start_x
            + self.align_offset_x(row);
        self.origin + point(x, row.y)
    }

    pub fn index_at(&self, position: Point<Pixels>) -> usize {
        if self.rows.is_empty() {
            return 0;
        }
        let local = position - self.origin;
        let row_ix = ((local.y / self.line_height).floor().max(0.0) as usize)
            .min(self.rows.len().saturating_sub(1));
        let row = &self.rows[row_ix];
        let line = &self.lines[row.line];
        let rel_x = local.x - self.align_offset_x(row) + row.start_x;
        let index = line.start + line.line.unwrapped_layout.closest_index_for_x(rel_x);
        self.display.source_index(index.clamp(row.start, row.end))
    }

    pub fn row_edge(&self, source: usize, end: bool) -> usize {
        if self.rows.is_empty() {
            return 0;
        }
        let row = &self.rows[self.row_for_index(self.display.display_index(source))];
        self.display
            .source_index(if end { row.end } else { row.start })
    }

    pub fn visual_row_at(
        &self,
        position: Point<Pixels>,
    ) -> Option<(usize, usize, Pixels, Pixels, &WrappedLine)> {
        if self.rows.is_empty() || !self.bounds.contains(&position) {
            return None;
        }
        let local = position - self.origin;
        let row_ix = ((local.y / self.line_height).floor().max(0.0) as usize)
            .min(self.rows.len().saturating_sub(1));
        let row = &self.rows[row_ix];
        let line = &self.lines[row.line];
        Some((
            row.start,
            line.start,
            row.start_x,
            self.align_offset_x(row),
            &line.line,
        ))
    }

    pub fn for_each_visual_row(&self, mut f: impl FnMut(VisualRowSlice<'_>)) {
        for row in self.rows.iter() {
            let line = &self.lines[row.line];
            f(VisualRowSlice {
                row_range: row.start..row.end,
                line_start: line.start,
                row_start_x: row.start_x,
                align_x: self.align_offset_x(row),
                row_y: self.origin.y + row.y,
                line: &line.line,
            });
        }
    }

    pub fn selection_bounds(&self, range: Range<usize>, paint: impl FnMut(Bounds<Pixels>)) {
        let range = self.display.range(range);
        self.disp_range_bounds(range, true, paint);
    }

    pub fn disp_range_bounds(
        &self,
        disp_range: Range<usize>,
        is_selection: bool,
        mut paint: impl FnMut(Bounds<Pixels>),
    ) {
        let start_row = self.rows.partition_point(|row| row.end < disp_range.start);
        for row in &self.rows[start_row..] {
            if is_selection {
                if disp_range.end <= row.start {
                    break;
                }
                if disp_range.start > row.end {
                    continue;
                }
            } else if row.start >= disp_range.end {
                break;
            }
            let seg_start = disp_range.start.max(row.start);
            let seg_end = disp_range.end.min(row.end);
            if !is_selection && seg_start >= seg_end {
                continue;
            }
            let line = &self.lines[row.line];
            let align_x = self.align_offset_x(row);
            let left = line
                .line
                .unwrapped_layout
                .x_for_index(seg_start.saturating_sub(line.start))
                - row.start_x
                + align_x;
            let mut right = line
                .line
                .unwrapped_layout
                .x_for_index(seg_end.saturating_sub(line.start))
                - row.start_x
                + align_x;
            if is_selection && disp_range.end > row.end {
                right += px(4.0);
            }
            paint(Bounds::new(
                self.origin + point(left, row.y),
                size((right - left).max(px(1.0)), self.line_height),
            ));
        }
    }
}
