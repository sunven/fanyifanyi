use serde_json::Value;
use unicode_segmentation::UnicodeSegmentation;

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

fn pair(left: &Value, right: &Value) -> Option<String> {
    Some(format!("{}  {}", text(left)?, text(right)?))
}

fn section(output: &mut String, name: &str, values: impl Iterator<Item = String>) {
    let mut values = values.peekable();
    if values.peek().is_some() {
        output.push_str(
            "

",
        );
        output.push_str(name);
        for row in values {
            output.push('\n');
            output.push_str(&row);
        }
    }
}

pub(super) fn entry(query: &str, response: &Value) -> String {
    let word = &response["ec"]["word"];
    if !word.is_object() {
        return "没有收录这个词。".into();
    }
    let mut output = match text(&word["usphone"]) {
        Some(phone) => format!("{query}  /{phone}/"),
        None => query.into(),
    };
    section(
        &mut output,
        "词形",
        rows(&word["wfs"]).filter_map(|row| pair(&row["wf"]["name"], &row["wf"]["value"])),
    );
    section(
        &mut output,
        "释义",
        rows(&word["trs"]).filter_map(|row| {
            let meaning = text(&row["tran"])?;
            Some(match text(&row["pos"]) {
                Some(pos) => format!("{pos}  {meaning}"),
                None => meaning.into(),
            })
        }),
    );
    section(
        &mut output,
        "短语",
        rows(&response["phrs"]["phrs"])
            .filter_map(|row| pair(&row["headword"], &row["translation"])),
    );
    section(
        &mut output,
        "同义词",
        rows(&response["syno"]["synos"]).filter_map(|row| {
            let words = rows(&row["ws"])
                .filter_map(text)
                .collect::<Vec<_>>()
                .join(", ");
            if words.is_empty() {
                return None;
            }
            let heading = [text(&row["pos"]), text(&row["tran"])]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join("  ");
            Some(if heading.is_empty() {
                words
            } else {
                format!(
                    "{heading}
{words}"
                )
            })
        }),
    );
    section(
        &mut output,
        "同根词",
        rows(&response["rel_word"]["rels"]).filter_map(|row| {
            let group = &row["rel"];
            let words = rows(&group["words"])
                .filter_map(|row| pair(&row["word"], &row["tran"]))
                .collect::<Vec<_>>()
                .join(
                    "
",
                );
            if words.is_empty() {
                return None;
            }
            Some(match text(&group["pos"]) {
                Some(pos) => format!(
                    "{pos}
{words}"
                ),
                None => words,
            })
        }),
    );
    output
}
