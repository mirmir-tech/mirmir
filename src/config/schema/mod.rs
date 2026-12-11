use std::path::PathBuf;

use libmir::KvCacheDType;
use serde::{Deserialize, Serialize};

pub use self::server::{DEFAULT_REMOTE_BIND, RemoteCertificate, ServerSettings};
use super::model_runtime::ModelRuntimeConfig;
use crate::error::{Error, Result};

mod server;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppConfig {
    pub schema_version: u32,
    pub default_model: Option<String>,
    pub runtime: RuntimeSettings,
    pub server: ServerSettings,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RuntimeSettings {
    pub kv_block_size: Option<usize>,
    pub kv_blocks: Option<u32>,
    pub kv_cache_dtype: Option<KvCacheDType>,
    pub max_batch_requests: Option<usize>,
    pub max_batch_tokens: Option<usize>,
    pub prefill_batch_wait_us: Option<u64>,
    pub decode_batch_wait_us: Option<u64>,
    pub decode_priority_burst: Option<usize>,
    pub cached_prefill_policy: Option<libmir::CachedPrefillPolicy>,
    pub prefill_decode_policy: Option<libmir::PrefillDecodePolicy>,
    pub prefill_refill_policy: Option<libmir::PrefillRefillPolicy>,
    /// CUDA-only speculative window (1..=8) for multi-token prediction models.
    pub speculative_draft_tokens: Option<libmir::DraftTokens>,
    #[cfg(target_os = "macos")]
    pub metal_decode_reservation: Option<libmir::MetalDecodeReservation>,
    pub memory_reserve_percent: Option<u8>,
    pub memory_reserve_bytes: Option<u64>,
    pub vision_max_pixels: Option<usize>,
    pub vision_attention_budget_bytes: Option<u64>,
    pub vision_memory_percent: Option<u8>,
    /// Opt-in 8-bit output projection for checkpoints that ship a 16-bit one.
    pub output_head: Option<libmir::OutputHeadPrecision>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelConfig {
    pub schema_version: u32,
    pub id: String,
    pub path: PathBuf,
    #[serde(default)]
    pub hub: Option<HubModelConfig>,
    #[serde(default)]
    pub generation: GenerationConfig,
    #[serde(default, skip_serializing_if = "ModelRuntimeConfig::is_unset")]
    pub runtime: ModelRuntimeConfig,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HubModelConfig {
    pub repo_id: String,
    pub revision: String,
    pub commit: String,
    /// Snapshot-relative paths owned by this download (set for GGUF variants).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    /// Optional `mmproj` vision projector path beside a direct `.gguf` text
    /// file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<PathBuf>,
}

impl HubModelConfig {
    #[must_use]
    pub const fn new(repo_id: String, revision: String, commit: String) -> Self {
        Self {
            repo_id,
            revision,
            commit,
            files: Vec::new(),
            vision: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct GenerationConfig {
    pub max_tokens: Option<usize>,
    pub temperature: Option<f32>,
    pub top_p: Option<f32>,
    pub top_k: Option<usize>,
    pub repetition_penalty: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct SecretsConfig {
    pub schema_version: u32,
    pub hugging_face: HuggingFaceSecrets,
    pub server: ServerSecrets,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct ServerSecrets {
    pub api_key: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct HuggingFaceSecrets {
    pub token: Option<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            default_model: None,
            runtime: RuntimeSettings::default(),
            server: ServerSettings::default(),
        }
    }
}

impl Default for SecretsConfig {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            hugging_face: HuggingFaceSecrets::default(),
            server: ServerSecrets::default(),
        }
    }
}

impl AppConfig {
    pub fn validate(&self) -> Result<()> {
        validate_schema(self.schema_version)?;
        if matches!(self.runtime.kv_block_size, Some(0)) {
            return Err(Error::Config("runtime.kv_block_size must be positive".to_owned()));
        }
        if matches!(self.runtime.kv_blocks, Some(0)) {
            return Err(Error::Config("runtime.kv_blocks must be positive".to_owned()));
        }
        if self.runtime.memory_reserve_percent.is_some_and(|percent| percent > 100) {
            return Err(Error::Config(
                "runtime.memory_reserve_percent must be between 0 and 100".to_owned(),
            ));
        }
        if matches!(self.runtime.vision_max_pixels, Some(0)) {
            return Err(Error::Config("runtime.vision_max_pixels must be positive".to_owned()));
        }
        if matches!(self.runtime.vision_attention_budget_bytes, Some(0)) {
            return Err(Error::Config(
                "runtime.vision_attention_budget_bytes must be positive".to_owned(),
            ));
        }
        if self
            .runtime
            .vision_memory_percent
            .is_some_and(|percent| !(1..=100).contains(&percent))
        {
            return Err(Error::Config(
                "runtime.vision_memory_percent must be between 1 and 100".to_owned(),
            ));
        }
        self.runtime.validate_prefill_policies()?;
        self.server.validate()?;
        Ok(())
    }
}

impl ModelConfig {
    pub fn validate(&self, expected_id: &str) -> Result<()> {
        validate_schema(self.schema_version)?;
        if self.id != expected_id {
            return Err(Error::Config(format!(
                "model id `{}` does not match file id `{expected_id}`",
                self.id
            )));
        }
        if self.path.as_os_str().is_empty() {
            return Err(Error::Config(format!("model `{expected_id}` has an empty path")));
        }
        Ok(())
    }
}

pub(super) fn validate_schema(version: u32) -> Result<()> {
    if version == SCHEMA_VERSION {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "unsupported schema_version {version}; expected {SCHEMA_VERSION}"
        )))
    }
}
