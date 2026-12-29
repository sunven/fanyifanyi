use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, StyledExt, h_flex,
    text::{TextView, TextViewStyle},
    v_flex,
};

struct Entry<'a> {
    word: &'a str,
    pronunciation: Option<&'a str>,
    sections: Vec<Section<'a>>,
}

struct Section<'a> {
    title: &'a str,
    lines: Vec<&'a str>,
}

impl<'a> Entry<'a> {
    fn parse(query: &'a str, text: &'a str) -> Option<Self> {
        if query.is_empty() {
            return None;
        }
        let mut blocks = text.split("\n\n");
        let header = blocks.next()?;
        let pronunciation = if header == query {
            None
        } else {
            let phone = header.strip_prefix(query)?.strip_prefix("  ")?;
            if !phone.starts_with('/') || !phone.ends_with('/') {
                return None;
            }
            Some(phone)
        };
        let mut sections: Vec<Section<'a>> = Vec::new();
        for block in blocks.filter(|block| !block.is_empty()) {
            if let Some((title @ ("词形" | "释义" | "短语" | "同义词" | "同根词"), body)) =
                block.split_once('\n')
            {
                sections.push(Section {
                    title,
                    lines: body.lines().collect(),
                });
            } else {
                // A service definition may itself contain blank paragraphs.
                // Keep those continuations instead of treating them as headings.
                sections.last_mut()?.lines.extend(block.lines());
            }
        }
        Some(Self {
            word: query,
            pronunciation,
            sections,
        })
    }
}

// Service text is data, including angle brackets and Markdown punctuation.
// Escape it before passing it to the existing selectable native text renderer.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('\n', "<br>")
}

fn reading_text(
    id: impl Into<ElementId>,
    text: &str,
    window: &mut Window,
    cx: &mut App,
) -> TextView {
    TextView::html(id, format!("<p>{}</p>", escaped(text)), window, cx)
        .style(TextViewStyle::default().paragraph_gap(rems(0.)))
        .selectable(true)
        .w_full()
        .min_w_0()
        .text_size(px(15.))
        .line_height(px(24.))
}

fn word_class(text: &str) -> bool {
    text.ends_with('.')
        && text.len() <= 12
        && text.chars().all(|c| c.is_ascii_alphabetic() || c == '.')
}

fn class_label(text: &str, cx: &App) -> Div {
    div()
        .flex_shrink_0()
        .px_2()
        .h_6()
        .rounded(px(4.))
        .bg(cx.theme().primary.opacity(0.08))
        .text_color(cx.theme().primary)
        .text_size(px(12.))
        .line_height(px(24.))
        .font_medium()
        .child(text.to_owned())
}

fn section_row(
    section: &str,
    line: &str,
    id: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    if let Some((left, right)) = line.split_once("  ") {
        if word_class(left) {
            return v_flex()
                .min_w_0()
                .gap_2()
                .child(div().flex().child(class_label(left, cx)))
                .child(reading_text(id, right, window, cx));
        }
        if matches!(section, "短语" | "同根词") {
            let heading = reading_text((id.clone(), 0), left, window, cx).font_medium();
            let meaning = reading_text((id, 1), right, window, cx)
                .text_size(px(14.))
                .text_color(cx.theme().secondary_foreground);
            return v_flex().min_w_0().gap_1().child(heading).child(meaning);
        }
        if section == "词形" {
            let label = div()
                .text_size(px(12.))
                .line_height(px(24.))
                .text_color(cx.theme().muted_foreground)
                .child(left.to_owned());
            return h_flex().items_start().min_w_0().gap_3().child(label).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(reading_text(id, right, window, cx)),
            );
        }
    }
    if word_class(line) {
        return div().flex().child(class_label(line, cx));
    }
    div().min_w_0().child(reading_text(id, line, window, cx))
}

/// Style only recognized dictionary output; keep other responses on the existing
/// plain-text surface. The original result remains the source for the Copy action.
pub fn render(query: &str, text: &str, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    let entry = Entry::parse(query, text)?;
    let headword = reading_text("dictionary-headword", entry.word, window, cx)
        .font_family("Georgia")
        .text_size(px(32.))
        .line_height(px(40.));
    let mut header = v_flex().min_w_0().gap_2().child(headword);
    if let Some(phone) = entry.pronunciation {
        let pronunciation = reading_text("dictionary-pronunciation", phone, window, cx)
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(cx.theme().secondary_foreground);
        header = header.child(
            h_flex()
                .gap_2()
                .child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("美"),
                )
                .child(div().flex_1().min_w_0().child(pronunciation)),
        );
    }
    let mut page = v_flex().w_full().min_w_0().gap_6().child(header);
    for (section_index, section) in entry.sections.iter().enumerate() {
        let heading = h_flex()
            .gap_3()
            .text_size(px(12.))
            .font_medium()
            .text_color(cx.theme().muted_foreground)
            .child(section.title.to_owned())
            .child(div().flex_1().h_px().bg(cx.theme().border));
        let mut body = v_flex().min_w_0().gap_4().child(heading);
        for (line_index, line) in section.lines.iter().enumerate() {
            let id = format!("dictionary-{section_index}-{line_index}").into();
            body = body.child(section_row(section.title, line, id, window, cx));
        }
        page = page.child(body);
    }
    Some(
        div()
            .id(SharedString::from(format!("dictionary-reading-{query}")))
            .size_full()
            .min_w_0()
            .overflow_y_scroll()
            .child(page)
            .into_any_element(),
    )
}

#[cfg(test)]
mod tests {
    use super::{Entry, escaped};

    #[test]
    fn service_text_is_literal_and_cannot_insert_html_or_images() {
        assert_eq!(escaped("<img src="), "&lt;img src=");
        assert_eq!(
            escaped("A & B > C\n**literal**"),
            "A &amp; B &gt; C<br>**literal**"
        );
    }

    #[test]
    fn definitions_with_blank_paragraphs_do_not_drop_content() {
        let entry = Entry::parse(
            "word",
            "word\n\n释义\nfirst line\n\nsecond paragraph\nlast line",
        )
        .unwrap();
        assert_eq!(
            entry.sections[0].lines,
            ["first line", "second paragraph", "last line"]
        );
    }

    #[test]
    fn preserves_every_dictionary_section_and_its_order() {
        let text = "good  /ɡʊd/\n\n词形\n比较级  better\n最高级  best\n\n释义\nadj.  好的；优良的\n\n短语\ngood at  善于\n\n同义词\nadj.  好的；优良的\nfine, great\n\n同根词\nadj.\ngoodly  漂亮的";
        let entry = Entry::parse("good", text).unwrap();
        assert_eq!(entry.word, "good");
        assert_eq!(entry.pronunciation, Some("/ɡʊd/"));
        assert_eq!(
            entry.sections.iter().map(|s| s.title).collect::<Vec<_>>(),
            ["词形", "释义", "短语", "同义词", "同根词"]
        );
        let displayed = entry
            .sections
            .iter()
            .flat_map(|s| s.lines.iter())
            .copied()
            .collect::<Vec<_>>();
        assert_eq!(
            displayed,
            [
                "比较级  better",
                "最高级  best",
                "adj.  好的；优良的",
                "good at  善于",
                "adj.  好的；优良的",
                "fine, great",
                "adj.",
                "goodly  漂亮的"
            ]
        );
    }

    #[test]
    fn keeps_multiword_queries_and_unformatted_meanings_intact() {
        let entry = Entry::parse(
            "in front of",
            "in front of\n\n释义\nwords with spaces 与中文",
        )
        .unwrap();
        assert_eq!(entry.word, "in front of");
        assert_eq!(entry.pronunciation, None);
        assert_eq!(entry.sections[0].lines, ["words with spaces 与中文"]);
    }

    #[test]
    fn absent_optional_content_does_not_invent_sections_or_pronunciation() {
        let entry = Entry::parse("word", "word").unwrap();
        assert!(entry.pronunciation.is_none());
        assert!(entry.sections.is_empty());
    }

    #[test]
    fn unrelated_or_uncollected_results_use_the_original_text_fallback() {
        assert!(Entry::parse("word", "没有收录这个词。").is_none());
        assert!(Entry::parse("word", "other  /ʌðər/\n\n释义\n别的").is_none());
        assert!(Entry::parse("", "").is_none());
    }
}
