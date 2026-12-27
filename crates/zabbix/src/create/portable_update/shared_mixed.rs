// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use super::*;
use crate::create::content_fingerprint;
use graph_8_0::shared_mixed::{CONTRACT, readback_fingerprint};

const DOMAIN: &[u8] = b"zdashstitch-shared-mixed-update-8-0-0\0";

pub(super) fn fingerprint(
    snapshot: &VersionedDashboardSnapshot,
    additions: &[Vec<[u32; 4]>],
) -> Option<String> {
    let raw = snapshot.raw_api_document();
    readback_fingerprint(raw)?;
    let access = DashboardAccessState::read(raw)?;
    if !access.private || !access.users.is_empty() || !access.groups.is_empty() {
        return None;
    }
    let mut raw = raw.clone();
    let pages = raw["pages"].as_array_mut()?;
    if additions.len() != pages.len() {
        return None;
    }
    for (page, additions) in pages.iter_mut().zip(additions) {
        let widgets = page["widgets"].as_array_mut()?;
        for bounds in additions {
            let widget = widgets
                .iter_mut()
                .find(|widget| geometry(widget).as_ref() == Some(bounds))?;
            if widget["type"] != "item" || widget.as_object_mut()?.remove("widgetid").is_none() {
                return None;
            }
        }
    }
    VersionedDashboardSnapshot::from_adapter_raw(
        snapshot.connection_id().to_owned(),
        snapshot.server_version().clone(),
        raw,
    )
    .ok()?
    .fingerprint_with_canonical_order(DOMAIN)
    .ok()
}

impl ReadWriteGateway {
    /// Proof for adding one slot to the shared role of several graphs and card groups.
    pub async fn verify_eight_zero_portable_shared_mixed_growth(
        &self,
        target: VersionedDashboardSnapshot,
        document: &Value,
        links: &[LinkedGraphCompositionPage],
        groups: &[(usize, bool)],
        role_len: usize,
        draft_fingerprint: &str,
    ) -> Result<VerifiedPortableUpdate, CreateRejection> {
        target.check_portable_update_scope()?;
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with("contract", CONTRACT)
        };
        let name = document["name"].as_str().ok_or_else(unverified)?;
        if !(3..=4).contains(&role_len)
            || self.capabilities().version != *target.server_version()
            || !is_private_owner(
                target.raw_api_document(),
                self.reader().identity().account_userid(),
            )
            || !matches!(self.reader().matches_live_version().await, Ok(true))
            || !self
                .portable_target_is_editable(target.dashboard_id())
                .await
        {
            return Err(unverified());
        }
        let proof = self
            .verify_shared_mixed_sources(
                document,
                target.connection_id(),
                draft_fingerprint,
                name,
                groups,
                role_len,
            )
            .await?;
        let change =
            growth_change(&target, document, links, groups, role_len).ok_or_else(unverified)?;
        Ok(VerifiedPortableUpdate {
            target,
            graphs: vec![proof],
            params: change.params,
            expected: change.expected,
            readback: change.readback,
            differences: change.differences,
            repeats_append: false,
            access: None,
            previous_mixed_sources: None,
            fixed_clock_append: None,
        })
    }
}

struct GrowthChange {
    params: Value,
    expected: String,
    readback: PortableUpdateReadback,
    differences: Vec<PortableUpdateDifference>,
}

fn growth_change(
    target: &VersionedDashboardSnapshot,
    document: &Value,
    links: &[LinkedGraphCompositionPage],
    groups: &[(usize, bool)],
    role_len: usize,
) -> Option<GrowthChange> {
    use PortableUpdateDifference::{AddWidget, Field, UnchangedWidget};

    readback_fingerprint(target.raw_api_document())?;
    let mut candidate = target.raw_api_document().clone();
    let mut params_pages = Vec::new();
    let mut differences = Vec::new();
    let mut additions = Vec::new();
    let before_pages = candidate["pages"].as_array_mut()?;
    let desired_pages = document["pages"].as_array()?;
    if before_pages.len() != desired_pages.len() || before_pages.len() != links.len() {
        return None;
    }
    let new_ids = placeholder_ids(
        before_pages
            .iter()
            .flat_map(|page| page["widgets"].as_array().into_iter().flatten())
            .filter_map(|widget| widget["widgetid"].as_str()),
        links
            .iter()
            .flat_map(|link| &link.widgetids)
            .filter(|id| id.is_none())
            .count(),
    )?;
    let mut new_ids = new_ids.into_iter();
    let mut roles = groups.iter().flat_map(|(width, shared)| {
        (0..*width).map(move |index| {
            (
                *width == 1 && *shared,
                *width == role_len && index + 1 == role_len,
            )
        })
    });
    for ((before, desired), link) in before_pages.iter_mut().zip(desired_pages).zip(links) {
        let pageid = link.pageid.as_deref()?;
        let page_name = before["name"].as_str()?.to_owned();
        let existing = before["widgets"].as_array_mut()?;
        let desired = desired["widgets"].as_array()?;
        let ids = link.widgetids.iter().flatten().collect::<BTreeSet<_>>();
        if desired.len() != link.widgetids.len()
            || ids.len() != existing.len()
            || ids.len() != link.widgetids.iter().flatten().count()
        {
            return None;
        }
        let mut patches = Vec::new();
        let mut new_cards = Vec::new();
        let mut changed_page = false;
        for (wanted, id) in desired.iter().zip(&link.widgetids) {
            let (expands, added_card) = roles.next()?;
            match id {
                Some(id) if !added_card => {
                    let widget = existing
                        .iter_mut()
                        .find(|widget| widget["widgetid"] == id.as_str())?;
                    let mut patch = json!({"widgetid":id});
                    if expands {
                        let (name, value) = repeated_growth::appended_graph_item(
                            &widget["fields"],
                            &wanted["fields"],
                        )?;
                        widget["fields"] = wanted["fields"].clone();
                        patch["fields"] = wanted["fields"].clone();
                        differences.push(Field {
                            page: page_name.clone(),
                            widget: widget["name"].as_str()?.to_owned(),
                            name,
                            before: None,
                            after: value,
                        });
                        changed_page = true;
                    }
                    // This local comparison preserves each logical widget's
                    // geometry and prevents swapped equally named widgets.
                    if rect(widget)? != rect(wanted)? {
                        return None;
                    }
                    if !expands {
                        let [x, y, _, _] = rect(widget)?;
                        differences.push(UnchangedWidget {
                            page: page_name.clone(),
                            name: widget["name"].as_str()?.to_owned(),
                            x,
                            y,
                        });
                    }
                    patches.push(patch);
                }
                None if added_card => {
                    let bounds @ [x, y, _, _] = geometry(wanted)?;
                    if !has_room(existing, wanted)? || wanted["type"] != "item" {
                        return None;
                    }
                    let name = wanted["name"].as_str()?.to_owned();
                    differences.push(AddWidget {
                        page: page_name.clone(),
                        name: name.clone(),
                        x,
                        y,
                    });
                    differences.push(Field {
                        page: page_name.clone(),
                        widget: name,
                        name: "itemid.0".into(),
                        before: None,
                        after: wanted["fields"][0]["value"].as_str()?.to_owned(),
                    });
                    new_cards.push(bounds);
                    patches.push(wanted.clone());
                    let mut widget = wanted.clone();
                    widget["widgetid"] = json!(new_ids.next()?);
                    existing.push(widget);
                    changed_page = true;
                }
                _ => return None,
            }
        }
        if before["dashboard_pageid"] != pageid {
            return None;
        }
        let mut patch = json!({"dashboard_pageid":pageid});
        if changed_page {
            patch["widgets"] = json!(patches);
        }
        params_pages.push(patch);
        additions.push(new_cards);
    }
    if roles.next().is_some() || content_fingerprint(&candidate)? != content_fingerprint(document)?
    {
        return None;
    }
    let candidate = VersionedDashboardSnapshot::from_adapter_raw(
        target.connection_id().to_owned(),
        target.server_version().clone(),
        candidate,
    )
    .ok()?;
    let expected = fingerprint(&candidate, &additions)?;
    Some(GrowthChange {
        params: json!({"dashboardid":target.dashboard_id(),"pages":params_pages}),
        expected,
        readback: PortableUpdateReadback::ExpandedSharedMixed { additions },
        differences,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ZabbixVersion;

    fn snapshot(raw: Value) -> VersionedDashboardSnapshot {
        VersionedDashboardSnapshot::from_adapter_raw(
            "fixture".into(),
            ZabbixVersion {
                major: 8,
                minor: 0,
                patch: 0,
            },
            raw,
        )
        .unwrap_or_else(|_| panic!("fixture snapshot"))
    }

    fn fixture(slots: usize) -> Value {
        let pages: Vec<_> = (0..2).map(|p| {
            let first = 100 + p * 10;
            let mut fields = vec![json!({"type":"0","name":"ds.0.dataset_type","value":"0"})];
            for (i, color) in ["FF0000","0040FF","00B85C"].into_iter().take(slots).enumerate() {
                fields.extend([
                    json!({"type":"4","name":format!("ds.0.itemids.{i}"),"value":(first + i).to_string()}),
                    json!({"type":"1","name":format!("ds.0.color.{i}"),"value":color}),
                ]);
            }
            let mut widgets = vec![json!({"widgetid":(30+p*10).to_string(),
                "type":"svggraph","name":"Graph","x":"0","y":"0","width":"18","height":"4",
                "view_mode":"0","fields":fields})];
            widgets.extend((0..slots).map(|i| json!({"widgetid":(31+p*10+i).to_string(),
                "type":"item","name":"Card","x":(18+i*12).to_string(),"y":"0","width":"12","height":"4",
                "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":(first+i).to_string()}]})));
            json!({"dashboard_pageid":(10+p).to_string(),"name":format!("Page {p}"),"display_period":"0","widgets":widgets})
        }).collect();
        json!({"dashboardid":"1","name":"Dashboard","display_period":"30","auto_start":"1",
            "private":"1","userid":"2","users":[],"userGroups":[],"pages":pages})
    }

    #[test]
    fn shared_growth_keeps_existing_widget_ids_and_accepts_only_new_card_ids() {
        let prior = snapshot(fixture(2));
        let desired = fixture(3);
        let links = [
            LinkedGraphCompositionPage {
                pageid: Some("10".into()),
                widgetids: vec![
                    Some("30".into()),
                    Some("31".into()),
                    Some("32".into()),
                    None,
                ],
            },
            LinkedGraphCompositionPage {
                pageid: Some("11".into()),
                widgetids: vec![
                    Some("40".into()),
                    Some("41".into()),
                    Some("42".into()),
                    None,
                ],
            },
        ];
        let groups = [(1, true), (3, true), (1, true), (3, true)];
        let mut wire = desired.clone();
        for page in wire["pages"].as_array_mut().into_iter().flatten() {
            for widget in page["widgets"].as_array_mut().into_iter().flatten() {
                if let Some(object) = widget.as_object_mut() {
                    object.remove("widgetid");
                }
            }
        }
        let proposal = growth_change(&prior, &wire, &links, &groups, 3)
            .unwrap_or_else(|| panic!("matching graph and card expansion"));
        let mut observed = desired;
        observed["pages"][0]["widgets"][3]["widgetid"] = json!("99");
        observed["pages"][1]["widgets"][3]["widgetid"] = json!("98");
        for page in observed["pages"].as_array_mut().into_iter().flatten() {
            if let Some(widgets) = page["widgets"].as_array_mut() {
                widgets.reverse();
                for widget in widgets {
                    if let Some(fields) = widget["fields"].as_array_mut() {
                        fields.reverse();
                    }
                }
            }
        }
        assert!(
            proposal
                .readback
                .matches_fingerprint(&snapshot(observed.clone()), &proposal.expected)
        );
        for (page, widget, key, wrong) in [
            (0, 3, "widgetid", json!("88")),
            (1, 0, "x", json!("43")),
            (0, 1, "name", json!("Changed")),
            (1, 0, "widgetid", json!("31")),
        ] {
            let mut changed = observed.clone();
            changed["pages"][page]["widgets"][widget][key] = wrong;
            assert!(
                !proposal
                    .readback
                    .matches_fingerprint(&snapshot(changed), &proposal.expected)
            );
        }
        observed["userid"] = json!("3");
        assert!(
            !proposal
                .readback
                .matches_fingerprint(&snapshot(observed), &proposal.expected)
        );
    }
}
