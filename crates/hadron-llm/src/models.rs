use hadron_core::{HadronError, ModelDescriptor, ProviderKind, Result};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct OpenAiModelsResponse {
    #[serde(default)]
    data: Vec<OpenAiModelEntry>,
}

#[derive(Debug, Deserialize)]
struct ApexRouterModelMeta {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    healthy: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct OpenAiModelEntry {
    id: String,
    #[serde(default)]
    owned_by: Option<String>,
    #[serde(default)]
    apexrouter: Option<ApexRouterModelMeta>,
}

impl OpenAiModelEntry {
    fn is_advertised_healthy(&self) -> bool {
        let Some(ar) = &self.apexrouter else {
            return true;
        };
        if ar.healthy == Some(false) {
            return false;
        }
        if ar
            .status
            .as_deref()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("down"))
        {
            return false;
        }
        true
    }
}

#[derive(Debug, Deserialize)]
struct OllamaTagsResponse {
    #[serde(default)]
    models: Vec<OllamaTagEntry>,
}

#[derive(Debug, Deserialize)]
struct OllamaTagEntry {
    name: String,
}

#[derive(Debug, Deserialize)]
struct AnthropicModelsResponse {
    #[serde(default)]
    data: Vec<AnthropicModelEntry>,
}

#[derive(Debug, Deserialize)]
struct AnthropicModelEntry {
    id: String,
    #[serde(default)]
    display_name: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiModelsResponse {
    #[serde(default)]
    models: Vec<GeminiModelEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeminiModelEntry {
    name: String,
    #[serde(default)]
    display_name: Option<String>,
    #[serde(default)]
    supported_generation_methods: Vec<String>,
}

pub fn parse_openai_models_json(raw: &str) -> Result<Vec<ModelDescriptor>> {
    let parsed: OpenAiModelsResponse = serde_json::from_str(raw)
        .map_err(|e| HadronError::Llm(format!("failed parsing OpenAI /v1/models JSON: {e}")))?;
    Ok(parsed
        .data
        .into_iter()
        .filter(OpenAiModelEntry::is_advertised_healthy)
        .map(|m| ModelDescriptor {
            id: m.id,
            display_name: None,
            provider: ProviderKind::OpenAiCompat,
            owned_by: m.owned_by,
        })
        .collect())
}

pub fn parse_ollama_tags_json(raw: &str) -> Result<Vec<ModelDescriptor>> {
    let parsed: OllamaTagsResponse = serde_json::from_str(raw)
        .map_err(|e| HadronError::Llm(format!("failed parsing Ollama /api/tags JSON: {e}")))?;
    Ok(parsed
        .models
        .into_iter()
        .map(|m| ModelDescriptor {
            id: m.name,
            display_name: None,
            provider: ProviderKind::OpenAiCompat,
            owned_by: Some("ollama".to_string()),
        })
        .collect())
}

pub fn parse_anthropic_models_json(raw: &str) -> Result<Vec<ModelDescriptor>> {
    let parsed: AnthropicModelsResponse = serde_json::from_str(raw)
        .map_err(|e| HadronError::Llm(format!("failed parsing Anthropic /v1/models JSON: {e}")))?;
    Ok(parsed
        .data
        .into_iter()
        .map(|m| ModelDescriptor {
            id: m.id,
            display_name: m.display_name,
            provider: ProviderKind::Anthropic,
            owned_by: Some("anthropic".to_string()),
        })
        .collect())
}

pub fn parse_gemini_models_json(raw: &str) -> Result<Vec<ModelDescriptor>> {
    let parsed: GeminiModelsResponse = serde_json::from_str(raw)
        .map_err(|e| HadronError::Llm(format!("failed parsing Gemini /v1beta/models JSON: {e}")))?;
    Ok(parsed
        .models
        .into_iter()
        .filter(|m| {
            m.supported_generation_methods
                .iter()
                .any(|g| g == "generateContent")
        })
        .map(|m| ModelDescriptor {
            id: m
                .name
                .strip_prefix("models/")
                .unwrap_or(&m.name)
                .to_string(),
            display_name: m.display_name,
            provider: ProviderKind::Gemini,
            owned_by: Some("google".to_string()),
        })
        .collect())
}
