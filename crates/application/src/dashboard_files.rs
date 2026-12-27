// SPDX-License-Identifier: MIT OR Apache-2.0

//! A preview is scoped to the exact original bytes. Saving a copy does not
//! create a deployment, read local credentials or contact Zabbix.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use zdashstitch_core::formats::{MetricOrigin, MetricSelector, ValueType};
use zdashstitch_template_import::{
    ExportSyntax,
    dashboard_file::{self, DashboardView, FileAction, ItemSource, MetricWidget},
};

use crate::catalog_library::{CatalogLibrary, export_syntax};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Selection {
    #[serde(default)]
    dataset: u16,
    catalog_id: String,
    version: u32,
    metric_id: String,
    host: String,
    key: String,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum CatalogAction {
    AddMetric {
        dashboard: usize,
        page: usize,
        widget: MetricWidget,
        sources: Vec<Selection>,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum EditAction {
    Catalog(CatalogAction),
    Native(FileAction),
}

// The client previews exact keys, but the library owns their identity and type.
// No catalog IDs, local versions or UI metadata enter the native file.
fn resolve(actions: Vec<EditAction>, library: &CatalogLibrary) -> Option<Vec<FileAction>> {
    if actions.len() > 64 {
        return None;
    }
    let mut catalogs = BTreeMap::new();
    if actions.iter().any(|a| matches!(a, EditAction::Catalog(_))) {
        for (version, catalog) in library.versioned_catalogs().ok()? {
            catalogs.insert((catalog.catalog_id, version), catalog.metrics);
        }
    }
    actions
        .into_iter()
        .map(|action| {
            let (dashboard, page, widget, sources) = match action {
                EditAction::Native(a) => return Some(a),
                EditAction::Catalog(CatalogAction::AddMetric {
                    dashboard,
                    page,
                    widget,
                    sources,
                }) => (dashboard, page, widget, sources),
            };
            let sources = sources
                .into_iter()
                .map(|s| {
                    let metrics = catalogs.get(&(s.catalog_id, s.version))?;
                    let metric = metrics.iter().find(|m| m.id == s.metric_id)?;
                    let MetricSelector::Key(key) = &metric.selector else {
                        return None;
                    };
                    if metric.origin != MetricOrigin::TemplateItem
                        || *key != s.key
                        || matches!(metric.value_type, ValueType::Binary | ValueType::Json)
                        || (widget == MetricWidget::Svggraph && !metric.value_type.is_numeric())
                    {
                        return None;
                    }
                    Some(ItemSource {
                        dataset: s.dataset,
                        host: s.host,
                        key: s.key,
                    })
                })
                .collect::<Option<Vec<_>>>()?;
            Some(FileAction::AddMetric {
                dashboard,
                page,
                widget,
                sources,
            })
        })
        .collect()
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct FileEdit {
    #[serde(default)]
    series_palette: Vec<String>,
    fingerprint: String,
    dashboards: Vec<DashboardView>,
    #[serde(default)]
    actions: Vec<EditAction>,
}

pub struct EditedFile {
    pub name: &'static str,
    pub bytes: Vec<u8>,
}

fn fingerprint(syntax: ExportSyntax, bytes: &[u8]) -> String {
    let mut hash = Sha256::new();
    hash.update(match syntax {
        ExportSyntax::Yaml => "yaml\0",
        ExportSyntax::Json => "json\0",
        ExportSyntax::Xml => "xml\0",
    });
    hash.update(bytes);
    format!("{:x}", hash.finalize())
}

pub fn preview(name: &str, bytes: &[u8]) -> Option<FileEdit> {
    let syntax = export_syntax(name)?;
    let dashboards = dashboard_file::inspect(bytes, syntax).ok()?;
    Some(FileEdit {
        series_palette: dashboard_file::COLORS
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
        fingerprint: fingerprint(syntax, bytes),
        dashboards,
        actions: Vec::new(),
    })
}

pub fn save_copy(
    name: &str,
    bytes: &[u8],
    edit: FileEdit,
    library: &CatalogLibrary,
) -> Option<EditedFile> {
    let syntax = export_syntax(name)?;
    if edit.fingerprint != fingerprint(syntax, bytes) {
        return None;
    }
    let actions = resolve(edit.actions, library)?;
    Some(EditedFile {
        name: match syntax {
            ExportSyntax::Yaml => "zbx_export_dashboards_edited.yaml",
            ExportSyntax::Json => "zbx_export_dashboards_edited.json",
            ExportSyntax::Xml => "zbx_export_dashboards_edited.xml",
        },
        bytes: dashboard_file::apply_edits(bytes, syntax, &edit.dashboards, &actions).ok()?,
    })
}
