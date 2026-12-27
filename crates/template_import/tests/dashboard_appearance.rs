// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::{Value, json};
use zdashstitch_template_import::{
    ExportSyntax::Json,
    dashboard_file::{Axis, edited_copy, inspect},
};

fn graph() -> Value {
    json!({"zabbix_export":{"version":"8.0","dashboards":[{"name":"Example","pages":[{
        "widgets":[{"type":"svggraph","fields":[
            {"type":"STRING","name":"ds.1.items.0","value":"CPU*"},
            {"type":"STRING","name":"ds.1.color","value":"ba3099"},
            {"type":"INTEGER","name":"ds.0.dataset_type","value":"0"},
            {"type":"ITEM","name":"ds.0.itemids.1","value":{"host":"B","key":"demo"}},
            {"type":"STRING","name":"ds.0.color.1","value":"14005F"},
            {"type":"ITEM","name":"ds.0.itemids.0","value":{"host":"A","key":"demo"}},
            {"type":"STRING","name":"ds.0.color.0","value":"44AB22"},
            {"type":"INTEGER","name":"ds.0.width","value":"10"},
            {"type":"INTEGER","name":"ds.0.axisy","value":"1"},
            {"type":"STRING","name":"time_period._reference","value":"ABCDE._timeperiod"},
            {"type":"STRING","name":"ds.0.future","value":"keep"}
        ]}]
    }]}]}})
}

fn fields(doc: &mut Value) -> &mut Value {
    &mut doc["zabbix_export"]["dashboards"][0]["pages"][0]["widgets"][0]["fields"]
}

#[test]
fn patterns_and_direct_rows_keep_distinct_colors_and_scales()
-> Result<(), Box<dyn std::error::Error>> {
    let mut doc = graph();
    let raw = serde_json::to_vec(&doc)?;
    let mut edit = inspect(&raw, Json)?;
    assert_eq!(edited_copy(&raw, Json, &edit)?, raw);
    let sets = &mut edit[0].pages[0].widgets[0].gaps;
    assert_eq!(sets[0].style.colors[0].value, "44AB22");
    assert_eq!(sets[0].style.colors[1].row, Some(1));
    assert_eq!(sets[1].style.colors[0].row, None);
    assert_eq!(sets[0].style.axis, Axis::Right);
    assert_eq!(sets[1].style.width, 1);
    assert_eq!(sets[1].style.transparency, 5);
    sets[0].style.colors[1].value = "AABBCC".into();
    sets[0].style.axis = Axis::Left;
    sets[0].style.width = 0;
    sets[1].style.colors[0].value = "0199C0".into();
    sets[1].style.transparency = 10;
    let copy = edited_copy(&raw, Json, &edit)?;
    assert_eq!(inspect(&copy, Json)?, edit);
    let f = fields(&mut doc);
    f[4]["value"] = json!("AABBCC");
    f[8]["value"] = json!("0");
    f[7]["value"] = json!("0");
    f[1]["value"] = json!("0199C0");
    f.as_array_mut()
        .ok_or("fields")?
        .push(json!({"type":"INTEGER","name":"ds.1.transparency","value":"10"}));
    assert_eq!(serde_json::from_slice::<Value>(&copy)?, doc);
    Ok(())
}

#[test]
fn rejects_injected_color_targets_and_invalid_values() -> Result<(), Box<dyn std::error::Error>> {
    let raw = serde_json::to_vec(&graph())?;
    for case in 0..7 {
        let mut edit = inspect(&raw, Json)?;
        let style = &mut edit[0].pages[0].widgets[0].gaps[0].style;
        match case {
            0 => style.width = 11,
            1 => style.transparency = 11,
            2 => style.colors[0].value = "#AABBCC".into(),
            3 => style.colors[1].value = "ZZZZZZ".into(),
            4 => style.colors[0].row = None,
            5 => style.colors.swap(0, 1),
            _ => style.colors.clear(),
        }
        assert!(edited_copy(&raw, Json, &edit).is_err());
    }
    Ok(())
}

#[test]
fn ambiguous_or_unknown_styles_stay_opaque() -> Result<(), Box<dyn std::error::Error>> {
    for (name, value) in [
        ("width", "2"),
        ("transparency", "11"),
        ("axisy", "2"),
        ("color.0", "123"),
    ] {
        let mut doc = graph();
        fields(&mut doc)
            .as_array_mut()
            .ok_or("fields")?
            .push(json!({
                "type":"INTEGER", "name":format!("ds.0.{name}"), "value":value
            }));
        let raw = serde_json::to_vec(&doc)?;
        let mut edit = inspect(&raw, Json)?;
        let sets = &mut edit[0].pages[0].widgets[0].gaps;
        assert_eq!(sets.len(), 1);
        assert_eq!(sets[0].dataset, 1);
        sets[0].style.colors[0].value = "000000".into();
        fields(&mut doc)[1]["value"] = json!("000000");
        assert_eq!(
            serde_json::from_slice::<Value>(&edited_copy(&raw, Json, &edit)?)?,
            doc
        );
    }
    Ok(())
}
