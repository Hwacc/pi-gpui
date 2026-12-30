//! Quotes in a message, in the field and sent, drawn like those in an answer
//! (`Node::Quote` in `markdown.rs`): to the right of a bar, one for each layer.
//!
//! The text itself stays what pi gets. Its `> ` markers are only left out of
//! what is drawn, so every row of a long line starts at the same place.

use std::ops::Range;

use gpui::{Bounds, Pixels, SharedString, TextRun, Window, WrappedLine, point, px};

use super::TextLayout;
use crate::quote::Quotes;

const BAR_WIDTH: f32 = 4.;
/// From a bar to the text of its layer, the bar included.
const INDENT: f32 = 20.;
/// Layers after this one are not indented further: the text needs room too.
const MAX_LAYERS: usize = 8;
/// Air between a quote and the text around it in the field.
pub(super) const FIELD_GAP: f32 = 6.;

fn indent(layers: usize) -> Pixels {
    px(INDENT) * layers as f32
}

/// How a hard line differs from plain text.
#[derive(Clone, Copy, Default)]
pub(super) struct Inset {
    layers: usize,
    /// Length of the markers, which are not in the shaped line.
    pub(super) hidden: usize,
}

impl Inset {
    pub(super) fn left(self) -> Pixels {
        indent(self.layers)
    }
}

/// Shapes `text` without the markers of its quotes. A quoted line wraps
/// earlier, by its indent.
pub(crate) fn shape(
    text: &SharedString,
    font_size: Pixels,
    runs: &[TextRun],
    width: Option<Pixels>,
    quotes: &Quotes,
    window: &Window,
) -> Option<Vec<WrappedLine>> {
    let text_system = window.text_system();
    if quotes.lines.is_empty() {
        let lines = text_system.shape_text(text.clone(), font_size, runs, width, None);
        return lines.ok().map(|lines| lines.into_vec());
    }
    let mut shaped = Vec::new();
    let mut quoted = quotes.lines.iter().peekable();
    let mut start = 0;
    for line in text.split('\n') {
        let end = start + line.len();
        let mut shown = start..end;
        let mut width = width;
        if let Some(quote) = quoted.next_if(|quote| quote.marker.start == start) {
            shown.start = quote.marker.end;
            let indent = indent(quote.depth.min(MAX_LAYERS));
            width = width.map(|width| (width - indent).max(font_size));
        }
        let runs = runs_in(runs, shown.clone());
        let line = SharedString::from(text[shown].to_string());
        let lines = text_system.shape_text(line, font_size, &runs, width, None);
        shaped.extend(lines.ok()?);
        start = end + 1;
    }
    Some(shaped)
}

/// The part of `runs` that styles `range`.
fn runs_in(runs: &[TextRun], range: Range<usize>) -> Vec<TextRun> {
    let mut end = 0;
    runs.iter()
        .filter_map(|run| {
            let start = end;
            end += run.len;
            let len = end.min(range.end).saturating_sub(start.max(range.start));
            (len > 0).then(|| TextRun { len, ..run.clone() })
        })
        .collect()
}

impl TextLayout {
    /// For lines from [`shape`]: puts the quoted ones in their places, with
    /// `gap` between a quote and the text around it.
    pub(crate) fn with_quotes(mut self, quotes: &Quotes, gap: Pixels) -> Self {
        if quotes.lines.is_empty() {
            return self;
        }
        let mut quoted = quotes.lines.iter().peekable();
        let mut hidden = 0;
        let mut shift = px(0.);
        for index in 0..self.line_starts.len() {
            self.line_starts[index] += hidden;
            let start = self.line_starts[index];
            let inset = quoted
                .next_if(|quote| quote.marker.start == start)
                .map(|quote| Inset {
                    layers: quote.depth.min(MAX_LAYERS),
                    hidden: quote.marker.len(),
                })
                .unwrap_or_default();
            if self
                .insets
                .last()
                .is_some_and(|above| (above.layers == 0) != (inset.layers == 0))
            {
                shift += gap;
            }
            self.line_tops[index] += shift;
            hidden += inset.hidden;
            self.insets.push(inset);
        }
        self.height += shift;
        self
    }

    pub(super) fn inset(&self, line: usize) -> Inset {
        self.insets.get(line).copied().unwrap_or_default()
    }

    /// The bars beside the quotes, one for each layer.
    pub(crate) fn quote_bars(&self) -> Vec<Bounds<Pixels>> {
        let layers = self.insets.iter().map(|inset| inset.layers);
        let mut bars = Vec::new();
        for layer in 0..layers.max().unwrap_or(0) {
            let left = indent(layer);
            let mut first = None;
            for index in 0..=self.insets.len() {
                let quoted = self.inset(index).layers > layer;
                if quoted {
                    first.get_or_insert(index);
                } else if let Some(first) = first.take() {
                    bars.push(Bounds::from_corners(
                        point(left, self.line_tops[first]),
                        point(left + px(BAR_WIDTH), self.line_bottom(index - 1)),
                    ));
                }
            }
        }
        bars
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines without glyphs: only their places matter here.
    fn layout(text: &str) -> TextLayout {
        let quotes = Quotes::of(text);
        let lines = text.split('\n').map(|_| WrappedLine::default()).collect();
        TextLayout::new(lines, px(10.)).with_quotes(&quotes, px(6.))
    }

    #[test]
    fn a_quote_stands_apart_from_the_text_around_it() {
        let layout = layout("\n> \n> \n\n> ");
        assert_eq!(layout.line_tops, [0., 16., 26., 42., 58.].map(px));
        assert_eq!(layout.height, px(68.));
    }

    #[test]
    fn a_nested_quote_has_a_bar_for_each_layer() {
        let bars: Vec<_> = layout("> \n> > \n> ")
            .quote_bars()
            .into_iter()
            .map(|bar| [bar.left(), bar.top(), bar.bottom()])
            .collect();
        assert_eq!(bars, [[0., 0., 30.].map(px), [20., 10., 20.].map(px)]);
    }

    #[test]
    fn hidden_markers_count_in_the_offsets() {
        // The lines are empty, so each starts one after the marker before it.
        let layout = layout("> \n> > \n");
        assert_eq!(layout.line_starts, [0, 3, 8]);
        assert_eq!(layout.offset_for_position(point(px(90.), px(15.))), 7);
        assert_eq!(layout.position_for_offset(7), point(px(40.), px(10.)));
        assert_eq!(layout.position_for_offset(8), point(px(0.), px(26.)));
    }

    #[test]
    fn runs_are_cut_to_the_line() {
        let run = |len| TextRun {
            len,
            font: gpui::font("Any"),
            color: gpui::black(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let lengths = |range| -> Vec<usize> {
            let runs = runs_in(&[run(4), run(4), run(4)], range);
            runs.iter().map(|run| run.len).collect()
        };
        assert_eq!(lengths(2..9), [2, 4, 1]);
        assert_eq!(lengths(4..8), [4]);
        assert!(lengths(5..5).is_empty());
    }
}
