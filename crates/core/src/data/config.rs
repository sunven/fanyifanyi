use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::ErrorKind,
    path::Path,
    sync::Mutex,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};

use super::{HistoryProvider, now_millis, write_json};

const CONFIG: &str = "ai-config-v1.json";
const SECRETS: &str = "secrets.json";
const PENDING_CONFIG: &str = ".ai-config-v1.pending";
const PENDING_SECRETS: &str = ".secrets.pending";
static MODEL_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub models: Vec<Model>,
    pub active_model_id: String,
    pub translation_provider: HistoryProvider,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    #[serde(rename = "baseURL")]
    pub base_url: String,
    pub model: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            models: vec![Model {
                id: "default-1".into(),
                name: "DeepSeek V3".into(),
                base_url: "https://ark.cn-beijing.volces.com/api/v3".into(),
                model: "deepseek-v3".into(),
            }],
            active_model_id: "default-1".into(),
            translation_provider: HistoryProvider::Google,
        }
    }
}

impl Config {
    pub fn active_model(&self) -> Option<&Model> {
        self.models
            .iter()
            .find(|model| model.id == self.active_model_id)
    }

    pub fn set_provider(&mut self, dir: &Path, provider: HistoryProvider) -> Result<(), String> {
        let mut next = self.clone();
        next.translation_provider = provider;
        self.persist(dir, next, &[])
    }

    pub fn set_active_model(&mut self, dir: &Path, id: &str) -> Result<(), String> {
        let mut next = self.clone();
        next.active_model_id = id.into();
        self.persist(dir, next, &[])
    }

    /// A draft with an empty ID creates a model, otherwise the ID must already exist.
    pub fn save_model(
        &mut self,
        dir: &Path,
        mut model: Model,
        key: &str,
    ) -> Result<String, String> {
        if [&model.name, &model.base_url, &model.model]
            .iter()
            .any(|field| field.trim().is_empty())
        {
            return Err("请填写所有必填字段".into());
        }
        let mut next = self.clone();
        let id = if model.id.is_empty() {
            let mut number = now_millis()?;
            model.id = format!("model-{number}");
            while self.models.iter().any(|item| item.id == model.id) {
                number += 1;
                model.id = format!("model-{number}");
            }
            let id = model.id.clone();
            next.models.push(model);
            id
        } else {
            let current = next
                .models
                .iter_mut()
                .find(|m| m.id == model.id)
                .ok_or("模型不存在")?;
            *current = model;
            current.id.clone()
        };
        self.persist(dir, next, &[(&id, key.trim())])?;
        Ok(id)
    }

    pub fn delete_model(&mut self, dir: &Path, id: &str) -> Result<(), String> {
        if self.models.len() <= 1 {
            return Err("至少需要保留一个模型配置".into());
        }
        let mut next = self.clone();
        let index = next
            .models
            .iter()
            .position(|model| model.id == id)
            .ok_or("模型不存在")?;
        next.models.remove(index);
        if next.active_model_id == id {
            next.active_model_id = next.models[0].id.clone();
        }
        self.persist(dir, next, &[(id, "")])
    }

    pub fn reset(&mut self, dir: &Path) -> Result<(), String> {
        let changes: Vec<_> = self
            .models
            .iter()
            .map(|model| (model.id.as_str(), ""))
            .collect();
        let next = Self::default();
        self.write_changes(dir, &next, &changes)?;
        *self = next;
        Ok(())
    }

    fn persist(&mut self, dir: &Path, next: Self, changes: &[(&str, &str)]) -> Result<(), String> {
        self.write_changes(dir, &next, changes)?;
        *self = next;
        Ok(())
    }

    fn write_changes(
        &self,
        dir: &Path,
        next: &Self,
        changes: &[(&str, &str)],
    ) -> Result<(), String> {
        let _guard = MODEL_LOCK.lock().unwrap();
        if load_config(dir)? != *self {
            return Err("模型配置已变更，请重新打开设置".into());
        }
        if changes.is_empty() {
            return save_config(dir, next);
        }
        let mut secrets: BTreeMap<String, String> =
            read_json(&dir.join(SECRETS))?.unwrap_or_default();
        let mut changed = false;
        for (id, key) in changes {
            changed |= update_key(&mut secrets, id, key);
        }
        if !changed {
            return save_config(dir, next);
        }
        let pending = dir.join(PENDING_SECRETS);
        write_json(&pending, &secrets)?;
        if let Err(error) = write_json(&dir.join(PENDING_CONFIG), next) {
            let _ = fs::remove_file(pending);
            return Err(error);
        }
        finish_save(dir)
    }
}

// The pending metadata marks a complete pair. Both renames are safe to resume at startup.
fn finish_save(dir: &Path) -> Result<(), String> {
    let error = |error| format!("保存模型设置失败：{error}");
    let config = dir.join(PENDING_CONFIG);
    if config.try_exists().map_err(error)? {
        let secrets = dir.join(PENDING_SECRETS);
        if secrets.try_exists().map_err(error)? {
            fs::rename(secrets, dir.join(SECRETS)).map_err(error)?;
        }
        fs::rename(config, dir.join(CONFIG)).map_err(error)?;
    }
    Ok(())
}

pub fn load_config(dir: &Path) -> Result<Config, String> {
    finish_save(dir)?;
    Ok(read_json(&dir.join(CONFIG))?.unwrap_or_default())
}

pub fn save_config(dir: &Path, config: &Config) -> Result<(), String> {
    if config.active_model().is_none() {
        return Err("当前模型不存在".into());
    }
    write_json(&dir.join(CONFIG), config)
}

pub fn has_config(dir: &Path) -> Result<bool, String> {
    finish_save(dir)?;
    let path = dir.join(CONFIG);
    path.try_exists()
        .map_err(|error| format!("检查 {} 失败：{error}", path.display()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyConfig {
    version: Option<u32>,
    models: Vec<LegacyModel>,
    active_model_id: Option<String>,
    translation_provider: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyModel {
    #[serde(flatten)]
    model: Model,
    api_key: Option<String>,
}

pub fn import_legacy_config(
    dir: &Path,
    metadata: Option<&str>,
    inline: Option<&str>,
) -> Result<bool, String> {
    if has_config(dir)? {
        return Ok(false);
    }
    let Some(raw) = metadata.or(inline) else {
        return Ok(false);
    };
    let legacy: LegacyConfig =
        serde_json::from_str(raw).map_err(|_| "旧版模型配置无法解析".to_string())?;
    if metadata.is_some() && legacy.version != Some(1) {
        return Err("旧版模型配置版本不受支持".into());
    }
    let mut ids = BTreeSet::new();
    if legacy.models.is_empty()
        || legacy.models.iter().any(|entry| {
            let model = &entry.model;
            [&model.id, &model.name, &model.base_url, &model.model]
                .into_iter()
                .any(|field| field.is_empty())
                || !ids.insert(&model.id)
        })
    {
        return Err("旧版模型配置无效".into());
    }
    let active_model_id = legacy
        .active_model_id
        .filter(|id| ids.contains(id))
        .unwrap_or_else(|| legacy.models[0].model.id.clone());
    let translation_provider = match legacy.translation_provider.as_deref() {
        Some("ai") => HistoryProvider::Ai,
        Some("microsoft") => HistoryProvider::Microsoft,
        _ => HistoryProvider::Google,
    };
    let (models, keys): (Vec<_>, Vec<_>) = legacy
        .models
        .into_iter()
        .map(|entry| (entry.model, entry.api_key))
        .unzip();
    let config = Config {
        models,
        active_model_id,
        translation_provider,
    };

    // Write keys first. The config file records completion, and retrying only fills missing keys.
    if metadata.is_none()
        && keys
            .iter()
            .any(|key| key.as_ref().is_some_and(|key| !key.is_empty()))
    {
        let path = dir.join(SECRETS);
        let mut secrets: BTreeMap<String, String> = read_json(&path)?.unwrap_or_default();
        let old_len = secrets.len();
        for (model, key) in config.models.iter().zip(keys) {
            if let Some(key) = key.filter(|key| !key.is_empty()) {
                secrets.entry(secret_name(&model.id)).or_insert(key);
            }
        }
        if secrets.len() != old_len {
            write_json(&path, &secrets)?;
        }
    }
    save_config(dir, &config)?;
    Ok(true)
}

fn secret_name(id: &str) -> String {
    format!("ai-config:model:{id}:apiKey")
}

pub fn api_key(dir: &Path, id: &str) -> Result<String, String> {
    let secrets: BTreeMap<String, String> = read_json(&dir.join(SECRETS))?.unwrap_or_default();
    Ok(secrets.get(&secret_name(id)).cloned().unwrap_or_default())
}

/// A queued request must never use a key saved later for a different endpoint.
pub fn model_api_key(dir: &Path, model: &Model) -> Result<String, String> {
    let _guard = MODEL_LOCK.lock().unwrap();
    if !load_config(dir)?.models.contains(model) {
        return Err("模型配置已变更，请重新翻译".into());
    }
    api_key(dir, &model.id)
}

pub fn set_api_key(dir: &Path, id: &str, key: &str) -> Result<(), String> {
    let path = dir.join(SECRETS);
    let mut secrets: BTreeMap<String, String> = read_json(&path)?.unwrap_or_default();
    if update_key(&mut secrets, id, key) {
        write_json(&path, &secrets)?;
    }
    Ok(())
}

fn update_key(secrets: &mut BTreeMap<String, String>, id: &str, key: &str) -> bool {
    if key.is_empty() {
        secrets.remove(&secret_name(id)).is_some()
    } else {
        secrets.insert(secret_name(id), key.into()).as_deref() != Some(key)
    }
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(|error| format!("解析 {} 失败：{error}", path.display())),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("读取 {} 失败：{error}", path.display())),
    }
}
