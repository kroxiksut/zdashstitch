// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{BTreeMap, BTreeSet};

use super::*;

pub(super) fn normalize_ids(pages: &mut [Value], links: &[NewGraphIds]) -> Option<()> {
    if pages.len() != links.len() {
        return None;
    }
    for (page, link) in pages.iter_mut().zip(links) {
        if link.new_page {
            page.as_object_mut()?.remove("dashboard_pageid")?;
        }
        let widgets = page["widgets"].as_array_mut()?;
        let first_new = widgets.len().checked_sub(link.new_widgets)?;
        if link.new_page && first_new != 0 {
            return None;
        }
        for widget in &mut widgets[first_new..] {
            widget.as_object_mut()?.remove("widgetid")?;
            widget["fields"]
                .as_array_mut()?
                .sort_by_cached_key(Value::to_string);
        }
    }
    Some(())
}

pub(super) fn make_change(
    target: &VersionedDashboardSnapshot,
    graph: &VerifiedDashboardCreate,
    links: Vec<LinkedGraphCompositionPage>,
) -> Option<(Value, Value, PortableUpdateReadback)> {
    let before = target.raw_api_document();
    if !graph_8_0::graph_readback_supported(before) {
        return None;
    }
    let desired = graph.create_params["pages"].as_array()?;
    if desired.len() != links.len() {
        return None;
    }
    let old_pages = by_id(before["pages"].as_array()?, "dashboard_pageid")?;
    let mut new_pages = placeholder_ids(old_pages.keys().copied(), desired.len())?.into_iter();
    let old_widget_ids = old_pages.values().flat_map(|page| {
        page["widgets"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|widget| widget["widgetid"].as_str())
    });
    let new_widget_count = links
        .iter()
        .flat_map(|link| &link.widgetids)
        .filter(|id| id.is_none())
        .count();
    let mut new_widgets = placeholder_ids(old_widget_ids, new_widget_count)?.into_iter();
    let mut used_pages = BTreeSet::new();
    let mut wire_pages = Vec::with_capacity(links.len());
    let mut expected_pages = Vec::with_capacity(links.len());
    let mut ids = Vec::with_capacity(links.len());
    for (desired, link) in desired.iter().zip(links) {
        let requested = desired["widgets"].as_array()?;
        if requested.len() != link.widgetids.len() {
            return None;
        }
        let mut expected;
        let mut wire;
        let new = link.pageid.is_none();
        let allocated;
        if let Some(pageid) = link.pageid {
            if !used_pages.insert(pageid.clone()) {
                return None;
            }
            let old = *old_pages.get(pageid.as_str())?;
            if old["display_period"] != desired["display_period"] {
                return None;
            }
            let mut retained = BTreeMap::new();
            let mut additions = Vec::new();
            for (widgetid, widget) in link.widgetids.into_iter().zip(requested) {
                if let Some(widgetid) = widgetid {
                    if retained.insert(widgetid, widget).is_some() {
                        return None;
                    }
                } else {
                    additions.push(widget);
                }
            }
            expected = old.clone();
            wire = json!({"dashboard_pageid":pageid});
            let mut updated = Vec::with_capacity(requested.len());
            let mut patches = Vec::with_capacity(requested.len());
            for existing in old["widgets"].as_array()? {
                let id = existing["widgetid"].as_str()?;
                let Some(desired) = retained.remove(id) else {
                    continue;
                };
                let mut prior = existing.clone();
                prior.as_object_mut()?.remove("widgetid")?;
                prior["fields"]
                    .as_array_mut()?
                    .sort_by_cached_key(Value::to_string);
                let mut comparable = desired.clone();
                comparable["fields"]
                    .as_array_mut()?
                    .sort_by_cached_key(Value::to_string);
                let mut piece = existing.clone();
                let mut patch = json!({"widgetid":id});
                if piece["name"] != desired["name"] {
                    piece["name"] = desired["name"].clone();
                    patch["name"] = piece["name"].clone();
                }
                prior["name"] = desired["name"].clone();
                if geometry(&prior)? != geometry(desired)?
                    || prior["fields"] != comparable["fields"]
                {
                    if !graph
                        .scoped_graph
                        .as_ref()?
                        .proves_two_ordinary_rows(desired["fields"].as_array()?)
                    {
                        return None;
                    }
                    if allowed_graph_fields(
                        &prior["fields"],
                        &comparable["fields"],
                        PortableUpdateSources::PatternColor("ds.0.color.0"),
                    )? {
                        patch["fields"] = desired["fields"].clone();
                        piece["fields"] = desired["fields"].clone();
                        prior["fields"] = comparable["fields"].clone();
                    }
                    patch_geometry(&mut piece, desired, &mut patch);
                    for key in GEOMETRY {
                        prior[key] = desired[key].clone();
                    }
                }
                if prior != comparable || !has_room(&updated, &piece)? {
                    return None;
                }
                updated.push(piece);
                patches.push(patch);
            }
            if !retained.is_empty() {
                return None;
            }
            allocated = additions.len();
            for desired in additions {
                if !has_room(&updated, desired)? {
                    return None;
                }
                patches.push(desired.clone());
                let mut desired = desired.clone();
                desired["widgetid"] = json!(new_widgets.next()?);
                updated.push(desired);
            }
            if old["name"] != desired["name"] {
                wire["name"] = desired["name"].clone();
                expected["name"] = desired["name"].clone();
            }
            if expected["widgets"].as_array()? != &updated {
                wire["widgets"] = json!(patches);
                expected["widgets"] = json!(updated);
            }
        } else {
            if link.widgetids.iter().any(Option::is_some) {
                return None;
            }
            wire = desired.clone();
            expected = wire.clone();
            expected["dashboard_pageid"] = json!(new_pages.next()?);
            allocated = requested.len();
            for widget in expected["widgets"].as_array_mut()? {
                widget["widgetid"] = json!(new_widgets.next()?);
            }
        }
        wire_pages.push(wire);
        expected_pages.push(expected);
        ids.push(NewGraphIds {
            new_page: new,
            new_widgets: allocated,
        });
    }
    let mut expected = before.clone();
    expected["pages"] = json!(expected_pages);
    expected["name"] = json!(graph.name);
    Some((
        json!({"dashboardid":target.dashboard_id(),"name":graph.name,"pages":wire_pages}),
        expected,
        PortableUpdateReadback::LinkedComposition { pages: ids },
    ))
}

pub(super) fn expand_mixed_hosts(
    target: &VersionedDashboardSnapshot,
    graph: &VerifiedDashboardCreate,
    links: Vec<LinkedGraphCompositionPage>,
) -> Option<(Value, Value, PortableUpdateReadback)> {
    if !graph.scoped_graph.as_ref()?.is_host_expansion() {
        return None;
    }
    let mut expected = target.raw_api_document().clone();
    if expected["name"] != graph.name {
        return None;
    }
    let pages = expected["pages"].as_array_mut()?;
    let desired = graph.create_params["pages"].as_array()?;
    if pages.len() != 2 || links.len() != 2 || desired.len() != 2 {
        return None;
    }
    let new_id = placeholder_ids(
        pages
            .iter()
            .flat_map(|page| page["widgets"].as_array().into_iter().flatten())
            .filter_map(|widget| widget["widgetid"].as_str()),
        1,
    )?
    .pop()?;
    let mut payload_pages = Vec::with_capacity(pages.len());
    for (index, ((page, wanted), link)) in pages.iter_mut().zip(desired).zip(links).enumerate() {
        let pageid = link.pageid?;
        if page["dashboard_pageid"] != pageid
            || page["name"] != wanted["name"]
            || page["display_period"] != wanted["display_period"]
        {
            return None;
        }
        let before = page["widgets"].as_array_mut()?;
        let desired = wanted["widgets"].as_array()?;
        let append_item = index == 0;
        if before.len() != if append_item { 3 } else { 1 }
            || desired.len() != before.len() + usize::from(append_item)
            || link.widgetids.len() != desired.len()
            || link
                .widgetids
                .iter()
                .take(before.len())
                .any(Option::is_none)
            || (append_item && link.widgetids.last()?.is_some())
        {
            return None;
        }
        let mut patches = Vec::with_capacity(desired.len());
        for widget in before.iter_mut() {
            let id = widget["widgetid"].as_str()?;
            let position = link
                .widgetids
                .iter()
                .position(|stored| stored.as_deref() == Some(id))?;
            let proposed = desired.get(position)?;
            let mut prior = widget.clone();
            prior.as_object_mut()?.remove("widgetid")?;
            let mut patch = json!({"widgetid":id});
            if prior["type"] == "svggraph" {
                if !allowed_graph_fields(
                    &prior["fields"],
                    &proposed["fields"],
                    PortableUpdateSources::ThreeOrdinary,
                )? {
                    return None;
                }
                prior["fields"] = proposed["fields"].clone();
                patch["fields"] = proposed["fields"].clone();
            }
            if prior != *proposed {
                return None;
            }
            if let Some(fields) = patch.get("fields") {
                widget["fields"] = fields.clone();
            }
            patches.push(patch);
        }
        if append_item {
            let item = desired.last()?;
            if item["type"] != "item" || !has_room(before, item)? {
                return None;
            }
            patches.push(item.clone());
            let mut item = item.clone();
            item["widgetid"] = json!(new_id);
            before.push(item);
        }
        payload_pages.push(json!({"dashboard_pageid":pageid,"widgets":patches}));
    }
    Some((
        json!({"dashboardid":target.dashboard_id(),"pages":payload_pages}),
        expected,
        PortableUpdateReadback::ExpandedMixedHosts,
    ))
}

fn by_id<'a>(rows: &'a [Value], key: &str) -> Option<BTreeMap<&'a str, &'a Value>> {
    let mapped = rows
        .iter()
        .map(|row| Some((row[key].as_str()?, row)))
        .collect::<Option<BTreeMap<_, _>>>()?;
    (rows.len() == mapped.len()).then_some(mapped)
}

pub(super) fn rename_pattern_companion(
    target: &VersionedDashboardSnapshot,
    graph: &VerifiedDashboardCreate,
    links: &[LinkedGraphPage],
) -> Option<(Value, Value, PortableUpdateReadback)> {
    if !graph.scoped_graph.as_ref()?.is_pattern_graph_and_item() {
        return None;
    }
    let mut expected = target.raw_api_document().clone();
    if expected["name"] != graph.name
        || graph_8_0::pattern_graph_and_item_readback(&expected) != Some(true)
    {
        return None;
    }
    let [page] = expected["pages"].as_array_mut()?.as_mut_slice() else {
        return None;
    };
    let [wanted] = graph.create_params["pages"].as_array()?.as_slice() else {
        return None;
    };
    let [link] = links else {
        return None;
    };
    if page["dashboard_pageid"] != link.pageid
        || page["name"] != wanted["name"]
        || page["display_period"] != wanted["display_period"]
        || link.widgetids.len() != 2
    {
        return None;
    }
    let mut patches = Vec::with_capacity(2);
    for widget in page["widgets"].as_array_mut()? {
        let id = widget["widgetid"].as_str()?.to_owned();
        let index = link.widgetids.iter().position(|expected| *expected == id)?;
        let patch = patch_linked_widget(
            widget,
            &wanted["widgets"][index],
            &id,
            LinkedWidgetChange::Labels,
        )?;
        if patch.get("name").is_some() != (widget["type"] == "item") {
            return None;
        }
        patches.push(patch);
    }
    Some((
        json!({"dashboardid":target.dashboard_id(),"pages":[
            {"dashboard_pageid":link.pageid,"widgets":patches}
        ]}),
        expected,
        PortableUpdateReadback::UpdatedPatternItemName,
    ))
}

pub(super) fn expand_independent_role(
    target: &VersionedDashboardSnapshot,
    graph: &VerifiedDashboardCreate,
    links: Vec<LinkedGraphPage>,
) -> Option<(Value, Value, PortableUpdateReadback)> {
    if !graph.scoped_graph.as_ref()?.is_independent_role_expansion() {
        return None;
    }
    let mut expected = target.raw_api_document().clone();
    if expected["name"] != graph.name
        || (graph_8_0::independent_role_pairs_readback(&expected) != Some(true)
            && graph_8_0::independent_role_expansion_readback(&expected) != Some(true))
    {
        return None;
    }
    let pages = expected["pages"].as_array_mut()?;
    let desired = graph.create_params["pages"].as_array()?;
    if pages.len() != 2 || desired.len() != 2 || links.len() != 2 {
        return None;
    }
    let mut payload = Vec::with_capacity(2);
    let mut changed_page = None;
    for (index, ((page, wanted), link)) in pages.iter_mut().zip(desired).zip(links).enumerate() {
        if page["dashboard_pageid"] != link.pageid
            || page["name"] != wanted["name"]
            || page["display_period"] != wanted["display_period"]
            || link.widgetids.len() != 2
        {
            return None;
        }
        let mut patches = Vec::with_capacity(2);
        let mut page_changed = false;
        for widget in page["widgets"].as_array_mut()? {
            let id = widget["widgetid"].as_str()?.to_owned();
            let position = link
                .widgetids
                .iter()
                .position(|candidate| *candidate == id)?;
            let proposed = wanted["widgets"].as_array()?.get(position)?;
            let mut previous = widget.clone();
            previous.as_object_mut()?.remove("widgetid")?;
            let mut comparison = proposed.clone();
            if previous["type"] == "svggraph"
                && previous["fields"].as_array()?.len() == 5
                && comparison["fields"].as_array()?.len() == 7
            {
                if !allowed_graph_fields(
                    &previous["fields"],
                    &comparison["fields"],
                    PortableUpdateSources::ThreeOrdinary,
                )? || changed_page.replace(index).is_some()
                {
                    return None;
                }
                previous["fields"] = comparison["fields"].clone();
                widget["fields"] = comparison["fields"].clone();
                patches.push(json!({"widgetid":id,"fields":comparison["fields"]}));
                page_changed = true;
            } else {
                patches.push(json!({"widgetid":id}));
            }
            previous["fields"]
                .as_array_mut()?
                .sort_by_cached_key(Value::to_string);
            comparison["fields"]
                .as_array_mut()?
                .sort_by_cached_key(Value::to_string);
            if previous != comparison {
                return None;
            }
        }
        let mut page_wire = json!({"dashboard_pageid":link.pageid});
        if page_changed {
            page_wire["widgets"] = json!(patches);
        }
        payload.push(page_wire);
    }
    Some((
        json!({"dashboardid":target.dashboard_id(),"pages":payload}),
        expected,
        PortableUpdateReadback::ExpandedIndependentRole {
            page: changed_page?,
        },
    ))
}

pub(super) fn replace_independent_role_host(
    target: &VersionedDashboardSnapshot,
    graph: &VerifiedDashboardCreate,
    links: Vec<LinkedGraphPage>,
) -> Option<(Value, Value, PortableUpdateReadback)> {
    if !graph.scoped_graph.as_ref()?.is_independent_role_pairs() {
        return None;
    }
    let mut expected = target.raw_api_document().clone();
    if expected["name"] != graph.name
        || graph_8_0::independent_role_pairs_readback(&expected) != Some(true)
    {
        return None;
    }
    let pages = expected["pages"].as_array_mut()?;
    let desired = graph.create_params["pages"].as_array()?;
    if pages.len() != 2 || desired.len() != 2 || links.len() != 2 {
        return None;
    }
    let mut payload = Vec::with_capacity(pages.len());
    let mut changed_page = None;
    for (page_index, ((page, wanted), link)) in pages.iter_mut().zip(desired).zip(links).enumerate()
    {
        if page["dashboard_pageid"] != link.pageid
            || page["name"] != wanted["name"]
            || page["display_period"] != wanted["display_period"]
            || link.widgetids.len() != 2
        {
            return None;
        }
        let mut patches = Vec::with_capacity(2);
        for widget in page["widgets"].as_array_mut()? {
            let id = widget["widgetid"].as_str()?.to_owned();
            let index = link.widgetids.iter().position(|expected| *expected == id)?;
            let patch = patch_linked_widget(
                widget,
                &wanted["widgets"][index],
                &id,
                LinkedWidgetChange::CompositionReferences,
            )?;
            if patch.get("fields").is_some() {
                patches.push(patch);
            }
        }
        let mut payload_page = json!({"dashboard_pageid":link.pageid});
        if !patches.is_empty() {
            if patches.len() != 2 || changed_page.replace(page_index).is_some() {
                return None;
            }
            payload_page["widgets"] = json!(patches);
        }
        payload.push(payload_page);
    }
    Some((
        json!({"dashboardid":target.dashboard_id(),"pages":payload}),
        expected,
        PortableUpdateReadback::UpdatedIndependentRolePairs {
            page: changed_page?,
        },
    ))
}

pub(super) fn append_linked_mixed_item(
    target: &VersionedDashboardSnapshot,
    graph: &VerifiedDashboardCreate,
    link: LinkedGraphCompositionPage,
) -> Option<(Value, Value, PortableUpdateReadback)> {
    if !graph.scoped_graph.as_ref()?.is_linked_item_append() {
        return None;
    }
    let mut expected = target.raw_api_document().clone();
    graph_8_0::linked_item_page_readback(&expected)?;
    if expected["name"] != graph.name {
        return None;
    }
    let current_page = &mut expected["pages"][0];
    let incoming_page = &graph.create_params["pages"][0];
    let pageid = link.pageid?;
    if current_page["dashboard_pageid"] != pageid
        || current_page["name"] != incoming_page["name"]
        || current_page["display_period"] != incoming_page["display_period"]
    {
        return None;
    }
    let previous = current_page["widgets"].as_array_mut()?;
    let desired = incoming_page["widgets"].as_array()?;
    let (new_id, old_links) = link.widgetids.split_last()?;
    if !(2..=3).contains(&previous.len())
        || desired.len() != previous.len() + 1
        || old_links.len() != previous.len()
        || new_id.is_some()
    {
        return None;
    }
    let mut patches = Vec::with_capacity(desired.len());
    for widget in previous.iter() {
        let id = widget["widgetid"].as_str()?;
        let position = old_links
            .iter()
            .position(|link| link.as_deref() == Some(id))?;
        let mut comparison = widget.clone();
        patch_linked_widget(
            &mut comparison,
            &desired[position],
            id,
            LinkedWidgetChange::Labels,
        )?;
        if comparison != *widget {
            return None;
        }
        patches.push(json!({"widgetid":id}));
    }
    let newest = desired.last()?;
    if newest["type"] != "item" || !has_room(previous, newest)? {
        return None;
    }
    let assigned = placeholder_ids(
        previous
            .iter()
            .filter_map(|widget| widget["widgetid"].as_str()),
        1,
    )?
    .pop()?;
    let mut widget = newest.clone();
    widget["widgetid"] = json!(assigned);
    previous.push(widget);
    patches.push(newest.clone());
    Some((
        json!({"dashboardid":target.dashboard_id(),"pages":[
            {"dashboard_pageid":pageid,"widgets":patches}
        ]}),
        expected,
        PortableUpdateReadback::AppendedLinkedMixedItem {
            widget_count: desired.len(),
        },
    ))
}

pub(super) fn append_linked_mixed_page(
    target: &VersionedDashboardSnapshot,
    graphs: &[VerifiedDashboardCreate],
    links: Vec<LinkedGraphCompositionPage>,
) -> Option<(Value, Value, PortableUpdateReadback)> {
    let before = target.raw_api_document();
    graph_8_0::linked_mixed_pages_readback(before)?;
    let pages = before["pages"].as_array()?;
    let (added, retained) = graphs.split_last()?;
    let (new_link, old_links) = links.split_last()?;
    if !(1..=2).contains(&pages.len())
        || retained.len() != pages.len()
        || old_links.len() != pages.len()
        || new_link.pageid.is_some()
        || !matches!(new_link.widgetids.as_slice(), [None, None])
    {
        return None;
    }
    let added_proof = added.scoped_graph.as_ref()?;
    if added.name != before["name"].as_str()? || !added_proof.is_graph_and_item() {
        return None;
    }
    let mut payload_pages = Vec::with_capacity(graphs.len());
    for ((page, proposal), link) in pages.iter().zip(retained).zip(old_links) {
        if proposal.name != added.name
            || !added_proof.same_mixed_pair_evidence(proposal.scoped_graph.as_ref()?)
            || page["dashboard_pageid"].as_str()? != link.pageid.as_deref()?
        {
            return None;
        }
        let wanted = &proposal.create_params["pages"][0];
        if page["name"] != wanted["name"]
            || page["display_period"] != wanted["display_period"]
            || link.widgetids.len() != 2
        {
            return None;
        }
        for widget in page["widgets"].as_array()? {
            let id = widget["widgetid"].as_str()?;
            let position = link
                .widgetids
                .iter()
                .position(|stored| stored.as_deref() == Some(id))?;
            let mut comparison = widget.clone();
            patch_linked_widget(
                &mut comparison,
                &wanted["widgets"][position],
                id,
                LinkedWidgetChange::Labels,
            )?;
            if comparison != *widget {
                return None;
            }
        }
        payload_pages.push(json!({"dashboard_pageid":page["dashboard_pageid"]}));
    }
    let mut added_page = added.create_params["pages"][0].clone();
    for widget in added_page["widgets"].as_array()? {
        let anchor = retained[0].create_params["pages"][0]["widgets"]
            .as_array()?
            .iter()
            .find(|old| old["type"] == widget["type"])?;
        let mut without_rename = widget.clone();
        without_rename["name"] = anchor["name"].clone();
        if without_rename != *anchor {
            return None;
        }
    }
    payload_pages.push(added_page.clone());
    added_page["dashboard_pageid"] = json!(
        placeholder_ids(
            pages
                .iter()
                .filter_map(|page| page["dashboard_pageid"].as_str()),
            1,
        )?
        .pop()?
    );
    let ids = placeholder_ids(
        pages
            .iter()
            .flat_map(|page| page["widgets"].as_array().into_iter().flatten())
            .filter_map(|widget| widget["widgetid"].as_str()),
        2,
    )?;
    for (widget, id) in added_page["widgets"].as_array_mut()?.iter_mut().zip(ids) {
        widget["widgetid"] = json!(id);
    }
    let mut expected = before.clone();
    expected["pages"].as_array_mut()?.push(added_page);
    Some((
        json!({"dashboardid":target.dashboard_id(),"pages":payload_pages}),
        expected,
        PortableUpdateReadback::AppendedLinkedMixedPage {
            page_count: payload_pages.len(),
        },
    ))
}

fn rename(
    differences: &mut Vec<PortableUpdateDifference>,
    object: &'static str,
    old: &Value,
    new: &Value,
) -> Option<()> {
    let before = old["name"].as_str()?;
    let after = new["name"].as_str()?;
    if before != after {
        differences.push(PortableUpdateDifference::Name {
            object,
            before: before.into(),
            after: after.into(),
        });
    }
    Some(())
}

pub(super) fn differences(before: &Value, after: &Value) -> Option<Vec<PortableUpdateDifference>> {
    use PortableUpdateDifference::*;
    let mut result = Vec::new();
    rename(&mut result, "dashboard", before, after)?;
    let before = before["pages"].as_array()?;
    let after = after["pages"].as_array()?;
    let old_pages = by_id(before, "dashboard_pageid")?;
    let new_pages = by_id(after, "dashboard_pageid")?;
    for (index, page) in before.iter().enumerate() {
        let old_name = page["name"].as_str()?;
        let matching = new_pages.get(page["dashboard_pageid"].as_str()?);
        if matching.is_none() {
            result.push(RemovePage {
                name: old_name.into(),
                number: index + 1,
            });
        }
        let updated_widgets = matching.map_or(Some(BTreeMap::new()), |matching| {
            by_id(matching["widgets"].as_array()?, "widgetid")
        })?;
        for widget in page["widgets"].as_array()? {
            if !updated_widgets.contains_key(widget["widgetid"].as_str()?) {
                let [x, y, ..] = rect(widget)?;
                result.push(RemoveWidget {
                    page: old_name.into(),
                    name: widget["name"].as_str()?.into(),
                    x,
                    y,
                });
            }
        }
    }
    for (index, page) in after.iter().enumerate() {
        let name = page["name"].as_str()?;
        let id = page["dashboard_pageid"].as_str()?;
        let old_widgets = if let Some(old) = old_pages.get(id) {
            let from = page_position(before, id)?;
            if from != index {
                result.push(MovePage {
                    name: name.into(),
                    from: from + 1,
                    to: index + 1,
                });
            }
            rename(&mut result, "page", old, page)?;
            by_id(old["widgets"].as_array()?, "widgetid")?
        } else {
            result.push(AddPage {
                name: name.into(),
                number: index + 1,
            });
            BTreeMap::new()
        };
        for widget in page["widgets"].as_array()? {
            if let Some(old) = old_widgets.get(widget["widgetid"].as_str()?) {
                rename(&mut result, "widget", old, widget)?;
                geometry_difference(&mut result, old, widget, name)?;
                field_differences(&mut result, old, widget, name)?;
            } else {
                let [x, y, ..] = rect(widget)?;
                result.push(AddWidget {
                    page: name.into(),
                    name: widget["name"].as_str()?.into(),
                    x,
                    y,
                });
            }
        }
    }
    Some(result)
}
