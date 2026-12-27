// SPDX-License-Identifier: MIT OR Apache-2.0

use roxmltree::Node;
use serde_json::{Map, Value};

use super::{Result, invalid};

fn member(name: &str) -> Option<&'static str> {
    match name {
        "dashboards" => Some("dashboard"),
        "pages" => Some("page"),
        "widgets" => Some("widget"),
        "fields" => Some("field"),
        _ => None,
    }
}

pub(super) fn read(root: Node<'_, '_>) -> Result<Value> {
    Ok(serde_json::json!({"zabbix_export": element(root)?}))
}

fn element(node: Node<'_, '_>) -> Result<Value> {
    let name = node.tag_name().name();
    let mut entries = Map::new();
    let mut items = Vec::new();
    let mut text = String::new();
    for child in node.children() {
        if child.is_text() {
            text.push_str(child.text().unwrap_or_default());
        } else if child.is_element() {
            let key = child.tag_name().name();
            if let Some(expected) = member(name) {
                if key != expected {
                    return Err(invalid());
                }
                items.push(element(child)?);
            } else if entries.insert(key.to_owned(), element(child)?).is_some() {
                return Err(invalid());
            }
        }
    }
    if member(name).is_some() || !entries.is_empty() {
        if !text.trim().is_empty() {
            return Err(invalid());
        }
    } else if name != "page"
        || node
            .parent_element()
            .is_none_or(|p| !p.has_tag_name("pages"))
    {
        return Ok(Value::String(text));
    } else if !text.trim().is_empty() {
        return Err(invalid());
    }
    if member(name).is_some() {
        Ok(Value::Array(items))
    } else {
        Ok(Value::Object(entries))
    }
}

// Tag names only come from the checked XML tree or constant property names.
// User edits are always text, including strings that look like XML markup.
fn emit(out: &mut String, name: &str, value: &Value) {
    out.push('<');
    out.push_str(name);
    out.push('>');
    match value {
        Value::Array(values) => {
            if let Some(tag) = member(name) {
                for item in values {
                    emit(out, tag, item);
                }
            }
        }
        Value::Object(map) => {
            for (key, child) in map {
                emit(out, key, child);
            }
        }
        Value::String(s) => {
            for c in s.chars() {
                match c {
                    '&' => out.push_str("&amp;"),
                    '<' => out.push_str("&lt;"),
                    '>' => out.push_str("&gt;"),
                    '\r' => out.push_str("&#13;"),
                    _ => out.push(c),
                }
            }
        }
        _ => unreachable!("checked XML node"),
    }
    out.push_str("</");
    out.push_str(name);
    out.push('>');
}

pub(super) fn write(doc: &Value) -> Vec<u8> {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    emit(&mut out, "zabbix_export", &doc["zabbix_export"]);
    out.into_bytes()
}
