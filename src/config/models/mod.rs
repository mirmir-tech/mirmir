use std::{
    fs,
    path::{Path, PathBuf},
};

use super::{GenerationConfig, HubModelConfig, ModelConfig, Store, file::write_toml};
use crate::error::{Error, Result};

#[derive(Debug, Clone)]
pub struct ResolvedModel {
    pub key: String,
    pub path: PathBuf,
    pub vision: Option<PathBuf>,
    pub generation: GenerationConfig,
    pub runtime: super::model_runtime::ModelRuntimeConfig,
}

/// Owned local model source ready to pass as [`libmir::ModelSource`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedSource {
    Directory(PathBuf),
    Gguf { text: PathBuf, vision: Option<PathBuf> },
}

impl ResolvedSource {
    #[must_use]
    pub fn as_model_source(&self) -> libmir::ModelSource<'_> {
        match self {
            Self::Directory(path) => libmir::ModelSource::Directory(path),
            Self::Gguf { text, vision } => {
                libmir::ModelSource::Gguf { text, vision: vision.as_deref() }
            },
        }
    }
}

impl ResolvedModel {
    pub(crate) fn source(&self) -> Result<ResolvedSource> {
        resolve_source(&self.path, self.vision.as_deref())
    }
}

/// Resolves a local path (directory or direct `.gguf` file) into a typed
/// [`ResolvedSource`] without writing any files to disk.
pub fn resolve_source(path: &Path, vision: Option<&Path>) -> Result<ResolvedSource> {
    if path.is_file() && libmir::WeightContainer::of(path) == Some(libmir::WeightContainer::Gguf) {
        return Ok(ResolvedSource::Gguf {
            text: path.to_path_buf(),
            vision: vision.map(Path::to_path_buf),
        });
    }
    if !path.is_dir() || path.join("config.json").exists() && !holds_gguf_weights_only(path)? {
        return Ok(ResolvedSource::Directory(path.to_path_buf()));
    }
    let (mut text, mut discovered_vision, mut unreadable) = (None, None, None);
    for file in libmir::gguf::files_in(path).map_err(libmir::Error::from)? {
        match libmir::gguf::GgufHeader::read(&file) {
            Ok(header) if header.is_projector() => {
                discovered_vision.get_or_insert(file);
            },
            Ok(_) => {
                text.get_or_insert(file);
            },
            Err(error) => {
                tracing::warn!(file = %file.display(), %error, "skipping an unreadable GGUF file");
                unreadable.get_or_insert(error);
            },
        }
    }
    match (text, unreadable) {
        (Some(text), _) => Ok(ResolvedSource::Gguf {
            text,
            vision: vision.map(Path::to_path_buf).or(discovered_vision),
        }),
        (None, Some(error)) => Err(libmir::Error::from(error).into()),
        (None, None) => Ok(ResolvedSource::Directory(path.to_path_buf())),
    }
}

/// Whether `directory` holds GGUF weights and no `SafeTensors` ones. Such a
/// directory with a `config.json` is an import an earlier version wrote,
/// whose files it derived from the GGUF headers then: the model loads from
/// its GGUF files, derived again, as any GGUF does, never from those files.
fn holds_gguf_weights_only(directory: &Path) -> Result<bool> {
    let mut gguf = false;
    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        match libmir::WeightContainer::of(&path) {
            Some(libmir::WeightContainer::Gguf) => gguf = true,
            Some(libmir::WeightContainer::SafeTensors) => return Ok(false),
            None => {},
        }
    }
    Ok(gguf)
}

impl Store {
    /// Records a downloaded Hub model: `reference` (`owner/name[:VARIANT]`)
    /// at `commit` of `revision`, loading from `path`.
    pub fn save_hub_model(
        &self,
        reference: &str,
        revision: &str,
        commit: &str,
        path: PathBuf,
    ) -> Result<ModelConfig> {
        self.save_hub_entry(reference, revision, commit, path, Vec::new(), None)
    }

    /// Records a downloaded GGUF variant pointing directly at its snapshot
    /// `.gguf` text shard, with its owned snapshot-relative `files` and
    /// optional `vision` projector path.
    pub fn save_hub_variant(
        &self,
        reference: &str,
        revision: &str,
        commit: &str,
        path: PathBuf,
        files: Vec<String>,
        vision: Option<PathBuf>,
    ) -> Result<ModelConfig> {
        self.save_hub_entry(reference, revision, commit, path, files, vision)
    }

    fn save_hub_entry(
        &self,
        reference: &str,
        revision: &str,
        commit: &str,
        path: PathBuf,
        files: Vec<String>,
        vision: Option<PathBuf>,
    ) -> Result<ModelConfig> {
        let key = model_key(reference)?;
        self.paths.ensure_config_dirs()?;
        let _writes = super::store::config_writes();
        // A new snapshot of the repository keeps the saved defaults and context.
        let (generation, runtime) = self.load_model_config(&key).map_or_else(
            |_| (GenerationConfig::default(), super::model_runtime::ModelRuntimeConfig::default()),
            |model| (model.generation, model.runtime),
        );
        let model = ModelConfig {
            schema_version: super::schema::SCHEMA_VERSION,
            id: key.clone(),
            path,
            hub: Some(HubModelConfig {
                repo_id: reference.to_owned(),
                revision: revision.to_owned(),
                commit: commit.to_owned(),
                files,
                vision,
            }),
            generation,
            runtime,
        };
        write_toml(&self.model_config_path(&key)?, &model, false)?;
        Ok(model)
    }

    pub fn remove_hub_model_config(&self, repo_id: &str) -> Result<bool> {
        let key = model_key(repo_id)?;
        let model = match self.load_model_config(&key) {
            Err(Error::ModelNotFound(_)) => return Ok(false),
            // A variant's own key holds no other model: unreadable, it goes.
            Err(error) if key.contains('@') => {
                tracing::warn!(model = %repo_id, %error, "removing a configuration that cannot be read");
                fs::remove_file(self.model_config_path(&key)?)?;
                return Ok(true);
            },
            model => model?,
        };
        if model.hub.as_ref().is_none_or(|hub| hub.repo_id != repo_id) {
            return Err(Error::Config(format!("model `{key}` is not managed from `{repo_id}`")));
        }
        fs::remove_file(self.model_config_path(&key)?)?;
        Ok(true)
    }

    pub(super) fn load_model_config(&self, key: &str) -> Result<ModelConfig> {
        let path = self.model_config_path(key)?;
        if !saved(&path) {
            return Err(Error::ModelNotFound(key.to_owned()));
        }
        read_model_config(&path, key)
    }

    /// Where the configuration `key` is saved; `key` is one file name.
    pub(super) fn model_config_path(&self, key: &str) -> Result<PathBuf> {
        Ok(self.paths.models_dir.join(format!("{}.toml", config_id(key)?)))
    }
}

/// Whether a configuration is saved at `path` under that very name: on a
/// case-insensitive file system, a key's file answers to its other
/// spellings too, which are other keys.
fn saved(path: &Path) -> bool {
    let (Some(directory), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| entry.file_name() == name)
}

fn read_model_config(path: &Path, key: &str) -> Result<ModelConfig> {
    let model: ModelConfig = toml::from_str(&fs::read_to_string(path)?)?;
    model.validate(key)?;
    Ok(model)
}

/// `id` when it can name a configuration file: a key's characters, ASCII
/// letters, digits, `-`, `_`, `.` and `@`, never `.` or `..`.
fn config_id(id: &str) -> Result<&str> {
    let valid = !id.is_empty()
        && id != "."
        && id != ".."
        && id
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "-_.@".contains(character));
    if valid {
        Ok(id)
    } else {
        Err(Error::Config(format!("invalid model configuration id `{id}`")))
    }
}

/// The file-system key of a Hub reference, `owner/name[:VARIANT]`.
pub fn model_key(reference: &str) -> Result<String> {
    Ok(reference.parse::<super::HubReference>()?.key())
}

/// The key a configuration `selector` names: a Hub reference's, with or
/// without an owner, else the selector itself, a configuration id. A path
/// is selected only as one that exists, never as an id.
pub(super) fn selector_key(selector: &str) -> Result<String> {
    model_key(selector).or_else(|_| Ok(config_id(selector)?.to_owned()))
}

mod installed;
mod listing;
mod select;
#[cfg(test)]
mod tests;
