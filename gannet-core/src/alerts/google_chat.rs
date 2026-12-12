//! An alert as a Google Chat card (`cardsV2`). A card takes a little HTML, so every text is escaped.

use std::iter::once;

use serde_json::{Value, json};

use super::builder::{Block, Body, Color, Fact, Inline, Line};
use super::text::str_of;

const TEXT_LENGTH: usize = 3000;
const CELL_LENGTH: usize = 40;
/// Google Chat's limits for one card: 100 widgets and 32 KB.
const WIDGETS: usize = 100;
const BYTES: usize = 32_000;

pub fn format(body: &Body) -> Value {
    let title = body.blocks.iter().find_map(|block| match block {
        Block::Header(text) => Some(text.as_str()),
        _ => None,
    });
    let mut widgets = Vec::new();
    for block in &body.blocks {
        add(&mut widgets, block, body.color);
    }
    fitted(widgets, title.unwrap_or("Gannet"))
}

fn add(widgets: &mut Vec<Value>, block: &Block, color: Option<Color>) {
    match block {
        // The title is a paragraph, not the card's header: a header cuts long titles off.
        Block::Header(text) => {
            let title = format!("<b>{}</b>", safe(text));
            widgets.push(paragraph(match color {
                Some(Color::Red) => format!("<font color=\"#d93025\">{title}</font>"),
                Some(Color::Yellow) => format!("<font color=\"#b06000\">{title}</font>"),
                None => title,
            }));
        }
        Block::Code(text) => widgets.push(code(text)),
        Block::Lines(lines) => widgets.extend(joined(lines).into_iter().map(paragraph)),
        Block::Divider => widgets.push(json!({ "divider": {} })),
        Block::Facts(facts) => add_facts(widgets, facts),
        Block::Table { headers, rows } => widgets.push(code(&table(headers, rows))),
    }
}

fn paragraph(text: String) -> Value {
    json!({ "textParagraph": { "text": text } })
}

fn code(text: &str) -> Value {
    paragraph(format!("<pre><code>{}</code></pre>", escaped(&cut(text, TEXT_LENGTH))))
}

/// Lines in as few paragraphs as their length allows.
fn joined(lines: &[Line]) -> Vec<String> {
    let mut paragraphs: Vec<String> = Vec::new();
    for line in lines.iter().map(html_line) {
        match paragraphs.last_mut() {
            Some(last) if last.len() + line.len() < TEXT_LENGTH => {
                last.push_str("<br>");
                last.push_str(&line);
            }
            _ => paragraphs.push(line),
        }
    }
    paragraphs
}

/// A main fact has a line of its own, the others stand two side by side.
fn add_facts(widgets: &mut Vec<Value>, facts: &[Fact]) {
    let labelled = |fact: &Fact| {
        json!({ "decoratedText": { "topLabel": fact.title, "text": html_line(&fact.value), "wrapText": true } })
    };
    let flush = |widgets: &mut Vec<Value>, pair: &mut Vec<Value>| match pair.len() {
        0 => {}
        1 => widgets.append(pair),
        _ => {
            let columns: Vec<Value> = pair.drain(..).map(|fact| json!({ "widgets": [fact] })).collect();
            widgets.push(json!({ "columns": { "columnItems": columns } }));
        }
    };
    let mut pair = Vec::new();
    for fact in facts {
        if fact.primary {
            flush(widgets, &mut pair);
            widgets.push(labelled(fact));
        } else {
            pair.push(labelled(fact));
            if pair.len() == 2 {
                flush(widgets, &mut pair);
            }
        }
    }
    flush(widgets, &mut pair);
}

/// Cards have no table, so the columns are lined up in a code block.
fn table(headers: &[String], rows: &[Vec<Value>]) -> String {
    let cell = |value: &Value| {
        let text = match value {
            Value::Null => "NULL".to_owned(),
            value => str_of(value),
        };
        cut(&text.replace('\n', " "), CELL_LENGTH)
    };
    let header: Vec<String> = headers.to_vec();
    let rows: Vec<Vec<String>> = rows.iter().map(|row| row.iter().map(cell).collect()).collect();
    let widths: Vec<usize> = (0..header.len())
        .map(|column| once(&header).chain(&rows).map(|row| row[column].chars().count()).max().unwrap_or(0))
        .collect();
    let line = |row: &Vec<String>| {
        let cells: Vec<String> = row.iter().zip(&widths).map(|(cell, &width)| format!("{cell:<width$}")).collect();
        cells.join(" | ").trim_end().to_owned()
    };
    let rule: Vec<String> = widths.iter().map(|&width| "-".repeat(width)).collect();
    let lines: Vec<String> = once(line(&header)).chain(once(rule.join("-+-"))).chain(rows.iter().map(line)).collect();
    lines.join("\n")
}

fn html_line(line: &Line) -> String {
    let parts: Vec<String> = line.inlines.iter().map(html).collect();
    parts.join(line.sep)
}

fn html(inline: &Inline) -> String {
    match inline {
        // A webhook cannot mention people by name, so a name is only written.
        Inline::Text(text) | Inline::Mention(text) => safe(text),
        Inline::Bold(text) => format!("<b>{}</b>", safe(text)),
        Inline::Italic(text) => format!("<i>{}</i>", safe(text)),
        Inline::Icon(icon) => (*icon).to_owned(),
        Inline::Code(code) => format!("<code>{}</code>", safe(code)),
        Inline::Link { text, url } => {
            format!("<a href=\"{}\">{}</a>", escaped(url).replace('"', "&quot;"), safe(text))
        }
        Inline::Line(line) => html_line(line),
    }
}

fn safe(text: &str) -> String {
    escaped(&cut(text, TEXT_LENGTH)).replace('\n', "<br>")
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn cut(text: &str, length: usize) -> String {
    match text.chars().count() > length {
        true => text.chars().take(length - 3).chain("...".chars()).collect(),
        false => text.to_owned(),
    }
}

/// The card, without its last widgets if it is more than Google Chat takes.
fn fitted(mut widgets: Vec<Value>, title: &str) -> Value {
    let card = |widgets: &[Value]| {
        json!({
            "fallbackText": title,
            "cardsV2": [{ "cardId": "gannet", "card": { "sections": [{ "widgets": widgets }] } }],
        })
    };
    let fits = |message: &Value| message.to_string().len() <= BYTES;
    let whole = card(&widgets);
    if widgets.len() <= WIDGETS && fits(&whole) {
        return whole;
    }
    widgets.truncate(WIDGETS - 1);
    loop {
        let mut kept = widgets.clone();
        kept.push(paragraph("<i>The rest is left out: it is too long for Google Chat.</i>".into()));
        let message = card(&kept);
        if widgets.pop().is_none() || fits(&message) {
            return message;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widgets(message: &Value) -> &Vec<Value> {
        message["cardsV2"][0]["card"]["sections"][0]["widgets"].as_array().unwrap()
    }

    fn text(widget: &Value) -> &str {
        widget["textParagraph"]["text"].as_str().unwrap()
    }

    fn fact(title: &str, value: &str, primary: bool) -> Fact {
        let value = Line { inlines: vec![Inline::Text(value.into())], sep: " " };
        Fact { title: title.into(), value, primary }
    }

    #[test]
    fn writes_a_card_that_cannot_be_broken_by_its_own_text() {
        let body = Body {
            blocks: vec![
                Block::Header("Failure: a < b".into()),
                Block::Divider,
                Block::Facts(vec![
                    fact("Table", "db.main.people", true),
                    fact("Column", "email", false),
                    fact("Tags", "<none> & more", false),
                    fact("Owners", "@data-team", false),
                ]),
                Block::Code("select * from t where a <> 1".into()),
                Block::Table {
                    headers: vec!["email".into(), "n".into()],
                    rows: vec![vec![json!("a@example.com"), json!(2)], vec![Value::Null, json!(10)]],
                },
            ],
            color: Some(Color::Red),
        };
        let message = format(&body);
        assert_eq!(message["fallbackText"], "Failure: a < b");
        let widgets = widgets(&message);
        assert_eq!(text(&widgets[0]), "<font color=\"#d93025\"><b>Failure: a &lt; b</b></font>");
        assert_eq!(widgets[1], json!({ "divider": {} }));
        assert_eq!(widgets[2]["decoratedText"]["topLabel"], "Table");
        let columns = widgets[3]["columns"]["columnItems"].as_array().unwrap();
        assert_eq!(columns[1]["widgets"][0]["decoratedText"]["text"], "&lt;none&gt; &amp; more");
        assert_eq!(widgets[4]["decoratedText"]["topLabel"], "Owners", "a fact without a partner");
        assert_eq!(text(&widgets[5]), "<pre><code>select * from t where a &lt;&gt; 1</code></pre>");
        let table = "email         | n\n--------------+---\na@example.com | 2\nNULL          | 10";
        assert_eq!(text(&widgets[6]), format!("<pre><code>{table}</code></pre>"));
    }

    #[test]
    fn leaves_the_end_out_when_google_chat_would_refuse_it() {
        let blocks = |count: usize, length: usize| {
            let code = (0..count).map(|_| Block::Code("x".repeat(length)));
            let blocks = once(Block::Header("Error messages".into())).chain(code).collect();
            format(&Body { blocks, color: None })
        };
        assert_eq!(widgets(&blocks(5, 10)).len(), 6);
        for (message, kept) in [(blocks(200, 10), 100), (blocks(20, 5_000), 12)] {
            assert!(message.to_string().len() <= BYTES);
            assert_eq!(widgets(&message).len(), kept);
            assert!(text(widgets(&message).last().unwrap()).contains("The rest is left out"));
        }
    }
}
