// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{
    LinkedGraphPage, PortableUpdateDifference, PortableUpdateReadback, VerifiedPortableUpdate,
    graph_8_0, is_private_owner,
};
use crate::create::{CreateRejection, CreateRejectionCode, content_fingerprint};
use crate::{DashboardAccessState, ReadWriteGateway, VersionedDashboardSnapshot};
use graph_8_0::shared_growth::{CONTRACT, rows};

const DOMAIN: &[u8] = b"zdashstitch-portable-shared-graph-growth-8-0-0\0";

pub(super) fn fingerprint(snapshot: &VersionedDashboardSnapshot) -> Option<String> {
    let raw = snapshot.raw_api_document();
    let access = DashboardAccessState::read(raw)?;
    if !graph_8_0::exact_version(snapshot.server_version())
        || !access.private
        || !access.users.is_empty()
        || !access.groups.is_empty()
    {
        return None;
    }
    rows(raw, true)?;
    snapshot.fingerprint_with_canonical_order(DOMAIN).ok()
}

impl ReadWriteGateway {
    pub async fn verify_eight_zero_portable_shared_graph_growth(
        &self,
        target: VersionedDashboardSnapshot,
        document: &Value,
        links: &[LinkedGraphPage],
        changed: &[(usize, usize)],
        draft_fingerprint: &str,
    ) -> Result<VerifiedPortableUpdate, CreateRejection> {
        target.check_portable_update_scope()?;
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with("contract", CONTRACT)
        };
        let name = document["name"].as_str().ok_or_else(unverified)?;
        if self.capabilities().version != *target.server_version()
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
        let proposal = growth_change(&target, document, links, changed).ok_or_else(unverified)?;
        let proof = self
            .verify_shared_growth_sources(
                document,
                target.connection_id(),
                draft_fingerprint,
                name,
                &proposal.changed,
            )
            .await?;
        Ok(VerifiedPortableUpdate {
            target,
            graphs: vec![proof],
            params: proposal.params,
            expected: proposal.expected,
            readback: PortableUpdateReadback::ExpandedSharedGraphs,
            differences: proposal.differences,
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
    differences: Vec<PortableUpdateDifference>,
    changed: Vec<usize>,
}

fn growth_change(
    target: &VersionedDashboardSnapshot,
    document: &Value,
    links: &[LinkedGraphPage],
    changed: &[(usize, usize)],
) -> Option<GrowthChange> {
    fingerprint(target)?;
    rows(document, false)?;
    let mut candidate = target.raw_api_document().clone();
    let mut patched_pages = Vec::new();
    let mut differences = Vec::new();
    let mut expanded = Vec::new();
    let mut flat_index = 0;
    let before_pages = candidate["pages"].as_array_mut()?;
    let intended_pages = document["pages"].as_array()?;
    if before_pages.len() != intended_pages.len() || before_pages.len() != links.len() {
        return None;
    }
    for (page_index, ((before, desired), link)) in before_pages
        .iter_mut()
        .zip(intended_pages)
        .zip(links)
        .enumerate()
    {
        let page_name = before["name"].as_str()?.to_owned();
        let desired_widgets = desired["widgets"].as_array()?;
        if before["dashboard_pageid"] != link.pageid
            || desired_widgets.len() != link.widgetids.len()
            || before["widgets"].as_array()?.len() != link.widgetids.len()
            || link.widgetids.iter().collect::<BTreeSet<_>>().len() != link.widgetids.len()
        {
            return None;
        }
        let mut widgets = Vec::new();
        let mut changed_page = false;
        for (index, (id, desired)) in link.widgetids.iter().zip(desired_widgets).enumerate() {
            let widget = before["widgets"]
                .as_array_mut()?
                .iter_mut()
                .find(|widget| widget["widgetid"] == id.as_str())?;
            let mut patch = json!({"widgetid":id});
            if changed.contains(&(page_index, index)) {
                let (name, value) = super::repeated_growth::appended_graph_item(
                    &widget["fields"],
                    &desired["fields"],
                )?;
                widget["fields"] = desired["fields"].clone();
                patch["fields"] = desired["fields"].clone();
                differences.push(PortableUpdateDifference::Field {
                    page: page_name.clone(),
                    widget: widget["name"].as_str()?.to_owned(),
                    name,
                    before: None,
                    after: value,
                });
                expanded.push(flat_index);
                changed_page = true;
            }
            flat_index += 1;
            widgets.push(patch);
        }
        let mut patch = json!({"dashboard_pageid":link.pageid});
        if changed_page {
            patch["widgets"] = json!(widgets);
        }
        patched_pages.push(patch);
    }
    if expanded.len() != changed.len()
        || expanded.len() < 2
        || content_fingerprint(&candidate)? != content_fingerprint(document)?
    {
        return None;
    }
    let candidate = VersionedDashboardSnapshot::from_adapter_raw(
        target.connection_id().to_owned(),
        target.server_version().clone(),
        candidate,
    )
    .ok()?;
    Some(GrowthChange {
        params: json!({"dashboardid":target.dashboard_id(),"pages":patched_pages}),
        expected: fingerprint(&candidate)?,
        differences,
        changed: expanded,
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

    fn field_rows() -> Value {
        json!([
            {"type":"0","name":"ds.0.dataset_type","value":"0"},
            {"type":"4","name":"ds.0.itemids.0","value":"101"},
            {"type":"1","name":"ds.0.color.0","value":"FF0000"},
            {"type":"4","name":"ds.0.itemids.1","value":"102"},
            {"type":"1","name":"ds.0.color.1","value":"0040FF"},
            {"type":"4","name":"ds.0.itemids.2","value":"103"},
            {"type":"1","name":"ds.0.color.2","value":"00B85C"},
        ])
    }

    fn dashboard() -> Value {
        let mut first = json!({"widgetid":"11","type":"svggraph","name":"CPU",
            "x":"0","y":"0","width":"18","height":"4","view_mode":"0","fields":field_rows()});
        let mut second = first.clone();
        second["widgetid"] = json!("12");
        second["y"] = json!("4");
        let third = first.clone();
        first["widgetid"] = json!("13");
        json!({
            "dashboardid":"1","userid":"2","name":"Metrics","display_period":"30",
            "auto_start":"1","private":"1","users":[],"userGroups":[],
            "pages":[
                {"dashboard_pageid":"5","name":"Overview","display_period":"0","widgets":[third,second]},
                {"dashboard_pageid":"6","name":"Details","display_period":"0","widgets":[first]},
            ],
        })
    }

    #[test]
    fn shared_growth_readback_preserves_ids_acl_and_page_order() {
        let raw = dashboard();
        let expected = fingerprint(&snapshot(raw.clone())).unwrap_or_else(|| panic!("readback"));
        let mut reordered = raw.clone();
        for page in reordered["pages"].as_array_mut().into_iter().flatten() {
            if let Some(widgets) = page["widgets"].as_array_mut() {
                widgets.reverse();
                for widget in widgets {
                    if let Some(fields) = widget["fields"].as_array_mut() {
                        fields.reverse();
                    }
                }
            }
        }
        assert_eq!(
            fingerprint(&snapshot(reordered)).as_deref(),
            Some(expected.as_str())
        );
        for (path, value) in [
            ("/userid", json!("3")),
            ("/users", json!([{"userid":"3","permission":"2"}])),
            ("/pages/1/dashboard_pageid", json!("7")),
            ("/pages/1/widgets/0/widgetid", json!("14")),
            ("/pages/1/widgets/0/x", json!("18")),
            ("/pages/1/widgets/0/fields/5/value", json!("104")),
        ] {
            let mut observed = raw.clone();
            *observed
                .pointer_mut(path)
                .unwrap_or_else(|| panic!("fixture path {path}")) = value;
            assert_ne!(
                fingerprint(&snapshot(observed)).as_deref(),
                Some(expected.as_str()),
                "{path}"
            );
        }
        let mut swapped = raw.clone();
        swapped["pages"] = json!([raw["pages"][1], raw["pages"][0]]);
        assert_ne!(
            fingerprint(&snapshot(swapped)).as_deref(),
            Some(expected.as_str())
        );
    }
}
