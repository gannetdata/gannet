use serde_json::{Value, json};

use crate::rows::{BadRows, Row, bad, list, read_rows, required};

pub(crate) struct Asset {
    id: String,
    kind: String,
    path: String,
    fqn: Option<String>,
    tags: Vec<String>,
    owners: Vec<String>,
    on_bi_platform: bool,
}

impl Asset {
    pub(crate) fn table(id: &str, entry: &Value) -> Asset {
        let text = |key: &str| entry.get(key).and_then(Value::as_str).map(str::to_owned);
        let words = |key: &str| -> Vec<String> {
            let items = entry.get(key).and_then(Value::as_array).into_iter().flatten();
            items.filter_map(Value::as_str).map(str::to_owned).collect()
        };
        let platform = entry.get("meta").and_then(|meta| meta.get("platform"));
        let kind = text("artifact_type").unwrap_or_default();
        Asset {
            id: id.to_owned(),
            path: text("normalized_full_path").unwrap_or_default(),
            fqn: text("fqn"),
            tags: words("tags"),
            owners: words("owners"),
            on_bi_platform: kind == "exposure" && platform.is_some_and(crate::rows::truthy),
            kind,
        }
    }
}

pub(crate) fn singular_tests(json: &str) -> Result<Vec<Asset>, BadRows> {
    let read = |mut row: Row| -> Result<Asset, BadRows> {
        let row = &mut row;
        required(row, "name")?;
        let package = required(row, "package_name")?;
        let path = required(row, "original_path")?;
        if !row.contains_key("tags") {
            return Err(bad("tags"));
        }
        Ok(Asset {
            id: required(row, "unique_id")?,
            kind: "test".into(),
            path: format!("{package}/{path}").replace('\\', "/"),
            fqn: None,
            tags: list(row, "tags")?,
            owners: Vec::new(),
            on_bi_platform: false,
        })
    };
    read_rows(json)?.into_iter().map(read).collect()
}

pub(crate) fn groups(assets: &[Asset]) -> Value {
    let all: Vec<&Asset> = assets.iter().collect();
    let data: Vec<&Asset> = assets.iter().filter(|asset| !asset.on_bi_platform).collect();
    json!({
        "data_assets": [
            { "name": "dwh", "data": warehouse_tree(&data) },
            { "name": "dbt", "data": folder_tree(&data) },
            { "name": "tags", "data": by_word(&data, |asset| &asset.tags, "No tags") },
            { "name": "owners", "data": by_word(&data, |asset| &asset.owners, "No owners") },
        ],
        "bi_assets": null,
        "dbt": folder_tree(&all),
        "tags": by_word(&all, |asset| &asset.tags, "No tags"),
        "owners": by_word(&all, |asset| &asset.owners, "No owners"),
    })
}

fn item(asset: &Asset) -> Value {
    json!({ "node_id": asset.id, "resource_type": asset.kind })
}

fn warehouse_tree(assets: &[&Asset]) -> Value {
    let mut tree = Row::new();
    for asset in assets {
        let in_warehouse = matches!(asset.kind.as_str(), "source" | "model" | "snapshot");
        if let Some(fqn) = asset.fqn.as_deref().filter(|_| in_warehouse) {
            add(&mut tree, fqn.split('.').collect(), item(asset));
        }
    }
    Value::Object(tree)
}

fn folder_tree(assets: &[&Asset]) -> Value {
    let mut tree = Row::new();
    for asset in assets {
        add(&mut tree, asset.path.split('/').collect(), item(asset));
    }
    Value::Object(tree)
}

fn add(tree: &mut Row, mut path: Vec<&str>, item: Value) {
    path.pop();
    let mut folder = tree;
    for part in path {
        let next = folder.entry(part).or_insert_with(|| json!({}));
        let Some(next) = next.as_object_mut() else { return };
        folder = next;
    }
    if let Some(files) = folder.entry("__files__").or_insert_with(|| json!([])).as_array_mut() {
        files.push(item);
    }
}

fn by_word(assets: &[&Asset], words: impl Fn(&Asset) -> &Vec<String>, none: &str) -> Value {
    let mut groups = Row::new();
    for asset in assets {
        let mut under: Vec<&str> = words(asset).iter().map(String::as_str).collect();
        if under.is_empty() {
            under.push(none);
        }
        for word in under {
            if let Some(items) = groups.entry(word).or_insert_with(|| json!([])).as_array_mut() {
                items.push(item(asset));
            }
        }
    }
    Value::Object(groups)
}
