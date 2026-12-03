use super::{choice, existing_file, new_file, required};
use crate::{config_command::read_key, invalid, operational::config_error};
use reliquary_memory::{
    CredentialId, EmbeddingModelEndpoint, EmbeddingNormalization, GeneralModelEndpoint,
    GeneralRoute, ModelProvider, ModelRoute, ModelSlot, ProductError, ReliquaryConfig,
};
use std::{
    io::{self, BufRead},
    path::Path,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Purpose {
    Exact,
    Recall,
    Import,
}

impl Purpose {
    pub(super) fn choose(input: &mut dyn BufRead) -> Result<Self, ProductError> {
        eprintln!(
            "Exact reads and direct writes can use exact mode. Recall adds model-backed retrieval. Import also enables processing staged history."
        );
        let options = [
            ("exact", Self::Exact),
            ("recall", Self::Recall),
            ("import", Self::Import),
        ];
        let labels = options.map(|(label, _)| label);
        Ok(options[choice(input, "Model use [exact/recall/import]", &labels)?].1)
    }
}

pub(super) struct PreparedConfig {
    config: ReliquaryConfig,
    save: bool,
}

impl PreparedConfig {
    pub(super) fn path(&self) -> &Path {
        self.config.path()
    }

    pub(super) fn publish(&mut self) -> Result<(), ProductError> {
        if self.save {
            self.config.save().map_err(config_error)?;
            eprintln!("Saved model configuration at {}", self.path().display());
        }
        Ok(())
    }
}

pub(super) fn prepare(
    input: &mut dyn BufRead,
    purpose: Purpose,
    config_path: Option<&str>,
) -> Result<Option<PreparedConfig>, ProductError> {
    let (mut config, mut save) = if let Some(path) = config_path {
        (
            ReliquaryConfig::open(existing_file(path)?).map_err(config_error)?,
            false,
        )
    } else if purpose == Purpose::Exact {
        return Ok(None);
    } else if choice(
        input,
        "Model configuration [existing/new]",
        &["existing", "new"],
    )? == 0
    {
        let path = existing_file(&required(input, "Existing CVCFG path")?)?;
        (ReliquaryConfig::open(path).map_err(config_error)?, false)
    } else {
        let path = new_file(&required(input, "New CVCFG path")?)?;
        let mut config = ReliquaryConfig::new_blank(path);
        configure_routes(input, &mut config)?;
        (config, true)
    };

    if purpose != Purpose::Exact {
        let general = config
            .model(ModelSlot::General)
            .map_err(config_error)?
            .ok_or_else(|| invalid("recall and import processing require a General model route"))?;
        if config
            .model(ModelSlot::Embedding)
            .map_err(config_error)?
            .is_none()
        {
            return Err(invalid(
                "recall and import processing require an Embedding model route",
            ));
        }
        if purpose == Purpose::Import {
            save |= ensure_entity_resolution(input, &mut config, general, save)?;
        }
    }
    let runtime = config.configured_runtime().map_err(config_error)?;
    eprintln!(
        "Offline configuration check passed. {}",
        runtime.readiness()
    );
    Ok(Some(PreparedConfig { config, save }))
}

fn ensure_entity_resolution(
    input: &mut dyn BufRead,
    config: &mut ReliquaryConfig,
    general: ModelRoute,
    new_config: bool,
) -> Result<bool, ProductError> {
    if let Some(ModelRoute::General(route)) = config
        .model(ModelSlot::EntityResolution)
        .map_err(config_error)?
    {
        eprintln!("Entity Resolution uses {:?}.", route.endpoint.model);
        return Ok(false);
    }
    let ModelRoute::General(route) = &general else {
        return Err(invalid(
            "expected a General model route for Entity Resolution",
        ));
    };
    eprintln!(
        "Entity Resolution will use the General model {:?} and its credential.",
        route.endpoint.model
    );
    if !new_config
        && choice(
            input,
            "Add this route to the selected CVCFG [yes/no]",
            &["yes", "no"],
        )? != 0
    {
        return Err(invalid(
            "processing to ready requires an explicit Entity Resolution route",
        ));
    }
    config
        .set_model(ModelSlot::EntityResolution, &general)
        .map_err(config_error)?;
    Ok(true)
}

fn configure_routes(
    input: &mut dyn BufRead,
    config: &mut ReliquaryConfig,
) -> Result<(), ProductError> {
    let general_id = credential_id("general")?;
    let general = GeneralRoute {
        endpoint: GeneralModelEndpoint {
            provider: ModelProvider::OpenAiReady,
            url: required(input, "OpenAI-compatible General chat completions URL")?,
            model: required(input, "General model name")?,
            credential_id: general_id.clone(),
        },
        reasoning_effort: None,
    };
    let url = required(input, "OpenAI-compatible Embedding URL")?;
    let model = required(input, "Embedding model name")?;
    let dimensions = required(input, "Embedding dimensions")?
        .trim()
        .parse::<u32>()
        .map_err(|_| invalid("embedding dimensions must be an integer"))?;
    let normalization = if choice(input, "Embedding normalization [l2/none]", &["l2", "none"])? == 0
    {
        EmbeddingNormalization::L2
    } else {
        EmbeddingNormalization::None
    };
    let shared = choice(
        input,
        "Embedding API key [same if the endpoint accepts the General key/separate]",
        &["same", "separate"],
    )? == 0;
    let embedding_id = if shared {
        general_id.clone()
    } else {
        credential_id("embedding")?
    };
    let embedding = EmbeddingModelEndpoint {
        provider: ModelProvider::OpenAiReady,
        url,
        model,
        dimensions,
        normalization,
        credential_id: embedding_id.clone(),
    };
    config
        .set_model(ModelSlot::General, &ModelRoute::General(general))
        .map_err(config_error)?;
    config
        .set_model(ModelSlot::Embedding, &ModelRoute::Embedding(embedding))
        .map_err(config_error)?;

    eprintln!("Enter the General provider API key.");
    config.add_api_key(general_id, read_key(false, io::empty())?);
    if !shared {
        eprintln!("Enter the Embedding provider API key.");
        config.add_api_key(embedding_id, read_key(false, io::empty())?);
    }
    Ok(())
}

fn credential_id(name: &str) -> Result<CredentialId, ProductError> {
    CredentialId::new(name).map_err(|error| invalid(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_mode_has_no_implicit_config_file() {
        assert!(
            prepare(&mut io::empty(), Purpose::Exact, None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn choosing_import_sets_explicit_entity_resolution_to_general() {
        let mut config = ReliquaryConfig::new_blank("unsaved.cfg");
        let general = ModelRoute::General(GeneralRoute {
            endpoint: GeneralModelEndpoint {
                provider: ModelProvider::OpenAiReady,
                model: "sample general".into(),
                url: "https://example.invalid/v1/chat/completions".into(),
                credential_id: credential_id("general").unwrap(),
            },
            reasoning_effort: None,
        });
        assert!(ensure_entity_resolution(&mut io::empty(), &mut config, general, true).unwrap());
        let Some(ModelRoute::General(route)) = config.model(ModelSlot::EntityResolution).unwrap()
        else {
            panic!("missing Entity Resolution route");
        };
        assert_eq!(route.endpoint.model, "sample general");
        assert_eq!(route.endpoint.credential_id.as_str(), "general");
    }
}
