// SPDX-License-Identifier: MIT OR Apache-2.0

//! In-memory preparation of untrusted portable packages. No local storage or
//! catalogue registration takes place at this stage.

use crate::compatibility::project_evaluation_profile;
use serde::Serialize;
use zdashstitch_core::formats::{
    MAX_FILE_BYTES, TypedPortableBundle, TypedProject, from_yaml_str, read_typed_package_bytes,
};

#[derive(Serialize)]
pub struct ImportCompatibility {
    pub knowledge: &'static str,
    pub calculated: Option<zdashstitch_core::VersionRange>,
    pub declared_outside_registry: bool,
}

/// Registry-derived estimate only; it does not prove server capabilities.
pub fn compatibility(project: &TypedProject) -> ImportCompatibility {
    let Some(profile) = project_evaluation_profile(project) else {
        return ImportCompatibility {
            knowledge: "unknown",
            calculated: None,
            declared_outside_registry: false,
        };
    };
    let report = crate::analyze_project_compatibility(project, &profile.widget_capabilities());
    let pages: Vec<_> = match &project.root {
        zdashstitch_core::formats::ProjectRoot::Page(page) => vec![page],
        zdashstitch_core::formats::ProjectRoot::Dashboard(dashboard) => {
            dashboard.pages.iter().collect()
        }
    };
    let has_unknown = pages
        .iter()
        .flat_map(|page| &page.widgets)
        .any(|widget| match widget {
            zdashstitch_core::formats::Widget::Zabbix {
                registry_state,
                fields,
                ..
            } => {
                *registry_state == zdashstitch_core::formats::RegistryState::Unknown
                    || fields.iter().any(|field| {
                        field.registry_state == zdashstitch_core::formats::RegistryState::Unknown
                    })
            }
            _ => false,
        });
    let knowledge = match report.knowledge {
        crate::CompatibilityKnowledge::Known => "known",
        crate::CompatibilityKnowledge::Unknown => "unknown",
        crate::CompatibilityKnowledge::Incompatible => "incompatible",
    };
    let knowledge = if has_unknown && knowledge == "known" {
        "unknown"
    } else {
        knowledge
    };
    let calculated = if knowledge == "known" {
        report.calculated
    } else {
        None
    };
    let declared_outside_registry = calculated.as_ref().is_some_and(|range| {
        project.declared_compatibility.minimum < range.minimum
            || range.maximum_exclusive.as_ref().is_some_and(|max| {
                project
                    .declared_compatibility
                    .maximum_exclusive
                    .as_ref()
                    .is_none_or(|declared| declared > max)
            })
    });
    ImportCompatibility {
        knowledge,
        calculated,
        declared_outside_registry,
    }
}

#[derive(Debug)]
pub struct PackageErrors {
    pub typed: &'static str,
}

/// Inspect the current portable project in bounded ZIP or standalone YAML.
pub fn inspect_package(raw: &[u8]) -> Result<TypedPortableBundle, PackageErrors> {
    if !raw.starts_with(b"PK") {
        return inspect_standalone(raw);
    }
    read_typed_package_bytes(raw).map_err(|error| PackageErrors {
        typed: error.code(),
    })
}

fn inspect_standalone(raw: &[u8]) -> Result<TypedPortableBundle, PackageErrors> {
    let invalid = || PackageErrors {
        typed: "standalone_invalid",
    };
    if raw.len() > MAX_FILE_BYTES {
        return Err(invalid());
    }
    let text = std::str::from_utf8(raw).map_err(|_| invalid())?;
    let bundle = TypedPortableBundle {
        project: from_yaml_str(text).map_err(|_| invalid())?,
        catalogs: Default::default(),
    };
    bundle.validate().map_err(|_| invalid())?;
    Ok(bundle)
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;
    use std::path::Path;
    use zdashstitch_core::formats::{
        ProjectRoot, build_typed_package_bytes, load_typed_project_file,
    };

    #[test]
    fn inspects_v5_and_rejects_experimental_packages() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace");
        let raw = std::fs::read(root.join("fixtures/formats/v1/legacy-db-pilot-package.zip"))
            .expect("fixture");
        assert!(inspect_package(&raw).is_err());
        for version in [2, 3, 4] {
            let raw = format!(
                r#"format: zdashstitch.project/v{version}
project_id: sample
kind: page
declared_compatibility: {{minimum: "8.0.0"}}
provenance: {{kind: local}}
catalogs: []
roles: {{}}
root: {{id: page, name: Overview, widgets: []}}
"#
            );
            assert!(inspect_package(raw.as_bytes()).is_err());
        }
        let original =
            load_typed_project_file(&root.join("examples/page-v5.yaml")).expect("v5 fixture");
        let bytes = build_typed_package_bytes(&original).expect("v5 package");
        let reopened = inspect_package(&bytes).expect("valid v5");
        assert_eq!(reopened, original);
        assert!(inspect_package(b"not a zip").is_err());
    }

    #[test]
    fn standalone_yaml_is_bounded_strict_and_requires_no_catalogs() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace");
        let raw = std::fs::read(root.join("examples/clock-page-v5.yaml")).expect("fixture");
        assert!(inspect_package(&raw).is_ok());
        let with_catalog = std::fs::read(root.join("examples/page-v5.yaml")).expect("fixture");
        assert!(inspect_package(&with_catalog).is_err());
        assert!(inspect_package(b"format: a\nformat: b\n").is_err());
        assert!(inspect_package(&vec![b'x'; MAX_FILE_BYTES + 1]).is_err());
    }

    #[test]
    fn native_global_dashboard_export_is_not_a_portable_project() {
        let native = br#"zabbix_export:
  version: '8.0'
  dashboards:
    - name: Synthetic global dashboard
      pages:
        - name: Overview
"#;
        let error = inspect_package(native).expect_err("native configuration export refused");
        assert_eq!(error.typed, "standalone_invalid");
    }

    #[test]
    fn unknown_widget_never_claims_registry_compatibility() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace");
        let bundle =
            load_typed_project_file(&root.join("fixtures/formats/v5/positive/unknown-widget.yaml"))
                .expect("fixture");
        let report = compatibility(&bundle.project);
        assert_eq!(report.knowledge, "unknown");
        assert!(report.calculated.is_none());
    }

    #[test]
    fn registry_range_warning_distinguishes_narrowing_from_extension() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace");
        let mut bundle =
            load_typed_project_file(&root.join("examples/clock-page-v5.yaml")).expect("fixture");
        let baseline = compatibility(&bundle.project);
        assert_eq!(baseline.knowledge, "known");
        let calculated = baseline.calculated.expect("range");
        bundle.project.declared_compatibility.minimum = calculated.minimum.clone();
        bundle.project.declared_compatibility.maximum_exclusive =
            Some(zdashstitch_core::Version::new(8, 0, 0));
        if calculated
            .maximum_exclusive
            .as_ref()
            .is_none_or(|maximum| *maximum >= zdashstitch_core::Version::new(8, 0, 0))
        {
            assert!(!compatibility(&bundle.project).declared_outside_registry);
        }
        bundle.project.declared_compatibility.minimum = zdashstitch_core::Version::new(1, 0, 0);
        let unsupported = compatibility(&bundle.project);
        assert_eq!(unsupported.knowledge, "unknown");
        assert!(unsupported.calculated.is_none());
        assert!(!unsupported.declared_outside_registry);
    }

    #[test]
    fn portable_package_and_library_copies_keep_versioned_content() {
        use crate::offline_pages::OfflinePageStore;
        use crate::page_library::PageLibrary;
        use crate::portable_redaction::{
            RedactionChange, RedactionError, RedactionTarget, preview,
        };
        use zdashstitch_core::Version;
        use zdashstitch_core::formats::{CatalogReference, MetricCatalog, MetricsFormat, Widget};
        use zdashstitch_zabbix::AdapterProfile;

        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace");
        let local = tempfile::tempdir().expect("storage");
        let store = OfflinePageStore::new(local.path().to_owned());
        let library = PageLibrary::new(local.path().to_owned());
        for (profile, knowledge) in [
            (AdapterProfile::V7_4, "known"),
            (AdapterProfile::V8_0, "unknown"),
        ] {
            let mut source =
                load_typed_project_file(&workspace.join("examples/clock-page-v5.yaml"))
                    .expect("fixture");
            source.project.declared_compatibility = profile.widget_version_range();
            if profile == AdapterProfile::V8_0 {
                source.project.declared_compatibility.minimum = Version::new(8, 0, 2);
                let catalog: MetricCatalog = from_yaml_str(include_str!(
                    "../../../fixtures/formats/v5/positive/json-mixed-catalog.yaml"
                ))
                .expect("8.0 catalog");
                source.project.catalogs.push(CatalogReference {
                    id: catalog.catalog_id.clone(),
                    file: "metrics/linux.yaml".to_owned(),
                });
                source.catalogs.insert(catalog.catalog_id.clone(), catalog);
            }
            let bytes = build_typed_package_bytes(&source).expect("typed package");
            let imported = inspect_package(&bytes).expect("import");
            assert_eq!(imported, source);
            assert_eq!(compatibility(&imported.project).knowledge, knowledge);
            let saved = store.save_imported(imported).expect("save draft");
            let reopened = OfflinePageStore::new(local.path().to_owned())
                .get(&saved.local_id)
                .expect("read draft")
                .expect("saved draft");
            let entry = library
                .save_draft(&saved.local_id)
                .expect("save library page");
            let duplicate = library
                .duplicate(&entry.library_id, entry.revision)
                .expect("duplicate");
            assert_ne!(entry.library_id, duplicate.library_id);
            let copy = PageLibrary::new(local.path().to_owned())
                .take_page(&duplicate.library_id)
                .expect("open duplicate");
            assert_ne!(copy.local_id, reopened.local_id);
            let ProjectRoot::Page(mut expected_page) = source.project.root.clone() else {
                panic!("page fixture");
            };
            let ProjectRoot::Page(copied_page) = &copy.bundle.project.root else {
                panic!("page copy");
            };
            let Widget::Zabbix { id, .. } = &mut expected_page.widgets[0] else {
                panic!("widget fixture");
            };
            assert_ne!(copied_page.widgets[0].id(), id);
            id.clone_from(&copied_page.widgets[0].id().to_owned());
            expected_page.id.clone_from(&copy.local_id);
            assert_eq!(*copied_page, expected_page);
            assert_eq!(
                copy.bundle.project.declared_compatibility,
                source.project.declared_compatibility,
            );
            assert_eq!(copy.bundle.catalogs, source.catalogs);
            assert_eq!(copy.embedded_catalogs, reopened.embedded_catalogs);
            assert!(copy.catalog_versions.is_empty());
            let reexport = store
                .export_package(&copy.local_id)
                .expect("export")
                .expect("draft");
            let exported = inspect_package(&reexport).expect("read export");
            assert_eq!(exported, copy.bundle);
            let redacted = preview(
                &exported,
                &[RedactionChange {
                    target: RedactionTarget::PageName { page_index: 0 },
                    replacement: "Portable copy".to_owned(),
                    apply_to_matching: false,
                }],
            )
            .expect("redact page title");
            let redacted_archive =
                build_typed_package_bytes(&redacted.bundle).expect("redacted ZIP");
            assert_eq!(
                read_typed_package_bytes(&redacted_archive).expect("reopen redacted ZIP"),
                redacted.bundle,
            );
            assert_eq!(
                redacted.bundle.project.declared_compatibility,
                source.project.declared_compatibility
            );
            assert_eq!(redacted.bundle.catalogs, source.catalogs);
            assert_ne!(redacted.bundle.project.root, reopened.bundle.project.root);
            assert_eq!(
                store
                    .get(&saved.local_id)
                    .expect("read original")
                    .expect("original")
                    .bundle,
                reopened.bundle
            );
            if profile == AdapterProfile::V8_0 {
                assert!(redacted.remaining.unknown_objects > 0);
                assert_eq!(redacted.bundle.catalogs["linux"].format, MetricsFormat::V2);
                assert_eq!(
                    redacted.bundle.catalogs["linux"]
                        .source
                        .export_format_version
                        .as_deref(),
                    Some("8.0"),
                );
                assert!(matches!(
                    preview(
                        &exported,
                        &[RedactionChange {
                            target: RedactionTarget::WidgetName {
                                page_index: 0,
                                widget_index: 0
                            },
                            replacement: "Public widget".to_owned(),
                            apply_to_matching: false,
                        }]
                    ),
                    Err(RedactionError::Protected)
                ));
            }
        }
    }

    #[test]
    fn imported_roots_reopen_with_embedded_catalogs() {
        use crate::{offline_dashboards::OfflineDashboardStore, offline_pages::OfflinePageStore};
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace");
        let local = tempfile::tempdir().expect("local storage");
        let page = load_typed_project_file(&root.join("examples/page-v5.yaml")).expect("page");
        let expected = page.catalogs.clone();
        let store = OfflinePageStore::new(local.path().to_owned());
        let saved = store.save_imported(page).expect("save page");
        let reopened = store
            .get(&saved.local_id)
            .expect("read page")
            .expect("saved page");
        assert_eq!(reopened.bundle.catalogs, expected);
        assert_eq!(reopened.embedded_catalogs.len(), expected.len());
        assert!(reopened.catalog_versions.is_empty());
        assert!(!crate::offline_pages::catalog_sources_valid(
            &[],
            &[],
            &reopened.bundle
        ));
        let id = reopened.embedded_catalogs[0].clone();
        let overlapping = vec![crate::offline_pages::CatalogChoice {
            catalog_id: id,
            version: 1,
        }];
        assert!(!crate::offline_pages::catalog_sources_valid(
            &overlapping,
            &reopened.embedded_catalogs,
            &reopened.bundle
        ));
        let dashboard =
            load_typed_project_file(&root.join("examples/dashboard-v5.yaml")).expect("dashboard");
        let expected = dashboard.catalogs.clone();
        let store = OfflineDashboardStore::new(local.path().to_owned());
        let saved = store.save_imported(dashboard).expect("save dashboard");
        let reopened = store
            .get(&saved.local_id)
            .expect("read dashboard")
            .expect("saved dashboard");
        assert_eq!(reopened.bundle.catalogs, expected);
        assert_eq!(reopened.embedded_catalogs.len(), expected.len());
        assert!(reopened.catalog_versions.is_empty());
    }

    #[test]
    fn embedded_catalogs_survive_edit_library_copy_and_dashboard_assembly() {
        use crate::{
            offline_dashboards::{CreateDashboard, OfflineDashboardStore},
            offline_pages::{
                CreatePage, MetricChoice, OfflinePageStore, SeriesChoice, UpdatePage, WidgetChoice,
            },
            page_library::PageLibrary,
        };
        use zdashstitch_core::formats::Widget;
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("workspace");
        let local = tempfile::tempdir().expect("storage");
        let bundle =
            load_typed_project_file(&workspace.join("examples/page-v5.yaml")).expect("page");
        let store = OfflinePageStore::new(local.path().to_owned());
        let saved = store.save_imported(bundle).expect("save");
        let ProjectRoot::Page(page) = &saved.bundle.project.root else {
            panic!("page")
        };
        let widgets = page
            .widgets
            .iter()
            .map(|widget| match widget {
                Widget::Graph {
                    id,
                    layout,
                    title,
                    series,
                    ..
                } => WidgetChoice::Graph {
                    widget_id: Some(id.clone()),
                    layout: Some(layout.clone()),
                    title: title.clone(),
                    metrics: series
                        .iter()
                        .map(|item| SeriesChoice {
                            catalog_id: item.metric.catalog.clone(),
                            metric_id: item.metric.metric.clone(),
                            hosts: item.hosts.clone(),
                            color: item.color.clone(),
                        })
                        .collect(),
                },
                Widget::ItemValue {
                    id,
                    layout,
                    title,
                    metric,
                    hosts,
                    expansion,
                } => WidgetChoice::ItemValue {
                    widget_id: Some(id.clone()),
                    layout: Some(layout.clone()),
                    title: title.clone(),
                    metric: MetricChoice {
                        catalog_id: metric.catalog.clone(),
                        metric_id: metric.metric.clone(),
                    },
                    hosts: hosts.clone(),
                    expansion: *expansion,
                },
                Widget::Zabbix { .. } => panic!("unexpected fixture"),
            })
            .collect();
        let changed = store
            .update(
                &saved.local_id,
                UpdatePage {
                    expected_revision: saved.revision,
                    confirmed_widget_removals: vec![],
                    page: CreatePage {
                        display_period: None,
                        name: "Renamed".into(),
                        evaluation_profile: None,
                        catalogs: vec![],
                        roles: saved.bundle.project.roles.clone(),
                        widgets,
                    },
                },
            )
            .expect("edit");
        assert_eq!(changed.bundle.catalogs, saved.bundle.catalogs);
        assert_eq!(changed.embedded_catalogs, saved.embedded_catalogs);
        let library = PageLibrary::new(local.path().to_owned());
        let template = library.save_draft(&saved.local_id).expect("library copy");
        let copy = library.take_page(&template.library_id).expect("take copy");
        assert_eq!(copy.bundle.catalogs, saved.bundle.catalogs);
        assert_eq!(copy.embedded_catalogs, saved.embedded_catalogs);
        let dashboard = OfflineDashboardStore::new(local.path().to_owned())
            .create(CreateDashboard {
                name: "Assembled".into(),
                page_ids: vec![copy.local_id],
                rotation: None,
            })
            .expect("assemble");
        assert_eq!(dashboard.bundle.catalogs, saved.bundle.catalogs);
        assert_eq!(dashboard.embedded_catalogs, saved.embedded_catalogs);
        assert!(dashboard.catalog_versions.is_empty());
    }
}
