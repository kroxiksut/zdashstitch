// SPDX-License-Identifier: MIT OR Apache-2.0

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zdashstitch_core::formats::{GraphSeries, ItemExpansion, Layout, TypedProjectFormat};

use super::{
    BTreeMap, BTreeSet, Cardinality, HostSelection, OfflineDashboard, OfflineDashboardStore,
    OfflinePageView, Page, ProjectRoot, Role, Selection, TypedPortableBundle, WRITE_LOCK, Widget,
    WorkcopyError, ZabbixWidgetFieldValue, corrupt, now_ms, set_reusable_info, sources_conflict,
};
use crate::portable_lld_review::{linked_period_fields, place_portable_layouts};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleGrowthRequest {
    expected_revision: u64,
    role_id: String,
    operation: RoleGrowthOperation,
    confirmation: Option<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum RoleGrowthOperation {
    Shared,
    Separate { widget_id: String },
    LinkedPeriod { consumer_host: String },
}

#[derive(Serialize)]
pub struct RoleGrowthResult {
    preview: RoleGrowthPreview,
    #[serde(skip_serializing_if = "Option::is_none")]
    page: Option<OfflinePageView>,
}

#[derive(Serialize)]
struct RoleGrowthPreview {
    fingerprint: String,
    role_id: String,
    added_slot: String,
    copied_slots: Vec<SlotCopy>,
    pages: Vec<AffectedPage>,
}

#[derive(Serialize)]
struct SlotCopy {
    from: String,
    to: String,
}

#[derive(Serialize)]
struct AffectedPage {
    id: String,
    name: String,
    widgets: Vec<AffectedWidget>,
}

#[derive(Serialize)]
struct AffectedWidget {
    id: String,
    name: String,
    added_rows: usize,
    added_cards: usize,
    placement_changes: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    added_host_pattern: Option<String>,
}

struct LinkedPeriodGrowth<'a> {
    page_id: &'a str,
    provider_id: String,
    consumer: Option<(String, &'a str)>,
}

impl OfflineDashboardStore {
    pub fn grow_role(
        &self,
        dashboard_id: &str,
        page_id: &str,
        request: &RoleGrowthRequest,
    ) -> Result<RoleGrowthResult, WorkcopyError> {
        let _lock = WRITE_LOCK
            .lock()
            .map_err(|_| WorkcopyError::new("storage_write_failed"))?;
        let mut file = self.load()?;
        let dashboard = file
            .dashboards
            .iter_mut()
            .find(|dashboard| dashboard.local_id == dashboard_id)
            .ok_or_else(|| WorkcopyError::new("offline_dashboard_not_found"))?;
        if dashboard.revision != request.expected_revision {
            return Err(WorkcopyError::new("offline_page_conflict"));
        }
        let (bundle, preview) = prepare(dashboard, page_id, request)?;
        let Some(confirmation) = request.confirmation.as_deref() else {
            return Ok(RoleGrowthResult {
                preview,
                page: None,
            });
        };
        if confirmation != preview.fingerprint {
            return Err(sources_conflict());
        }

        dashboard.bundle = bundle;
        dashboard.revision = dashboard.revision.checked_add(1).ok_or_else(corrupt)?;
        dashboard.updated_at_ms = now_ms().max(dashboard.updated_at_ms);
        let ProjectRoot::Dashboard(root) = &dashboard.bundle.project.root else {
            return Err(corrupt());
        };
        let page = root
            .pages
            .iter()
            .find(|page| page.id == page_id)
            .ok_or_else(corrupt)?;
        if matches!(request.operation, RoleGrowthOperation::Separate { .. })
            && let Some(state) = file
                .reusable
                .get_mut(dashboard_id)
                .and_then(|pages| pages.get_mut(page_id))
        {
            state.edited(page);
        }
        let mut snapshot = self.page_snapshot(dashboard, page.clone())?.view()?;
        set_reusable_info(&mut snapshot, &file.reusable, dashboard_id, page_id);
        self.write(&file)?;
        Ok(RoleGrowthResult {
            preview,
            page: Some(snapshot),
        })
    }
}

fn prepare(
    dashboard: &OfflineDashboard,
    page_id: &str,
    request: &RoleGrowthRequest,
) -> Result<(TypedPortableBundle, RoleGrowthPreview), WorkcopyError> {
    let before = &dashboard.bundle;
    let mut after = before.clone();
    let (ProjectRoot::Dashboard(old_root), ProjectRoot::Dashboard(new_root)) =
        (&before.project.root, &mut after.project.root)
    else {
        return Err(corrupt());
    };
    let page = new_root
        .pages
        .iter_mut()
        .find(|page| page.id == page_id)
        .ok_or_else(|| WorkcopyError::new("offline_page_not_found"))?;
    let role_id = request.role_id.as_str();
    let role = before
        .project
        .roles
        .get(role_id)
        .filter(|role| role.cardinality == Cardinality::Many)
        .ok_or_else(sources_conflict)?;
    let slots = role
        .slots
        .as_deref()
        .filter(|slots| !slots.is_empty())
        .ok_or_else(sources_conflict)?;
    let roles = &mut after.project.roles;
    let mut used_slots = roles
        .values()
        .flat_map(|role| role.slots.iter().flatten().cloned())
        .collect::<BTreeSet<_>>();
    let mut slot_ids =
        (1..=used_slots.len() + slots.len() + 1).map(|number| format!("node-{number}"));
    let mut next_slot = || {
        slot_ids
            .find(|candidate| used_slots.insert(candidate.clone()))
            .ok_or_else(corrupt)
    };
    let (grown_role, copied_slots) = match &request.operation {
        RoleGrowthOperation::Shared | RoleGrowthOperation::LinkedPeriod { .. } => {
            (role_id.to_owned(), Vec::new())
        }
        RoleGrowthOperation::Separate { widget_id } => {
            let Some(Widget::Graph { series, .. }) = page
                .widgets
                .iter_mut()
                .find(|widget| widget.id() == widget_id)
            else {
                return Err(sources_conflict());
            };
            if count_all_series(series, role_id) == 0 {
                return Err(sources_conflict());
            }
            let new_role = (1..=roles.len() + 1)
                .map(|number| format!("role-{number}"))
                .find(|candidate| !roles.contains_key(candidate))
                .ok_or_else(corrupt)?;
            let copied_slots = slots
                .iter()
                .map(|from| {
                    Ok(SlotCopy {
                        from: from.clone(),
                        to: next_slot()?,
                    })
                })
                .collect::<Result<Vec<_>, WorkcopyError>>()?;
            let slot_map = copied_slots
                .iter()
                .map(|copy| (&copy.from, &copy.to))
                .collect::<BTreeMap<_, _>>();
            for entry in series
                .iter_mut()
                .filter(|entry| entry.hosts.role == role_id)
            {
                entry.hosts.role.clone_from(&new_role);
                if let Some(slot_id) = &mut entry.hosts.slot_id {
                    *slot_id = (*slot_map.get(slot_id).ok_or_else(sources_conflict)?).clone();
                }
            }
            (new_role, copied_slots)
        }
    };
    let mut new_slots = if copied_slots.is_empty() {
        slots.to_vec()
    } else {
        copied_slots.iter().map(|copy| copy.to.clone()).collect()
    };
    let added_slot = next_slot()?;
    new_slots.push(added_slot.clone());
    let linked_growth = match &request.operation {
        RoleGrowthOperation::Shared => {
            grow_linked_period_provider(before, page, role_id, slots, &added_slot).map(
                |provider_id| LinkedPeriodGrowth {
                    page_id,
                    provider_id,
                    consumer: None,
                },
            )
        }
        RoleGrowthOperation::LinkedPeriod { consumer_host } => {
            let provider_id =
                grow_linked_period_provider(before, page, role_id, slots, &added_slot)
                    .ok_or_else(sources_conflict)?;
            let consumer_id = grow_linked_period_consumer(before, page, consumer_host)
                .ok_or_else(sources_conflict)?;
            Some(LinkedPeriodGrowth {
                page_id,
                provider_id,
                consumer: Some((consumer_id, consumer_host)),
            })
        }
        RoleGrowthOperation::Separate { .. } => None,
    };
    roles.insert(
        grown_role.clone(),
        Role {
            slots: Some(new_slots),
            ..role.clone()
        },
    );
    let pages = affected_pages(
        &old_root.pages,
        &new_root.pages,
        &before.project.roles,
        roles,
        &grown_role,
        !matches!(request.operation, RoleGrowthOperation::Separate { .. }),
        linked_growth.as_ref(),
    )?;
    if pages.is_empty() {
        return Err(sources_conflict());
    }
    after.project.format = after
        .project
        .format
        .max(TypedProjectFormat::for_roles(&after.project.roles));
    after.validate().map_err(|_| sources_conflict())?;
    let fingerprint_input = serde_json::to_vec(&(
        "offline-role-growth-v1",
        dashboard.revision,
        page_id,
        role_id,
        &request.operation,
        before,
        &after,
        &pages,
    ))
    .map_err(|_| corrupt())?;
    let fingerprint = format!("{:x}", Sha256::digest(fingerprint_input));
    Ok((
        after,
        RoleGrowthPreview {
            fingerprint,
            role_id: grown_role,
            added_slot,
            copied_slots,
            pages,
        },
    ))
}

fn grow_linked_period_consumer(
    before: &TypedPortableBundle,
    page: &mut Page,
    exact_host: &str,
) -> Option<String> {
    if exact_host.is_empty()
        || exact_host.len() > 255
        || exact_host.trim() != exact_host
        || exact_host.contains('*')
        || exact_host.chars().any(char::is_control)
    {
        return None;
    }
    let [_, Widget::Zabbix { id, fields, .. }] = page.widgets.as_mut_slice() else {
        return None;
    };
    let host_field = |index| {
        fields
            .iter()
            .find(|field| field.name == format!("ds.0.hosts.{index}") && field.field_type == 1)
    };
    let mut added = host_field(0)?.clone();
    let ZabbixWidgetFieldValue::DynamicPattern { value, role } = &mut added.value else {
        return None;
    };
    let ZabbixWidgetFieldValue::DynamicPattern {
        value: second,
        role: second_role,
    } = &host_field(1)?.value
    else {
        return None;
    };
    let mask_role = before.project.roles.get(role)?;
    if role != second_role
        || mask_role.cardinality != Cardinality::Many
        || mask_role.slots.is_some()
        || [value.as_str(), second.as_str()]
            .into_iter()
            .any(|old| old.contains('*') || old.eq_ignore_ascii_case(exact_host))
    {
        return None;
    }
    added.name = "ds.0.hosts.2".into();
    *value = exact_host.to_owned();
    fields.push(added);
    Some(id.clone())
}

fn grow_linked_period_provider(
    before: &TypedPortableBundle,
    page: &mut Page,
    role: &str,
    slots: &[String],
    added_slot: &str,
) -> Option<String> {
    let (0, 1, consumer) = linked_period_fields(before)? else {
        return None;
    };
    if slots.len() != 2 || consumer.len() != 12 || consumer.iter().any(|field| {
        matches!(&field.value, ZabbixWidgetFieldValue::DynamicPattern { role: used, .. } if used == role)
    }) {
        return None;
    }
    let [Widget::Zabbix { id, fields, .. }, _] = page.widgets.as_mut_slice() else {
        return None;
    };
    if fields.len() != 6
        || !fields.iter().any(|field| {
            field.name == "ds.0.dataset_type"
                && field.field_type == 0
                && matches!(field.value, ZabbixWidgetFieldValue::Integer { value: 0 })
        })
    {
        return None;
    }
    let mut lld_row = None;
    for (index, slot) in slots.iter().enumerate() {
        let field = fields
            .iter()
            .find(|field| field.name == format!("ds.0.itemids.{index}"))?;
        if field.field_type != 4 {
            return None;
        }
        let hosts = match &field.value {
            ZabbixWidgetFieldValue::LldInstance { hosts, .. } if lld_row.is_none() => {
                lld_row = Some((index, field));
                hosts
            }
            ZabbixWidgetFieldValue::Metric { hosts, .. } => hosts,
            _ => return None,
        };
        if hosts.role != role
            || hosts.selection != Selection::Slot
            || hosts.slot_id.as_ref() != Some(slot)
        {
            return None;
        }
    }
    let (index, row) = lld_row?;
    let mut row = row.clone();
    row.name = "ds.0.itemids.2".into();
    let ZabbixWidgetFieldValue::LldInstance { hosts, .. } = &mut row.value else {
        return None;
    };
    hosts.slot_id = Some(added_slot.to_owned());
    let mut color = fields
        .iter()
        .find(|field| {
            field.name == format!("ds.0.color.{index}")
                && field.field_type == 1
                && matches!(&field.value, ZabbixWidgetFieldValue::String { value }
                if value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit()))
        })?
        .clone();
    color.name = "ds.0.color.2".into();
    fields.extend([row, color]);
    Some(id.clone())
}

fn affected_pages(
    before: &[Page],
    after: &[Page],
    before_roles: &BTreeMap<String, Role>,
    after_roles: &BTreeMap<String, Role>,
    grown_role: &str,
    shared: bool,
    linked_growth: Option<&LinkedPeriodGrowth<'_>>,
) -> Result<Vec<AffectedPage>, WorkcopyError> {
    let mut pages = Vec::new();
    for (before_page, page) in before.iter().zip(after) {
        let mut changes = page
            .widgets
            .iter()
            .map(|widget| {
                let linked_growth = linked_growth.filter(|growth| growth.page_id == page.id);
                let (name, added_rows, added_cards) = match widget {
                    Widget::Graph { title, series, .. } => {
                        (title, count_all_series(series, grown_role), 0)
                    }
                    Widget::ItemValue {
                        title,
                        hosts,
                        expansion,
                        ..
                    } => {
                        let grows = uses_all(hosts, grown_role);
                        if grows && *expansion != ItemExpansion::WidgetPerHost {
                            return Err(sources_conflict());
                        }
                        (title, 0, usize::from(grows))
                    }
                    Widget::Zabbix { name, fields, .. } => {
                        if shared
                            && fields.iter().any(|field| match &field.value {
                                ZabbixWidgetFieldValue::DynamicPattern { role, .. } => {
                                    role == grown_role
                                }
                                ZabbixWidgetFieldValue::Host {
                                    role, selection, ..
                                } => role == grown_role && *selection != Selection::Slot,
                                ZabbixWidgetFieldValue::Metric { hosts, .. }
                                | ZabbixWidgetFieldValue::LldInstance { hosts, .. } => {
                                    uses_all(hosts, grown_role)
                                }
                                _ => false,
                            })
                        {
                            return Err(sources_conflict());
                        }
                        (
                            name,
                            usize::from(
                                linked_growth
                                    .is_some_and(|growth| growth.provider_id == widget.id()),
                            ),
                            0,
                        )
                    }
                };
                Ok(AffectedWidget {
                    id: widget.id().to_owned(),
                    name: name.clone(),
                    added_rows,
                    added_cards,
                    placement_changes: false,
                    added_host_pattern: linked_growth
                        .and_then(|growth| growth.consumer.as_ref())
                        .filter(|(id, _)| id == widget.id())
                        .map(|(_, mask)| (*mask).to_owned()),
                })
            })
            .collect::<Result<Vec<_>, WorkcopyError>>()?;
        if changes.iter().any(|change| change.added_cards != 0) {
            let old_placements = placements(before_page, before_roles)?;
            let new_placements = placements(page, after_roles)?;
            for ((change, before), after) in
                changes.iter_mut().zip(old_placements).zip(new_placements)
            {
                change.placement_changes = !after.starts_with(&before);
            }
        }
        changes.retain(|change| {
            change.added_rows != 0
                || change.added_cards != 0
                || change.placement_changes
                || change.added_host_pattern.is_some()
        });
        if !changes.is_empty() {
            pages.push(AffectedPage {
                id: page.id.clone(),
                name: page.name.clone(),
                widgets: changes,
            });
        }
    }
    Ok(pages)
}

fn uses_all(hosts: &HostSelection, role_id: &str) -> bool {
    hosts.role == role_id && hosts.selection == Selection::All
}

fn count_all_series(series: &[GraphSeries], role_id: &str) -> usize {
    series
        .iter()
        .filter(|entry| uses_all(&entry.hosts, role_id))
        .count()
}

fn placements(
    page: &Page,
    roles: &BTreeMap<String, Role>,
) -> Result<Vec<Vec<[u16; 4]>>, WorkcopyError> {
    let counts = page
        .widgets
        .iter()
        .map(|widget| match widget {
            Widget::ItemValue {
                hosts,
                expansion: ItemExpansion::WidgetPerHost,
                ..
            } if hosts.selection == Selection::All => roles
                .get(&hosts.role)
                .and_then(|role| role.slots.as_ref())
                .map(Vec::len)
                .filter(|count| *count > 0)
                .ok_or_else(sources_conflict),
            _ => Ok(1),
        })
        .collect::<Result<Vec<_>, _>>()?;
    let layouts = counts
        .iter()
        .zip(&page.widgets)
        .flat_map(|(&count, widget)| std::iter::repeat_n(widget.layout(), count))
        .collect::<Vec<_>>();
    if layouts.len() > 256 {
        return Err(sources_conflict());
    }
    if counts
        .iter()
        .zip(&page.widgets)
        .any(|(&count, widget)| count > 1 && matches!(widget.layout(), Layout::Fixed { .. }))
    {
        return Err(sources_conflict());
    }
    let placed =
        place_portable_layouts(layouts.into_iter(), None).map_err(|_| sources_conflict())?;
    let mut iter = placed.into_iter();
    Ok(counts
        .into_iter()
        .map(|count| iter.by_ref().take(count).collect())
        .collect())
}
