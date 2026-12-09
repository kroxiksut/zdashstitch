// SPDX-License-Identifier: MIT OR Apache-2.0

use serde::Serialize;
use serde_json::Value;

const MAX_FIELDS: usize = 512;
const MAX_COLUMNS: usize = 16;

/// Display settings explicitly present in a saved widget. Never used for writes.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StaticWidgetAppearance {
    show_header: Option<bool>,
    #[serde(flatten)]
    settings: StaticWidgetSettings,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum StaticWidgetSettings {
    Clock {
        clock_type: Option<u16>,
        time_type: Option<u16>,
        time_format: Option<u16>,
        time_seconds: Option<bool>,
    },
    Hostavail {
        layout: Option<u16>,
        only_totals: Option<bool>,
    },
    Problems {
        show: Option<u16>,
        show_tags: Option<u16>,
        show_timeline: Option<bool>,
        row_limit: Option<u16>,
    },
    Problemsbysv {
        show_type: Option<u16>,
        layout: Option<u16>,
    },
    Systeminfo {
        info_type: Option<u16>,
        show_update_details: Option<bool>,
    },
    Tophosts {
        order: Option<u16>,
        row_limit: Option<u16>,
        column_titles: Vec<Option<ColumnTitle>>,
        column_titles_partial: bool,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ColumnTitle {
    HostName,
    Processes,
    Utilization,
}

pub(crate) fn project(widget: &Value, server_version: &str) -> Option<StaticWidgetAppearance> {
    // The projected subset has the same field names, types and values in
    // 7.4.16 and 8.0.0. Another adapter requires independent confirmation.
    if !matches!(server_version, "7.4.16" | "8.0.0") {
        return None;
    }

    let fields = widget
        .get("fields")
        .and_then(Value::as_array)
        .filter(|fields| fields.len() <= MAX_FIELDS)
        .map_or(&[][..], Vec::as_slice);
    let integer = |name, min, max| {
        let value = unsigned(unique_value(fields, name, 0)?)?;
        (min..=max).contains(&value).then_some(value)
    };
    let flag = |name| integer(name, 0, 1).map(|value| value == 1);
    let layout = || integer("layout", 0, 1);
    let show_header = match widget.get("view_mode").and_then(unsigned) {
        Some(0) => Some(true),
        Some(1) => Some(false),
        _ => None,
    };
    let (settings, has_settings) = match widget.get("type")?.as_str()? {
        "clock" => {
            let clock_type = integer("clock_type", 0, 1);
            let time_type = integer("time_type", 0, 2);
            let time_format = integer("time_format", 0, 1);
            let time_seconds = flag("time_sec");
            (
                StaticWidgetSettings::Clock {
                    clock_type,
                    time_type,
                    time_format,
                    time_seconds,
                },
                clock_type.or(time_type).or(time_format).is_some() || time_seconds.is_some(),
            )
        }
        "hostavail" => {
            let layout = layout();
            let only_totals = flag("only_totals");
            (
                StaticWidgetSettings::Hostavail {
                    layout,
                    only_totals,
                },
                layout.is_some() || only_totals.is_some(),
            )
        }
        "problems" => {
            let show = integer("show", 1, 3);
            let show_tags = integer("show_tags", 0, 3);
            let show_timeline = flag("show_timeline");
            let row_limit = integer("show_lines", 1, 100);
            (
                StaticWidgetSettings::Problems {
                    show,
                    show_tags,
                    show_timeline,
                    row_limit,
                },
                show.or(show_tags).or(row_limit).is_some() || show_timeline.is_some(),
            )
        }
        "problemsbysv" => {
            let show_type = integer("show_type", 0, 1);
            let layout = layout();
            (
                StaticWidgetSettings::Problemsbysv { show_type, layout },
                show_type.or(layout).is_some(),
            )
        }
        "systeminfo" => {
            let info_type = integer("info_type", 0, 1);
            let show_update_details = flag("show_software_update_check_details");
            (
                StaticWidgetSettings::Systeminfo {
                    info_type,
                    show_update_details,
                },
                info_type.is_some() || show_update_details.is_some(),
            )
        }
        "tophosts" => {
            let mut column_titles: Vec<_> = (0..MAX_COLUMNS)
                .map(|index| {
                    let name = format!("columns.{index}.name");
                    column_title(unique_value(fields, &name, 1)?.as_str()?)
                })
                .collect();
            column_titles.truncate(
                column_titles
                    .iter()
                    .rposition(Option::is_some)
                    .map_or(0, |index| index + 1),
            );
            let column_names = fields
                .iter()
                .filter_map(|field| field.get("name")?.as_str())
                .filter(|name| is_column_name(name))
                .count();
            let column_titles_partial = column_titles.iter().any(Option::is_none)
                || column_titles.iter().flatten().count() != column_names;
            let order = integer("order", 2, 3);
            let row_limit = integer("show_lines", 1, 1000);
            let has_settings = order.or(row_limit).is_some() || column_names > 0;
            (
                StaticWidgetSettings::Tophosts {
                    order,
                    row_limit,
                    column_titles,
                    column_titles_partial,
                },
                has_settings,
            )
        }
        _ => return None,
    };
    (has_settings || show_header.is_some()).then_some(StaticWidgetAppearance {
        show_header,
        settings,
    })
}

fn unique_value<'a>(fields: &'a [Value], name: &str, kind: u16) -> Option<&'a Value> {
    let mut matching = fields
        .iter()
        .filter(|field| field.get("name").and_then(Value::as_str) == Some(name));
    let field = matching.next()?;
    if matching.next().is_some() || field.get("type").and_then(unsigned) != Some(kind) {
        return None;
    }
    field.get("value")
}

fn unsigned(value: &Value) -> Option<u16> {
    if let Some(number) = value.as_u64() {
        return u16::try_from(number).ok();
    }
    let text = value.as_str()?;
    if text.len() > 5
        || (text.starts_with('0') && text.len() > 1)
        || !text.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    text.parse().ok()
}

fn column_title(value: &str) -> Option<ColumnTitle> {
    // Fixed headings from the distribution. Do not copy arbitrary names
    // (including short, well-formed names that could carry secrets).
    match value {
        "Host name" => Some(ColumnTitle::HostName),
        "Processes" => Some(ColumnTitle::Processes),
        "Utilization" => Some(ColumnTitle::Utilization),
        _ => None,
    }
}

fn is_column_name(name: &str) -> bool {
    let Some(index) = name
        .strip_prefix("columns.")
        .and_then(|name| name.strip_suffix(".name"))
    else {
        return false;
    };
    !index.is_empty()
        && (index.len() == 1 || !index.starts_with('0'))
        && index.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn body(widget: &Value, version: &str) -> Value {
        serde_json::to_value(project(widget, version))
            .unwrap_or_else(|error| panic!("static preview: {error}"))
    }

    #[test]
    fn static_widget_settings_require_exact_verified_versions_and_valid_values() {
        let clock = json!({"type":"clock", "view_mode":"1", "fields":[
            {"type":0,"name":"clock_type","value":"0"},
            {"type":"0","name":"time_type","value":2},
            {"type":1,"name":"time_format","value":"0"},
            {"type":0,"name":"time_sec","value":0},
            {"type":4,"name":"itemid.0","value":"987654321"}
        ]});
        for version in ["7.4.16", "8.0.0"] {
            assert_eq!(
                body(&clock, version),
                json!({
                    "kind":"clock","show_header":false,"clock_type":0,
                    "time_type":2,"time_format":null,"time_seconds":false
                })
            );
        }
        for version in ["7.4.15", "8.0", "8.0.1", "8.2.0"] {
            assert!(project(&clock, version).is_none());
        }
        assert!(project(&json!({"type":"vendor.clock","view_mode":0}), "8.0.0").is_none());
        assert!(project(&json!({"type":"clock","view_mode":2,"fields":[]}), "8.0.0").is_none());

        let problems = json!({"type":"problems", "view_mode":"0", "fields":[
            {"type":0, "name":"show", "value":3},
            {"type":1, "name":"show", "value":"3"},
            {"type":0, "name":"show_tags", "value":"0"},
            {"type":0, "name":"show_timeline", "value":"01"},
            {"type":0, "name":"show_lines", "value":101}
        ]});
        assert_eq!(
            body(&problems, "8.0.0"),
            json!({
                "kind":"problems","show_header":true,"show":null,
                "show_tags":0,"show_timeline":null,"row_limit":null
            })
        );
    }

    #[test]
    fn static_widget_top_host_headings_are_bounded_and_keep_column_positions() {
        let hosts = json!({"type":"tophosts", "view_mode":9, "fields":[
            {"type":0,"name":"order","value":3},
            {"type":0,"name":"show_lines","value":1000},
            {"type":1,"name":"columns.0.name","value":"Host name"},
            {"type":1,"name":"columns.1.name","value":"Secret hunter2"},
            {"type":1,"name":"columns.2.name","value":"Processes"},
            {"type":1,"name":"columns.3.name","value":"Utilization"},
            {"type":1,"name":"columns.3.name","value":"Utilization"},
            {"type":1,"name":"columns.16.name","value":"Utilization"},
            {"type":1,"name":"columns.2.item","value":"SAMPLE._itemid"}
        ]});
        assert_eq!(
            body(&hosts, "8.0.0"),
            json!({
                "kind":"tophosts","show_header":null,"order":3,"row_limit":1000,
                "column_titles":["host_name",null,"processes"],"column_titles_partial":true
            })
        );
        let oversized = json!({"type":"tophosts","fields":vec![json!({
            "type":0,"name":"show_lines","value":1
        }); MAX_FIELDS + 1]});
        assert!(project(&oversized, "8.0.0").is_none());
    }
}
