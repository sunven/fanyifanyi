use fanyi_core::{DictionaryEntry, DictionaryPhrase};
use gpui::{prelude::*, *};
use gpui_component::{
    ActiveTheme, StyledExt, h_flex,
    text::{TextView, TextViewStyle},
    v_flex,
};

// Service text is data, including angle brackets and Markdown punctuation.
// Escape it before passing it to the existing selectable native text renderer.
fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn literal_html(text: &str) -> String {
    // gpui-component 0.5.1 parses HTML twice. Its minifier preserves direct <pre>
    // text but writes it decoded; escape for both passes. Each pass also strips
    // one leading newline after <pre>, so pad twice to retain the source's own.
    // The reader treats <pre> as an ordinary paragraph, with our font and wrapping.
    format!("<pre>\n\n{}</pre>", escaped(&escaped(text)))
}

fn reading_text(
    id: impl Into<ElementId>,
    text: &str,
    window: &mut Window,
    cx: &mut App,
) -> TextView {
    TextView::html(id, literal_html(text), window, cx)
        .style(TextViewStyle::default().paragraph_gap(rems(0.)))
        .selectable(true)
        .w_full()
        .min_w_0()
        .text_size(px(15.))
        .line_height(px(24.))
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

fn sense_row(
    part_of_speech: Option<&str>,
    meaning: Option<&str>,
    id: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let mut row = v_flex().min_w_0().gap_2();
    if let Some(pos) = part_of_speech {
        row = row.child(div().flex().child(class_label(pos, cx)));
    }
    if let Some(meaning) = meaning {
        row = row.child(reading_text(id, meaning, window, cx));
    }
    row
}

fn phrase_row(
    phrase: &DictionaryPhrase,
    id: SharedString,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let heading = reading_text((id.clone(), 0), &phrase.word, window, cx).font_medium();
    let meaning = reading_text((id, 1), &phrase.meaning, window, cx)
        .text_size(px(14.))
        .text_color(cx.theme().secondary_foreground);
    v_flex().min_w_0().gap_1().child(heading).child(meaning)
}

fn section(title: &str, rows: Vec<Div>, cx: &App) -> Option<Div> {
    if rows.is_empty() {
        return None;
    }
    let heading = h_flex()
        .gap_3()
        .text_size(px(12.))
        .font_medium()
        .text_color(cx.theme().muted_foreground)
        .child(title.to_owned())
        .child(div().flex_1().h_px().bg(cx.theme().border));
    Some(v_flex().min_w_0().gap_4().child(heading).children(rows))
}

/// Reading uses semantic fields; copying remains bound to the result's plain text.
pub fn render(entry: &DictionaryEntry, window: &mut Window, cx: &mut App) -> AnyElement {
    let headword = reading_text("dictionary-headword", &entry.word, window, cx)
        .font_family("Georgia")
        .text_size(px(32.))
        .line_height(px(40.));
    let mut header = v_flex().min_w_0().gap_2().child(headword);
    if let Some(phone) = &entry.pronunciation {
        let pronunciation = reading_text(
            "dictionary-pronunciation",
            &format!("/{phone}/"),
            window,
            cx,
        )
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
    let forms = entry
        .forms
        .iter()
        .enumerate()
        .map(|(index, form)| {
            let label = div()
                .text_size(px(12.))
                .line_height(px(24.))
                .text_color(cx.theme().muted_foreground)
                .child(form.name.clone());
            h_flex().items_start().min_w_0().gap_3().child(label).child(
                div().flex_1().min_w_0().child(reading_text(
                    SharedString::from(format!("dictionary-form-{index}")),
                    &form.value,
                    window,
                    cx,
                )),
            )
        })
        .collect();
    let senses = entry
        .senses
        .iter()
        .enumerate()
        .map(|(index, sense)| {
            sense_row(
                sense.part_of_speech.as_deref(),
                Some(&sense.meaning),
                format!("dictionary-sense-{index}").into(),
                window,
                cx,
            )
        })
        .collect();
    let phrases = entry
        .phrases
        .iter()
        .enumerate()
        .map(|(index, phrase)| {
            phrase_row(
                phrase,
                format!("dictionary-phrase-{index}").into(),
                window,
                cx,
            )
        })
        .collect();
    let mut synonyms = Vec::new();
    for (index, group) in entry.synonyms.iter().enumerate() {
        if group.part_of_speech.is_some() || group.meaning.is_some() {
            synonyms.push(sense_row(
                group.part_of_speech.as_deref(),
                group.meaning.as_deref(),
                format!("dictionary-synonym-heading-{index}").into(),
                window,
                cx,
            ));
        }
        synonyms.push(div().min_w_0().child(reading_text(
            SharedString::from(format!("dictionary-synonyms-{index}")),
            &group.words.join(", "),
            window,
            cx,
        )));
    }
    let mut related_words = Vec::new();
    for (group_index, group) in entry.related_words.iter().enumerate() {
        if let Some(pos) = &group.part_of_speech {
            related_words.push(div().flex().child(class_label(pos, cx)));
        }
        for (word_index, word) in group.words.iter().enumerate() {
            related_words.push(phrase_row(
                word,
                format!("dictionary-related-{group_index}-{word_index}").into(),
                window,
                cx,
            ));
        }
    }
    let page = v_flex().w_full().min_w_0().gap_6().child(header).children(
        [
            section("词形", forms, cx),
            section("释义", senses, cx),
            section("短语", phrases, cx),
            section("同义词", synonyms, cx),
            section("同根词", related_words, cx),
        ]
        .into_iter()
        .flatten(),
    );
    div()
        .id(SharedString::from(format!(
            "dictionary-reading-{}",
            entry.word
        )))
        .size_full()
        .min_w_0()
        .overflow_y_scroll()
        .child(page)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{escaped, literal_html};

    #[test]
    fn service_text_is_literal_and_cannot_insert_html_or_images() {
        assert_eq!(escaped("<img src="), "&lt;img src=");
        assert_eq!(
            escaped("A & B > C\n**literal**"),
            "A &amp; B &gt; C\n**literal**"
        );
        assert_eq!(
            escaped("first\n\n短语\nNote.  literal"),
            "first\n\n短语\nNote.  literal"
        );
    }

    #[test]
    fn literal_reading_preserves_whitespace_without_break_tags_or_markup() {
        assert_eq!(
            literal_html("\n  first\n\n短语\nNote.  literal <img> & **text**  "),
            "<pre>\n\n\n  first\n\n短语\nNote.  literal &amp;lt;img&amp;gt; &amp;amp; **text**  </pre>"
        );
    }
}
