// SPDX-License-Identifier: MIT OR Apache-2.0

use std::{
    fs,
    io::{Cursor, Write},
    path::{Path, PathBuf},
};

use serde::Deserialize;
use tempfile::tempdir;
use zdashstitch_core::formats::{
    CatalogReference, DashboardRotation, LegacyRootSelection, MAX_ARCHIVE_ENTRIES, MAX_FILE_BYTES,
    MetricCatalog, ProjectRoot, TypedProject, TypedProjectFormat, build_package_bytes,
    build_typed_package_bytes, build_typed_yaml_bytes, from_yaml_str, load_project_file,
    load_typed_project_file, package_entry_hashes, read_package, read_package_bytes,
    read_typed_package, read_typed_package_bytes, to_yaml_string, write_package,
    write_typed_package,
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap_or_else(|| panic!("core crate must be nested under the workspace root"))
        .to_path_buf()
}

#[test]
fn expanded_graph_series_require_v5_and_round_trip_without_changing_v4() {
    let fixture = root().join("examples/page-v2.yaml");
    let mut bundle =
        load_typed_project_file(&fixture).unwrap_or_else(|error| panic!("page: {error}"));
    let ProjectRoot::Page(page) = &mut bundle.project.root else {
        panic!("page root")
    };
    let zdashstitch_core::formats::Widget::Graph { series, .. } = &mut page.widgets[0] else {
        panic!("graph")
    };
    let row = series[0].clone();
    series.resize(33, row);
    for old in [
        TypedProjectFormat::V2,
        TypedProjectFormat::V3,
        TypedProjectFormat::V4,
    ] {
        bundle.project.format = old;
        assert!(to_yaml_string(&bundle.project).is_err());
    }
    bundle.project.format = TypedProjectFormat::V5;
    let yaml = to_yaml_string(&bundle.project).unwrap_or_else(|error| panic!("YAML: {error}"));
    assert_eq!(
        from_yaml_str::<TypedProject>(&yaml).ok(),
        Some(bundle.project.clone())
    );
    let zip = build_typed_package_bytes(&bundle).unwrap_or_else(|error| panic!("ZIP: {error}"));
    assert_eq!(read_typed_package_bytes(&zip).ok(), Some(bundle));
}

#[test]
fn expanded_role_slots_require_v5_and_round_trip() {
    let fixture = root().join("examples/page-v2.yaml");
    let mut bundle =
        load_typed_project_file(&fixture).unwrap_or_else(|error| panic!("page: {error}"));
    let role = bundle
        .project
        .roles
        .get_mut("system_nodes")
        .unwrap_or_else(|| panic!("role"));
    role.slots = Some((0..257).map(|i| format!("node-{i}")).collect());
    bundle.project.format = TypedProjectFormat::V4;
    assert!(to_yaml_string(&bundle.project).is_err());
    assert_eq!(
        TypedProjectFormat::for_roles(&bundle.project.roles),
        TypedProjectFormat::V5
    );
    bundle.project.format = TypedProjectFormat::V5;
    let zip = build_typed_package_bytes(&bundle).unwrap_or_else(|error| panic!("ZIP: {error}"));
    assert_eq!(read_typed_package_bytes(&zip).ok(), Some(bundle));
}

#[test]
fn expanded_role_count_requires_v5() {
    let fixture = root().join("examples/page-v2.yaml");
    let mut bundle =
        load_typed_project_file(&fixture).unwrap_or_else(|error| panic!("page: {error}"));
    let sample = bundle
        .project
        .roles
        .get("system_nodes")
        .cloned()
        .unwrap_or_else(|| panic!("role"));
    for i in 0..64 {
        bundle
            .project
            .roles
            .insert(format!("role-{i}"), sample.clone());
    }
    bundle.project.format = TypedProjectFormat::V4;
    assert!(to_yaml_string(&bundle.project).is_err());
    assert_eq!(
        TypedProjectFormat::for_roles(&bundle.project.roles),
        TypedProjectFormat::V5
    );
    bundle.project.format = TypedProjectFormat::V5;
    let zip = build_typed_package_bytes(&bundle).unwrap_or_else(|error| panic!("ZIP: {error}"));
    assert_eq!(read_typed_package_bytes(&zip).ok(), Some(bundle));
}

#[test]
fn expanded_catalog_package_requires_v5_and_exact_manifest() {
    let fixture = root().join("examples/page-v2.yaml");
    let mut bundle =
        load_typed_project_file(&fixture).unwrap_or_else(|error| panic!("page: {error}"));
    let sample = bundle
        .catalogs
        .values()
        .next()
        .cloned()
        .unwrap_or_else(|| panic!("catalog"));
    for i in 0..32 {
        let id = format!("catalog-{i}");
        let mut catalog = sample.clone();
        catalog.catalog_id.clone_from(&id);
        bundle.project.catalogs.push(CatalogReference {
            id: id.clone(),
            file: format!("metrics/{id}.yaml"),
        });
        bundle.catalogs.insert(id, catalog);
    }
    bundle.project.format = TypedProjectFormat::V4;
    assert!(build_typed_package_bytes(&bundle).is_err());
    assert_eq!(
        TypedProjectFormat::for_catalogs(&bundle.project.catalogs),
        TypedProjectFormat::V5
    );
    bundle.project.format = TypedProjectFormat::V5;
    let zip = build_typed_package_bytes(&bundle).unwrap_or_else(|error| panic!("ZIP: {error}"));
    assert_eq!(read_typed_package_bytes(&zip).ok(), Some(bundle.clone()));
    assert_eq!(
        package_entry_hashes(&zip)
            .unwrap_or_else(|error| panic!("hashes: {error}"))
            .len(),
        34
    );

    let mut source =
        zip::ZipArchive::new(Cursor::new(zip)).unwrap_or_else(|error| panic!("archive: {error}"));
    let mut contents = Vec::new();
    for index in 0..source.len() {
        let mut entry = source
            .by_index(index)
            .unwrap_or_else(|error| panic!("entry: {error}"));
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut bytes)
            .unwrap_or_else(|error| panic!("read: {error}"));
        let name =
            std::str::from_utf8(entry.name_raw()).unwrap_or_else(|error| panic!("name: {error}"));
        contents.push((name.to_owned(), bytes));
    }
    contents.push(("metrics/extra.yaml".to_owned(), b"unlisted".to_vec()));
    let entries: Vec<_> = contents
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let extra = make_zip(&entries, CompressionMethod::Stored);
    assert_eq!(
        read_typed_package_bytes(&extra)
            .err()
            .map(|error| error.code()),
        Some("archive_entries")
    );
    contents.pop();
    contents.push(("metrics/../escape.yaml".to_owned(), b"unsafe".to_vec()));
    let entries: Vec<_> = contents
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    assert!(read_typed_package_bytes(&make_zip(&entries, CompressionMethod::Stored)).is_err());
}

#[test]
fn dashboard_rotation_is_versioned_and_survives_yaml_and_zip() {
    let fixture = root().join("examples/dashboard-v3.yaml");
    let source = load_typed_project_file(&fixture).unwrap_or_else(|error| panic!("v3: {error}"));
    let ProjectRoot::Dashboard(root) = &source.project.root else {
        panic!("dashboard root")
    };
    assert_eq!(source.project.format, TypedProjectFormat::V3);
    assert_eq!(
        root.rotation,
        Some(DashboardRotation {
            auto_start: false,
            display_period: 120
        })
    );
    for auto_start in [false, true] {
        let mut bundle = source.clone();
        let ProjectRoot::Dashboard(dashboard) = &mut bundle.project.root else {
            panic!("dashboard root")
        };
        dashboard.rotation = Some(DashboardRotation {
            auto_start,
            display_period: 120,
        });
        let yaml = build_typed_yaml_bytes(&bundle).unwrap_or_else(|error| panic!("yaml: {error}"));
        let parsed = from_yaml_str::<TypedProject>(std::str::from_utf8(&yaml).unwrap_or_default());
        assert_eq!(parsed.ok().as_ref(), Some(&bundle.project));
        let zip = build_typed_package_bytes(&bundle).unwrap_or_else(|error| panic!("zip: {error}"));
        assert_eq!(read_typed_package_bytes(&zip).ok(), Some(bundle.clone()));
        assert_eq!(
            read_package_bytes(&zip).err().map(|error| error.code()),
            Some("project_format")
        );
        bundle.project.format = TypedProjectFormat::V2;
        assert_eq!(
            build_typed_package_bytes(&bundle)
                .err()
                .map(|error| error.code()),
            Some("dashboard_rotation")
        );
    }
    let yaml = fs::read_to_string(fixture)
        .unwrap_or_else(|error| panic!("read example: {error}"))
        .replace("\r\n", "\n");
    for broken in [
        yaml.replace("auto_start: false", "auto_start: 'false'"),
        yaml.replace("display_period: 120", "display_period: 121"),
        yaml.replace("display_period: 120", "display_period: 120.0"),
        yaml.replace(
            "rotation:\n    auto_start: false\n    display_period: 120",
            "rotation: null",
        ),
        yaml.replace(
            "  rotation:\n    auto_start: false\n    display_period: 120\n",
            "",
        ),
    ] {
        assert!(from_yaml_str::<TypedProject>(&broken).is_err());
    }
}

#[test]
fn v4_page_display_period_survives_yaml_and_zip_and_requires_v4() {
    let fixture = root().join("examples/page-v4.yaml");
    let mut bundle =
        load_typed_project_file(&fixture).unwrap_or_else(|error| panic!("v4: {error}"));
    assert_eq!(bundle.project.format, TypedProjectFormat::V4);
    for period in [0, 10, 30, 60, 120, 600, 1800, 3600] {
        let ProjectRoot::Page(page) = &mut bundle.project.root else {
            panic!("page root");
        };
        page.display_period = Some(period);
        let yaml = build_typed_yaml_bytes(&bundle).unwrap_or_else(|error| panic!("YAML: {error}"));
        assert_eq!(
            from_yaml_str::<TypedProject>(std::str::from_utf8(&yaml).unwrap_or_default()).ok(),
            Some(bundle.project.clone()),
        );
        let zip = build_typed_package_bytes(&bundle).unwrap_or_else(|error| panic!("ZIP: {error}"));
        assert_eq!(read_typed_package_bytes(&zip).ok(), Some(bundle.clone()));
        for format in [TypedProjectFormat::V2, TypedProjectFormat::V3] {
            let mut older = bundle.clone();
            older.project.format = format;
            assert_eq!(
                build_typed_package_bytes(&older)
                    .err()
                    .map(|error| error.code()),
                Some("page_display_period")
            );
        }
    }
    let yaml = fs::read_to_string(fixture).unwrap_or_else(|error| panic!("read example: {error}"));
    for invalid in ["null", "true", "'60'", "60.0", "15", "-1", "3601"] {
        assert!(
            from_yaml_str::<TypedProject>(
                &yaml.replace("display_period: 60", &format!("display_period: {invalid}"))
            )
            .is_err()
        );
    }
}

#[test]
fn mixed_catalog_versions_round_trip_in_both_project_packages() {
    let mut legacy = read_package(&root().join("examples/db-pilot-package.zip"))
        .unwrap_or_else(|error| panic!("legacy package: {error}"));
    let catalog: MetricCatalog = from_yaml_str(
        &fs::read_to_string(root().join("fixtures/formats/v2/positive/json-mixed-catalog.yaml"))
            .unwrap_or_else(|error| panic!("catalog fixture: {error}")),
    )
    .unwrap_or_else(|error| panic!("catalog: {error}"));
    legacy.catalogs.insert("linux".to_owned(), catalog.clone());
    let raw = build_package_bytes(&legacy).unwrap_or_else(|error| panic!("legacy build: {error}"));
    assert_eq!(
        read_package_bytes(&raw).unwrap_or_else(|error| panic!("legacy reopen: {error}")),
        legacy
    );

    let typed = legacy
        .migrate(&LegacyRootSelection::Page {
            dashboard_id: "db-pilot".to_owned(),
            page_id: "operating-system".to_owned(),
        })
        .unwrap_or_else(|error| panic!("migration: {error}"));
    let raw =
        build_typed_package_bytes(&typed).unwrap_or_else(|error| panic!("typed build: {error}"));
    assert_eq!(
        read_typed_package_bytes(&raw).unwrap_or_else(|error| panic!("typed reopen: {error}")),
        typed
    );
    assert_eq!(typed.catalogs["linux"], catalog);
}

#[test]
fn legacy_package_migration_keeps_explicit_root_and_catalogs() {
    let source = read_package(&root().join("examples/db-pilot-package.zip"))
        .unwrap_or_else(|error| panic!("legacy package: {error}"));
    for selection in [
        LegacyRootSelection::Dashboard {
            dashboard_id: "db-pilot".to_owned(),
        },
        LegacyRootSelection::Page {
            dashboard_id: "db-pilot".to_owned(),
            page_id: "clickhouse".to_owned(),
        },
    ] {
        let migrated = source
            .migrate(&selection)
            .unwrap_or_else(|error| panic!("migration: {error}"));
        match selection {
            LegacyRootSelection::Dashboard { .. } => {
                assert!(matches!(migrated.project.root, ProjectRoot::Dashboard(_)))
            }
            LegacyRootSelection::Page { .. } => {
                assert!(matches!(migrated.project.root, ProjectRoot::Page(_)))
            }
        }
        assert_eq!(migrated.catalogs, source.catalogs);
        let bytes =
            build_typed_package_bytes(&migrated).unwrap_or_else(|error| panic!("export: {error}"));
        assert_eq!(
            read_typed_package_bytes(&bytes).unwrap_or_else(|error| panic!("reopen: {error}")),
            migrated
        );
    }
    let error = source
        .migrate(&LegacyRootSelection::Dashboard {
            dashboard_id: "missing".to_owned(),
        })
        .err()
        .unwrap_or_else(|| panic!("missing root must fail"));
    assert_eq!(error.code(), "legacy_root_not_found");
}

fn project_path() -> PathBuf {
    root().join("examples/db-pilot.yaml")
}

fn make_zip(entries: &[(&str, &[u8])], compression: CompressionMethod) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(compression);
    for (name, content) in entries {
        writer
            .start_file(*name, options)
            .unwrap_or_else(|error| panic!("cannot start ZIP entry {name}: {error}"));
        writer
            .write_all(content)
            .unwrap_or_else(|error| panic!("cannot write ZIP entry {name}: {error}"));
    }
    writer
        .finish()
        .unwrap_or_else(|error| panic!("cannot finish test ZIP: {error}"))
        .into_inner()
}

#[test]
fn entry_hashes_cover_uncompressed_bytes_and_reject_unsafe_names() {
    use sha2::{Digest, Sha256};
    let raw = make_zip(
        &[
            ("project.yaml", b"example"),
            ("metrics/test.yaml", b"metric"),
        ],
        CompressionMethod::Deflated,
    );
    let hashes = package_entry_hashes(&raw).unwrap_or_else(|error| panic!("hashes: {error}"));
    assert_eq!(
        hashes.get("project.yaml"),
        Some(&format!("{:x}", Sha256::digest(b"example")))
    );
    assert_eq!(
        hashes.get("metrics/test.yaml"),
        Some(&format!("{:x}", Sha256::digest(b"metric")))
    );
    let unsafe_zip = make_zip(&[("../secret", b"private")], CompressionMethod::Stored);
    assert_eq!(
        package_entry_hashes(&unsafe_zip)
            .err()
            .map(|error| error.code()),
        Some("archive_name")
    );
}

#[test]
fn standalone_yaml_round_trips_only_without_catalogs() {
    let bundle = load_typed_project_file(&root().join("examples/clock-page-v2.yaml"))
        .unwrap_or_else(|error| panic!("fixture: {error}"));
    let raw = build_typed_yaml_bytes(&bundle).unwrap_or_else(|error| panic!("yaml: {error}"));
    let project: zdashstitch_core::formats::TypedProject =
        zdashstitch_core::formats::from_yaml_str(
            std::str::from_utf8(&raw).unwrap_or_else(|error| panic!("utf8: {error}")),
        )
        .unwrap_or_else(|error| panic!("parse: {error}"));
    assert_eq!(project, bundle.project);
    let with_catalog = load_typed_project_file(&root().join("examples/page-v2.yaml"))
        .unwrap_or_else(|error| panic!("catalog fixture: {error}"));
    assert_eq!(
        build_typed_yaml_bytes(&with_catalog)
            .err()
            .map(|error| error.code()),
        Some("standalone_catalogs")
    );
}

fn make_symlink_zip() -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    writer
        .add_symlink(
            "project.yaml",
            "../outside",
            SimpleFileOptions::default().unix_permissions(0o120777),
        )
        .unwrap_or_else(|error| panic!("cannot add ZIP symlink: {error}"));
    writer
        .finish()
        .unwrap_or_else(|error| panic!("cannot finish symlink ZIP: {error}"))
        .into_inner()
}

#[test]
fn directory_and_data_only_zip_round_trip_without_network_or_extraction() {
    let bundle = load_project_file(&project_path())
        .unwrap_or_else(|error| panic!("DB Pilot directory must load: {error}"));
    let raw = build_package_bytes(&bundle)
        .unwrap_or_else(|error| panic!("DB Pilot package must build: {error}"));
    assert!(raw.starts_with(b"PK"));
    let decoded = read_package_bytes(&raw)
        .unwrap_or_else(|error| panic!("built package must reopen: {error}"));
    assert_eq!(bundle, decoded);

    let existing = read_package(&root().join("examples/db-pilot-package.zip"))
        .unwrap_or_else(|error| panic!("reference package must load: {error}"));
    assert_eq!(bundle, existing);

    let output = tempdir().unwrap_or_else(|error| panic!("cannot create test directory: {error}"));
    let package = output.path().join("db-pilot.zip");
    write_package(&bundle, &package)
        .unwrap_or_else(|error| panic!("cannot publish package: {error}"));
    assert_eq!(
        bundle,
        read_package(&package).unwrap_or_else(|error| panic!("cannot reopen package: {error}"))
    );
    let second = write_package(&bundle, &package)
        .err()
        .unwrap_or_else(|| panic!("existing output must not be overwritten"));
    assert_eq!(second.code(), "destination_exists");
    let leftovers = fs::read_dir(output.path())
        .unwrap_or_else(|error| panic!("cannot inspect test directory: {error}"))
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(".zdashstitch-")
        })
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn typed_dashboard_and_page_packages_keep_root_kind() {
    for relative in [
        "examples/dashboard-v2.yaml",
        "examples/page-v2.yaml",
        "examples/clock-page-v2.yaml",
        "examples/global-view-v2.yaml",
        "fixtures/formats/v2/positive/unknown-widget.yaml",
    ] {
        let bundle = load_typed_project_file(&root().join(relative))
            .unwrap_or_else(|error| panic!("typed project must load: {error}"));
        let kind = bundle.project.kind;
        let project_root = bundle.project.root.clone();
        let raw = build_typed_package_bytes(&bundle)
            .unwrap_or_else(|error| panic!("typed package must build: {error}"));
        let reopened = read_typed_package_bytes(&raw)
            .unwrap_or_else(|error| panic!("typed package must reopen: {error}"));
        assert_eq!(reopened.project.kind, kind);
        assert_eq!(reopened.project.root, project_root);
        assert_eq!(reopened, bundle);
    }
}

#[test]
fn dynamic_patterns_round_trip_and_require_declared_roles() {
    let mut bundle =
        load_typed_project_file(&root().join("fixtures/formats/v2/positive/dynamic-pattern.yaml"))
            .unwrap_or_else(|error| panic!("load: {error}"));
    let bytes =
        build_typed_package_bytes(&bundle).unwrap_or_else(|error| panic!("package: {error}"));
    assert_eq!(
        read_typed_package_bytes(&bytes).unwrap_or_else(|error| panic!("reopen: {error}")),
        bundle
    );
    bundle.project.roles.clear();
    assert_eq!(
        bundle.validate().err().map(|error| error.code()),
        Some("unknown_role")
    );
    let mut bundle =
        load_typed_project_file(&root().join("fixtures/formats/v2/positive/dynamic-pattern.yaml"))
            .unwrap_or_else(|error| panic!("load: {error}"));
    let zdashstitch_core::formats::ProjectRoot::Page(page) = &mut bundle.project.root else {
        panic!("page")
    };
    let zdashstitch_core::formats::Widget::Zabbix { fields, .. } = &mut page.widgets[0] else {
        panic!("widget")
    };
    fields[0].field_type = 0;
    assert_eq!(
        bundle.validate().err().map(|error| error.code()),
        Some("widget_field_value_kind")
    );
    let zdashstitch_core::formats::ProjectRoot::Page(page) = &mut bundle.project.root else {
        panic!("page")
    };
    let zdashstitch_core::formats::Widget::Zabbix { fields, .. } = &mut page.widgets[0] else {
        panic!("widget")
    };
    fields[0].field_type = 1;
    fields[0].name = "reference".into();
    assert_eq!(
        bundle.validate().err().map(|error| error.code()),
        Some("widget_pattern_field")
    );
}

#[test]
fn typed_package_is_atomically_written_without_overwrite() {
    let bundle = load_typed_project_file(&root().join("examples/page-v2.yaml"))
        .unwrap_or_else(|error| panic!("typed project must load: {error}"));
    let output = tempdir().unwrap_or_else(|error| panic!("cannot create test directory: {error}"));
    let destination = output.path().join("page.zip");
    write_typed_package(&bundle, &destination)
        .unwrap_or_else(|error| panic!("typed package must write: {error}"));
    assert_eq!(
        read_typed_package(&destination)
            .unwrap_or_else(|error| panic!("typed package must reopen: {error}")),
        bundle
    );
    assert_eq!(
        write_typed_package(&bundle, &destination)
            .err()
            .unwrap_or_else(|| panic!("typed package overwrite must fail"))
            .code(),
        "destination_exists"
    );
}

#[derive(Deserialize)]
struct NegativeCase {
    name: String,
    #[serde(rename = "type")]
    case_type: String,
    file: Option<String>,
    source: Option<String>,
    reader: Option<String>,
    code: String,
}

#[test]
fn shared_v2_negative_cases_have_stable_codes() {
    let cases: Vec<NegativeCase> =
        serde_json::from_str(&read_text("fixtures/formats/v2/negative-cases.json"))
            .unwrap_or_else(|error| panic!("negative case manifest must parse: {error}"));
    for case in cases {
        let error = match case.case_type.as_str() {
            "document" => load_typed_project_file(
                &root().join("fixtures/formats/v2").join(
                    case.file
                        .as_deref()
                        .unwrap_or_else(|| panic!("{} has no file", case.name)),
                ),
            )
            .err()
            .unwrap_or_else(|| panic!("{} must fail", case.name)),
            "package" => {
                let source = case
                    .source
                    .as_deref()
                    .unwrap_or_else(|| panic!("{} has no source", case.name));
                let raw = if source.ends_with("db-pilot.yaml") {
                    let bundle = load_project_file(&root().join(source))
                        .unwrap_or_else(|error| panic!("cannot load {source}: {error}"));
                    build_package_bytes(&bundle)
                        .unwrap_or_else(|error| panic!("cannot package {source}: {error}"))
                } else {
                    let bundle = load_typed_project_file(&root().join(source))
                        .unwrap_or_else(|error| panic!("cannot load {source}: {error}"));
                    build_typed_package_bytes(&bundle)
                        .unwrap_or_else(|error| panic!("cannot package {source}: {error}"))
                };
                match case.reader.as_deref() {
                    Some("v1") => read_package_bytes(&raw)
                        .err()
                        .unwrap_or_else(|| panic!("{} must fail", case.name)),
                    Some("v2") => read_typed_package_bytes(&raw)
                        .err()
                        .unwrap_or_else(|| panic!("{} must fail", case.name)),
                    _ => panic!("{} has an unknown reader", case.name),
                }
            }
            _ => panic!("{} has an unknown case type", case.name),
        };
        assert_eq!(error.code(), case.code, "case {}", case.name);
    }
}

#[test]
fn archive_path_type_count_size_and_ratio_policies_fail_closed() {
    let traversal = make_zip(
        &[("../project.yaml", b"invalid")],
        CompressionMethod::Stored,
    );
    assert_eq!(
        read_package_bytes(&traversal)
            .err()
            .unwrap_or_else(|| panic!("traversal archive must fail"))
            .code(),
        "archive_name"
    );

    let unexpected = make_zip(&[("token.txt", b"secret")], CompressionMethod::Stored);
    assert_eq!(
        read_package_bytes(&unexpected)
            .err()
            .unwrap_or_else(|| panic!("unexpected entry must fail"))
            .code(),
        "archive_name"
    );

    assert_eq!(
        read_package_bytes(&make_symlink_zip())
            .err()
            .unwrap_or_else(|| panic!("symlink entry must fail"))
            .code(),
        "archive_file_type"
    );

    let names: Vec<String> = (0..=MAX_ARCHIVE_ENTRIES)
        .map(|index| format!("metrics/a{index}.yaml"))
        .collect();
    let entries: Vec<(&str, &[u8])> = names
        .iter()
        .map(|name| (name.as_str(), b"x".as_slice()))
        .collect();
    let too_many = make_zip(&entries, CompressionMethod::Stored);
    assert_eq!(
        read_package_bytes(&too_many)
            .err()
            .unwrap_or_else(|| panic!("entry-count overflow must fail"))
            .code(),
        "archive_entries"
    );

    let oversized_content = vec![b'x'; MAX_FILE_BYTES + 1];
    let oversized = make_zip(
        &[("project.yaml", oversized_content.as_slice())],
        CompressionMethod::Stored,
    );
    assert_eq!(
        read_package_bytes(&oversized)
            .err()
            .unwrap_or_else(|| panic!("oversized entry must fail"))
            .code(),
        "entry_size"
    );

    let repetitive_content = vec![b'x'; 1024 * 1024];
    let ratio = make_zip(
        &[("project.yaml", repetitive_content.as_slice())],
        CompressionMethod::Deflated,
    );
    assert_eq!(
        read_package_bytes(&ratio)
            .err()
            .unwrap_or_else(|| panic!("extreme compression ratio must fail"))
            .code(),
        "compression_ratio"
    );
}

#[test]
fn yaml_aliases_and_missing_catalogs_are_rejected_before_use() {
    let alias = make_zip(
        &[(
            "project.yaml",
            b"format: &format zdashstitch.project/v1\nproject_id: *format\n",
        )],
        CompressionMethod::Stored,
    );
    assert_eq!(
        read_package_bytes(&alias)
            .err()
            .unwrap_or_else(|| panic!("YAML aliases must fail"))
            .code(),
        "yaml_alias"
    );

    let project = fs::read(project_path())
        .unwrap_or_else(|error| panic!("cannot read project fixture: {error}"));
    let missing_catalog = make_zip(&[("project.yaml", &project)], CompressionMethod::Stored);
    assert_eq!(
        read_package_bytes(&missing_catalog)
            .err()
            .unwrap_or_else(|| panic!("missing catalogs must fail"))
            .code(),
        "archive_contents"
    );
}

#[test]
fn filesystem_links_are_not_followed() {
    let directory =
        tempdir().unwrap_or_else(|error| panic!("cannot create test directory: {error}"));
    let linked = directory.path().join("project.yaml");
    if !create_file_symlink(&project_path(), &linked) {
        return;
    }
    assert!(load_project_file(&linked).is_err());
}

#[cfg(unix)]
fn create_file_symlink(target: &Path, link: &Path) -> bool {
    std::os::unix::fs::symlink(target, link).is_ok()
}

#[cfg(windows)]
fn create_file_symlink(target: &Path, link: &Path) -> bool {
    std::os::windows::fs::symlink_file(target, link).is_ok()
}

#[cfg(not(any(unix, windows)))]
fn create_file_symlink(_target: &Path, _link: &Path) -> bool {
    false
}

fn read_text(relative: &str) -> String {
    fs::read_to_string(root().join(relative))
        .unwrap_or_else(|error| panic!("cannot read {relative}: {error}"))
}

/// P0-11 (2): every public file and package reader rejects duplicate keys and
/// anchors/aliases with the reference codes.
#[test]
fn file_and_package_readers_reject_duplicate_keys_and_aliases() {
    let v1 = read_text("examples/db-pilot.yaml");
    let v2 = read_text("examples/page-v2.yaml");
    let cases = [
        (
            "v1",
            "yaml_duplicate_key",
            format!("{v1}project_id: other\n"),
        ),
        (
            "v1",
            "yaml_alias",
            v1.replacen("project_id: ", "project_id: &id ", 1),
        ),
        (
            "v2",
            "yaml_duplicate_key",
            format!("{v2}project_id: other\n"),
        ),
        (
            "v2",
            "yaml_alias",
            v2.replacen("project_id: ", "project_id: &id ", 1),
        ),
    ];
    let temporary = tempdir().unwrap_or_else(|error| panic!("temp directory: {error}"));
    for (reader, code, text) in cases {
        let path = temporary.path().join("project.yaml");
        fs::write(&path, &text).unwrap_or_else(|error| panic!("write project: {error}"));
        let raw = make_zip(
            &[("project.yaml", text.as_bytes())],
            CompressionMethod::Stored,
        );
        let (file, package) = if reader == "v1" {
            (
                load_project_file(&path).err(),
                read_package_bytes(&raw).err(),
            )
        } else {
            (
                load_typed_project_file(&path).err(),
                read_typed_package_bytes(&raw).err(),
            )
        };
        let file = file.unwrap_or_else(|| panic!("{reader} file must fail with {code}"));
        assert_eq!(file.code(), code, "{reader} file: {file}");
        let package = package.unwrap_or_else(|| panic!("{reader} package must fail with {code}"));
        assert_eq!(package.code(), code, "{reader} package: {package}");
    }
}
