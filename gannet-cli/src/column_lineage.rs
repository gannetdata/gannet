use std::error::Error;
use std::path::Path;

use serde_json::{Value, json};

use crate::dbt::Dbt;

pub type Link = [String; 5];

/// One column of a table, as dbt v2 found it when it compiled the project.
#[derive(Debug, PartialEq)]
pub struct Column {
    pub table: String,
    pub name: String,
    pub index: i64,
    pub data_type: Option<String>,
}

pub struct Compiled {
    pub links: Vec<Link>,
    pub columns: Vec<Column>,
}

const QUIET: &str = "{gn_cli_run: true}";

pub fn read(dbt: &Dbt, project_dir: &Path) -> Result<Compiled, Box<dyn Error>> {
    if !project_dir.join("dbt_project.yml").is_file() {
        return Err(format!("{} is not a dbt project", project_dir.display()).into());
    }
    eprintln!("Working out column lineage (dbt compile)...");
    dbt.forget_project_output()?;
    let compile = ["compile", "--static-analysis", "strict", "--generate-info-schema", "--vars", QUIET];
    let compiled = dbt.run_in_project(project_dir, &compile);
    let show = |view: &str| {
        let show = ["show", "--info", view, "--output", "json", "--limit", "-1", "--vars", QUIET];
        dbt.run_in_project(project_dir, &show).ok()
    };
    let found = show("column_lineage").and_then(|output| links(&output));
    let columns = show("node_columns").and_then(|output| columns(&output)).unwrap_or_default();
    match (compiled, found) {
        (Ok(_), Some(links)) => Ok(Compiled { links, columns }),
        (Err(error), Some(links)) if !links.is_empty() => {
            eprintln!("Some columns and links may be missing, because {error}");
            Ok(Compiled { links, columns })
        }
        (Err(error), _) => Err(error),
        (Ok(_), None) => Err("dbt compiled the project but gave no column lineage".into()),
    }
}

pub fn upload(dbt: &Dbt, project_dir: &Path) -> Result<(), Box<dyn Error>> {
    let found = read(dbt, project_dir)?;
    if found.links.is_empty() && found.columns.is_empty() {
        println!("dbt found no columns, so the tables are left as they were.");
        return Ok(());
    }
    dbt.write_helper("macros/column_lineage_rows.sql", &rows_macro(&found))?;
    let said = dbt.run_operation("gannet_cli.upload_column_lineage", &json!({}))?;
    if said.contains_key("no_node_columns_table") {
        println!(
            "Uploaded {} column links. The columns need a newer Gannet package: update it, then run \
             `dbt run --select gannet` in your project.",
            found.links.len()
        );
    } else {
        println!("Uploaded {} column links and {} columns.", found.links.len(), found.columns.len());
    }
    Ok(())
}

/// A macro for each of the two tables, holding its rows.
fn rows_macro(found: &Compiled) -> String {
    let links: Vec<Value> = found
        .links
        .iter()
        .map(|[table, column, parent, parent_column, how]| {
            json!({"unique_id": table, "column_name": column, "parent_unique_id": parent,
                   "parent_column_name": parent_column, "evolution": how})
        })
        .collect();
    let columns: Vec<Value> = found
        .columns
        .iter()
        .map(|c| json!({"unique_id": c.table, "column_name": c.name, "column_index": c.index, "data_type": c.data_type}))
        .collect();
    let holding = |name: &str, rows: Vec<Value>| {
        let text = Value::from(rows).to_string().replace("endraw", "end\\u0072aw");
        format!(
            "{{% macro {name}() %}}\n{{% set text %}}{{% raw %}}{text}{{% endraw %}}{{% endset %}}\n\
             {{% do return(fromjson(text)) %}}\n{{% endmacro %}}\n"
        )
    };
    holding("column_lineage_rows", links) + &holding("node_column_rows", columns)
}

/// The rows `dbt show` printed, from its log in JSON.
fn shown(output: &str) -> Option<Vec<Value>> {
    let preview = output.lines().find_map(|line| {
        let log: Value = serde_json::from_str(line).ok()?;
        (log["info"]["name"] == "ShowNode").then(|| log["data"]["preview"].as_str().map(str::to_owned))?
    })?;
    serde_json::from_str(&preview).ok()
}

fn ours(id: &str) -> bool {
    id.split('.').nth(1) == Some("gannet")
}

/// The columns of the project's own tables: dbt lists those of its tests too.
fn columns(output: &str) -> Option<Vec<Column>> {
    let column = |row: &Value| -> Option<Column> {
        let text = |name: &str| row[name].as_str().filter(|text| !text.is_empty());
        let table = text("node_unique_id")?;
        let kind = table.split('.').next()?;
        if !["model", "seed", "snapshot", "source"].contains(&kind) || ours(table) {
            return None;
        }
        let data_type = text("data_type_actual")
            .or_else(|| text("data_type_declared"))
            .map(str::to_owned)
            .or_else(|| text("data_type_inferred").and_then(sql_type));
        Some(Column {
            table: table.to_owned(),
            name: text("column_name")?.to_owned(),
            index: row["column_index"].as_i64().unwrap_or(0),
            data_type,
        })
    };
    Some(shown(output)?.iter().filter_map(column).collect())
}

/// dbt's inferred type is Arrow's name for it ("Utf8", "Int64"). The usual SQL word is shown instead.
fn sql_type(arrow: &str) -> Option<String> {
    let (name, inside) = match arrow.split_once('(') {
        Some((name, rest)) => (name, rest.trim_end_matches(')')),
        None => (arrow, ""),
    };
    let word = match name {
        "Null" => return None,
        "Boolean" => "boolean",
        "Int8" => "tinyint",
        "Int16" => "smallint",
        "Int32" | "UInt8" | "UInt16" => "integer",
        "Int64" | "UInt32" | "UInt64" => "bigint",
        "Float16" | "Float32" => "float",
        "Float64" => "double",
        "Utf8" | "LargeUtf8" | "Utf8View" => "varchar",
        "Binary" | "LargeBinary" | "BinaryView" => "binary",
        "Date32" | "Date64" => "date",
        "Time32" | "Time64" => "time",
        "Timestamp" if inside.ends_with("None") => "timestamp",
        "Timestamp" => "timestamp with time zone",
        "Decimal128" | "Decimal256" => return Some(format!("decimal({inside})")),
        "List" | "LargeList" => "array",
        "Struct" => "struct",
        "Map" => "map",
        _ => return Some(arrow.to_lowercase()),
    };
    Some(word.to_owned())
}

fn links(output: &str) -> Option<Vec<Link>> {
    let rows = shown(output)?;
    let link = |row: &Value| -> Option<Link> {
        let text = |name: &str| row[name].as_str().map(str::to_owned);
        let link = [
            text("child_node_unique_id")?,
            text("child_column_name")?,
            text("parent_node_unique_id")?,
            text("parent_column_name")?,
            text("evolution")?,
        ];
        (!ours(&link[0]) && !ours(&link[2])).then_some(link)
    };
    Some(rows.iter().filter_map(link).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn writes_the_links_as_a_macro_that_no_name_can_break_out_of() {
        let link = ["model.app.a", "{% endraw %}", "seed.app.b", "id", "copy"].map(String::from);
        let column = Column { table: "model.app.a".into(), name: "{% endraw %}".into(), index: 0, data_type: None };
        let text = rows_macro(&Compiled { links: vec![link], columns: vec![column] });
        assert!(text.starts_with("{% macro column_lineage_rows() %}\n{% set text %}{% raw %}[{"));
        assert!(text.contains("{% macro node_column_rows() %}\n{% set text %}{% raw %}[{"));
        assert_eq!(text.matches("endraw").count(), 2, "only the tags that close them");
        assert!(text.contains(r#""parent_column_name":"id""#));
        assert!(text.contains(r#""column_index":0,"data_type":null"#));
    }

    #[test]
    fn reads_the_columns_of_tables_with_their_types_in_sql_words() {
        let row = |id: &str, name: &str, index: i64, declared: Value, inferred: &str| {
            json!({"node_unique_id": id, "column_name": name, "column_index": index,
                   "data_type_declared": declared, "data_type_inferred": inferred, "data_type_actual": null})
        };
        let rows = json!([
            row("model.app.users", "email", 2, json!("varchar(80)"), "Utf8"),
            row("seed.app.raw", "created_at", 0, Value::Null, "Timestamp(Microsecond, None)"),
            row("source.app.crm.accounts", "total", 1, Value::Null, "Decimal128(18, 3)"),
            row("test.app.not_null_users_email", "email", 0, Value::Null, "Utf8"),
            row("model.gannet.dbt_models", "name", 0, Value::Null, "Utf8"),
        ]);
        let output = json!({"info": {"name": "ShowNode"}, "data": {"preview": rows.to_string()}}).to_string();
        let found: Vec<(String, i64, Option<String>)> =
            columns(&output).unwrap().into_iter().map(|c| (c.name, c.index, c.data_type)).collect();
        assert_eq!(
            found,
            [
                ("email".into(), 2, Some("varchar(80)".into())),
                ("created_at".into(), 0, Some("timestamp".into())),
                ("total".into(), 1, Some("decimal(18, 3)".into())),
            ]
        );
    }

    #[test]
    fn reads_the_links_dbt_shows_and_leaves_the_packages_own_out() {
        let row = |child: &str, parent: &str| {
            json!({"child_node_unique_id": child, "child_column_name": "id",
                   "parent_node_unique_id": parent, "parent_column_name": "user_id",
                   "evolution": "copy", "ingested_at": "2026-12-08T00:00:00Z"})
        };
        let rows = json!([row("model.app.users", "seed.app.raw"), row("model.gannet.x", "model.app.users")]);
        let output = [
            json!({"info": {"name": "MainReportVersion", "msg": "dbt"}}).to_string(),
            json!({"info": {"name": "ShowNode"}, "data": {"preview": rows.to_string()}}).to_string(),
        ]
        .join("\n");
        let expected = ["model.app.users", "id", "seed.app.raw", "user_id", "copy"].map(String::from);
        assert_eq!(links(&output), Some(vec![expected]));
        assert_eq!(links("plain text"), None);
    }
}
