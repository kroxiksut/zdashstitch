// SPDX-License-Identifier: MIT OR Apache-2.0

use super::{Result, invalid, list};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct HostReference {
    pub host: String,
    pub field: String,
    pub supported: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum FileAction {
    // Only the application can resolve a catalog selection into native items.
    #[serde(skip)]
    AddMetric {
        dashboard: usize,
        page: usize,
        widget: super::MetricWidget,
        sources: Vec<super::ItemSource>,
    },
    AddPage {
        dashboard: usize,
    },
    CopyPage {
        dashboard: usize,
        page: usize,
    },
    RemovePage {
        dashboard: usize,
        page: usize,
    },
    AddClock {
        dashboard: usize,
        page: usize,
    },
    CopyWidget {
        dashboard: usize,
        page: usize,
        widget: usize,
        target_page: usize,
    },
    RemoveWidget {
        dashboard: usize,
        page: usize,
        widget: usize,
    },
    ReplaceHost {
        dashboard: usize,
        from: String,
        to: String,
    },
}

pub(super) fn valid_host(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name.trim() == name
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b" ._-".contains(&c))
}

fn known_field(widget: &str, ty: &str, field: &str) -> bool {
    let index = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    match (widget, ty, field) {
        ("item" | "itemcard" | "gauge" | "clock", "ITEM", "itemid.0" | "itemid")
        | ("graph", "GRAPH", "graphid.0" | "graphid")
        | ("graph", "ITEM", "itemid.0" | "itemid")
        | ("hostcard", "HOST", "hostid.0" | "hostid") => true,
        ("svggraph" | "piechart", "ITEM", name) => {
            matches!(name.split('.').collect::<Vec<_>>().as_slice(),
                ["ds",n,"itemids",m] if index(n)&&index(m))
        }
        (
            "tophosts" | "problems" | "hostnavigator" | "itemnavigator" | "hostavail",
            "HOST",
            name,
        ) => name.strip_prefix("hostids.").is_some_and(index),
        _ => false,
    }
}

fn reference(widget: &str, f: &Value) -> Option<HostReference> {
    let value = &f["value"];
    let host = value["host"].as_str()?;
    let field = f["name"].as_str()?;
    let ty = f["type"].as_str()?;
    let count = value.as_object()?.len();
    let shape = match ty {
        "HOST" => count == 1,
        "ITEM" => count == 2 && value["key"].as_str().is_some_and(|s| !s.is_empty()),
        "GRAPH" => count == 2 && value["name"].as_str().is_some_and(|s| !s.is_empty()),
        _ => false,
    };
    Some(HostReference {
        host: host.to_owned(),
        field: field.to_owned(),
        supported: shape
            && valid_host(host)
            && known_field(widget, ty, field)
            && f.as_object()?.len() == 3,
    })
}

pub(super) fn references(widget: &Value) -> Result<Vec<HostReference>> {
    let ty = widget["type"].as_str().ok_or_else(invalid)?;
    Ok(list(widget, "fields")?
        .iter()
        .filter_map(|f| reference(ty, f))
        .collect())
}

fn replace_host(d: &mut Value, from: &str, to: &str) -> Result<()> {
    if !valid_host(from) || !valid_host(to) || from == to {
        return Err(invalid());
    }
    let mut matched = false;
    for p in d
        .get_mut("pages")
        .and_then(Value::as_array_mut)
        .ok_or_else(invalid)?
    {
        for w in p
            .get_mut("widgets")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let ty = w["type"].as_str().ok_or_else(invalid)?.to_owned();
            for f in w
                .get_mut("fields")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                if f["value"]["host"] != from {
                    continue;
                }
                if !reference(&ty, f).is_some_and(|r| r.supported) {
                    return Err(invalid());
                }
                f["value"]["host"] = Value::from(to);
                matched = true;
            }
        }
    }
    if !matched {
        return Err(invalid());
    }
    Ok(())
}

// A producer's reference and a consumer's *_reference are both page-local.
// Never duplicate their identifiers or remove an endpoint behind the user's back.
pub(super) fn independent(w: &Value) -> bool {
    matches!(
        w["type"].as_str(),
        Some("item" | "itemcard" | "clock" | "graph" | "svggraph" | "gauge" | "piechart")
    ) && w.as_object().is_some_and(|obj| {
        obj.keys().all(|k| {
            matches!(
                k.as_str(),
                "type" | "name" | "x" | "y" | "width" | "height" | "hide_header" | "fields"
            )
        })
    }) && list(w, "fields").is_ok_and(|fields| {
        fields.iter().all(|f| {
            f["name"].as_str().is_some_and(|s| !s.contains("reference"))
                && f.as_object().is_some_and(|o| o.len() == 3)
                && (f["value"].is_string()
                    || f["value"].is_number()
                    || w["type"]
                        .as_str()
                        .and_then(|ty| reference(ty, f))
                        .is_some_and(|r| r.supported))
        })
    })
}

pub(super) fn known_page(p: &Value) -> bool {
    p.as_array().is_some_and(Vec::is_empty)
        || p.as_object().is_some_and(|o| {
            o.keys()
                .all(|k| matches!(k.as_str(), "name" | "display_period" | "widgets"))
        })
}

fn children<'a>(parent: &'a mut Value, key: &str) -> Result<&'a mut Vec<Value>> {
    if parent.as_array().is_some_and(Vec::is_empty) {
        *parent = json!({});
    }
    if parent.get(key).is_none() || parent[key].as_object().is_some_and(|m| m.is_empty()) {
        parent[key] = json!([]);
    }
    parent[key].as_array_mut().ok_or_else(invalid)
}

fn widgets(pages: &mut [Value], page: usize) -> Result<&mut Vec<Value>> {
    children(pages.get_mut(page).ok_or_else(invalid)?, "widgets")
}

impl FileAction {
    pub(super) fn apply(&self, doc: &mut Value) -> Result<()> {
        let dashboards = doc["zabbix_export"]["dashboards"]
            .as_array_mut()
            .ok_or_else(invalid)?;
        let dashboard = match self {
            Self::ReplaceHost {
                dashboard,
                from,
                to,
            } => {
                return replace_host(
                    dashboards.get_mut(*dashboard).ok_or_else(invalid)?,
                    from,
                    to,
                );
            }
            Self::AddPage { dashboard }
            | Self::CopyPage { dashboard, .. }
            | Self::RemovePage { dashboard, .. }
            | Self::AddClock { dashboard, .. }
            | Self::AddMetric { dashboard, .. }
            | Self::CopyWidget { dashboard, .. }
            | Self::RemoveWidget { dashboard, .. } => *dashboard,
        };
        let pages = children(dashboards.get_mut(dashboard).ok_or_else(invalid)?, "pages")?;
        match *self {
            Self::AddPage { .. } => pages.push(json!({})),
            Self::CopyPage { page, .. } | Self::RemovePage { page, .. } => {
                let p = pages.get(page).ok_or_else(invalid)?;
                if !known_page(p) || !list(p, "widgets")?.iter().all(independent) {
                    return Err(invalid());
                }
                if matches!(self, Self::CopyPage { .. }) {
                    pages.push(p.clone());
                } else if pages.len() > 1 {
                    pages.remove(page);
                } else {
                    return Err(invalid());
                }
            }
            Self::AddClock { page, .. } => {
                widgets(pages, page)?.push(json!({"type":"clock","width":"12","height":"4"}))
            }
            Self::AddMetric {
                page,
                widget,
                ref sources,
                ..
            } => {
                widgets(pages, page)?.push(widget.encode(sources)?);
            }
            Self::CopyWidget { page, widget, .. } | Self::RemoveWidget { page, widget, .. } => {
                let source = widgets(pages, page)?;
                let w = source
                    .get(widget)
                    .filter(|w| independent(w))
                    .ok_or_else(invalid)?;
                if let Self::CopyWidget { target_page, .. } = *self {
                    let copy = w.clone();
                    widgets(pages, target_page)?.push(copy);
                } else {
                    source.remove(widget);
                }
            }
            Self::ReplaceHost { .. } => return Err(invalid()),
        }
        if pages.len() > 50 {
            return Err(invalid());
        }
        if matches!(self, Self::CopyPage { .. } | Self::CopyWidget { .. }) {
            super::check_nodes(doc)?;
            // Bound intermediate clones even when later actions remove them.
            if serde_json::to_vec(doc).map_err(|_| invalid())?.len() > 2 * super::MAX_FILE_BYTES {
                return Err(invalid());
            }
        }
        Ok(())
    }
}
