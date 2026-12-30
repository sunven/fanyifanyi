use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DictionaryEntry {
    pub word: String,
    pub pronunciation: Option<String>,
    pub forms: Vec<DictionaryForm>,
    pub senses: Vec<DictionarySense>,
    pub phrases: Vec<DictionaryPhrase>,
    pub synonyms: Vec<DictionarySynonyms>,
    pub related_words: Vec<DictionaryRelatedWords>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryForm {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionarySense {
    pub part_of_speech: Option<String>,
    pub meaning: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryPhrase {
    pub word: String,
    pub meaning: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionarySynonyms {
    pub part_of_speech: Option<String>,
    pub meaning: Option<String>,
    pub words: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryRelatedWords {
    pub part_of_speech: Option<String>,
    pub words: Vec<DictionaryPhrase>,
}

/// A lookup's semantic entry and compatible copy text, kept together.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DictionaryResult {
    entry: Option<DictionaryEntry>,
    plain_text: String,
}

impl DictionaryResult {
    pub fn from_entry(entry: DictionaryEntry) -> Self {
        let plain_text = entry.plain_text();
        Self {
            entry: Some(entry),
            plain_text,
        }
    }

    pub fn entry(&self) -> Option<&DictionaryEntry> {
        self.entry.as_ref()
    }

    pub fn plain_text(&self) -> &str {
        &self.plain_text
    }
}

pub(super) fn request(client: &reqwest::Client, query: &str) -> reqwest::RequestBuilder {
    // Preserve the existing Youdao V4 request protocol.
    const KEY: &str = "Mk6hqtUp33DGGtoS63tTJbMUYjRrG1Lu";
    let word = format!("{query}webdict");
    let t = (word.graphemes(true).count() % 10).to_string();
    let salt = format!("{:x}", md5::compute(word.as_bytes()));
    let sign = format!(
        "{:x}",
        md5::compute(format!("web{query}{t}{KEY}{salt}").as_bytes())
    );
    client
        .post("https://dict.youdao.com/jsonapi_s?doctype=json&jsonversion=4")
        .form(&[
            ("q", query),
            ("le", "en"),
            ("client", "web"),
            ("t", &t),
            ("sign", &sign),
            ("keyfrom", "webdict"),
        ])
}

fn text(value: &Value) -> Option<&str> {
    value.as_str().filter(|s| !s.trim().is_empty())
}

fn rows(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn phrase(word: &Value, meaning: &Value) -> Option<DictionaryPhrase> {
    Some(DictionaryPhrase {
        word: text(word)?.into(),
        meaning: text(meaning)?.into(),
    })
}

fn section(output: &mut String, name: &str, values: impl Iterator<Item = String>) {
    let mut values = values.peekable();
    if values.peek().is_some() {
        output.push_str("\n\n");
        output.push_str(name);
        for row in values {
            output.push('\n');
            output.push_str(&row);
        }
    }
}

pub(super) fn entry(query: &str, response: &Value) -> DictionaryResult {
    let word = &response["ec"]["word"];
    if !word.is_object() {
        return DictionaryResult {
            entry: None,
            plain_text: "没有收录这个词。".into(),
        };
    }
    DictionaryResult::from_entry(DictionaryEntry {
        word: query.trim().into(),
        pronunciation: text(&word["usphone"]).map(str::to_owned),
        forms: rows(&word["wfs"])
            .filter_map(|row| {
                Some(DictionaryForm {
                    name: text(&row["wf"]["name"])?.into(),
                    value: text(&row["wf"]["value"])?.into(),
                })
            })
            .collect(),
        senses: rows(&word["trs"])
            .filter_map(|row| {
                Some(DictionarySense {
                    part_of_speech: text(&row["pos"]).map(str::to_owned),
                    meaning: text(&row["tran"])?.into(),
                })
            })
            .collect(),
        phrases: rows(&response["phrs"]["phrs"])
            .filter_map(|row| phrase(&row["headword"], &row["translation"]))
            .collect(),
        synonyms: rows(&response["syno"]["synos"])
            .filter_map(|row| {
                let words: Vec<_> = rows(&row["ws"])
                    .filter_map(text)
                    .map(str::to_owned)
                    .collect();
                (!words.is_empty()).then(|| DictionarySynonyms {
                    part_of_speech: text(&row["pos"]).map(str::to_owned),
                    meaning: text(&row["tran"]).map(str::to_owned),
                    words,
                })
            })
            .collect(),
        related_words: rows(&response["rel_word"]["rels"])
            .filter_map(|row| {
                let group = &row["rel"];
                let words: Vec<_> = rows(&group["words"])
                    .filter_map(|row| phrase(&row["word"], &row["tran"]))
                    .collect();
                (!words.is_empty()).then(|| DictionaryRelatedWords {
                    part_of_speech: text(&group["pos"]).map(str::to_owned),
                    words,
                })
            })
            .collect(),
    })
}

impl DictionaryEntry {
    fn plain_text(&self) -> String {
        let mut output = match &self.pronunciation {
            Some(phone) => format!("{}  /{phone}/", self.word),
            None => self.word.clone(),
        };
        section(
            &mut output,
            "词形",
            self.forms
                .iter()
                .map(|form| format!("{}  {}", form.name, form.value)),
        );
        section(
            &mut output,
            "释义",
            self.senses.iter().map(|sense| match &sense.part_of_speech {
                Some(pos) => format!("{pos}  {}", sense.meaning),
                None => sense.meaning.clone(),
            }),
        );
        section(
            &mut output,
            "短语",
            self.phrases
                .iter()
                .map(|phrase| format!("{}  {}", phrase.word, phrase.meaning)),
        );
        section(
            &mut output,
            "同义词",
            self.synonyms.iter().map(|group| {
                let heading = [group.part_of_speech.as_deref(), group.meaning.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join("  ");
                let words = group.words.join(", ");
                if heading.is_empty() {
                    words
                } else {
                    format!("{heading}\n{words}")
                }
            }),
        );
        section(
            &mut output,
            "同根词",
            self.related_words.iter().map(|group| {
                let words = group
                    .words
                    .iter()
                    .map(|word| format!("{}  {}", word.word, word.meaning))
                    .collect::<Vec<_>>()
                    .join("\n");
                match &group.part_of_speech {
                    Some(pos) => format!("{pos}\n{words}"),
                    None => words,
                }
            }),
        );
        output
    }
}
