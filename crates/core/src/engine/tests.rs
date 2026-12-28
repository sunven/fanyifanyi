use super::*;

#[test]
fn ai_errors_omit_gateway_pages_and_bound_provider_messages() {
    assert_eq!(response_detail(" \n<!DOCTYPE HTML>\n<html>503</html>"), "");
    assert_eq!(response_detail("<html>Bad Gateway</html>"), "");
    assert_eq!(response_detail("  quota exceeded  "), "quota exceeded");
    let body = serde_json::json!({"error":{"message":"超".repeat(400)}});
    assert_eq!(response_detail(&body.to_string()), "超".repeat(300));
    assert_eq!(response_detail(r#"{"message":"模型不可用"}"#), "模型不可用");
}

#[test]
fn desk_detects_chinese_and_screenshots_always_translate_to_chinese() {
    assert_eq!(target_language("Hello", false), "zh-CN");
    assert_eq!(target_language("Hello 中文", false), "en");
    assert_eq!(target_language("𠀀", false), "en");
    assert_eq!(target_language("Hello 中文", true), "zh-CN");
}

async fn check_live_translation(provider: HistoryProvider) {
    let text = Translator::new()
        .unwrap()
        .translate(
            Path::new("unused"),
            provider,
            None,
            "Hello world.\nGood morning.",
            HistoryKind::Desk,
        )
        .await
        .unwrap();
    assert_eq!(text.lines().count(), 2, "{text}");
    for line in text.lines() {
        assert!(
            line.chars()
                .any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)),
            "{text}"
        );
    }
}

#[tokio::test]
#[ignore = "sends fixed sample text to Google Translate"]
async fn live_google_translation() {
    check_live_translation(HistoryProvider::Google).await;
}

#[tokio::test]
#[ignore = "sends fixed sample text to Microsoft Translator"]
async fn live_microsoft_translation() {
    check_live_translation(HistoryProvider::Microsoft).await;
}

#[tokio::test]
#[ignore = "looks up a fixed word in Youdao Dictionary"]
async fn live_youdao_dictionary() {
    let entry = Translator::new()
        .unwrap()
        .dictionary("apple")
        .await
        .unwrap();
    assert!(entry.contains("释义") && entry.contains("苹果"), "{entry}");
}

#[test]
fn dictionary_request_matches_youdao_v4_protocol() {
    // Fixed vectors from the Easydict V4 protocol, hashed independently with Python hashlib.
    for (query, t, sign) in [
        ("good", "1", "96eea02156f165866c59ad446fcfa7ed"),
        ("look up", "4", "2b6bb24d534cb0ceb1f008acd03b54e0"),
        ("cafe\u{301}", "1", "0f89f4b0b6a001e664fe63ddc718c762"),
        ("👩‍👩‍👧‍👦", "8", "41aa9fce5207b1d930b6fa4aa4e5791c"),
        ("  a&b+c= 中文?  ", "1", "42ff49c28e93fe451d07cfe3b76af23f"),
    ] {
        let request = dictionary::request(&reqwest::Client::new(), query)
            .build()
            .unwrap();
        assert_eq!(request.method(), "POST");
        assert_eq!(
            request.url().as_str(),
            "https://dict.youdao.com/jsonapi_s?doctype=json&jsonversion=4"
        );
        assert_eq!(
            request.headers()["content-type"],
            "application/x-www-form-urlencoded"
        );

        let body = std::str::from_utf8(request.body().unwrap().as_bytes().unwrap()).unwrap();
        let parameters = reqwest::Url::parse(&format!("http://localhost/?{body}"))
            .unwrap()
            .query_pairs()
            .into_owned()
            .collect::<std::collections::BTreeMap<_, _>>();
        let expected = [
            ("q", query),
            ("le", "en"),
            ("client", "web"),
            ("keyfrom", "webdict"),
            ("t", t),
            ("sign", sign),
        ]
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .into_iter()
        .collect();
        assert_eq!(parameters, expected, "query: {query:?}");
    }
}

#[test]
fn dictionary_shows_all_sections_of_a_youdao_v4_entry() {
    // Trimmed from Easydict's good_v4.json at cfda6e2f43741a3210a290e422846f1d83742d38.
    let response = serde_json::from_str(include_str!("youdao-v4-good.json")).unwrap();
    let entry = dictionary::entry("good", &response);
    for row in [
        "good  /ɡʊd/",
        "复数  goods",
        "比较级  better",
        "最高级  best",
        "n.  善，正义",
        "good at  善于",
        "good and  完全，非常",
        "好的；优良的",
        "fine, Ok, great, religious, bright",
        "benefit, plus, mercy",
        "goody  感伤的",
        "goodly  漂亮的",
        "goodish  相当好的",
    ] {
        assert!(entry.contains(row), "missing {row} in {entry}");
    }
}

#[test]
fn malformed_rows_do_not_hide_valid_dictionary_content() {
    let response = serde_json::json!({
        "ec":{"word":{"usphone":42,"trs":[{"tran":"words with spaces"},{"tran":42},null]}},
        "phrs":{"phrs":[{"headword": "missing translation"}]},
        "syno":{"synos":[{"ws":[null,"",42]}]},
        "rel_word":{"rels":[{"rel":{"words":[{"word":"invalid"}]}}]}
    });
    assert_eq!(
        dictionary::entry("test", &response),
        "test\n\n释义\nwords with spaces"
    );
    assert_eq!(
        dictionary::entry("word", &serde_json::json!({"ec":{"word":{}}})),
        "word"
    );
    assert_eq!(
        dictionary::entry("word", &serde_json::json!({"ec":{"word":[]}})),
        "没有收录这个词。"
    );
}

#[tokio::test]
async fn model_test_rejects_an_invalid_success_response() {
    let translator = Translator::new().unwrap();
    for body in [
        "",
        "<html>Login</html>",
        r#"{"choices":[{"message":{"content":" "}}]}"#,
    ] {
        let (url, server) = serve_ai_response("200 OK", "", body).await;
        assert!(
            translator
                .test_model(&url, "draft", "draft-key")
                .await
                .is_err()
        );
        server.await.unwrap();
    }
}

#[tokio::test]
async fn model_test_uses_unsaved_draft_and_never_translation_text() {
    let translator = Translator::new().unwrap();
    let (url, server) = serve_ai_response(
        "200 OK",
        "",
        r#"{"choices":[{"message":{"content":"OK"}}]}"#,
    )
    .await;
    let url = url.replace("127.0.0.1", "localhost");
    assert!(translator.test_model(&url, "draft", "  ").await.is_err());
    translator
        .test_model(&url, "draft", " draft-key ")
        .await
        .unwrap();
    let request = server.await.unwrap();
    assert!(request.starts_with("POST /v1/chat/completions "));
    assert!(request.contains("authorization: Bearer draft-key"));
    let (_, body) = request.split_once("\r\n\r\n").unwrap();
    let json: serde_json::Value = serde_json::from_str(body).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"model": "draft", "messages": [{"role": "user", "content": "Reply with OK."}]})
    );
}

#[tokio::test]
async fn ai_translation_rejects_truncation_and_accepts_a_missing_finish_reason() {
    let translator = Translator::new().unwrap();
    let mut config = crate::Config::default();
    let timestamp = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "fanyi-ai-translation-{}-{timestamp}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).unwrap();
    let mut results = Vec::new();
    for body in [
        r#"{"choices":[{"finish_reason":"length","message":{"content":"不完整"}}]}"#,
        r#"{"choices":[{"message":{"content":"你好。"}}]}"#,
        r#"{"choices":[{"finish_reason":"stop","message":{"content":"你好。"}}]}"#,
    ] {
        let (url, server) = serve_ai_response("200 OK", "", body).await;
        let model = Model {
            base_url: url,
            ..config.models[0].clone()
        };
        config.save_model(&dir, model.clone(), "test-key").unwrap();
        results.push(
            translator
                .translate(
                    &dir,
                    HistoryProvider::Ai,
                    Some(&model),
                    "Hello.",
                    HistoryKind::Desk,
                )
                .await,
        );
        server.await.unwrap();
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(results[0].as_ref().unwrap_err().contains("截断"));
    assert_eq!(results[1].as_deref(), Ok("你好。"));
    assert_eq!(results[2].as_deref(), Ok("你好。"));
}

async fn serve_ai_response(
    status: &str,
    headers: &str,
    body: &str,
) -> (String, tokio::task::JoinHandle<String>) {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/v1/", listener.local_addr().unwrap());
    let response = format!(
        "HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let server = tokio::spawn(async move {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (mut client, _) = listener.accept().await.unwrap();
            let mut data = Vec::new();
            let mut buf = [0; 1024];
            loop {
                let len = client.read(&mut buf).await.unwrap();
                assert_ne!(len, 0);
                data.extend_from_slice(&buf[..len]);
                if let Some((headers, body)) = std::str::from_utf8(&data)
                    .ok()
                    .and_then(|request| request.split_once("\r\n\r\n"))
                {
                    let size = headers
                        .lines()
                        .find_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            name.eq_ignore_ascii_case("content-length")
                                .then(|| value.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= size {
                        break;
                    }
                }
            }
            client.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8(data).unwrap()
        })
        .await
        .expect("mock server did not receive and answer the request within five seconds")
    });
    (url, server)
}

#[test]
fn ai_endpoint_accepts_legacy_full_urls_and_validates_required_fields() {
    for suffix in ["", "/", "/chat/completions", "/Chat/Completions/"] {
        assert_eq!(
            ai_endpoint(&format!(" https://example.test/v1{suffix} "), "mock", "key")
                .unwrap()
                .as_str(),
            "https://example.test/v1/chat/completions"
        );
    }
    assert!(ai_endpoint("file:///local", "mock", "key").is_err());
    assert!(ai_endpoint("http://localhost", " ", "key").is_err());
    assert!(ai_endpoint("http://localhost", "mock", " ").is_err());
}

#[test]
fn plaintext_ai_endpoints_are_only_allowed_for_loopback() {
    for host in ["localhost", "127.0.0.1", "127.0.0.10", "[::1]"] {
        assert!(ai_endpoint(&format!("http://{host}:8443/v1"), "mock", "key").is_ok());
    }
    for host in ["localhost.example.test", "192.168.1.1", "[2001:db8::1]"] {
        assert!(ai_endpoint(&format!("http://{host}/v1"), "mock", "key").is_err());
    }
    assert!(ai_endpoint("http://localhost@example.test/v1", "mock", "key").is_err());
}

#[tokio::test]
async fn loopback_ai_redirect_cannot_forward_the_request_to_another_origin() {
    let translator = Translator::new().unwrap();
    let (target_url, target) = serve_ai_response(
        "200 OK",
        "",
        r#"{"choices":[{"message":{"content":"OK"}}]}"#,
    )
    .await;
    let (url, source) = serve_ai_response(
        "307 Temporary Redirect",
        &format!("Location: {target_url}\r\n"),
        "",
    )
    .await;
    let result = translator.test_model(&url, "draft", "test-key").await;
    source.await.unwrap();
    assert!(result.is_err());
    assert!(!target.is_finished());
    target.abort();
}
