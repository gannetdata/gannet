//! The columns the report and the Catalog list for each table: those written in the project's yml (the
//! package's `dbt_columns` table) and, with dbt v2, every column the table has.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::column_lineage::Column;

pub fn add(report: &mut Value, written: &str, found: &[Column]) {
    let written: Vec<Value> = serde_json::from_str(written).unwrap_or_default();
    let mut in_yml: HashMap<&str, Vec<&Value>> = HashMap::new();
    for row in &written {
        if let Some(table) = row["parent_unique_id"].as_str() {
            in_yml.entry(table).or_default().push(row);
        }
    }
    let mut in_dbt: HashMap<&str, Vec<&Column>> = HashMap::new();
    for column in found {
        in_dbt.entry(&column.table).or_default().push(column);
    }
    let Some(models) = report["models"].as_object_mut() else {
        return;
    };
    for (id, model) in models {
        let columns = of(in_dbt.remove(id.as_str()), in_yml.remove(id.as_str()));
        if !columns.is_empty() {
            model["columns"] = columns.into();
        }
    }
}

/// One table's columns: dbt's, in the table's order, with what the yml says about each; then any the yml
/// names and dbt did not find. Capitals do not count: warehouses and yml files do not agree on them.
fn of(found: Option<Vec<&Column>>, written: Option<Vec<&Value>>) -> Vec<Value> {
    let mut found = found.unwrap_or_default();
    found.sort_by_key(|c| c.index);
    let mut written = written.unwrap_or_default();
    written.sort_by_key(|row| row["name"].as_str().unwrap_or_default().to_lowercase());
    let named = |row: &Value, name: &str| row["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name));

    let mut columns: Vec<Value> = found
        .iter()
        .map(|column| {
            let yml = written.iter().position(|row| named(row, &column.name)).map(|at| written.remove(at));
            let data_type = yml.and_then(|row| row["data_type"].as_str()).or(column.data_type.as_deref());
            json!({"name": column.name, "data_type": data_type, "description": yml.map(|row| &row["description"])})
        })
        .collect();
    columns.extend(
        written
            .into_iter()
            .filter(|row| row["name"].is_string())
            .map(|row| json!({"name": row["name"], "data_type": row["data_type"], "description": row["description"]})),
    );
    columns
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, index: i64, data_type: &str) -> Column {
        Column { table: "model.app.users".into(), name: name.into(), index, data_type: Some(data_type.into()) }
    }

    #[test]
    fn puts_dbts_columns_in_order_with_what_the_yml_says() {
        let mut report = json!({"models": {"model.app.users": {}, "model.app.posts": {}, "model.app.likes": {}}});
        let written = json!([
            {"parent_unique_id": "model.app.users", "name": "EMAIL", "data_type": null, "description": "Where to write"},
            {"parent_unique_id": "model.app.users", "name": "gone", "data_type": "date", "description": null},
            {"parent_unique_id": "model.app.posts", "name": "body", "data_type": null, "description": "The text"},
        ]);
        add(&mut report, &written.to_string(), &[column("email", 1, "varchar"), column("user_id", 0, "bigint")]);
        assert_eq!(
            report["models"]["model.app.users"]["columns"],
            json!([
                {"name": "user_id", "data_type": "bigint", "description": null},
                {"name": "email", "data_type": "varchar", "description": "Where to write"},
                {"name": "gone", "data_type": "date", "description": null},
            ])
        );
        assert_eq!(
            report["models"]["model.app.posts"]["columns"],
            json!([{"name": "body", "data_type": null, "description": "The text"}])
        );
        assert_eq!(report["models"]["model.app.likes"], json!({}));
    }
}
