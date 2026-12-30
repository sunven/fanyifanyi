mod dictionary;
pub use dictionary::{
    DictionaryEntry, DictionaryForm, DictionaryPhrase, DictionaryRelatedWords, DictionaryResult,
    DictionarySense, DictionarySynonyms,
};
#[cfg(test)]
mod tests;
mod web;

fn target_language(text: &str, screenshot: bool) -> &'static str {
    if !screenshot && text.chars().any(|ch| matches!(ch as u32, 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x2a6df | 0x2a700..=0x2ceaf)) {
        "en"
    } else {
        "zh-CN"
    }
}

fn response_detail(body: &str) -> String {
    let json = serde_json::from_str::<serde_json::Value>(body).ok();
    let message = json
        .as_ref()
        .and_then(|value| {
            value
                .pointer("/error/message")
                .or_else(|| value.get("message"))
        })
        .and_then(serde_json::Value::as_str)
        .unwrap_or(body)
        .trim();
    if message.starts_with('<') {
        return String::new();
    }
    message.chars().take(300).collect()
}

use std::{
    net::{IpAddr, SocketAddr},
    path::Path,
    time::Duration,
};

use reqwest::{Url, redirect::Policy};

use crate::{HistoryKind, HistoryProvider, Model, model_api_key};

fn ai_endpoint(base: &str, model: &str, key: &str) -> Result<Url, String> {
    let mut url = Url::parse(base.trim()).map_err(|_| "API Base URL 无效")?;
    match (url.scheme(), url.host_str()) {
        ("https", Some(_)) | ("http", Some("localhost")) => {}
        ("http", Some(host))
            if host
                .trim_matches(['[', ']'])
                .parse::<IpAddr>()
                .is_ok_and(|ip| ip.is_loopback()) => {}
        ("http", _) => return Err("远程 AI 模型的 API Base URL 必须使用 HTTPS".into()),
        _ => return Err("API Base URL 必须使用 HTTP 或 HTTPS".into()),
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("API Base URL 不应包含用户名或密码".into());
    }
    let path = url.path().trim_end_matches('/');
    let suffix = "/chat/completions";
    let base_path = if path.to_ascii_lowercase().ends_with(suffix) {
        path[..path.len() - suffix.len()].trim_end_matches('/')
    } else {
        path
    };
    url.set_path(&format!("{base_path}{suffix}"));
    url.set_fragment(None);
    if key.trim().is_empty() {
        return Err("请先填写 API Key".into());
    }
    if model.trim().is_empty() {
        return Err("请填写模型标识".into());
    }
    Ok(url)
}

fn completion_content(body: &str) -> Result<String, String> {
    let response: serde_json::Value =
        serde_json::from_str(body).map_err(|error| format!("解析 AI 模型响应失败：{error}"))?;
    let choice = &response["choices"][0];
    if choice["finish_reason"].as_str() == Some("length") {
        return Err("AI 模型响应因达到长度上限被截断，请缩短原文后重试".into());
    }
    choice["message"]["content"]
        .as_str()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| "AI 模型响应缺少文本".into())
}

fn same_origin_redirects() -> Policy {
    Policy::custom(|attempt| {
        // A 307 or 308 can resend the translation text even if auth is stripped.
        if attempt
            .previous()
            .last()
            .is_some_and(|url| url.origin() != attempt.url().origin())
        {
            return attempt.stop();
        }
        Policy::default().redirect(attempt)
    })
}

pub struct Translator {
    web: web::WebTranslator,
    http: reqwest::Client,
    loopback_http: reqwest::Client,
}

impl Translator {
    pub fn new() -> Result<Self, reqwest::Error> {
        Ok(Self {
            web: web::WebTranslator::new()?,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .https_only(true)
                .redirect(same_origin_redirects())
                .build()?,
            loopback_http: reqwest::Client::builder()
                .timeout(Duration::from_secs(60))
                .no_proxy()
                .resolve_to_addrs(
                    "localhost",
                    &[
                        SocketAddr::from(([127, 0, 0, 1], 0)),
                        SocketAddr::from(([0, 0, 0, 0, 0, 0, 0, 1], 0)),
                    ],
                )
                .redirect(same_origin_redirects())
                .build()?,
        })
    }

    fn ai_request(&self, url: Url) -> reqwest::RequestBuilder {
        if url.scheme() == "http" {
            self.loopback_http.post(url)
        } else {
            self.http.post(url)
        }
    }

    pub async fn test_model(&self, base_url: &str, model: &str, key: &str) -> Result<(), String> {
        let response = self
            .ai_request(ai_endpoint(base_url, model, key)?)
            .timeout(Duration::from_secs(15))
            .bearer_auth(key.trim())
            .json(&serde_json::json!({
                "model": model.trim(),
                "messages": [{"role": "user", "content": "Reply with OK."}]
            }))
            .send()
            .await
            .map_err(|error| {
                if error.is_timeout() {
                    "测试超时，请检查网络连接或 API Base URL"
                } else if error.is_connect() {
                    "连接失败，请检查地址、网络或代理设置"
                } else {
                    "发送测试请求失败，请检查 API Base URL 和 API Key"
                }
            })?;
        let status = response.status();
        if status.is_success() {
            let body = response
                .text()
                .await
                .map_err(|_| "读取测试响应失败，请检查网络连接或 API Base URL")?;
            return completion_content(&body).map(|_| ());
        }
        let message = match status.as_u16() {
            400 => "请求被拒绝，请检查模型标识和 API Base URL",
            401 | 403 => "认证失败，请检查 API Key 和模型权限",
            404 => "接口不存在，请检查 API Base URL",
            429 => "请求被限流或额度不足",
            500..=599 => "服务暂时不可用，请稍后重试",
            _ => "模型测试失败",
        };
        Err(format!("{message}（HTTP {}）", status.as_u16()))
    }

    pub async fn translate(
        &self,
        dir: &Path,
        provider: HistoryProvider,
        model: Option<&Model>,
        source: &str,
        kind: HistoryKind,
    ) -> Result<String, String> {
        if source.trim().is_empty() {
            return Ok(String::new());
        }
        let target = target_language(source, kind == HistoryKind::Screenshot);
        match provider {
            HistoryProvider::Google => self.web.google(source, target).await,
            HistoryProvider::Microsoft => self.web.bing(source, target).await,
            HistoryProvider::Ai => {
                let model = model.ok_or("请先配置 AI 模型")?;
                let key = model_api_key(dir, model)?;
                let url = ai_endpoint(&model.base_url, &model.model, &key)?;
                let prompt = match kind {
                    HistoryKind::Desk => {
                        "请判断原文语言并进行中英互译。中文译为英文，英文译为中文。请准确、自然地表达原意，只输出译文。"
                    }
                    HistoryKind::Screenshot => {
                        "请把截图 OCR 识别的文本翻译成简体中文，只输出译文。"
                    }
                };
                let response = self.ai_request(url)
                    .bearer_auth(key.trim())
                    .json(&serde_json::json!({"model": model.model.trim(), "messages": [{"role": "user", "content": format!("{prompt}

<text>
{source}
</text>")}]}))
                    .send().await.map_err(|error| format!("发送翻译请求失败：{}", error.without_url()))?;
                let status = response.status();
                let body = response
                    .text()
                    .await
                    .map_err(|error| format!("读取翻译响应失败：{}", error.without_url()))?;
                if !status.is_success() {
                    return Err(format!("翻译服务返回 {status}。{}", response_detail(&body)));
                }
                completion_content(&body)
            }
        }
    }

    pub async fn dictionary(&self, query: &str) -> Result<DictionaryResult, String> {
        let query = query.trim();
        let response = dictionary::request(&self.http, query)
            .timeout(Duration::from_secs(30))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|error| format!("词典服务请求失败：{}", error.without_url()))?;
        let json = response
            .json()
            .await
            .map_err(|error| format!("解析词典结果失败：{error}"))?;
        Ok(dictionary::entry(query, &json))
    }
}
