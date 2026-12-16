// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeMap;

use serde_json::{Value, json};
use zdashstitch_core::formats::{
    DashboardRotation, Layout, MetricOrigin, MetricSelector, ProjectRoot, RegistryState,
    TypedPortableBundle, Widget, WidgetHeader, ZabbixWidgetFieldValue,
};
use zdashstitch_zabbix::FixedGlobalViewItem;

use super::{MaterializedPortableDashboard, VerifiedPortableLldEvidence, bundle_fingerprint};
use crate::workcopy::{WorkcopyError, WorkcopyService};

pub(crate) fn has_fixed_global_view_graph(bundle: &TypedPortableBundle) -> bool {
    let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
        return false;
    };
    let [page] = dashboard.pages.as_slice() else {
        return false;
    };
    if !page.name.is_empty() || page.display_period.unwrap_or(0) != 0 || page.widgets.len() != 8 {
        return false;
    }
    let kinds = [
        ("clock", true),
        ("hostavail", false),
        ("item", true),
        ("problems", false),
        ("problemsbysv", false),
        ("svggraph", true),
        ("systeminfo", false),
        ("tophosts", false),
    ];
    let mut actual = page
        .widgets
        .iter()
        .filter_map(|widget| {
            let Widget::Zabbix {
                widget_type,
                header,
                registry_state: RegistryState::Known,
                layout: Layout::Fixed { .. },
                ..
            } = widget
            else {
                return None;
            };
            Some((widget_type.as_str(), *header == Some(WidgetHeader::Hidden)))
        })
        .collect::<Vec<_>>();
    actual.sort_unstable();
    actual == kinds
}

impl WorkcopyService {
    /// Convert only confirmed host and item bindings to wire fields. The
    /// exact dashboard composition is validated independently by the adapter.
    pub(crate) fn materialize_portable_fixed_global_view(
        &self,
        evidence: &VerifiedPortableLldEvidence,
    ) -> Result<
        (
            MaterializedPortableDashboard,
            BTreeMap<String, FixedGlobalViewItem>,
        ),
        WorkcopyError,
    > {
        let unsupported = || WorkcopyError::new("portable_materialization_unsupported");
        if evidence.version.to_string() != "8.0.0"
            || evidence.scope.is_some()
            || !evidence.patterns.is_empty()
        {
            return Err(unsupported());
        }
        let (revision, bundle) = self.load_portable_source_draft(&evidence.local_id)?;
        if revision != evidence.revision
            || bundle_fingerprint(&bundle)? != evidence.draft_fingerprint
        {
            return Err(WorkcopyError::new("workcopy_revision_conflict"));
        }
        let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
            return Err(unsupported());
        };
        let [page] = dashboard.pages.as_slice() else {
            return Err(unsupported());
        };
        let mut selections = evidence.selections.iter().peekable();
        let mut bindings = BTreeMap::new();
        let mut widgets = Vec::with_capacity(page.widgets.len());
        for (widget_index, widget) in page.widgets.iter().enumerate() {
            let Widget::Zabbix {
                widget_type,
                name,
                header,
                registry_state: RegistryState::Known,
                layout: Layout::Fixed { x, y, w, h },
                fields,
                ..
            } = widget
            else {
                return Err(unsupported());
            };
            let mut rows = Vec::with_capacity(fields.len());
            for (field_index, field) in fields.iter().enumerate() {
                if field.registry_state != RegistryState::Known {
                    return Err(unsupported());
                }
                let mut selected = || {
                    selections
                        .next_if(|selection| {
                            selection.page_index == 0
                                && selection.widget_index == widget_index
                                && selection.field_index == field_index
                                && selection.require_saved_fingerprint
                        })
                        .ok_or_else(unsupported)
                };
                let value = match (&field.value, field.field_type) {
                    (ZabbixWidgetFieldValue::Integer { value }, 0) => json!(value.to_string()),
                    (ZabbixWidgetFieldValue::String { value }, 1) => json!(value),
                    (ZabbixWidgetFieldValue::Host { .. }, 3) => {
                        let source = selected()?;
                        if source.itemid.is_some() {
                            return Err(unsupported());
                        }
                        json!(source.hostid)
                    }
                    (
                        ZabbixWidgetFieldValue::Metric {
                            catalog, metric, ..
                        },
                        4,
                    ) => {
                        let source = selected()?;
                        let id = source.itemid.as_deref().ok_or_else(unsupported)?;
                        let catalog = bundle.catalogs.get(catalog).ok_or_else(unsupported)?;
                        let metric = catalog
                            .metrics
                            .iter()
                            .find(|candidate| candidate.id == *metric)
                            .ok_or_else(unsupported)?;
                        let MetricSelector::Key(key) = &metric.selector else {
                            return Err(unsupported());
                        };
                        if !metric.value_type.is_numeric() {
                            return Err(unsupported());
                        }
                        let template_identity = match metric.origin {
                            MetricOrigin::HostItem => None,
                            MetricOrigin::TemplateItem => Some((
                                catalog
                                    .source
                                    .template_uuid
                                    .clone()
                                    .ok_or_else(unsupported)?,
                                metric.uuid.clone().ok_or_else(unsupported)?,
                            )),
                            _ => return Err(unsupported()),
                        };
                        let target = FixedGlobalViewItem {
                            hostid: source.hostid.clone(),
                            key: key.clone(),
                            units: metric.units.clone(),
                            value_type: metric.value_type,
                            template_identity,
                        };
                        if bindings.insert(id.to_owned(), target).is_some() {
                            return Err(unsupported());
                        }
                        json!(id)
                    }
                    _ => return Err(unsupported()),
                };
                rows.push(json!({"name": field.name, "type": field.field_type.to_string(), "value": value}));
            }
            widgets.push(json!({
                "type": widget_type, "name": name, "x": x, "y": y, "width": w, "height": h,
                "view_mode": u8::from(*header == Some(WidgetHeader::Hidden)), "fields": rows,
            }));
        }
        if selections.next().is_some() {
            return Err(unsupported());
        }
        let rotation = dashboard
            .rotation
            .unwrap_or(DashboardRotation::LEGACY_DEFAULT);
        Ok((
            MaterializedPortableDashboard {
                document: json!({
                    "name": dashboard.name,
                    "display_period": rotation.display_period,
                    "auto_start": u8::from(rotation.auto_start),
                    "pages": [{
                        "name": page.name,
                        "display_period": page.display_period.unwrap_or(0),
                        "widgets": Value::Array(widgets),
                    }],
                }),
            },
            bindings,
        ))
    }
}
