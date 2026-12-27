// SPDX-License-Identifier: MIT OR Apache-2.0

//! Native global dashboard files. Keep the unprojected tree private. Only
//! explicit edits are replayed. Never accept arbitrary widget fields from the UI.

mod actions;
mod aggregation;
mod appearance;
mod gaps;
mod legend;
mod metric;
mod xml;
pub use actions::{FileAction, HostReference};
pub use aggregation::{Aggregate, Approximation, Grouping};
pub use appearance::{Axis, GraphStyle, SeriesColor};
pub use gaps::{DrawType, GapMode, GapSetting};
pub use legend::Legend;
pub use metric::{COLORS, ItemSource, MetricWidget};

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use zdashstitch_core::formats::{DashboardRotation, Page, strict};

use super::{ExportSyntax, ImportError, MAX_FILE_BYTES, check_nodes, xml::checked_document};

type Result<T> = std::result::Result<T, ImportError>;

fn invalid() -> ImportError {
    ImportError::new("dashboard_file_invalid")
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DashboardView {
    pub name: String,
    pub display_period: u32,
    pub auto_start: bool,
    pub pages: Vec<PageView>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PageView {
    pub known: bool,
    pub name: String,
    pub display_period: u32,
    pub widgets: Vec<WidgetView>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct WidgetView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legend: Option<Legend>,
    pub independent: bool,
    pub name: String,
    pub widget_type: String,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    #[serde(default)]
    pub hosts: Vec<HostReference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<GapSetting>,
}

fn parse(input: &[u8], syntax: ExportSyntax) -> Result<Value> {
    if input.len() > MAX_FILE_BYTES {
        return Err(ImportError::new("dashboard_file_size"));
    }
    let text = std::str::from_utf8(input).map_err(|_| invalid())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let doc = match syntax {
        ExportSyntax::Yaml => strict::yaml_value_from_str(text)?,
        ExportSyntax::Json => strict::json_value_from_str(text)?,
        ExportSyntax::Xml => xml::read(checked_document(text)?.root_element())?,
    };
    check_nodes(&doc)?;
    let export = &doc["zabbix_export"];
    if doc.as_object().map(|o| o.len()) != Some(1)
        || export.as_object().map(|o| o.len()) != Some(2)
        || export["version"] != "8.0"
        || export["dashboards"].as_array().is_none_or(Vec::is_empty)
    {
        return Err(invalid());
    }
    Ok(doc)
}

fn list<'a>(v: &'a Value, key: &str) -> Result<&'a [Value]> {
    match v.get(key) {
        None => Ok(&[]),
        Some(Value::Object(obj)) if obj.is_empty() => Ok(&[]),
        Some(Value::Array(a)) => Ok(a),
        _ => Err(invalid()),
    }
}

fn number(v: &Value, key: &str, default: u32) -> Result<u32> {
    match v.get(key) {
        None => Ok(default),
        Some(Value::String(s)) if s.bytes().all(|c| c.is_ascii_digit()) => {
            s.parse().map_err(|_| invalid())
        }
        Some(n) => n
            .as_u64()
            .and_then(|n| n.try_into().ok())
            .ok_or_else(invalid),
    }
}

fn title(v: &Value) -> Result<String> {
    if !v.is_object() {
        return Err(invalid());
    }
    v.get("name").map_or(Ok(String::new()), |s| {
        s.as_str().map(str::to_owned).ok_or_else(invalid)
    })
}

fn widget(v: &Value) -> Result<WidgetView> {
    let fields = list(v, "fields")?;
    for f in fields {
        if !f["type"].is_string() || !f["name"].is_string() || f["value"].is_null() {
            return Err(invalid());
        }
    }
    Ok(WidgetView {
        legend: legend::inspect(v, fields),
        independent: actions::independent(v),
        hosts: actions::references(v)?,
        gaps: gaps::inspect(v, fields),
        name: title(v)?,
        widget_type: v["type"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?
            .to_owned(),
        x: number(v, "x", 0)?,
        y: number(v, "y", 0)?,
        w: number(v, "width", 1)?,
        h: number(v, "height", 2)?,
    })
}

fn page(v: &Value) -> Result<PageView> {
    // PHP encodes an unnamed empty page as [] in a native JSON export.
    if v.as_array().is_some_and(Vec::is_empty) {
        return Ok(PageView {
            known: true,
            name: String::new(),
            display_period: 0,
            widgets: vec![],
        });
    }
    Ok(PageView {
        known: actions::known_page(v),
        name: title(v)?,
        display_period: number(v, "display_period", 0)?,
        widgets: list(v, "widgets")?
            .iter()
            .map(widget)
            .collect::<Result<_>>()?,
    })
}

fn dashboard(v: &Value) -> Result<DashboardView> {
    Ok(DashboardView {
        name: title(v)?,
        display_period: number(v, "display_period", 30)?,
        auto_start: match v.get("auto_start") {
            None => false,
            Some(a) if a == "YES" => true,
            Some(a) if a == "NO" => false,
            _ => return Err(invalid()),
        },
        pages: list(v, "pages")?.iter().map(page).collect::<Result<_>>()?,
    })
}

fn valid_name(s: &str) -> bool {
    s.chars().count() <= 255 && !s.chars().any(char::is_control)
}

fn validate(views: &[DashboardView]) -> Result<()> {
    let mut names = BTreeSet::new();
    for d in views {
        if d.name.trim().is_empty()
            || d.name.trim() != d.name
            || !valid_name(&d.name)
            || !names.insert(&d.name)
            || !DashboardRotation::valid_period(d.display_period)
        {
            return Err(invalid());
        }
        for p in &d.pages {
            if !valid_name(&p.name) || !Page::valid_display_period(p.display_period) {
                return Err(invalid());
            }
            let mut rows = [0u128; 64];
            for w in &p.widgets {
                if !valid_name(&w.name)
                    || !(1..=72).contains(&w.w)
                    || !(1..=64).contains(&w.h)
                    || w.x > 72 - w.w
                    || w.y > 64 - w.h
                {
                    return Err(invalid());
                }
                let bits = ((1u128 << w.w) - 1) << w.x;
                for row in &mut rows[w.y as usize..(w.y + w.h) as usize] {
                    if *row & bits != 0 {
                        return Err(invalid());
                    }
                    *row |= bits;
                }
            }
        }
    }
    Ok(())
}

fn projection(doc: &Value) -> Result<Vec<DashboardView>> {
    list(&doc["zabbix_export"], "dashboards")?
        .iter()
        .map(dashboard)
        .collect()
}

fn project(doc: &Value) -> Result<Vec<DashboardView>> {
    let views = projection(doc)?;
    validate(&views)?;
    Ok(views)
}

pub fn inspect(input: &[u8], syntax: ExportSyntax) -> Result<Vec<DashboardView>> {
    project(&parse(input, syntax)?)
}

fn set<T: PartialEq + ToString>(v: &mut Value, key: &str, before: T, after: T) {
    if before != after {
        v[key] = Value::String(after.to_string());
    }
}

fn patch(v: &mut Value, a: &DashboardView, b: &DashboardView) -> Result<()> {
    if a.pages.len() != b.pages.len() {
        return Err(invalid());
    }
    set(v, "name", &a.name, &b.name);
    set(v, "display_period", a.display_period, b.display_period);
    if a.auto_start != b.auto_start {
        v["auto_start"] = Value::from(if b.auto_start { "YES" } else { "NO" });
    }
    for (i, (a, b)) in a.pages.iter().zip(&b.pages).enumerate() {
        if a.known != b.known || a.widgets.len() != b.widgets.len() {
            return Err(invalid());
        }
        let p = &mut v["pages"][i];
        if a != b && p.as_array().is_some_and(Vec::is_empty) {
            *p = Value::Object(Default::default());
        }
        set(p, "name", &a.name, &b.name);
        set(p, "display_period", a.display_period, b.display_period);
        for (j, (a, b)) in a.widgets.iter().zip(&b.widgets).enumerate() {
            if a.widget_type != b.widget_type
                || a.hosts != b.hosts
                || a.independent != b.independent
            {
                return Err(invalid());
            }
            let w = &mut p["widgets"][j];
            gaps::patch(w, &a.gaps, &b.gaps)?;
            legend::patch(w, &a.legend, &b.legend)?;
            set(w, "name", &a.name, &b.name);
            set(w, "x", a.x, b.x);
            set(w, "y", a.y, b.y);
            set(w, "width", a.w, b.w);
            set(w, "height", a.h, b.h);
        }
    }
    Ok(())
}

/// Never materialize absent defaults during a no-op. Check the entire encoded
/// document, including all opaque fields, before handing it to the caller.
pub fn edited_copy(input: &[u8], syntax: ExportSyntax, edits: &[DashboardView]) -> Result<Vec<u8>> {
    apply_edits(input, syntax, edits, &[])
}

pub fn apply_edits(
    input: &[u8],
    syntax: ExportSyntax,
    edits: &[DashboardView],
    actions: &[FileAction],
) -> Result<Vec<u8>> {
    let mut doc = parse(input, syntax)?;
    if actions.len() > 64 {
        return Err(invalid());
    }
    let original = project(&doc)?;
    for action in actions {
        action.apply(&mut doc)?;
    }
    // Copies may temporarily overlap. Validate the final placement below.
    let before = if actions.is_empty() {
        original
    } else {
        projection(&doc)?
    };
    if before.len() != edits.len() {
        return Err(invalid());
    }
    if actions.is_empty() && before == edits {
        return Ok(input.to_vec());
    }
    validate(edits)?;
    for (index, (a, b)) in before.iter().zip(edits).enumerate() {
        patch(&mut doc["zabbix_export"]["dashboards"][index], a, b)?;
    }
    let output = match syntax {
        ExportSyntax::Yaml => strict::yaml_to_string(&doc)?.into_bytes(),
        ExportSyntax::Json => serde_json::to_vec(&doc).map_err(|_| invalid())?,
        ExportSyntax::Xml => xml::write(&doc),
    };
    let checked = parse(&output, syntax)?;
    if doc != checked || project(&checked)? != edits {
        return Err(invalid());
    }
    Ok(output)
}
