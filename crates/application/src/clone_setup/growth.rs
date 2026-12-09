// SPDX-License-Identifier: MIT OR Apache-2.0

//! GUI contract for adding one explicit series to a two-row SVG data set.

use serde::{Deserialize, Serialize};
use zdashstitch_zabbix::{
    HostListing, ItemDetails, ItemFlags, ReadOnlyGateway, VersionedDashboardSnapshot, is_zabbix_id,
};

use crate::clone_mapping::{
    AddedCloneSeries, CardinalityRequest, CloneCardinalityTransform, SeriesBindingKind,
    SourceSeries, SvgDatasetCardinality, plan_cardinality,
};
use crate::resolver::{
    Evidence, FieldAddress, SourceFacts, SourceKind, collect_target_facts, resolve_replace_host,
};

use super::{
    Applicability, CloneSetupRequest, ReplaceHostRequest, ResolveScope, SavedCloneWorkcopy,
    SourceHostDecision, SourceHostMapping, SourceModel, TargetSlot, TargetSlotId, WorkcopyError,
    WorkcopyService, fingerprint, target_resolution,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CloneGrowthRequest {
    sample: FieldAddress,
    pub(super) target_hostid: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CloneGrowthEditRequest {
    pub expected_local_fingerprint: String,
    growth: CloneGrowthRequest,
    pub growth_fingerprint: Option<String>,
}

pub enum CloneGrowthEdit {
    Preview(CloneGrowthPreview),
    Saved(Box<SavedCloneWorkcopy>),
}

#[derive(Clone, Serialize)]
pub struct CloneSeriesOption {
    field: FieldAddress,
    hostid: String,
    widget_name: String,
    dataset_index: u32,
    position: usize,
    source: SeriesLabel,
}

/// A bounded visible host result annotated for one saved clone, not a binding proof.
#[derive(Serialize)]
pub struct CloneGrowthHost {
    pub hostid: String,
    pub name: String,
    pub unavailable_reason: Option<&'static str>,
}

#[derive(Serialize)]
pub struct CloneGrowthHosts {
    pub local_fingerprint: String,
    pub hosts: Vec<CloneGrowthHost>,
    pub truncated: bool,
}

#[derive(Clone, Serialize)]
struct SeriesLabel {
    host: String,
    item: String,
    key: String,
}

#[derive(Serialize)]
pub struct CloneGrowthPreview {
    pub fingerprint: String,
    before: Vec<SeriesLabel>,
    after: Vec<SeriesLabel>,
}

#[derive(Serialize)]
pub struct SavedCloneGrowth {
    sample: FieldAddress,
    widget_name: String,
    dataset_index: u32,
    before: Vec<SeriesLabel>,
    after: Vec<SeriesLabel>,
}

impl SavedCloneWorkcopy {
    #[must_use]
    pub fn saved_growth(&self) -> Vec<SavedCloneGrowth> {
        let mappings = &self.draft().mapping().mappings;
        let raw = self.local().raw_api_document();
        let mut result = Vec::new();
        for added in mappings
            .iter()
            .filter_map(|mapping| mapping.added_series.as_ref())
        {
            let before: Vec<_> = added
                .retained
                .iter()
                .zip(0..)
                .filter_map(|(item, position)| {
                    let host = &added.retained_mapping(mappings, position)?.source_host;
                    Some(SeriesLabel {
                        host: host.name.clone(),
                        item: item.name.clone(),
                        key: item.key.clone(),
                    })
                })
                .collect();
            let mut after = before.clone();
            after.push(SeriesLabel {
                host: added.slot.host.name.clone(),
                item: added.item.name.clone(),
                key: added.item.key.clone(),
            });
            let widget = &added.sample.widget;
            result.push(SavedCloneGrowth {
                sample: added.sample.clone(),
                widget_name:
                    raw["pages"][widget.page_index]["widgets"][widget.widget_index]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                dataset_index: added.dataset_index,
                before,
                after,
            });
        }
        result.sort_by(|a, b| a.sample.cmp(&b.sample));
        result
    }
}

impl CloneGrowthPreview {
    pub(super) fn bind_to(
        &mut self,
        request: &CloneSetupRequest,
        local: &str,
        mappings: &[SourceHostMapping],
    ) -> Result<(), WorkcopyError> {
        self.fingerprint = fingerprint(&(
            request.revision,
            &request.source_fingerprint,
            &request.name,
            &request.hosts,
            request.keep_patterns,
            &request.pattern_choices,
            &request.growth,
            &request.lld_choices,
            local,
            mappings,
            &self.before,
            &self.after,
        ))?;
        Ok(())
    }
}

fn invalid() -> WorkcopyError {
    WorkcopyError::new("clone_growth_selection_invalid")
}

pub(super) fn samples(
    snapshot: &VersionedDashboardSnapshot,
    model: &SourceModel,
    facts: &SourceFacts,
) -> Vec<CloneSeriesOption> {
    let mut result = Vec::new();
    for widget in model
        .widgets
        .iter()
        .filter(|widget| widget.widget_type == "svggraph")
    {
        let fields = snapshot.raw_api_document()["pages"][widget.widget.page_index]["widgets"]
            [widget.widget.widget_index]["fields"]
            .as_array();
        let Some(fields) = fields else { continue };
        let names: Vec<_> = fields
            .iter()
            .filter_map(|field| field["name"].as_str())
            .collect();
        for dataset in &widget.datasets {
            if dataset.itemids.len() != 2
                || dataset.item_references != 0
                || !dataset.host_patterns.is_empty()
                || !dataset.item_patterns.is_empty()
                || (snapshot.server_version().major == 8 && dataset.dataset_type != Some(0))
            {
                continue;
            }
            let index = dataset.index;
            let prefix = format!("ds.{index}.itemids.");
            let third_color = format!("ds.{index}.color.2");
            if names
                .iter()
                .filter(|name| name.starts_with(&prefix))
                .count()
                != 2
                || names.contains(&third_color.as_str())
            {
                continue;
            }
            let rows: Vec<_> = (0..2)
                .filter_map(|position| {
                    let name = format!("{prefix}{position}");
                    let field = widget.sources.iter().find(|source| {
                        source.field.field_name == name
                            && source.applicability == Applicability::Editable
                    })?;
                    let SourceKind::Item { itemid } = &field.kind else {
                        return None;
                    };
                    let item = facts.items.get(itemid)?;
                    let host = facts.hosts.get(&item.hostid)?;
                    Some(CloneSeriesOption {
                        field: field.field.clone(),
                        hostid: host.hostid.clone(),
                        widget_name: widget.name.clone(),
                        dataset_index: index,
                        position,
                        source: SeriesLabel {
                            host: host.name.clone(),
                            item: item.name.clone(),
                            key: item.key.clone(),
                        },
                    })
                })
                .collect();
            if rows.len() == 2 && rows[0].hostid != rows[1].hostid {
                result.extend(rows);
            }
        }
    }
    result
}

pub(super) struct Growth {
    pub transform: Option<CloneCardinalityTransform>,
    pub preview: CloneGrowthPreview,
}

pub(super) struct GrowthSelection {
    sample: CloneSeriesOption,
    rows: Vec<CloneSeriesOption>,
}

fn plain_unsigned_enabled(item: &ItemDetails) -> bool {
    item.flags == ItemFlags::Plain
        && item.value_type == 3
        && item.enabled == Some(true)
        && item.discovery.is_none()
        && is_zabbix_id(&item.itemid)
        && is_zabbix_id(&item.hostid)
}

fn kept_source_signature(row: &CloneSeriesOption, item: &ItemDetails) -> Option<(String, String)> {
    (item.hostid == row.hostid && item.key == row.source.key && plain_unsigned_enabled(item))
        .then(|| (item.key.clone(), item.units.clone()))
}

/// A choice is useful only when both rows of its original data set survive.
fn complete_independent_pairs(
    options: Vec<CloneSeriesOption>,
    signature: impl Fn(&CloneSeriesOption) -> Option<(String, String)>,
) -> Vec<CloneSeriesOption> {
    let mut groups = std::collections::BTreeMap::new();
    for row in &options {
        let current = signature(row);
        let entry = groups
            .entry((row.field.widget.clone(), row.dataset_index))
            .or_insert((0usize, 0usize, current.clone(), true, 0u8));
        entry.0 += 1;
        entry.1 += usize::from(current.is_some());
        entry.3 &= current == entry.2;
        if row.position < 2 {
            entry.4 |= 1 << row.position;
        }
    }
    options
        .into_iter()
        .filter(|row| {
            groups
                .get(&(row.field.widget.clone(), row.dataset_index))
                .is_some_and(|group| group.0 == 2 && group.1 == 2 && group.3 && group.4 == 3)
        })
        .collect()
}

impl WorkcopyService {
    /// Search only the hosts visible to the active connection and bind the
    /// annotations to the exact saved clone before and after the network read.
    pub async fn clone_growth_hosts(
        &self,
        reader: &ReadOnlyGateway,
        branch: &SavedCloneWorkcopy,
        expected_fingerprint: &str,
        search: &str,
    ) -> Result<CloneGrowthHosts, WorkcopyError> {
        if branch.local().fingerprint() != expected_fingerprint {
            return Err(WorkcopyError::new("clone_local_changed"));
        }
        let intent = branch.draft().intent();
        if reader.identity().fingerprint() != intent.server_identity_fingerprint()
            || reader.capabilities().version.to_string() != intent.server_version()
        {
            return Err(WorkcopyError::new("clone_intent_server_changed"));
        }
        self.validate_saved_clone_current(branch)?;
        if !branch.can_extend_kept_growth() {
            return Err(invalid());
        }
        let found = self.clone_target_hosts(reader, search).await?;
        self.validate_saved_clone_current(branch)?;
        let sources: std::collections::BTreeSet<_> = branch
            .draft()
            .mapping()
            .mappings
            .iter()
            .map(|mapping| mapping.source_host.hostid.as_str())
            .collect();
        let selected: std::collections::BTreeSet<_> = intent
            .target()
            .hosts
            .iter()
            .map(|host| host.hostid.as_str())
            .collect();
        let hosts = found
            .objects
            .into_iter()
            .map(|host| {
                let unavailable_reason = if sources.contains(host.hostid.as_str()) {
                    Some("source")
                } else if selected.contains(host.hostid.as_str()) {
                    Some("selected")
                } else {
                    None
                };
                CloneGrowthHost {
                    hostid: host.hostid,
                    name: host.name,
                    unavailable_reason,
                }
            })
            .collect();
        Ok(CloneGrowthHosts {
            local_fingerprint: expected_fingerprint.to_owned(),
            hosts,
            truncated: found.truncated,
        })
    }

    async fn kept_growth_options(
        &self,
        reader: &ReadOnlyGateway,
        branch: &SavedCloneWorkcopy,
    ) -> Result<(SourceModel, SourceFacts, Vec<CloneSeriesOption>), WorkcopyError> {
        let first = branch.first_kept_growth().ok_or_else(invalid)?;
        let source = branch.draft().intent().source();
        let (_, local, model) =
            self.clone_setup_source(reader, &source.source_workcopy_id, &source.connection_id)?;
        let facts = crate::resolver::collect_source_facts(reader, &model)
            .await
            .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let items: std::collections::BTreeMap<_, _> = model
            .sources()
            .filter_map(|(_, source)| {
                let SourceKind::Item { itemid } = &source.kind else {
                    return None;
                };
                facts
                    .items
                    .get(itemid)
                    .map(|item| (source.field.clone(), item))
            })
            .collect();
        let first_supported = first.items().all(|item| {
            plain_unsigned_enabled(item)
                && item.key == first.item.key
                && item.units == first.item.units
        });
        let options = complete_independent_pairs(samples(&local, &model, &facts), |row| {
            let item = items.get(&row.field)?;
            if !(first_supported
                && row.field.widget != first.sample.widget
                && row.source.key != first.item.key
                && first.items().all(|existing| existing.hostid != row.hostid))
            {
                return None;
            }
            kept_source_signature(row, item)
        });
        Ok((model, facts, options))
    }

    pub async fn clone_growth_edit_options(
        &self,
        reader: &ReadOnlyGateway,
        branch: &SavedCloneWorkcopy,
    ) -> Result<Vec<CloneSeriesOption>, WorkcopyError> {
        self.validate_saved_clone_current(branch)?;
        self.kept_growth_options(reader, branch)
            .await
            .map(|(_, _, options)| options)
    }

    pub async fn edit_saved_clone_growth(
        &self,
        reader: &ReadOnlyGateway,
        branch: SavedCloneWorkcopy,
        request: CloneGrowthEditRequest,
    ) -> Result<CloneGrowthEdit, WorkcopyError> {
        if branch.local().fingerprint() != request.expected_local_fingerprint {
            return Err(WorkcopyError::new("clone_local_changed"));
        }
        let _ = self.revalidate_saved_clone(reader, &branch).await?;
        let first = branch.first_kept_growth().ok_or_else(invalid)?;
        if branch
            .draft()
            .mapping()
            .mappings
            .iter()
            .any(|mapping| mapping.source_host.hostid == request.growth.target_hostid)
        {
            return Err(invalid());
        }
        let (model, facts, options) = self.kept_growth_options(reader, &branch).await?;
        let mut mappings = branch.draft().mapping().mappings.clone();
        let mut selected = branch.draft().intent().target().hosts.clone();
        let selection = GrowthSelection::add_slot(
            &request.growth,
            &options,
            &model,
            &facts,
            reader,
            &mut mappings,
            &mut selected,
        )
        .await?;
        let added = selection
            .kept(&mappings)
            .filter(|series| series.independent_of(first))
            .ok_or_else(|| WorkcopyError::new("clone_growth_metric_incompatible"))?;
        let local = crate::clone_mapping::extend_kept_growth(branch.local(), &mappings, added)
            .map_err(|error| WorkcopyError::new(error.code()))?;
        let mut preview = selection.plan(&mappings)?.preview;
        preview.fingerprint = fingerprint(&(
            branch.local_id(),
            branch.draft().intent().mapping_revision(),
            branch.local().storage_fingerprint(),
            &request.growth,
            added,
            local.storage_fingerprint(),
            &preview.before,
            &preview.after,
        ))?;
        let Some(confirmed) = request.growth_fingerprint else {
            return Ok(CloneGrowthEdit::Preview(preview));
        };
        if confirmed != preview.fingerprint {
            return Err(WorkcopyError::new("clone_growth_preview_required"));
        }
        self.save_clone_growth_extension(branch, added.clone())
            .map(|branch| CloneGrowthEdit::Saved(Box::new(branch)))
    }
}

impl GrowthSelection {
    fn kept<'a>(&self, mappings: &'a [SourceHostMapping]) -> Option<&'a AddedCloneSeries> {
        mappings
            .iter()
            .filter_map(|mapping| mapping.added_series.as_ref())
            .find(|added| added.sample == self.sample.field)
    }

    pub(super) async fn add_slot(
        input: &CloneGrowthRequest,
        options: &[CloneSeriesOption],
        model: &SourceModel,
        facts: &SourceFacts,
        reader: &ReadOnlyGateway,
        mappings: &mut [SourceHostMapping],
        selected: &mut Vec<HostListing>,
    ) -> Result<Self, WorkcopyError> {
        let sample = options
            .iter()
            .find(|option| option.field == input.sample)
            .ok_or_else(invalid)?;
        let rows: Vec<_> = options
            .iter()
            .filter(|option| {
                option.field.widget == sample.field.widget
                    && option.dataset_index == sample.dataset_index
            })
            .cloned()
            .collect();
        let kept = rows
            .iter()
            .filter(|row| {
                mappings.iter().any(|mapping| {
                    mapping.source_host.hostid == row.hostid
                        && mapping.decision == SourceHostDecision::KeepSource
                })
            })
            .count();
        if kept != 0 && (kept != 2 || model.profile != zdashstitch_zabbix::AdapterProfile::V8_0) {
            return Err(WorkcopyError::new("clone_growth_pair_replacement_required"));
        }
        if !is_zabbix_id(&input.target_hostid)
            || input.target_hostid == sample.hostid
            || (kept == 2 && rows.iter().any(|row| row.hostid == input.target_hostid))
            || selected
                .iter()
                .any(|host| host.hostid == input.target_hostid)
        {
            return Err(invalid());
        }
        let mapping = mappings
            .iter_mut()
            .find(|mapping| mapping.source_host.hostid == sample.hostid)
            .ok_or_else(invalid)?;
        if kept == 0
            && mapping
                .references
                .iter()
                .any(|row| matches!(row.widget_type.as_str(), "item" | "graph"))
        {
            return Err(WorkcopyError::new("clone_growth_single_host_widget"));
        }
        if kept == 0 && mapping.references.len() != 1 {
            return Err(WorkcopyError::new("clone_growth_other_references"));
        }
        let request = ReplaceHostRequest {
            source_hostid: sample.hostid.clone(),
            target_hostid: input.target_hostid.clone(),
            scope: ResolveScope::Dashboard,
        };
        let target = collect_target_facts(
            reader,
            model,
            &request.source_hostid,
            &request.target_hostid,
        )
        .await
        .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let resolved = resolve_replace_host(model, &request, facts, &target)
            .map_err(|error| WorkcopyError::from_resolver(&error))?;
        let host = resolved
            .target_host
            .ok_or_else(|| WorkcopyError::new("clone_target_not_visible"))?;
        let extra = TargetSlot {
            slot_id: TargetSlotId(format!("extra-{}", sample.hostid)),
            host,
        };
        let mut row = resolved
            .rows
            .into_iter()
            .find(|row| row.field == sample.field)
            .ok_or_else(invalid)?;
        selected.push(HostListing {
            hostid: extra.host.hostid.clone(),
            host: extra.host.host.clone(),
            name: extra.host.name.clone(),
            groups: vec![],
            templates: vec![],
        });
        let resolution = target_resolution(extra.slot_id.clone(), &mut row);
        if kept == 2 {
            let incompatible = || WorkcopyError::new("clone_growth_metric_incompatible");
            let item_for = |series: &CloneSeriesOption| {
                let source = model
                    .sources()
                    .find(|(_, entry)| entry.field == series.field)?
                    .1;
                let SourceKind::Item { itemid } = &source.kind else {
                    return None;
                };
                facts.items.get(itemid).cloned()
            };
            let Some(Evidence::Item(evidence)) = &resolution.evidence else {
                return Err(incompatible());
            };
            let found = reader
                .items_by_ids(std::slice::from_ref(&evidence.itemid))
                .await
                .map_err(|error| WorkcopyError::from_zabbix(&error))?;
            let [item] = found.as_slice() else {
                return Err(incompatible());
            };
            let item = item.clone();
            let added = AddedCloneSeries {
                sample: sample.field.clone(),
                dataset_index: sample.dataset_index,
                retained: [
                    item_for(&rows[0]).ok_or_else(incompatible)?,
                    item_for(&rows[1]).ok_or_else(incompatible)?,
                ],
                slot: extra,
                item,
                resolution,
            };
            if !added.valid_for(mapping) {
                return Err(incompatible());
            }
            mapping.added_series = Some(added);
        } else {
            let SourceHostDecision::TargetSlots(targets) = &mut mapping.decision else {
                return Err(invalid());
            };
            targets.push(extra);
            mapping.references[0].targets.push(resolution);
        }
        Ok(Self {
            sample: sample.clone(),
            rows,
        })
    }

    pub(super) fn plan(&self, mappings: &[SourceHostMapping]) -> Result<Growth, WorkcopyError> {
        let sample = &self.sample;
        if let Some(added) = self.kept(mappings) {
            let before: Vec<_> = self.rows.iter().map(|row| row.source.clone()).collect();
            let mut after = before.clone();
            after.push(SeriesLabel {
                host: added.slot.host.name.clone(),
                item: added.item.name.clone(),
                key: added.item.key.clone(),
            });
            return Ok(Growth {
                transform: None,
                preview: CloneGrowthPreview {
                    fingerprint: String::new(),
                    before,
                    after,
                },
            });
        }
        let mut source_series = Vec::new();
        let mut slots = Vec::new();
        let mut resolutions = Vec::new();
        let mut before = Vec::new();
        let mut extra = None;
        for row in &self.rows {
            let mapping = mappings
                .iter()
                .find(|mapping| mapping.source_host.hostid == row.hostid)
                .ok_or_else(invalid)?;
            let SourceHostDecision::TargetSlots(targets) = &mapping.decision else {
                return Err(invalid());
            };
            let slot = targets.first().ok_or_else(invalid)?;
            let reference = mapping
                .references
                .iter()
                .find(|reference| reference.field == row.field)
                .ok_or_else(invalid)?;
            source_series.push(SourceSeries {
                slot_id: slot.slot_id.clone(),
                field: row.field.clone(),
            });
            slots.push(slot.clone());
            resolutions.push(reference.targets.first().ok_or_else(invalid)?.clone());
            before.push(row.source.clone());
            if row.field == sample.field {
                extra = targets.get(1).zip(reference.targets.get(1));
            }
        }
        let (extra_slot, extra_resolution) = extra.ok_or_else(invalid)?;
        slots.push(extra_slot.clone());
        resolutions.push(extra_resolution.clone());
        let request = CardinalityRequest {
            widget_type: "svggraph".into(),
            source_slot_ids: source_series
                .iter()
                .map(|series| series.slot_id.clone())
                .collect(),
            target_slots: slots,
            datasets: vec![SvgDatasetCardinality {
                dataset_index: sample.dataset_index,
                binding: SeriesBindingKind::ExplicitItem,
                source_series,
                template_slot_id: Some(TargetSlotId(format!("host-{}", sample.hostid))),
                target_resolutions: resolutions,
                // Scope of this GUI path. It adds exactly one row to an existing pair.
                max_series: 3,
            }],
        };
        let plan = plan_cardinality(&request);
        if !plan.is_ready() {
            return Err(WorkcopyError::new("clone_growth_metric_incompatible"));
        }
        let after = request
            .target_slots
            .iter()
            .zip(&request.datasets[0].target_resolutions)
            .map(|(slot, resolution)| {
                let Some(Evidence::Item(item)) = &resolution.evidence else {
                    return Err(WorkcopyError::new("clone_growth_metric_incompatible"));
                };
                Ok(SeriesLabel {
                    host: slot.host.name.clone(),
                    item: item.name.clone(),
                    key: item.key.clone(),
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Growth {
            transform: Some(CloneCardinalityTransform {
                widget: sample.field.widget.clone(),
                plan,
                added_item_colors: Default::default(),
            }),
            preview: CloneGrowthPreview {
                fingerprint: String::new(),
                before,
                after,
            },
        })
    }
}

#[cfg(test)]
mod option_tests {
    use super::{
        CloneSeriesOption, SeriesLabel, complete_independent_pairs, kept_source_signature,
    };
    use crate::resolver::{FieldAddress, WidgetAddress};
    use zdashstitch_zabbix::{ItemDetails, ItemFlags};

    fn row(widget: usize, position: usize, host: &str) -> CloneSeriesOption {
        CloneSeriesOption {
            field: FieldAddress {
                widget: WidgetAddress {
                    page_index: 0,
                    widget_index: widget,
                    dashboard_pageid: None,
                    widgetid: None,
                },
                field_name: format!("ds.0.itemids.{position}"),
            },
            hostid: host.into(),
            widget_name: String::new(),
            dataset_index: 0,
            position,
            source: SeriesLabel {
                host: host.into(),
                item: "Metric".into(),
                key: "metric".into(),
            },
        }
    }

    #[test]
    fn incomplete_overlapping_pair_is_not_offered_for_growth() {
        let rows = vec![
            row(0, 0, "A"),
            row(0, 1, "C"),
            row(1, 0, "D"),
            row(1, 1, "E"),
        ];
        let options = complete_independent_pairs(rows, |entry| {
            (entry.hostid != "A").then(|| (entry.source.key.clone(), "B".into()))
        });
        assert_eq!(
            options
                .iter()
                .map(|entry| entry.hostid.as_str())
                .collect::<Vec<_>>(),
            ["D", "E"]
        );
        assert_eq!(
            options
                .iter()
                .map(|entry| entry.position)
                .collect::<Vec<_>>(),
            [0, 1]
        );
        let valid = |entry: &CloneSeriesOption| Some((entry.source.key.clone(), "B".into()));
        assert!(complete_independent_pairs(vec![row(0, 0, "A")], valid).is_empty());
        let mut mismatch = row(0, 1, "B");
        mismatch.source.key = "different".into();
        assert!(complete_independent_pairs(vec![row(0, 0, "A"), mismatch], valid).is_empty());
        assert!(complete_independent_pairs(vec![row(0, 0, "A"), row(0, 0, "B")], valid).is_empty());
        assert!(
            complete_independent_pairs(vec![row(0, 0, "A"), row(0, 1, "B")], |entry| Some((
                entry.source.key.clone(),
                entry.hostid.clone()
            )))
            .is_empty()
        );
        assert!(
            complete_independent_pairs(vec![row(0, 0, "A"), row(0, 1, "B")], |entry| (entry
                .hostid
                != "B")
                .then(|| (entry.source.key.clone(), "B".into())))
            .is_empty()
        );
    }

    #[test]
    fn source_signature_rejects_wrong_owner_float_and_discovered_items() {
        let option = row(0, 0, "40001");
        let mut item = ItemDetails {
            itemid: "1".into(),
            hostid: "40001".into(),
            key: "metric".into(),
            name: "Metric".into(),
            value_type: 3,
            units: "B".into(),
            flags: ItemFlags::Plain,
            enabled: Some(true),
            templateid: None,
            discovery: None,
            owner_name: None,
        };
        assert_eq!(
            kept_source_signature(&option, &item),
            Some(("metric".into(), "B".into()))
        );
        item.value_type = 0;
        assert!(kept_source_signature(&option, &item).is_none());
        item.value_type = 3;
        item.flags = ItemFlags::Discovered;
        assert!(kept_source_signature(&option, &item).is_none());
        item.flags = ItemFlags::Plain;
        item.enabled = Some(false);
        assert!(kept_source_signature(&option, &item).is_none());
        item.enabled = None;
        assert!(kept_source_signature(&option, &item).is_none());
        item.enabled = Some(true);
        item.hostid = "40002".into();
        assert!(kept_source_signature(&option, &item).is_none());
    }
}
