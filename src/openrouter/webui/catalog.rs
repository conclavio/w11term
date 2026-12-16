//! Open WebUI lists models for the saved account, including workspace models.
//! Keep the picker local to that exact connection and honor hidden records.
use super::{Server, completions, connection};
use crate::openrouter::{CatalogRows, Model, ModelCatalog};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, de::Deserializer};
use serde_json::value::RawValue;

#[derive(Deserialize)]
struct Row {
    id: String,
    name: Option<String>,
    info: Option<Info>,
}

#[derive(Deserialize)]
struct Info {
    meta: Option<Metadata>,
}

#[derive(Deserialize)]
struct Metadata {
    hidden: Option<bool>,
}

pub(crate) fn visible(raw: &RawValue) -> Option<Model> {
    let row: Row = serde_json::from_str(raw.get()).ok()?;
    if !completions::valid_model(&row.id)
        || row
            .info
            .and_then(|info| info.meta)
            .and_then(|meta| meta.hidden)
            == Some(true)
    {
        return None;
    }
    let name = row.name.filter(|name| name != &row.id).unwrap_or_default();
    Some(Model {
        id: row.id,
        name,
        facts: Default::default(),
    })
}

pub fn models(
    server: &Server,
    preferred: &str,
    cancelled: impl Fn() -> bool,
) -> Result<ModelCatalog> {
    let (base, headers) = connection::model_credentials(server, false)?;
    let path = if server.is_openai() {
        "models"
    } else {
        "api/models"
    };
    let (status, bytes) = crate::https::request(
        &base.join(path)?,
        crate::https::Request::Json {
            headers: &headers,
            body: None,
        },
        4 * 1024 * 1024,
        cancelled,
    )?;
    completions::model_status(status, server.provider())?;
    parse(&bytes, preferred).map_err(|error| {
        if server.is_openai() {
            anyhow::anyhow!(
                "Could not read the {} model list. Enter the model ID manually.",
                server.provider()
            )
        } else {
            error
        }
    })
}

fn parse(bytes: &[u8], preferred: &str) -> Result<ModelCatalog> {
    #[derive(Deserialize)]
    struct Catalog<'a> {
        #[serde(borrow)]
        data: &'a RawValue,
    }
    let catalog: Catalog =
        serde_json::from_slice(bytes).context("Reading the Open WebUI model catalog")?;
    let catalog = serde_json::Deserializer::from_str(catalog.data.get())
        .deserialize_seq(CatalogRows {
            preferred,
            webui: true,
        })
        .context("Reading the Open WebUI model catalog")?;
    ensure!(
        !catalog.models.is_empty(),
        "Open WebUI returned no visible models. Enter a model ID manually."
    );
    Ok(catalog)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn skips_hidden_or_invalid_models_and_accepts_unnamed_local_models() {
        let json = json!({"data":[
            {"id":"abc:latest","name":"ABC","info":null},
            {"id":"abc:latest","name":"Duplicate"},
            {"id":"b","name":"b"},
            {"id":"c"},
            {"id":"d","name":null},
            {"id":"bad\nname"},
            {"id":"hidden","info":{"meta":{"hidden":true}}},
            {"id":"hidden2","info":{"meta":{"hidden":"unknown"}}},
            {"name":"no identifier"}
        ]});
        let rows = parse(&serde_json::to_vec(&json).unwrap(), "hidden").unwrap();
        assert!(!rows.shortened);
        let names: Vec<_> = rows
            .models
            .iter()
            .map(|m| (m.id.as_str(), m.name.as_str()))
            .collect();
        assert_eq!(
            names,
            [("abc:latest", "ABC"), ("b", ""), ("c", ""), ("d", "")]
        );
        assert!(parse(br#"{"data":[]}"#, "").is_err());
        assert!(parse(br#"{"messages":[]}"#, "").is_err());
    }

    #[test]
    fn account_catalogs_cannot_claim_openrouter_pricing_or_limits() {
        let rows = parse(
            br#"{"data":[{
            "id":"vendor/model","context_length":1000000,
            "pricing":{"prompt":"0","completion":"0"},
            "facts":{"context_tokens":999999}
        }]}"#,
            "",
        )
        .unwrap();
        assert_eq!(rows.models[0].facts, Default::default());
    }

    #[test]
    fn keep_the_selected_id_even_when_the_account_returns_more_than_the_picker_limit() {
        let data: Vec<_> = (0..600)
            .map(|i| json!({"id": format!("m{i:03}")}))
            .collect();
        let rows = parse(&serde_json::to_vec(&json!({"data":data})).unwrap(), "m599").unwrap();
        assert!(rows.shortened);
        assert_eq!(rows.models.len(), 512);
        assert_eq!(rows.models.last().unwrap().id, "m599");
    }
}
