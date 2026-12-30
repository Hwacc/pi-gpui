//! A quoted selection, written into the prompt as a Markdown blockquote.

use std::ops::Range;

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

/// `markdown` as one blockquote: every line prefixed with `> `, an empty line
/// as `> `, so the quote stays a single block when pi reads it back. A quote
/// inside the selection keeps its own markers and becomes a nested quote.
pub(crate) fn block(markdown: &str) -> String {
    let body = markdown.trim_matches(['\n', '\r']);
    if body.is_empty() {
        return String::new();
    }
    body.lines()
        .map(|line| {
            if line.is_empty() {
                "> ".to_string()
            } else {
                format!("> {line}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What replaces which range of `existing` for `quoted` at `range`: the quote
/// on lines of its own, with the caret on the line below. Blank lines around
/// it are added when the prompt is sent, except between two quotes, which
/// would otherwise merge into one.
pub(crate) fn insertion(
    existing: &str,
    range: Range<usize>,
    quoted: &str,
) -> (Range<usize>, String) {
    let before = existing.get(..range.start).unwrap_or_default();
    let after = existing.get(range.end..).unwrap_or_default();
    let above = before.strip_suffix('\n').unwrap_or(before);
    let above = above.rsplit('\n').next().unwrap_or_default();
    let lead = match (
        before.is_empty() || before.ends_with('\n'),
        is_marked(above),
    ) {
        (true, false) => "",
        (true, true) | (false, false) => "\n",
        (false, true) => "\n\n",
    };
    let breaks = after.bytes().take_while(|byte| *byte == b'\n').count();
    let below = after[breaks..].split('\n').next().unwrap_or_default();
    let tail = if is_marked(below) { "\n\n" } else { "\n" };
    (
        range.start..range.end + breaks,
        format!("{lead}{quoted}{tail}"),
    )
}

/// Stricter than Markdown, so `>100`, `>= 10`, `>> log` stay plain text, and
/// a quote ends when its space goes, as in Copilot.
fn is_marked(line: &str) -> bool {
    let indent = line.len() - line.trim_start_matches(' ').len();
    indent <= 3 && line[indent..].starts_with("> ")
}

/// `text` with a blank line around every blockquote: typed right under the
/// quote, a reply would otherwise be a lazy continuation of it.
pub(crate) fn separate(text: &str) -> String {
    let runs = ranges(text);
    if runs.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + runs.len() * 2);
    let mut copied = 0;
    for run in runs {
        if run.start > copied {
            let above = text[..run.start - 1]
                .rsplit('\n')
                .next()
                .unwrap_or_default();
            if !above.trim().is_empty() {
                out.push_str(&text[copied..run.start]);
                out.push('\n');
                copied = run.start;
            }
        }
        let end = text[run.end..]
            .find('\n')
            .map_or(text.len(), |len| run.end + len + 1);
        let next = text[end..].split('\n').next().unwrap_or_default();
        if end <= copied || next.trim().is_empty() {
            continue;
        }
        out.push_str(&text[copied..end]);
        out.push('\n');
        copied = end;
    }
    out.push_str(&text[copied..]);
    out
}

/// The blockquotes in `text`, as runs of lines marked with `>`.
pub(crate) fn ranges(text: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if !text.contains('>') {
        return found;
    }
    let mut depth = 0;
    for (event, range) in Parser::new(text).into_offset_iter() {
        match event {
            Event::Start(Tag::BlockQuote(_)) => {
                depth += 1;
                if depth == 1 {
                    marked_runs(text, range, &mut found);
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => depth -= 1,
            _ => {}
        }
    }
    found
}

/// Each quoted line split into its markers (`true`, every layer) and the rest.
pub(crate) fn styled_spans(text: &str, quotes: &[Range<usize>]) -> Vec<(Range<usize>, bool)> {
    let mut spans = Vec::new();
    for quote in quotes {
        let mut start = quote.start;
        for line in text[quote.clone()].split('\n') {
            let end = start + line.len();
            let marker = start + marker_len(line).min(line.len());
            if marker > start {
                spans.push((start..marker, true));
            }
            if marker < end {
                spans.push((marker..end, false));
            }
            start = end + 1;
        }
    }
    spans
}

/// Byte ranges of the markers at the start of the quoted lines: deleted and
/// stepped over as one unit in the message field.
pub(crate) fn markers(text: &str) -> Vec<Range<usize>> {
    styled_spans(text, &ranges(text))
        .into_iter()
        .filter_map(|(range, marker)| marker.then_some(range))
        .collect()
}

/// How many bytes of `line` are blockquote markers, every layer with the space
/// after it.
fn marker_len(line: &str) -> usize {
    let mut at = 0;
    loop {
        let indent = line[at..].len() - line[at..].trim_start_matches(' ').len();
        if indent > 3 || !line[at + indent..].starts_with("> ") {
            return at;
        }
        at += indent + 2;
    }
}

fn marked_runs(text: &str, range: Range<usize>, found: &mut Vec<Range<usize>>) {
    let mut start = text[..range.start].rfind('\n').map_or(0, |index| index + 1);
    let mut run: Option<Range<usize>> = None;
    while start < range.end {
        let end = text[start..]
            .find('\n')
            .map_or(text.len(), |len| start + len);
        if is_marked(&text[start..end]) {
            match &mut run {
                Some(run) => run.end = end,
                None => run = Some(start..end),
            }
        } else if let Some(run) = run.take() {
            found.push(run);
        }
        start = end + 1;
    }
    found.extend(run);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inserted(existing: &str, range: Range<usize>, quoted: &str) -> String {
        let (range, text) = insertion(existing, range, quoted);
        format!(
            "{}{text}|{}",
            &existing[..range.start],
            &existing[range.end..]
        )
    }

    fn quoted(text: &str) -> Vec<&str> {
        ranges(text).into_iter().map(|range| &text[range]).collect()
    }

    #[test]
    fn quotes_every_line_and_keeps_paragraphs_in_one_block() {
        assert_eq!(
            block("first line\nsecond line"),
            "> first line\n> second line"
        );
        assert_eq!(block("first\n\nsecond"), "> first\n> \n> second");
        assert_eq!(block("\n**bold** and `code`\n\n"), "> **bold** and `code`");
        assert_eq!(
            block("```rust\nlet x = 1;\n```"),
            "> ```rust\n> let x = 1;\n> ```"
        );
        assert_eq!(block("   "), ">    ");
        assert_eq!(block(" \n\n "), ">  \n> \n>  ");
        assert_eq!(block("\n\n"), "");
    }

    #[test]
    fn a_quote_inside_a_quote_keeps_its_markers() {
        assert_eq!(block("> nested\n> > deeper"), "> > nested\n> > > deeper");
        assert_eq!(block("  > indented\n>"), ">   > indented\n> >");
        assert_eq!(block(">100 stays\n> > x"), "> >100 stays\n> > > x");
    }

    #[test]
    fn puts_the_quote_on_lines_of_its_own() {
        let q = "> a";
        assert_eq!(inserted("", 0..0, q), "> a\n|");
        assert_eq!(inserted("question", 8..8, q), "question\n> a\n|");
        assert_eq!(inserted("question\n", 9..9, q), "question\n> a\n|");
        assert_eq!(inserted("question\n\n", 10..10, q), "question\n\n> a\n|");
        assert_eq!(inserted("before\nafter", 6..6, q), "before\n> a\n|after");
        assert_eq!(inserted("before\nafter", 7..7, q), "before\n> a\n|after");
        assert_eq!(inserted("before\n\nafter", 6..6, q), "before\n> a\n|after");
        assert_eq!(
            inserted("before\n\nafter", 8..8, q),
            "before\n\n> a\n|after"
        );
        assert_eq!(inserted("> b\n", 4..4, q), "> b\n\n> a\n|");
        assert_eq!(inserted("> b", 3..3, q), "> b\n\n> a\n|");
        assert_eq!(inserted("> b", 0..0, q), "> a\n\n|> b");
    }

    #[test]
    fn a_selected_range_is_replaced_by_the_quote() {
        let q = block("old text");
        assert_eq!(
            inserted("keep old text end", 5..13, &q),
            "keep \n> old text\n| end"
        );
    }

    #[test]
    fn a_quote_gets_the_blank_line_that_ends_it_when_sent() {
        assert_eq!(separate("> a\nquestion"), "> a\n\nquestion");
        assert_eq!(separate("> a\n\nquestion"), "> a\n\nquestion");
        assert_eq!(separate("> a\n> b\nquestion"), "> a\n> b\n\nquestion");
        assert_eq!(separate("> a\n"), "> a\n");
        assert_eq!(separate("> a\n\n> b\nquestion"), "> a\n\n> b\n\nquestion");
        assert_eq!(separate("> a\n  \nquestion"), "> a\n  \nquestion");
        assert_eq!(separate("question"), "question");
        assert_eq!(separate("before\n> a\nafter"), "before\n\n> a\n\nafter");
        assert_eq!(separate("before\n\n> a"), "before\n\n> a");
        assert_eq!(separate("> a\nmid\n> b"), "> a\n\nmid\n\n> b");
    }

    #[test]
    fn splits_each_quoted_line_into_markers_and_text() {
        let text = "x\n\n> a\n> \n> > b";
        let spans: Vec<_> = styled_spans(text, &ranges(text))
            .into_iter()
            .map(|(range, marker)| (&text[range], marker))
            .collect();
        assert_eq!(
            spans,
            [
                ("> ", true),
                ("a", false),
                ("> ", true),
                ("> > ", true),
                ("b", false)
            ]
        );
    }

    #[test]
    fn finds_the_marked_lines_of_blockquotes() {
        assert_eq!(quoted("> a\n> \n> b\n\nreply"), ["> a\n> \n> b"]);
        assert_eq!(quoted("intro\n\n> a\n\nmid\n\n> b"), ["> a", "> b"]);
        assert_eq!(quoted("> > nested\n> outer"), ["> > nested\n> outer"]);
        assert_eq!(quoted("  > indented"), ["  > indented"]);
        assert_eq!(quoted("> a\nlazy\n> b"), ["> a", "> b"]);
        assert!(quoted("```\n> code\n```").is_empty());
        assert!(quoted("a > b").is_empty());
    }

    #[test]
    fn markers_cover_each_quoted_line() {
        let text = "a\n> b\n> > c\nplain";
        assert_eq!(markers(text), [2..4, 6..10]);
    }

    #[test]
    fn a_quote_ends_with_its_space() {
        assert!(quoted(">").is_empty());
        assert!(quoted(">a").is_empty());
        assert_eq!(quoted("> "), ["> "]);
        assert_eq!(quoted("> a\n>\nb"), ["> a"]);
    }

    #[test]
    fn leaves_other_uses_of_a_leading_angle_bracket_alone() {
        for text in [">100", ">= 10", ">> log", ">>> print(1)", ">_<", ">_ x"] {
            assert!(quoted(text).is_empty(), "{text}");
            let around = format!("before\n{text}\nafter");
            assert_eq!(separate(&around), around);
        }
        assert_eq!(inserted(">100", 4..4, "> a"), ">100\n> a\n|");
        assert_eq!(quoted("> "), ["> "]);
    }
}
