use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock},
};

use serde::Deserialize;

const BUNDLED: &str = include_str!("model-catalog.gen.json");

#[derive(Debug, Deserialize)]
pub struct Catalog {
    schema_version: u32,
    models: Vec<Model>,
    defaults: Defaults,
}

#[derive(Debug, Deserialize)]
struct Model {
    id: String,
    kind: Kind,
    label: String,
    route_ids: HashMap<String, Option<String>>,
    listed: Listed,
    retired: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    efforts: Option<Vec<String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Llm,
    Stt,
}

#[derive(Debug, Deserialize)]
struct Listed {
    anarlog: bool,
}

#[derive(Debug, Deserialize)]
struct Defaults {
    anarlog: AppDefaults,
}

#[derive(Debug, Deserialize)]
struct AppDefaults {
    llm: Option<ModelRef>,
    #[serde(default)]
    providers: HashMap<String, ProviderDefaults>,
}

#[derive(Debug, Deserialize)]
struct ModelRef {
    provider: String,
    model: String,
}

#[derive(Debug, Deserialize)]
struct ProviderDefaults {
    llm: Option<String>,
    stt: Option<String>,
}

impl Catalog {
    pub fn is_retired(&self, kind: Kind, provider: &str, id: &str) -> bool {
        let routed: Vec<&Model> = self
            .models
            .iter()
            .filter(|model| {
                model.kind == kind
                    && model
                        .route_ids
                        .get(provider)
                        .is_some_and(|route| route.as_deref() == Some(id))
            })
            .collect();
        !routed.is_empty() && routed.iter().all(|model| model.retired.is_some())
    }

    pub fn models(&self, kind: Kind, provider: &str) -> Vec<(&str, &str)> {
        let mut models: Vec<(&str, &str)> = self
            .models
            .iter()
            .filter(|model| model.kind == kind && model.listed.anarlog && model.retired.is_none())
            .filter_map(|model| {
                let id = model.route_ids.get(provider)?.as_deref()?;
                Some((id, model.label.trim()))
            })
            .collect();
        let preselected = self.preselected(kind, provider);
        if let Some(index) = models.iter().position(|(id, _)| Some(*id) == preselected) {
            models[..=index].rotate_right(1);
        }
        models
    }

    pub fn efforts(&self, kind: Kind, provider: &str, id: &str) -> Option<&[String]> {
        self.models
            .iter()
            .find(|model| {
                model.kind == kind
                    && model
                        .route_ids
                        .get(provider)
                        .is_some_and(|route| route.as_deref() == Some(id))
            })
            .and_then(|model| model.efforts.as_deref())
    }

    pub fn label(&self, kind: Kind, provider: &str, id: &str) -> Option<&str> {
        self.models
            .iter()
            .find(|model| {
                model.kind == kind
                    && model
                        .route_ids
                        .get(provider)
                        .is_some_and(|route| route.as_deref() == Some(id))
            })
            .map(|model| model.label.trim())
    }

    fn preselected(&self, kind: Kind, provider: &str) -> Option<&str> {
        let defaults = &self.defaults.anarlog;
        defaults
            .providers
            .get(provider)
            .and_then(|preset| match kind {
                Kind::Llm => preset.llm.as_deref(),
                Kind::Stt => preset.stt.as_deref(),
            })
            .or_else(|| {
                defaults
                    .llm
                    .as_ref()
                    .filter(|default| kind == Kind::Llm && default.provider == provider)
                    .map(|default| default.model.as_str())
            })
    }
}

pub fn effective() -> Arc<Catalog> {
    static CATALOG: OnceLock<Arc<Catalog>> = OnceLock::new();
    CATALOG
        .get_or_init(|| Arc::new(parse(BUNDLED.as_bytes()).expect("bundled model catalog")))
        .clone()
}

fn parse(bytes: &[u8]) -> Option<Catalog> {
    let catalog: Catalog = serde_json::from_slice(bytes).ok()?;
    let mut ids = HashSet::new();
    let valid = catalog.schema_version == 1
        && !catalog.models.is_empty()
        && catalog
            .models
            .iter()
            .all(|model| ids.insert(model.id.as_str()));
    valid.then_some(catalog)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;

    fn manifest(label: &str) -> Value {
        json!({
            "schema_version": 1,
            "generated_at": "2026-12-08T00:00:00Z",
            "models": [{
                "id": "deepgram/nova-3",
                "kind": "stt",
                "label": label,
                "route_ids": { "deepgram": "nova-3-general" },
                "listed": { "anarlog": true, "char": true },
                "deprecated": null
            }],
            "defaults": { "anarlog": { "llm": null, "stt_live": null, "stt_recorded": null } }
        })
    }

    #[test]
    fn bundled_snapshot_is_a_valid_catalog() {
        assert!(parse(BUNDLED.as_bytes()).is_some());
    }

    #[test]
    fn saved_retired_model_still_resolves_to_its_label() {
        let mut retired = manifest("Nova 3");
        retired["models"][0]["retired"] = json!({ "since": "2026-12-01" });
        retired["models"][0]["listed"]["anarlog"] = json!(false);
        let catalog = parse(&serde_json::to_vec(&retired).unwrap()).unwrap();

        assert_eq!(
            catalog.label(Kind::Stt, "deepgram", "nova-3-general"),
            Some("Nova 3")
        );
    }
}
