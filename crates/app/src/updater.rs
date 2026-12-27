use base64::{Engine, engine::general_purpose::STANDARD};
use fanyi_platform::install::{bundle, replace};
use minisign_verify::{PublicKey, Signature};
use reqwest::{Client, Url};
use semver::Version;
use serde_json::Value;
use std::time::Duration;

const ENDPOINT: &str = "https://github.com/sunven/fanyifanyi/releases/latest/download/latest.json";
const PUBLIC_KEY: &str = include_str!("../../../assets/updater.pub");
const INVALID: &str = "更新清单格式错误";
const INVALID_SIGNATURE: &str = "更新包签名验证失败";

#[derive(Clone)]
pub struct Update {
    pub version: String,
    pub notes: Option<String>,
    url: Url,
    signature: String,
}

fn parse(data: &Value, current: &str) -> Result<Option<Update>, String> {
    let version = data["version"].as_str().ok_or(INVALID)?;
    let version =
        Version::parse(version.strip_prefix('v').unwrap_or(version)).map_err(|_| INVALID)?;
    if !version
        .cmp_precedence(&Version::parse(current).map_err(|_| INVALID)?)
        .is_gt()
    {
        return Ok(None);
    }
    let platform = &data["platforms"]["darwin-aarch64"];
    let url = Url::parse(platform["url"].as_str().ok_or(INVALID)?).map_err(|_| INVALID)?;
    if url.scheme() != "https" {
        return Err(INVALID.into());
    }
    let signature = platform["signature"].as_str().ok_or(INVALID)?.trim();
    if signature.is_empty() {
        return Err(INVALID.into());
    }
    Ok(Some(Update {
        version: version.to_string(),
        notes: data["notes"].as_str().map(str::to_owned),
        url,
        signature: signature.into(),
    }))
}

fn client() -> Result<Client, String> {
    Client::builder()
        .https_only(true)
        .user_agent(concat!("fanyifanyi/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .build()
        .map_err(|error| error.to_string())
}

pub(super) fn enabled() -> bool {
    !cfg!(debug_assertions)
        && std::env::var_os("FANYIFANYI_DATA_DIR").is_none()
        && std::env::current_exe().is_ok_and(|path| bundle(&path).is_ok())
}

pub async fn check() -> Result<Option<Update>, String> {
    if !enabled() {
        return Err("仅正式应用包可检查更新".into());
    }
    let response = client()?
        .get(ENDPOINT)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(|_| "检查更新失败，请检查网络后重试")?;
    let data = response.json().await.map_err(|_| INVALID)?;
    parse(&data, env!("CARGO_PKG_VERSION"))
}

fn percentage(downloaded: usize, total: Option<u64>) -> Option<u8> {
    total
        .filter(|n| *n > 0)
        .map(|n| (downloaded as f64 * 100. / n as f64).round().min(100.) as u8)
}

fn verify(bytes: &[u8], key: &str, signature: &str) -> Result<(), String> {
    let decode = |value: &str| {
        String::from_utf8(
            STANDARD
                .decode(value.trim())
                .map_err(|_| INVALID_SIGNATURE)?,
        )
        .map_err(|_| INVALID_SIGNATURE)
    };
    let key = PublicKey::decode(&decode(key)?).map_err(|_| INVALID_SIGNATURE)?;
    let signature = Signature::decode(&decode(signature)?).map_err(|_| INVALID_SIGNATURE)?;
    key.verify(bytes, &signature, true)
        .map_err(|_| INVALID_SIGNATURE.into())
}

impl Update {
    pub async fn install(&self, mut progress: impl FnMut(Option<u8>)) -> Result<(), String> {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let app = bundle(&executable)?.to_owned();
        let mut response = client()?
            .get(self.url.clone())
            .timeout(Duration::from_secs(600))
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
            .map_err(|_| "下载更新失败，请检查网络后重试")?;
        let total = response.content_length();
        let mut bytes = Vec::new();
        let mut last = percentage(0, total);
        progress(last);
        while let Some(chunk) = response.chunk().await.map_err(|_| "下载中断，请重试")? {
            if bytes.len() + chunk.len() > 512 * 1024 * 1024 {
                return Err("更新包过大".into());
            }
            bytes.extend_from_slice(&chunk);
            let percent = percentage(bytes.len(), total);
            if percent != last {
                progress(percent);
                last = percent;
            }
        }
        if last != Some(100) {
            progress(Some(100));
        }
        let update = self.clone();
        tokio::task::spawn_blocking(move || {
            verify(&bytes, PUBLIC_KEY, &update.signature)?;
            replace(&app, &update.version, &bytes).map_err(|error| format!("无法安装更新：{error}"))
        })
        .await
        .map_err(|error| error.to_string())?
    }
}

pub(super) fn offer(version: &str, ignored: Option<&str>, manual: bool) -> bool {
    manual || ignored != Some(version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn manifest(version: &str) -> Value {
        json!({"version": version, "platforms": {"darwin-aarch64": {
            "url": "https://github.com/sunven/fanyifanyi/releases/download/v0.10.0/fanyifanyi.app.tar.gz",
            "signature": "fixture"
        }}})
    }

    #[test]
    fn matches_existing_update_channel_and_public_key() {
        assert_eq!(
            ENDPOINT,
            "https://github.com/sunven/fanyifanyi/releases/latest/download/latest.json"
        );
        // macOS clients through 0.1.47 trust this Ed25519 public key.
        let key = String::from_utf8(STANDARD.decode(PUBLIC_KEY.trim()).unwrap()).unwrap();
        assert_eq!(
            key.lines().nth(1),
            Some("RWSQRZvfKO/q9m0ceU+ZUVEF0ekfmaL/Ta1cocedoRJZP7rUe3kRwWtI")
        );
    }

    #[test]
    fn release_notes_are_optional_and_preserved_for_the_install_prompt() {
        let mut data = manifest("0.10.0");
        assert!(parse(&data, "0.9.0").unwrap().unwrap().notes.is_none());
        data["notes"] = json!("第一行\n第二行");
        assert_eq!(
            parse(&data, "0.9.0").unwrap().unwrap().notes.as_deref(),
            Some("第一行\n第二行")
        );
    }

    #[test]
    fn only_newer_versions_are_offered() {
        let current = "0.9.0";
        for version in ["0.8.15", current, "0.9.0+build.7", "0.9.0-alpha"] {
            assert!(parse(&manifest(version), current).unwrap().is_none());
        }
        let update = parse(&manifest("v0.10.0"), current).unwrap().unwrap();
        assert_eq!(update.version, "0.10.0");
        assert!(parse(&manifest("newest"), current).is_err());
    }

    #[test]
    fn requires_a_signed_arm64_download_over_https() {
        let mut data = manifest("1.0.0");
        let current = "0.9.0";
        data["platforms"]["darwin-aarch64"]["signature"] = json!("");
        assert!(parse(&data, current).is_err());
        data["platforms"]["darwin-aarch64"]["signature"] = json!("fixture");
        data["platforms"]["darwin-aarch64"]["url"] = json!("http://example.test/");
        assert!(parse(&data, current).is_err());
        data["platforms"] = json!({"darwin-x86_64": {}});
        assert!(parse(&data, current).is_err());
    }

    #[test]
    #[ignore = "requires BUNDLE_DIR with the signed macOS release"]
    fn signed_release() {
        use std::{fs, path::PathBuf};

        let dir = PathBuf::from(std::env::var_os("BUNDLE_DIR").expect("BUNDLE_DIR"));
        let data: Value =
            serde_json::from_slice(&fs::read(dir.join("latest.json")).unwrap()).unwrap();
        let update = parse(&data, "0.1.47")
            .unwrap()
            .expect("must upgrade the last Tauri version");
        assert_eq!(update.version, env!("CARGO_PKG_VERSION"));
        assert_eq!(
            update.url.as_str(),
            format!(
                "https://github.com/sunven/fanyifanyi/releases/download/v{}/fanyifanyi.app.tar.gz",
                update.version
            )
        );
        let mut bytes = fs::read(dir.join("fanyifanyi.app.tar.gz")).unwrap();
        verify(&bytes, PUBLIC_KEY, &update.signature).unwrap();
        let app = std::env::temp_dir().join(format!(
            "fanyi-install-{}-{}.app",
            std::process::id(),
            fanyi_core::now_millis().unwrap()
        ));
        fs::create_dir(&app).unwrap();
        let installed = replace(&app, &update.version, &bytes);
        fs::remove_dir_all(app).unwrap();
        installed.unwrap();
        bytes[0] ^= 1;
        assert!(verify(&bytes, PUBLIC_KEY, &update.signature).is_err());
    }

    #[test]
    fn progress_waits_for_a_known_total() {
        assert_eq!(percentage(1, None), None);
        assert_eq!(percentage(1, Some(0)), None);
        assert_eq!(percentage(2, Some(3)), Some(67));
        assert_eq!(percentage(5, Some(3)), Some(100));
    }

    #[test]
    fn verifies_tauri_base64_wrapped_minisign_before_unpacking() {
        // Public verification vector from minisign-verify 0.2.5.
        let key = STANDARD.encode(
            "untrusted comment: fixture\nRWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3",
        );
        let signature = STANDARD.encode(
            "untrusted comment: signature from minisign secret key
RUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=
trusted comment: timestamp:1633700835\tfile:test\tprehashed
wLMDjy9FLAuxZ3q4NlEvkgtyhrr0gtTu6KC4KBJdITbbOeAi1zBIYo0v4iTgt8jJpIidRJnp94ABQkJAgAooBQ==",
        );
        verify(b"test", &key, &signature).unwrap();
        assert!(verify(b"changed", &key, &signature).is_err());
        assert!(verify(b"test", &key, "invalid").is_err());
        assert!(verify(b"test", PUBLIC_KEY, &signature).is_err());
    }
    #[test]
    fn ignoring_a_release_only_suppresses_automatic_prompts_for_that_release() {
        assert!(!offer("1.2.3", Some("1.2.3"), false));
        assert!(offer("1.2.3", Some("1.2.3"), true));
        assert!(offer("1.2.4", Some("1.2.3"), false));
        assert!(offer("1.2.3", None, false));
    }
}
