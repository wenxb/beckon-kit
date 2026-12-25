use std::{ops::Range, sync::Arc};

use gpui::{Hsla, SharedString, TextRun};
use unicode_segmentation::UnicodeSegmentation;

/// Mapping segment between raw source UTF-8 bytes and shaped display UTF-8 bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextProjectionSegment {
    Visible {
        src: Range<usize>,
        disp: Range<usize>,
    },
    Concealed {
        src: Range<usize>,
        disp_pos: usize,
    },
    Injected {
        src_pos: usize,
        disp: Range<usize>,
    },
}

/// Custom display text, styled runs, and source↔display mapping returned by a `TextFieldExtension`.
#[derive(Clone)]
pub struct TextProjection {
    pub display_text: SharedString,
    pub runs: Vec<TextRun>,
    pub segments: Vec<TextProjectionSegment>,
    pub identity: bool,
}

#[derive(Clone)]
enum DisplayMapping {
    Identity,
    Masked(Arc<[(usize, usize)]>),
    Projected(Arc<[TextProjectionSegment]>),
}

impl PartialEq for DisplayMapping {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Identity, Self::Identity) => true,
            (Self::Masked(a), Self::Masked(b)) => Arc::ptr_eq(a, b) || a == b,
            (Self::Projected(a), Self::Projected(b)) => Arc::ptr_eq(a, b) || a == b,
            _ => false,
        }
    }
}

impl Eq for DisplayMapping {}

/// Maps source UTF-8 byte indices to/from shaped display UTF-8 byte indices.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct DisplayText {
    pub text: SharedString,
    mapping: DisplayMapping,
}

impl DisplayText {
    pub fn new(source: &str, masked: bool) -> Self {
        if !masked {
            return Self {
                text: source.to_owned().into(),
                mapping: DisplayMapping::Identity,
            };
        }
        let mut text = String::new();
        let mut boundaries = Vec::new();
        for (index, grapheme) in source.grapheme_indices(true) {
            boundaries.push((index, text.len()));
            text.push(if grapheme == "\n" { '\n' } else { '•' });
        }
        boundaries.push((source.len(), text.len()));
        Self {
            text: text.into(),
            mapping: DisplayMapping::Masked(boundaries.into()),
        }
    }

    pub fn from_projection(projection: &TextProjection) -> Self {
        Self {
            text: projection.display_text.clone(),
            mapping: if projection.identity {
                DisplayMapping::Identity
            } else {
                DisplayMapping::Projected(Arc::from(projection.segments.as_slice()))
            },
        }
    }

    pub fn display_index(&self, source: usize) -> usize {
        match &self.mapping {
            DisplayMapping::Identity => source.min(self.text.len()),
            DisplayMapping::Masked(boundaries) => {
                let pos = boundaries.partition_point(|(index, _)| *index <= source);
                if pos > 0 {
                    boundaries[pos - 1].1
                } else {
                    source
                }
            }
            DisplayMapping::Projected(segments) => {
                for seg in segments.iter() {
                    match seg {
                        TextProjectionSegment::Visible { src, disp } => {
                            if source < src.start {
                                return disp.start;
                            }
                            if source <= src.end {
                                return (disp.start + (source - src.start)).min(disp.end);
                            }
                        }
                        TextProjectionSegment::Concealed { src, disp_pos } => {
                            if source < src.end {
                                return *disp_pos;
                            }
                        }
                        TextProjectionSegment::Injected { .. } => {}
                    }
                }
                self.text.len()
            }
        }
    }

    pub fn source_index(&self, display: usize) -> usize {
        match &self.mapping {
            DisplayMapping::Identity => display,
            DisplayMapping::Masked(boundaries) => {
                let pos = boundaries.partition_point(|(_, index)| *index <= display);
                if pos > 0 {
                    boundaries[pos - 1].0
                } else {
                    display
                }
            }
            DisplayMapping::Projected(segments) => {
                let mut last_src = 0usize;
                for seg in segments.iter() {
                    match seg {
                        TextProjectionSegment::Visible { src, disp } => {
                            if display < disp.start {
                                return src.start;
                            }
                            if display <= disp.end {
                                return (src.start + (display - disp.start)).min(src.end);
                            }
                            last_src = src.end;
                        }
                        TextProjectionSegment::Injected { src_pos, disp } => {
                            if display >= disp.start && display <= disp.end {
                                return *src_pos;
                            }
                            last_src = *src_pos;
                        }
                        TextProjectionSegment::Concealed { src, .. } => {
                            last_src = src.end;
                        }
                    }
                }
                last_src
            }
        }
    }

    pub fn range(&self, range: Range<usize>) -> Range<usize> {
        let a = self.display_index(range.start);
        let b = self.display_index(range.end);
        a.min(b)..a.max(b)
    }
}

/// Splits `runs` at `disp_sel` boundaries and overrides foreground color to `selected_fg`
/// (and underline/strikethrough tint when set) without altering font metrics.
pub fn split_runs_for_selection(
    runs: Vec<TextRun>,
    disp_sel: Range<usize>,
    selected_fg: Hsla,
) -> Vec<TextRun> {
    if disp_sel.start >= disp_sel.end || runs.is_empty() {
        return runs;
    }
    let mut out = Vec::with_capacity(runs.len() + 2);
    let mut pos = 0usize;
    for run in runs {
        let end = pos + run.len;
        if end <= disp_sel.start || pos >= disp_sel.end {
            out.push(run);
        } else {
            let s = disp_sel.start.max(pos);
            let e = disp_sel.end.min(end);
            if s > pos {
                out.push(TextRun {
                    len: s - pos,
                    ..run.clone()
                });
            }
            if e > s {
                let mut sel_run = TextRun {
                    len: e - s,
                    color: selected_fg,
                    ..run.clone()
                };
                if let Some(u) = &mut sel_run.underline {
                    u.color = Some(selected_fg.opacity(0.85));
                }
                if let Some(st) = &mut sel_run.strikethrough {
                    st.color = Some(selected_fg.opacity(0.85));
                }
                out.push(sel_run);
            }
            if end > e {
                out.push(TextRun {
                    len: end - e,
                    ..run
                });
            }
        }
        pos = end;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Font, rgb};

    #[test]
    fn password_geometry_maps_graphemes_not_utf8_bytes() {
        let display = DisplayText::new("文🦀e\u{301}", true);
        assert_eq!(&*display.text, "•••");
        assert_eq!(display.range(3..7), 3..6);
        assert_eq!(display.source_index(6), 7);
        assert_eq!(display.display_index(10), 9);
    }

    #[test]
    fn masked_multiline_geometry_retains_line_breaks() {
        let display = DisplayText::new("文\n🦀", true);
        assert_eq!(&*display.text, "•\n•");
        assert_eq!(display.display_index(4), 4);
        assert_eq!(display.source_index(7), 8);
    }

    #[test]
    fn split_runs_for_selection_preserves_length_and_recolors_middle() {
        let ink: Hsla = rgb(0x111111).into();
        let white: Hsla = rgb(0xffffff).into();
        let runs = vec![TextRun {
            len: 10,
            font: Font::default(),
            color: ink,
            ..Default::default()
        }];
        let split = split_runs_for_selection(runs, 3..7, white);
        assert_eq!(split.len(), 3);
        assert_eq!((split[0].len, split[0].color), (3, ink));
        assert_eq!((split[1].len, split[1].color), (4, white));
        assert_eq!((split[2].len, split[2].color), (3, ink));
    }
}
