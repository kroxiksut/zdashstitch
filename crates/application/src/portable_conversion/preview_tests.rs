// SPDX-License-Identifier: MIT OR Apache-2.0

#![allow(clippy::expect_used, clippy::unwrap_used)]

use serde_json::json;

use super::*;

fn preview_fixture(version: &str, clock_type: u16) -> VersionedDashboardSnapshot {
    VersionedDashboardSnapshot::from_adapter_raw(
        "synthetic-connection".into(),
        version.parse().expect("version"),
        json!({"dashboardid":"700", "name":"Source", "pages":[{
            "dashboard_pageid":"701", "name":"Page", "widgets":[{
                "widgetid":"7001", "type":"clock", "name":"Clock",
                "x":0, "y":0, "width":12, "height":4, "view_mode":0,
                "fields":[{"type":0,"name":"clock_type","value":clock_type}]
            }]
        }]}),
    )
    .expect("snapshot")
}

fn preview_observation(
    snapshot: &VersionedDashboardSnapshot,
) -> crate::offline_preview::SnapshotObservation {
    serde_json::from_value(json!({
        "version": snapshot.server_version().to_string(),
        "fingerprint": snapshot.storage_fingerprint(),
    }))
    .expect("observation")
}

fn converted_preview_page(
    version: &str,
    clock_type: u16,
) -> crate::offline_preview::ConvertedDraft {
    let snapshot = preview_fixture(version, clock_type);
    let bundle = convert_page(&snapshot, "701", "original".to_owned()).expect("conversion");
    with_preview_evidence(
        bundle,
        Some(&preview_observation(&snapshot)),
        &snapshot,
        &snapshot,
        Some("701"),
    )
}

#[test]
fn offline_preview_rejects_stale_base_and_locally_changed_source_settings() {
    let base = preview_fixture("8.0.0", 0);
    let changed = preview_fixture("8.0.0", 1);
    let observation = preview_observation(&base);
    let bundle = convert_page(&changed, "701", "original".to_owned()).expect("conversion");
    for observed in [&base, &changed] {
        assert!(
            with_preview_evidence(
                bundle.clone(),
                Some(&observation),
                observed,
                &changed,
                Some("701")
            )
            .preview
            .is_empty()
        );
    }
    assert!(
        with_preview_evidence(bundle, None, &changed, &changed, Some("701"))
            .preview
            .is_empty()
    );
}

#[test]
fn offline_preview_persists_locally_but_exports_v2_and_v3_without_evidence() {
    use crate::offline_dashboards::OfflineDashboardStore;
    use crate::offline_pages::OfflinePageStore;
    use crate::portable_import::{InspectedPackage, inspect_package};

    let root = tempfile::tempdir().expect("storage");
    let dir = root.path().to_owned();
    let page_store = OfflinePageStore::new(dir.clone());
    let dashboard_store = OfflineDashboardStore::new(dir);
    let page = page_store
        .save_converted(converted_preview_page("8.0.0", 1))
        .expect("save");
    assert_eq!(
        page_store
            .open(&page.local_id)
            .unwrap()
            .unwrap()
            .static_appearances
            .len(),
        1
    );

    let snapshot = preview_fixture("8.0.0", 1);
    let bundle = convert_dashboard(&snapshot, "original".to_owned()).expect("convert");
    let saved = dashboard_store
        .save_converted(with_preview_evidence(
            bundle,
            Some(&preview_observation(&snapshot)),
            &snapshot,
            &snapshot,
            None,
        ))
        .expect("save");
    assert_eq!(
        dashboard_store
            .page(&saved.local_id, "page-1")
            .unwrap()
            .unwrap()
            .static_appearances
            .len(),
        1
    );

    for bytes in [
        page_store.export_yaml(&page.local_id).unwrap().unwrap(),
        page_store.export_package(&page.local_id).unwrap().unwrap(),
        dashboard_store
            .export_yaml(&saved.local_id)
            .unwrap()
            .unwrap(),
        dashboard_store
            .export_package(&saved.local_id)
            .unwrap()
            .unwrap(),
    ] {
        let Ok(InspectedPackage::Typed(imported)) = inspect_package(&bytes) else {
            panic!("import")
        };
        match imported.project.kind {
            ProjectKind::Page => {
                let imported = page_store.save_imported(imported).unwrap();
                assert!(imported.view().unwrap().static_appearances.is_empty());
            }
            ProjectKind::Dashboard => {
                let imported = dashboard_store.save_imported(imported).unwrap();
                assert!(
                    dashboard_store
                        .page(&imported.local_id, "page-1")
                        .unwrap()
                        .unwrap()
                        .static_appearances
                        .is_empty()
                );
            }
        }
    }
}

#[test]
fn offline_preview_follows_library_forks_and_keeps_composed_pages_separate() {
    use crate::offline_dashboards::{CreateDashboard, OfflineDashboardStore, UpdateDashboard};
    use crate::offline_pages::OfflinePageStore;
    use crate::page_library::PageLibrary;

    let root = tempfile::tempdir().expect("storage");
    let dir = root.path().to_owned();
    let pages = OfflinePageStore::new(dir.clone());
    let dashboards = OfflineDashboardStore::new(dir.clone());
    let library = PageLibrary::new(dir);
    let digital = pages
        .save_converted(converted_preview_page("8.0.0", 1))
        .unwrap();
    let analog = pages
        .save_converted(converted_preview_page("8.0.0", 0))
        .unwrap();
    let without_evidence = pages.save_imported(digital.bundle.clone()).unwrap();
    let incompatible = pages
        .save_converted(converted_preview_page("7.4.16", 1))
        .unwrap();
    let item = library.save_draft(&analog.local_id).unwrap();
    let fork = library.take_page(&item.library_id).unwrap();
    let fork_view = pages.open(&fork.local_id).unwrap().unwrap();
    assert!(!fork_view.static_appearances.contains_key("widget-1"));
    assert_eq!(fork_view.static_appearances.len(), 1);
    let dashboard = dashboards
        .create(CreateDashboard {
            name: "Mixed".into(),
            page_ids: vec![
                digital.local_id.clone(),
                item.library_id.clone(),
                without_evidence.local_id.clone(),
            ],
            rotation: None,
        })
        .unwrap();
    for (page_id, setting) in [(&digital.local_id, 1), (&item.library_id, 0)] {
        let view = dashboards
            .page(&dashboard.local_id, page_id)
            .unwrap()
            .unwrap();
        let styles = serde_json::to_value(view.static_appearances).unwrap();
        assert_eq!(styles["widget-1"]["clock_type"], setting);
    }
    assert!(
        dashboards
            .page(&dashboard.local_id, &without_evidence.local_id)
            .unwrap()
            .unwrap()
            .static_appearances
            .is_empty()
    );
    let edited = dashboards
        .update(
            &dashboard.local_id,
            UpdateDashboard {
                expected_revision: dashboard.revision,
                name: "Reordered".into(),
                page_order: vec![item.library_id.clone(), digital.local_id.clone()],
                append_page_ids: vec![fork.local_id.clone()],
                rotation: None,
            },
        )
        .unwrap();
    assert_eq!(
        dashboards
            .page(&edited.local_id, &fork.local_id)
            .unwrap()
            .unwrap()
            .static_appearances
            .len(),
        1
    );
    let error = dashboards
        .create(CreateDashboard {
            name: "Incompatible".into(),
            page_ids: vec![digital.local_id, incompatible.local_id],
            rotation: None,
        })
        .unwrap_err();
    assert_eq!(error.code(), "offline_dashboard_sources_conflict");
}

#[test]
fn offline_preview_metadata_damage_and_changed_fields_degrade_without_losing_the_page() {
    let root = tempfile::tempdir().expect("storage");
    let store = crate::offline_pages::OfflinePageStore::new(root.path().to_owned());
    let page = store
        .save_converted(converted_preview_page("8.0.0", 1))
        .unwrap();
    let file = root.path().join("drafts/offline-pages/pages.json");
    let original: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let id = &page.local_id;
    assert_eq!(original["preview_evidence"][id][0]["version"], "8.0.0");
    assert!(
        original["pages"][0]["bundle"]
            .get("static_appearances")
            .is_none()
    );
    let mut malformed = original.clone();
    malformed["preview_evidence"] = json!(false);
    let mut changed_version = original.clone();
    changed_version["preview_evidence"][id][0]["version"] = json!("7.4.16");
    let mut unknown_version = original.clone();
    unknown_version["preview_evidence"][id][0]["version"] = json!("8.0.1");
    let mut duplicate = original.clone();
    let row = duplicate["preview_evidence"][id][0].clone();
    duplicate["preview_evidence"][id]
        .as_array_mut()
        .unwrap()
        .push(row);
    let mut stale_settings = original.clone();
    stale_settings["pages"][0]["bundle"]["project"]["root"]["widgets"][0]["fields"][0]["value"]["value"] =
        json!(0);
    let mut legacy = original.clone();
    legacy.as_object_mut().unwrap().remove("preview_evidence");
    for payload in [
        malformed,
        changed_version,
        unknown_version,
        duplicate,
        stale_settings,
        legacy,
    ] {
        std::fs::write(&file, serde_json::to_vec(&payload).unwrap()).unwrap();
        let view = store.open(id).unwrap().unwrap();
        assert!(view.static_appearances.is_empty(), "{payload}");
        assert_eq!(view.page.revision, page.revision);
    }
}

#[test]
fn offline_preview_survives_layout_edits_but_rejects_another_drafts_evidence() {
    use crate::offline_pages::{CreatePage, OfflinePageStore, UpdatePage, WidgetChoice};

    let root = tempfile::tempdir().expect("storage");
    let store = OfflinePageStore::new(root.path().to_owned());
    let copied = store
        .save_converted(converted_preview_page("8.0.0", 1))
        .unwrap();
    let edited = store
        .update(
            &copied.local_id,
            UpdatePage {
                expected_revision: copied.revision,
                confirmed_widget_removals: Vec::new(),
                page: CreatePage {
                    display_period: None,
                    name: "Moved clock".to_owned(),
                    evaluation_profile: None,
                    catalogs: Vec::new(),
                    roles: BTreeMap::new(),
                    widgets: vec![WidgetChoice::Preserved {
                        widget_id: "widget-1".to_owned(),
                        layout: Some(Layout::Fixed {
                            x: 2,
                            y: 1,
                            w: 12,
                            h: 4,
                        }),
                        patterns: BTreeMap::new(),
                        graph_rows: None,
                        graph_item_source_widget_id: None,
                        graph_period_source_widget_id: None,
                    }],
                },
            },
        )
        .unwrap();
    assert_eq!(
        store
            .open(&edited.local_id)
            .unwrap()
            .unwrap()
            .static_appearances
            .len(),
        1
    );
    let target = store.save_imported(edited.bundle).unwrap();
    let file = root.path().join("drafts/offline-pages/pages.json");
    let mut stored: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let mut transplanted = stored["preview_evidence"][&copied.local_id].clone();
    transplanted[0]["page_id"] = json!(target.local_id);
    stored["preview_evidence"][&target.local_id] = transplanted;
    std::fs::write(&file, serde_json::to_vec(&stored).unwrap()).unwrap();
    assert!(
        store
            .open(&target.local_id)
            .unwrap()
            .unwrap()
            .static_appearances
            .is_empty()
    );
}
