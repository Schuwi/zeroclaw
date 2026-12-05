//! Fork: convert the Markdown a model writes into Signal's native text styles.
//!
//! Signal has no markup; a message carries plain text plus style ranges
//! (`start:length:STYLE`, counted in UTF-16 code units). Without this,
//! `**bold**` arrives with its asterisks.
//!
//! Supported: fenced and inline code (monospace), `**bold**`, `*italic*`,
//! `_italic_`, `~~strike~~`, and `#` headings (rendered bold). Code is never
//! restyled inside. Emphasis markers must hug their text and `_` must sit on a
//! word edge, so `snake_case_names`, `2 * 3 * 4` and `* list items` survive.

#[derive(Clone, Copy)]
enum Kind {
    Fence,
    Code,
    Bold,
    Strike,
    Star,
    Underscore,
}

impl Kind {
    const ALL: [Kind; 6] = [
        Kind::Fence,
        Kind::Code,
        Kind::Bold,
        Kind::Strike,
        Kind::Star,
        Kind::Underscore,
    ];

    fn delimiter(self) -> &'static str {
        match self {
            Kind::Fence => "```",
            Kind::Code => "`",
            Kind::Bold => "**",
            Kind::Strike => "~~",
            Kind::Star => "*",
            Kind::Underscore => "_",
        }
    }

    fn style(self) -> &'static str {
        match self {
            Kind::Fence | Kind::Code => "MONOSPACE",
            Kind::Bold => "BOLD",
            Kind::Strike => "STRIKETHROUGH",
            Kind::Star | Kind::Underscore => "ITALIC",
        }
    }

    fn is_code(self) -> bool {
        matches!(self, Kind::Fence | Kind::Code)
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Find the first valid `open..close` pair of `kind` in `s`.
/// Returns byte offsets `(open, inner_start, inner_end, after)`.
fn find_span(s: &str, kind: Kind) -> Option<(usize, usize, usize, usize)> {
    let d = kind.delimiter();
    let mut from = 0;
    while let Some(rel) = s[from..].find(d) {
        let open = from + rel;
        let inner_start = open + d.len();
        from = inner_start;
        let prev = s[..open].chars().next_back();
        let first = s[inner_start..].chars().next();
        let Some(first) = first else { return None };

        let opens = match kind {
            Kind::Fence | Kind::Code => true,
            Kind::Bold | Kind::Strike => !first.is_whitespace(),
            Kind::Star => !first.is_whitespace() && first != '*' && !prev.is_some_and(is_word),
            Kind::Underscore => !first.is_whitespace() && !prev.is_some_and(is_word),
        };
        if !opens {
            continue;
        }

        // Look for the closing delimiter.
        let mut search = inner_start;
        while let Some(rel_close) = s[search..].find(d) {
            let close = search + rel_close;
            let after = close + d.len();
            let inner = &s[inner_start..close];
            let last = inner.chars().next_back();
            let next = s[after..].chars().next();
            let single_line = !inner.contains('\n');
            let hugging = last.is_some_and(|c| !c.is_whitespace());
            let ok = match kind {
                Kind::Fence => !inner.is_empty(),
                Kind::Code => !inner.is_empty() && single_line,
                Kind::Bold | Kind::Strike => hugging,
                Kind::Star => hugging && single_line && next != Some('*'),
                Kind::Underscore => hugging && single_line && !next.is_some_and(is_word),
            };
            if ok {
                return Some((open, inner_start, close, after));
            }
            // Single-line kinds cannot close past a line break.
            if !single_line && !matches!(kind, Kind::Fence | Kind::Bold | Kind::Strike) {
                break;
            }
            search = after;
        }
    }
    None
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// Drop a leading language tag (` ```rust `) and the newlines hugging a fence.
fn fence_body(inner: &str) -> &str {
    let body = match inner.split_once('\n') {
        Some((first, rest))
            if !first.trim().is_empty() && !first.trim().contains(char::is_whitespace) =>
        {
            rest
        }
        _ => inner,
    };
    body.trim_matches('\n')
}

fn walk(segment: &str, out: &mut String, styles: &mut Vec<String>) {
    let mut best: Option<(Kind, (usize, usize, usize, usize))> = None;
    for kind in Kind::ALL {
        if let Some(span) = find_span(segment, kind)
            && best.is_none_or(|(_, b)| span.0 < b.0)
        {
            best = Some((kind, span));
        }
    }
    let Some((kind, (open, inner_start, inner_end, after))) = best else {
        out.push_str(segment);
        return;
    };

    out.push_str(&segment[..open]);
    let start = utf16_len(out);
    let inner = &segment[inner_start..inner_end];
    if kind.is_code() {
        out.push_str(if matches!(kind, Kind::Fence) {
            fence_body(inner)
        } else {
            inner
        });
    } else {
        walk(inner, out, styles);
    }
    let length = utf16_len(out) - start;
    if length > 0 {
        styles.push(format!("{start}:{length}:{}", kind.style()));
    }
    walk(&segment[after..], out, styles);
}

/// Turn `# Heading` lines (outside code fences) into bold lines.
fn headings_to_bold(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_fence = false;
    for (i, line) in input.split('\n').enumerate() {
        if i > 0 {
            out.push('\n');
        }
        if line.trim_start().starts_with("```") {
            // A fence opened and closed on one line leaves the state alone.
            if line.matches("```").count() % 2 == 1 {
                in_fence = !in_fence;
            }
            out.push_str(line);
            continue;
        }
        let hashes = line.chars().take_while(|c| *c == '#').count();
        let rest = &line[hashes..];
        if !in_fence && (1..=6).contains(&hashes) && rest.starts_with(' ') {
            let title = rest.trim().trim_end_matches('#').trim().replace("**", "");
            if title.is_empty() {
                out.push_str(line);
            } else {
                out.push_str("**");
                out.push_str(&title);
                out.push_str("**");
            }
        } else {
            out.push_str(line);
        }
    }
    out
}

/// Convert Markdown to `(plain text, Signal textStyle entries)`.
/// With no recognised markup the text comes back unchanged and the list empty.
pub(crate) fn markdown_to_signal(input: &str) -> (String, Vec<String>) {
    let prepared = headings_to_bold(input);
    let mut out = String::with_capacity(prepared.len());
    let mut styles = Vec::new();
    walk(&prepared, &mut out, &mut styles);
    (out, styles)
}

#[cfg(test)]
mod tests {
    use super::markdown_to_signal as md;

    fn s(v: &[&str]) -> Vec<String> {
        v.iter().map(|x| (*x).to_string()).collect()
    }

    #[test]
    fn plain_text_is_untouched() {
        assert_eq!(md("hello world"), ("hello world".to_string(), s(&[])));
    }

    #[test]
    fn bold_italic_strike_code() {
        assert_eq!(md("a **b** c"), ("a b c".to_string(), s(&["2:1:BOLD"])));
        assert_eq!(md("*it* and _it_"), ("it and it".to_string(), s(&["0:2:ITALIC", "7:2:ITALIC"])));
        assert_eq!(md("~~x~~"), ("x".to_string(), s(&["0:1:STRIKETHROUGH"])));
        assert_eq!(md("run `ls -la` now"), ("run ls -la now".to_string(), s(&["4:6:MONOSPACE"])));
    }

    #[test]
    fn nested_styles_point_at_output_offsets() {
        let (text, styles) = md("**bold with `code` inside**");
        assert_eq!(text, "bold with code inside");
        assert_eq!(styles, s(&["10:4:MONOSPACE", "0:21:BOLD"]));
    }

    #[test]
    fn headings_become_bold() {
        assert_eq!(md("# Title\ntext"), ("Title\ntext".to_string(), s(&["0:5:BOLD"])));
        assert_eq!(md("## **Already**"), ("Already".to_string(), s(&["0:7:BOLD"])));
        assert_eq!(md("#hashtag"), ("#hashtag".to_string(), s(&[])));
    }

    #[test]
    fn lookalikes_survive() {
        for t in [
            "snake_case_name and other_name",
            "2 * 3 * 4",
            "* item one\n* item two",
            "- a_b\n- c_d",
            "rm *.txt *.log",
            "a || b || c",
            "5*3*2",
            "unclosed **bold",
            "lone ` backtick",
        ] {
            assert_eq!(md(t), (t.to_string(), s(&[])), "{t}");
        }
    }

    #[test]
    fn code_is_not_restyled_inside() {
        assert_eq!(md("`a_b_c *x*`"), ("a_b_c *x*".to_string(), s(&["0:9:MONOSPACE"])));
        let (text, styles) = md("```sh\necho **hi**\n# not a heading\n```\nafter");
        assert_eq!(text, "echo **hi**\n# not a heading\nafter");
        assert_eq!(styles, s(&["0:27:MONOSPACE"]));
    }

    #[test]
    fn offsets_are_utf16_units() {
        // 😀 is two UTF-16 units; ä is one.
        assert_eq!(md("😀 ä **b**"), ("😀 ä b".to_string(), s(&["5:1:BOLD"])));
    }

    #[test]
    fn bold_list_item() {
        assert_eq!(md("* **Name**: value"), ("* Name: value".to_string(), s(&["2:4:BOLD"])));
    }
}
