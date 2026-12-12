use serde_json::{Map, Value, json};

use super::builder::{Block, Body, Color, Fact, Inline, Line};
use super::text::{json as indented, str_of};

const SECTION_LENGTH: usize = 3000;
const HEADER_LENGTH: usize = 150;
const TABLE_COLUMNS: usize = 20;
const TABLE_ROWS: usize = 100;

pub fn format(body: &Body, mention: &mut dyn FnMut(&str) -> Option<String>) -> Value {
    let mut message = Message {
        mention,
        blocks: Vec::new(),
        attached: Vec::new(),
        divided: false,
        has_table: false,
    };
    for block in &body.blocks {
        message.add(block);
    }
    let (blocks, attached) = match message.divided || body.color.is_none() {
        true => (message.blocks, message.attached),
        false => (Vec::new(), message.blocks),
    };
    let mut attachment = json!({ "blocks": attached });
    if let Some(color) = body.color {
        attachment["color"] = json!(match color {
            Color::Red => "#ff0000",
            Color::Yellow => "#ffcc00",
        });
    }
    json!({ "blocks": blocks, "attachments": [attachment] })
}

fn text_of(inline: &Inline, mention: &mut dyn FnMut(&str) -> Option<String>) -> String {
    match inline {
        Inline::Text(text) => text.clone(),
        Inline::Bold(text) => format!("*{text}*"),
        Inline::Italic(text) => format!("_{text}_"),
        Inline::Icon(icon) => (*icon).to_owned(),
        Inline::Code(code) => format!("`{code}`"),
        Inline::Link { text, url } => format!("<{url}|{text}>"),
        Inline::Mention(name) => match mention(name) {
            Some(id) if id.starts_with('S') => format!("<!subteam^{id}>"),
            Some(id) => format!("<@{id}>"),
            None => name.clone(),
        },
        Inline::Line(line) => text_of_line(line, mention),
    }
}

fn text_of_line(line: &Line, mention: &mut dyn FnMut(&str) -> Option<String>) -> String {
    let texts = line.inlines.iter().map(|inline| text_of(inline, mention));
    texts.collect::<Vec<_>>().join(line.sep)
}

fn markdown(text: String) -> Value {
    let length = text.chars().count();
    let text = match length > SECTION_LENGTH {
        true => {
            let start: String = text.chars().take(SECTION_LENGTH - 6).collect();
            let end: String = text.chars().skip(length - 3).collect();
            format!("{start}...{end}")
        }
        false => text,
    };
    json!({ "type": "mrkdwn", "text": text })
}

fn section(text: String) -> Value {
    json!({ "type": "section", "text": markdown(text) })
}

fn fact_text(fact: &Fact, mention: &mut dyn FnMut(&str) -> Option<String>) -> String {
    format!("*{}*\n{}", fact.title, text_of_line(&fact.value, mention))
}

struct Message<'a> {
    mention: &'a mut dyn FnMut(&str) -> Option<String>,
    blocks: Vec<Value>,
    attached: Vec<Value>,
    divided: bool,
    has_table: bool,
}

impl Message<'_> {
    fn push(&mut self, block: Value) {
        match self.divided {
            true => self.attached.push(block),
            false => self.blocks.push(block),
        }
    }

    fn add(&mut self, block: &Block) {
        match block {
            Block::Header(text) => {
                let text = match text.chars().count() > HEADER_LENGTH {
                    true => text.chars().take(HEADER_LENGTH - 3).chain("...".chars()).collect(),
                    false => text.clone(),
                };
                self.push(json!({ "type": "header", "text": { "type": "plain_text", "text": text } }));
            }
            Block::Code(text) => self.push(section(format!("```{text}```"))),
            Block::Lines(lines) => {
                let lines: Vec<String> = lines.iter().map(|line| text_of_line(line, self.mention)).collect();
                self.push(section(lines.join("\n")));
            }
            Block::Divider => {
                self.push(json!({ "type": "divider" }));
                self.divided = true;
            }
            Block::Facts(facts) => self.facts(facts),
            Block::Table { headers, rows } => self.table(headers, rows),
        }
    }

    fn facts(&mut self, facts: &[Fact]) {
        let mut pair: Vec<Value> = Vec::new();
        let fields = |pair: &mut Vec<Value>| json!({ "type": "section", "fields": std::mem::take(pair) });
        for fact in facts {
            if !pair.is_empty() && (fact.primary || pair.len() == 2) {
                let block = fields(&mut pair);
                self.push(block);
            }
            match fact.primary {
                true => {
                    let block = section(fact_text(fact, self.mention));
                    self.push(block);
                }
                false => pair.push(markdown(fact_text(fact, self.mention))),
            }
        }
        if !pair.is_empty() {
            let block = fields(&mut pair);
            self.push(block);
        }
    }

    fn table(&mut self, headers: &[String], rows: &[Vec<Value>]) {
        if headers.len() > TABLE_COLUMNS || self.has_table {
            let rows = rows.iter().map(|row| {
                let cells = headers.iter().cloned().zip(row.iter().cloned());
                Value::Object(cells.collect::<Map<_, _>>())
            });
            self.push(section(format!("```{}```", indented(&Value::Array(rows.collect())))));
            return;
        }
        let header = |name: &String| {
            json!({ "type": "rich_text", "elements": [{ "type": "rich_text_section",
                    "elements": [{ "type": "text", "text": name, "style": { "bold": true } }] }] })
        };
        let cell = |value: &Value| {
            let text = match value {
                Value::Null => "NULL".to_owned(),
                value => str_of(value),
            };
            let text = if text.is_empty() { " ".to_owned() } else { text };
            json!({ "type": "raw_text", "text": text })
        };
        let mut all: Vec<Vec<Value>> = vec![headers.iter().map(header).collect()];
        all.extend(
            rows.iter()
                .take(TABLE_ROWS - 1)
                .map(|row| row.iter().map(cell).collect()),
        );
        let settings: Vec<Value> = headers
            .iter()
            .map(|_| json!({ "align": "left", "is_wrapped": false }))
            .collect();
        self.push(json!({ "type": "table", "rows": all, "column_settings": settings }));
        self.has_table = true;
    }
}
