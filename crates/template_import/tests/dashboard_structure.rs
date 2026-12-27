// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::json;
use zdashstitch_template_import::{
    ExportSyntax::{Json, Xml, Yaml},
    dashboard_file::{FileAction::*, apply_edits, inspect},
};

#[test]
fn copies_keep_fields_through_ordered_actions_in_each_format()
-> Result<(), Box<dyn std::error::Error>> {
    for (syntax, input) in [
        (
            Json,
            include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.json")
                .as_slice(),
        ),
        (
            Yaml,
            include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.yaml")
                .as_slice(),
        ),
        (
            Xml,
            include_bytes!("../../../fixtures/zabbix/8.0/dashboard-export-synthetic.xml")
                .as_slice(),
        ),
    ] {
        let mut v = inspect(input, syntax)?;
        let pages = &mut v[0].pages;
        let mut duplicate = pages[0].clone();
        duplicate.name = "Copy".into();
        duplicate.widgets.remove(0);
        let mut added = duplicate.clone();
        added.name = "New".into();
        added.widgets[0].x = 0;
        let mut clock = pages[0].widgets[0].clone();
        clock.x = 30;
        added.widgets.push(clock);
        pages.push(duplicate);
        pages.push(added);
        for p in pages {
            for w in &mut p.widgets {
                for r in &mut w.hosts {
                    r.host = "Pilot".into();
                }
            }
        }
        let actions = [
            CopyPage {
                dashboard: 0,
                page: 0,
            },
            RemoveWidget {
                dashboard: 0,
                page: 1,
                widget: 0,
            },
            AddPage { dashboard: 0 },
            CopyWidget {
                dashboard: 0,
                page: 1,
                widget: 0,
                target_page: 2,
            },
            AddClock {
                dashboard: 0,
                page: 2,
            },
            CopyPage {
                dashboard: 0,
                page: 2,
            },
            RemovePage {
                dashboard: 0,
                page: 3,
            },
            ReplaceHost {
                dashboard: 0,
                from: "synthetic".into(),
                to: "Pilot".into(),
            },
        ];
        let bytes = apply_edits(input, syntax, &v, &actions)?;
        assert_eq!(inspect(&bytes, syntax)?, v);
        assert_eq!(
            std::str::from_utf8(&bytes)?
                .matches("example.count[1]")
                .count(),
            3
        );
        v[0].pages[2].widgets[1].x = 29;
        assert!(apply_edits(input, syntax, &v, &actions).is_err());
    }
    Ok(())
}

#[test]
fn cannot_copy_or_delete_references_plugins_or_unrecognized_settings()
-> Result<(), Box<dyn std::error::Error>> {
    for widget in [
        json!({"type":"item","fields":[{"type":"STRING","name":"reference","value":"ABCDE"}]}),
        json!({"type":"clock","fields":[{"type":"STRING","name":"itemid._reference","value":"ABCDE._itemid"}]}),
        json!({"type":"future"}),
        json!({"type":"clock","extension":"opaque"}),
    ] {
        let input = serde_json::to_vec(
            &json!({"zabbix_export":{"version":"8.0","dashboards":[{"name":"A","pages":[{"widgets":[widget]},{}]}]}}),
        )?;
        let original = inspect(&input, Json)?;
        assert!(!original[0].pages[0].widgets[0].independent);
        let mut v = original.clone();
        let pages = &mut v[0].pages;
        pages.push(pages[0].clone());
        assert!(
            apply_edits(
                &input,
                Json,
                &v,
                &[CopyPage {
                    dashboard: 0,
                    page: 0
                }]
            )
            .is_err()
        );
        let mut v = original.clone();
        v[0].pages.remove(0);
        assert!(
            apply_edits(
                &input,
                Json,
                &v,
                &[RemovePage {
                    dashboard: 0,
                    page: 0
                }]
            )
            .is_err()
        );
        let mut v = original.clone();
        v[0].pages[1].widgets = original[0].pages[0].widgets.clone();
        assert!(
            apply_edits(
                &input,
                Json,
                &v,
                &[CopyWidget {
                    dashboard: 0,
                    page: 0,
                    widget: 0,
                    target_page: 1
                }]
            )
            .is_err()
        );
        let mut v = original;
        v[0].pages[0].widgets.clear();
        assert!(
            apply_edits(
                &input,
                Json,
                &v,
                &[RemoveWidget {
                    dashboard: 0,
                    page: 0,
                    widget: 0
                }]
            )
            .is_err()
        );
    }
    Ok(())
}

#[test]
fn last_page_invalid_index_and_action_limits_are_checked() -> Result<(), Box<dyn std::error::Error>>
{
    let input = br#"{"zabbix_export":{"version":"8.0","dashboards":[{"name":"D","pages":[[]]}]}}"#;
    let mut v = inspect(input, Json)?;
    v[0].pages.clear();
    assert!(
        apply_edits(
            input,
            Json,
            &v,
            &[RemovePage {
                dashboard: 0,
                page: 0
            }]
        )
        .is_err()
    );
    assert!(
        apply_edits(
            input,
            Json,
            &v,
            &[RemovePage {
                dashboard: 0,
                page: usize::MAX
            }]
        )
        .is_err()
    );
    let v = inspect(input, Json)?;
    let actions: Vec<_> = (0..33)
        .flat_map(|_| {
            [
                AddPage { dashboard: 0 },
                RemovePage {
                    dashboard: 0,
                    page: 1,
                },
            ]
        })
        .collect();
    assert!(apply_edits(input, Json, &v, &actions).is_err());
    let mut v = v;
    let page = v[0].pages[0].clone();
    v[0].pages.resize(51, page);
    let actions: Vec<_> = (0..50).map(|_| AddPage { dashboard: 0 }).collect();
    assert!(apply_edits(input, Json, &v, &actions).is_err());
    Ok(())
}
