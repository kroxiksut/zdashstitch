// SPDX-License-Identifier: MIT OR Apache-2.0

//! One-time upgrade of embedded projects in private local stores.

use std::sync::Mutex;

use cap_std::fs::Dir;
use serde_json::Value;
use zdashstitch_core::formats::strict::json_from_str;

use crate::workcopy::{
    WorkcopyError,
    store::{read_bounded, write_atomic},
};

const CURRENT: &str = "zdashstitch.project/v5";
static UPGRADE: Mutex<()> = Mutex::new(());

/// Store writers hold their normal mutation lock before taking this one.
/// A storage upgrade only takes this lock and validates pure in-memory data.
pub(crate) fn write_project_store(
    directory: &Dir,
    name: &str,
    raw: &[u8],
) -> Result<(), WorkcopyError> {
    let _guard = UPGRADE
        .lock()
        .map_err(|_| WorkcopyError::new("storage_unavailable"))?;
    write_atomic(directory, name, raw)
}

pub(crate) fn read_project_store<T>(
    directory: &Dir,
    name: &str,
    maximum: usize,
    records: &str,
    parse: impl Fn(&[u8]) -> Result<T, WorkcopyError>,
) -> Result<Option<T>, WorkcopyError> {
    let Some(raw) = read_bounded(directory, name, maximum)? else {
        return Ok(None);
    };
    if let Ok(file) = parse(&raw) {
        return Ok(Some(file));
    }

    // A caller can load while another caller (possibly a writer holding its
    // store's mutation lock) performs the upgrade. Read again under this lock.
    let _guard = UPGRADE
        .lock()
        .map_err(|_| WorkcopyError::new("storage_unavailable"))?;
    let Some(raw) = read_bounded(directory, name, maximum)? else {
        return Ok(None);
    };
    let original_error = match parse(&raw) {
        Ok(file) => return Ok(Some(file)),
        Err(error) => error,
    };
    let mut document: Value =
        json_from_str(std::str::from_utf8(&raw).map_err(|_| original_error.clone())?)
            .map_err(|_| original_error.clone())?;
    let mut changed = false;
    for record in document
        .get_mut(records)
        .and_then(Value::as_array_mut)
        .ok_or_else(|| original_error.clone())?
    {
        let project = record
            .get_mut("bundle")
            .and_then(|bundle| bundle.get_mut("project"))
            .ok_or_else(|| original_error.clone())?;
        match project["format"].as_str() {
            Some(CURRENT) => {}
            Some(
                format @ ("zdashstitch.project/v2"
                | "zdashstitch.project/v3"
                | "zdashstitch.project/v4"),
            ) if valid_old_shape(project, format) => {
                project["format"] = CURRENT.into();
                changed = true;
            }
            _ => return Err(original_error),
        }
    }
    if !changed {
        return Err(original_error);
    }
    // Keep the entire private document including fields unrelated to projects.
    // Validate the replacement using the regular store's invariants first.
    let replacement = serde_json::to_vec(&document).map_err(|_| original_error.clone())?;
    if replacement.len() > maximum {
        return Err(original_error);
    }
    let upgraded = parse(&replacement)?;
    let backup = format!("{name}.pre-project-v5");
    match read_bounded(directory, &backup, maximum)? {
        None => write_atomic(directory, &backup, &raw)?,
        Some(previous) if previous == raw => {}
        Some(_) => return Err(WorkcopyError::new("storage_write_failed")),
    }
    if read_bounded(directory, name, maximum)?.as_deref() != Some(raw.as_slice()) {
        return Err(WorkcopyError::new("storage_write_failed"));
    }
    write_atomic(directory, name, &replacement)?;
    Ok(Some(upgraded))
}

fn valid_old_shape(project: &Value, format: &str) -> bool {
    let root = &project["root"];
    let v4 = format == "zdashstitch.project/v4";
    let catalogs_fit = project["catalogs"]
        .as_array()
        .is_some_and(|items| items.len() <= 32);
    let roles_fit = project["roles"].as_object().is_some_and(|roles| {
        roles.len() <= 64
            && roles.values().all(|role| {
                role.get("slots")
                    .is_none_or(|slots| slots.as_array().is_some_and(|slots| slots.len() <= 256))
            })
    });
    if !catalogs_fit || !roles_fit {
        return false;
    }
    let page_valid = |page: &Value| {
        page["name"].as_str().is_some_and(|name| !name.is_empty())
            && (v4 || page.get("display_period").is_none())
            && page["widgets"].as_array().is_some_and(|widgets| {
                widgets.iter().all(|widget| {
                    widget.get("header").is_none()
                        && (widget["type"] != "graph"
                            || widget["series"]
                                .as_array()
                                .is_some_and(|series| series.len() <= 32))
                })
            })
    };
    match project["kind"].as_str() {
        Some("dashboard") => {
            (v4 || (root.get("rotation").is_some() == (format == "zdashstitch.project/v3")))
                && root["pages"]
                    .as_array()
                    .is_some_and(|pages| pages.iter().all(page_valid))
        }
        Some("page") => page_valid(root),
        _ => false,
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use std::{fs, path::Path};

    use sha2::{Digest, Sha256};
    use zdashstitch_core::formats::load_typed_project_file;

    use super::*;
    use crate::{
        offline_dashboards::OfflineDashboardStore,
        offline_pages::OfflinePageStore,
        page_library::PageLibrary,
        workcopy::{
            WorkcopyService,
            store::{CrashPoint, fail},
        },
    };

    fn example(name: &str) -> zdashstitch_core::formats::TypedPortableBundle {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .unwrap();
        load_typed_project_file(&workspace.join("examples").join(name)).unwrap()
    }

    #[test]
    fn upgrades_draft_and_library_tags_and_invalidates_the_old_bundle_fingerprint() {
        let root = tempfile::tempdir().unwrap();
        let root = root.path().to_path_buf();
        let pages = OfflinePageStore::new(root.clone());
        let page = pages.save_imported(example("page-v5.yaml")).unwrap();
        let library = PageLibrary::new(root.clone());
        let library_page = library.save_draft(&page.local_id).unwrap();
        let dashboards = OfflineDashboardStore::new(root.clone());
        let dashboard = dashboards
            .save_imported(example("dashboard-rotation-v5.yaml"))
            .unwrap();
        let old_dashboard_bundle = serde_json::to_string(&dashboard.bundle)
            .unwrap()
            .replace(CURRENT, "zdashstitch.project/v3");
        let old_fingerprint = format!("{:x}", Sha256::digest(old_dashboard_bundle.as_bytes()));

        let files = [
            ("drafts/offline-pages/pages.json", "zdashstitch.project/v2"),
            ("library/pages/pages.json", "zdashstitch.project/v2"),
            (
                "drafts/offline-dashboards/dashboards.json",
                "zdashstitch.project/v3",
            ),
        ]
        .map(|(relative, old_format)| {
            let file = root.join(relative);
            let backup = root.join(format!("{relative}.pre-project-v5"));
            let canonical: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
            let legacy = serde_json::to_string_pretty(&canonical)
                .unwrap()
                .replace(CURRENT, old_format);
            fs::write(&file, legacy.as_bytes()).unwrap();
            (file, backup, canonical, legacy)
        });

        assert_eq!(pages.get(&page.local_id).unwrap().unwrap(), page);
        assert_eq!(
            library
                .get(&library_page.library_id)
                .unwrap()
                .unwrap()
                .bundle,
            page.bundle
        );
        assert_eq!(
            dashboards.get(&dashboard.local_id).unwrap().unwrap(),
            dashboard
        );
        let service = WorkcopyService::new(root);
        assert!(!service.portable_draft_matches(
            &dashboard.local_id,
            dashboard.revision,
            &old_fingerprint
        ));
        let current = crate::portable_lld_review::bundle_fingerprint(&dashboard.bundle).unwrap();
        assert!(service.portable_draft_matches(&dashboard.local_id, dashboard.revision, &current));
        for (file, backup, canonical, legacy) in files {
            assert_eq!(fs::read(backup).unwrap(), legacy.as_bytes());
            assert_eq!(
                serde_json::from_slice::<Value>(&fs::read(file).unwrap()).unwrap(),
                canonical
            );
        }
    }

    #[test]
    fn rejects_invalid_legacy_and_recovers_after_interrupted_rename() {
        let root = tempfile::tempdir().unwrap();
        let store = OfflinePageStore::new(root.path().to_path_buf());
        let page = store.save_imported(example("page-v5.yaml")).unwrap();
        let file = root.path().join("drafts/offline-pages/pages.json");
        let backup = root
            .path()
            .join("drafts/offline-pages/pages.json.pre-project-v5");
        let raw = fs::read_to_string(&file).unwrap();
        let legacy = raw.replace(CURRENT, "zdashstitch.project/v2");
        for bad in [
            raw.replace(CURRENT, "zdashstitch.project/v1"),
            raw.replace(CURRENT, "zdashstitch.project/v9"),
            legacy.replacen("\"root\":{", "\"root\":{\"display_period\":0,", 1),
            legacy.replacen("\"root\":{", "\"root\":{\"unknown\":0,", 1),
            legacy.replacen("\"root\":{", "\"root\":{\"id\":\"other\",", 1),
        ] {
            assert_ne!(bad, legacy);
            fs::write(&file, bad.as_bytes()).unwrap();
            assert!(store.get(&page.local_id).is_err());
            assert_eq!(fs::read(&file).unwrap(), bad.as_bytes());
            assert!(!backup.exists());
        }
        fs::write(&file, legacy.as_bytes()).unwrap();
        fs::write(&backup, b"a different valid backup must remain untouched").unwrap();
        assert!(store.get(&page.local_id).is_err());
        assert_eq!(fs::read(&file).unwrap(), legacy.as_bytes());
        assert_eq!(
            fs::read(&backup).unwrap(),
            b"a different valid backup must remain untouched"
        );
        fs::write(&backup, legacy.as_bytes()).unwrap();

        fail::AT.with(|point| point.set(Some(CrashPoint::FileRename)));
        let result = store.get(&page.local_id);
        fail::AT.with(|point| point.set(None));
        assert!(result.is_err());
        assert_eq!(fs::read(&file).unwrap(), legacy.as_bytes());
        assert_eq!(fs::read(&backup).unwrap(), legacy.as_bytes());
        assert_eq!(store.get(&page.local_id).unwrap().unwrap(), page);
        assert_eq!(store.get(&page.local_id).unwrap().unwrap(), page);
        assert_eq!(fs::read(&backup).unwrap(), legacy.as_bytes());
    }

    #[test]
    fn concurrent_save_waits_for_upgrade_and_keeps_its_new_revision() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let store = OfflinePageStore::new(root.to_path_buf());
        let page = store.save_imported(example("page-v5.yaml")).unwrap();
        let library = PageLibrary::new(root.to_path_buf());
        let row = library.save_draft(&page.local_id).unwrap();
        let library_path = root.join("library/pages");
        let path = library_path.join("pages.json");
        let original = fs::read_to_string(&path)
            .unwrap()
            .replace(CURRENT, "zdashstitch.project/v2");
        fs::write(&path, &original).unwrap();
        let (validated, validation_done) = std::sync::mpsc::channel();
        let (proceed, migration_can_commit) = std::sync::mpsc::channel();
        let (saving, save_started) = std::sync::mpsc::channel();
        std::thread::scope(|threads| {
            threads.spawn(move || {
                let directory =
                    Dir::open_ambient_dir(library_path, cap_std::ambient_authority()).unwrap();
                read_project_store(
                    &directory,
                    "pages.json",
                    32 * 1024 * 1024,
                    "pages",
                    |bytes| {
                        let value: Value = serde_json::from_slice(bytes).unwrap();
                        if value["pages"][0]["bundle"]["project"]["format"] != CURRENT {
                            return Err(WorkcopyError::new("storage_unavailable"));
                        }
                        validated.send(()).unwrap();
                        migration_can_commit.recv().unwrap();
                        Ok(value)
                    },
                )
                .unwrap();
            });
            validation_done.recv().unwrap();
            threads.spawn(|| {
                saving.send(()).unwrap();
                library
                    .rename(&row.library_id, row.revision, "New name")
                    .unwrap();
            });
            save_started.recv().unwrap();
            proceed.send(()).unwrap();
        });
        let latest = library.get(&row.library_id).unwrap().unwrap();
        assert_eq!(latest.revision, row.revision + 1);
        assert_eq!(latest.display_name.as_deref(), Some("New name"));
        assert_eq!(
            fs::read_to_string(path.with_file_name("pages.json.pre-project-v5")).unwrap(),
            original
        );
    }
}
