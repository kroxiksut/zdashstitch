// SPDX-License-Identifier: MIT OR Apache-2.0

use serde_json::{Value, json};

use super::{
    LinkedGraphPage, PortableUpdateDifference, PortableUpdateReadback, VerifiedPortableUpdate,
    graph_8_0, is_private_owner, text,
};
use crate::create::{
    CreateRejection, CreateRejectionCode, VerifiedDashboardCreate, is_valid_dashboard_name,
};
use crate::{ReadWriteGateway, VersionedDashboardSnapshot};

const CONTRACT: &str = "update_copied_graph_period_patterns_and_clock_8_0_0";
const EDITABLE_FIELDS: [&[&str]; 2] = [
    &["ds.0.itemids.0", "ds.0.itemids.1"],
    &[
        "ds.0.hosts.0",
        "ds.0.hosts.1",
        "ds.0.items.0",
        "or.0.items.0",
        "problemhosts.0",
    ],
];

impl ReadWriteGateway {
    /// Make a closed update plan for the exact linked-period shape with
    /// overrides, a problem filter and a 60-second Clock page.
    pub async fn verify_eight_zero_portable_linked_period_update(
        &self,
        target: VersionedDashboardSnapshot,
        proposal: VerifiedDashboardCreate,
        links: &[LinkedGraphPage],
    ) -> std::result::Result<VerifiedPortableUpdate, CreateRejection> {
        target.check_portable_update_scope()?;
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with("contract", CONTRACT)
        };
        let context = self.publication_context();
        if !context.is_live_authenticated()
            || !graph_8_0::exact_version(target.server_version())
            || self.capabilities().version != *target.server_version()
            || proposal.server_version() != target.server_version()
            || proposal.connection_id() != target.connection_id()
            || proposal.authority_fingerprint() != context.binding_fingerprint()
            || proposal.access().is_some()
            || !is_private_owner(
                target.raw_api_document(),
                self.reader().identity().account_userid(),
            )
            || !self
                .portable_target_is_editable(target.dashboard_id())
                .await
        {
            return Err(unverified());
        }
        let (params, candidate, differences) = changes(
            &target,
            &proposal.create_params,
            proposal.content_fingerprint(),
            links,
        )
        .ok_or_else(unverified)?;
        let previous_sources = proposal
            .scoped_graph
            .as_ref()
            .ok_or_else(unverified)?
            .linked_period_update_baseline(self, target.raw_api_document())
            .await
            .map_err(|_| unverified())?
            .ok_or_else(unverified)?;
        let readback = PortableUpdateReadback::UpdatedLinkedPeriod;
        let expected = readback.fingerprint(&candidate).ok_or_else(unverified)?;
        Ok(VerifiedPortableUpdate {
            target,
            graphs: vec![proposal],
            params,
            expected,
            readback,
            differences,
            repeats_append: false,
            access: None,
            previous_mixed_sources: Some(previous_sources),
            fixed_clock_append: None,
        })
    }
}

fn changes(
    target: &VersionedDashboardSnapshot,
    proposal: &Value,
    desired_content: &str,
    links: &[LinkedGraphPage],
) -> Option<(
    Value,
    VersionedDashboardSnapshot,
    Vec<PortableUpdateDifference>,
)> {
    let raw = target.raw_api_document();
    let readback = PortableUpdateReadback::UpdatedLinkedPeriod;
    readback.fingerprint(target)?;
    let [graphs, clock] = raw["pages"].as_array()?.as_slice() else {
        return None;
    };
    let [graph_link, clock_link] = links else {
        return None;
    };
    for (page, link) in [(graphs, graph_link), (clock, clock_link)] {
        if page["dashboard_pageid"] != link.pageid
            || !page["widgets"]
                .as_array()?
                .iter()
                .map(|w| w["widgetid"].as_str())
                .eq(link.widgetids.iter().map(|id| Some(id.as_str())))
        {
            return None;
        }
    }
    let mut renamed = raw.clone();
    let mut patch = json!({"dashboardid":target.dashboard_id()});
    let mut differences = Vec::new();
    rename(
        raw,
        proposal,
        &mut renamed,
        &mut patch,
        "dashboard",
        &mut differences,
    )?;
    let graph_widgets = graphs["widgets"].as_array()?;
    let graph_page = graphs["name"].as_str()?;
    let provider_grows = graph_widgets.first()?["fields"].as_array()?.len() == 6
        && proposal["pages"][0]["widgets"][0]["fields"]
            .as_array()?
            .len()
            == 8;
    let consumer_grows = graph_widgets.get(1)?["fields"].as_array()?.len() == 12
        && proposal["pages"][0]["widgets"][1]["fields"]
            .as_array()?
            .len()
            == 13;
    if consumer_grows && !provider_grows {
        return None;
    }
    let mut widget_patches = Vec::with_capacity(graph_widgets.len());
    for (index, (current, editable)) in graph_widgets.iter().zip(EDITABLE_FIELDS).enumerate() {
        let desired = &proposal["pages"][0]["widgets"][index];
        let candidate = &mut renamed["pages"][0]["widgets"][index];
        let mut widget_patch = json!({"widgetid":current["widgetid"]});
        rename(
            current,
            desired,
            candidate,
            &mut widget_patch,
            "widget",
            &mut differences,
        )?;
        let desired_fields = desired["fields"].as_array()?;
        let widget = desired["name"].as_str()?;
        let mut changed_fields = false;
        let candidate_fields = candidate["fields"].as_array_mut()?;
        for field in &mut *candidate_fields {
            let name = field["name"].as_str()?;
            if !editable.contains(&name) {
                continue;
            }
            let desired = desired_fields.iter().find(|row| row["name"] == name)?;
            let before = text(field.get("value"))?;
            let after = text(desired.get("value"))?;
            if before != after {
                differences.push(PortableUpdateDifference::Field {
                    page: graph_page.to_owned(),
                    widget: widget.to_owned(),
                    name: name.to_owned(),
                    before: Some(before),
                    after: after.clone(),
                });
                field["value"] = json!(after);
                changed_fields = true;
            }
        }
        let added_fields: &[&str] = match index {
            0 if provider_grows => &["ds.0.itemids.2", "ds.0.color.2"],
            1 if consumer_grows => &["ds.0.hosts.2"],
            _ => &[],
        };
        for &name in added_fields {
            let added = desired_fields.iter().find(|row| row["name"] == name)?;
            differences.push(PortableUpdateDifference::Field {
                page: graph_page.to_owned(),
                widget: widget.to_owned(),
                name: name.to_owned(),
                before: None,
                after: text(added.get("value"))?,
            });
            candidate_fields.push(added.clone());
            changed_fields = true;
        }
        if changed_fields {
            widget_patch["fields"] = candidate["fields"].clone();
        }
        widget_patches.push(widget_patch);
    }
    if widget_patches
        .iter()
        .any(|widget| widget.as_object().is_some_and(|patch| patch.len() > 1))
    {
        patch["pages"] = json!([
            {"dashboard_pageid":graph_link.pageid, "widgets":widget_patches},
            {"dashboard_pageid":clock_link.pageid},
        ]);
    }
    if differences.is_empty()
        || (provider_grows && differences.len() != 2 + usize::from(consumer_grows))
        || graph_8_0::linked_period::readback_fingerprint(&renamed).as_deref()
            != Some(desired_content)
    {
        return None;
    }
    let candidate = VersionedDashboardSnapshot::from_adapter_raw(
        target.connection_id().to_owned(),
        target.server_version().clone(),
        renamed,
    )
    .ok()?;
    Some((patch, candidate, differences))
}

fn rename(
    current: &Value,
    desired: &Value,
    candidate: &mut Value,
    patch: &mut Value,
    object: &'static str,
    differences: &mut Vec<PortableUpdateDifference>,
) -> Option<()> {
    let before = current["name"].as_str()?;
    let after = desired["name"].as_str()?;
    if before != after {
        if !is_valid_dashboard_name(after) {
            return None;
        }
        differences.push(PortableUpdateDifference::Name {
            object,
            before: before.to_owned(),
            after: after.to_owned(),
        });
        candidate["name"] = json!(after);
        patch["name"] = json!(after);
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(raw: Value) -> VersionedDashboardSnapshot {
        VersionedDashboardSnapshot::from_adapter_raw(
            "linked-period-fixture".into(),
            "8.0.0".parse().unwrap_or_else(|_| panic!("version")),
            raw,
        )
        .unwrap_or_else(|_| panic!("fixture snapshot"))
    }

    fn overlaid_target() -> (Value, Vec<LinkedGraphPage>) {
        let mut raw = graph_8_0::linked_period::tests::document();
        raw["pages"][1]["display_period"] = json!("60");
        let fields = raw["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .unwrap_or_else(|| panic!("consumer fixture"));
        fields.truncate(6);
        fields.extend([
            json!({"name":"or.0.hosts.0","type":"1","value":"*"}),
            json!({"name":"or.0.items.0","type":"1","value":"CPU *"}),
            json!({"name":"or.0.invert_values","type":"0","value":"1"}),
            json!({"name":"graph_item_problems","type":"0","value":"1"}),
            json!({"name":"problemhosts.0","type":"1","value":"primary"}),
            json!({"name":"show_problems","type":"0","value":"1"}),
        ]);
        (
            raw,
            vec![
                LinkedGraphPage {
                    pageid: "4".into(),
                    widgetids: vec!["6".into(), "7".into()],
                },
                LinkedGraphPage {
                    pageid: "5".into(),
                    widgetids: vec!["8".into()],
                },
            ],
        )
    }

    #[test]
    fn linked_period_update_only_edits_allowed_fields_and_keeps_remote_ids()
    -> Result<(), &'static str> {
        let (raw, mut links) = overlaid_target();
        let target = snapshot(raw.clone());
        let mut desired = raw;
        desired["name"] = json!("Renamed dashboard");
        desired["pages"][0]["widgets"][0]["name"] = json!("Renamed provider");
        desired["pages"][0]["widgets"][0]["fields"][2]["value"] = json!("323");
        desired["pages"][0]["widgets"][1]["fields"][2]["value"] = json!("replacement");
        desired["pages"][0]["widgets"][1]["fields"][10]["value"] = json!("replacement");
        let content =
            graph_8_0::linked_period::readback_fingerprint(&desired).ok_or("desired content")?;
        let (params, candidate, differences) =
            changes(&target, &desired, &content, &links).ok_or("safe changes")?;
        assert_eq!(differences.len(), 5);
        assert_eq!(candidate.raw_api_document(), &desired);
        assert_eq!(params["pages"][0]["widgets"][0]["widgetid"], "6");
        assert_eq!(params["pages"][0]["widgets"][1]["widgetid"], "7");
        assert_eq!(params["pages"][1], json!({"dashboard_pageid":"5"}));
        assert!(params["private"].is_null());

        for (pointer, value) in [
            ("/pages/0/name", json!("Other page")),
            ("/pages/0/widgets/0/y", json!("1")),
            ("/pages/0/widgets/0/fields/3/value", json!("FF0000")),
            ("/pages/1/display_period", json!("0")),
            ("/pages/1/widgets/0/name", json!("Other Clock")),
        ] {
            let mut unrelated = desired.clone();
            *unrelated.pointer_mut(pointer).ok_or("fixture path")? = value;
            let plan = graph_8_0::linked_period::readback_fingerprint(&unrelated)
                .and_then(|content| changes(&target, &unrelated, &content, &links));
            assert!(plan.is_none(), "{pointer}");
        }
        links[0].widgetids.swap(0, 1);
        assert!(changes(&target, &desired, &content, &links).is_none());
        Ok(())
    }

    #[test]
    fn linked_period_growth_only_appends_the_new_item_and_color() -> Result<(), &'static str> {
        let (raw, links) = overlaid_target();
        let target = snapshot(raw.clone());
        let mut desired = raw;
        let fields = desired["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .ok_or("provider fields")?;
        fields.extend([
            json!({"name":"ds.0.itemids.2","type":"4","value":"323"}),
            json!({"name":"ds.0.color.2","type":"1","value":"332211"}),
        ]);
        let fingerprint =
            graph_8_0::linked_period::readback_fingerprint(&desired).ok_or("growth readback")?;
        let (params, candidate, differences) =
            changes(&target, &desired, &fingerprint, &links).ok_or("growth patch")?;
        assert_eq!(differences.len(), 2);
        assert_eq!(candidate.raw_api_document(), &desired);
        assert_eq!(params["pages"][0]["widgets"][1], json!({"widgetid":"7"}));
        assert_eq!(params["pages"][1], json!({"dashboard_pageid":"5"}));
        for (pointer, value) in [
            ("/name", json!("Different title")),
            ("/pages/0/widgets/0/fields/2/value", json!("324")),
            ("/pages/0/widgets/1/fields/4/value", json!("Changed *")),
            ("/pages/1/display_period", json!("0")),
        ] {
            let mut unrelated = desired.clone();
            *unrelated.pointer_mut(pointer).ok_or("fixture path")? = value;
            assert!(
                graph_8_0::linked_period::readback_fingerprint(&unrelated)
                    .and_then(|content| changes(&target, &unrelated, &content, &links))
                    .is_none(),
                "{pointer}"
            );
        }
        Ok(())
    }

    #[test]
    fn linked_period_growth_appends_one_exact_consumer_host() -> Result<(), &'static str> {
        let (raw, links) = overlaid_target();
        let target = snapshot(raw.clone());
        let mut desired = raw;
        desired["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .ok_or("provider fields")?
            .extend([
                json!({"name":"ds.0.itemids.2","type":"4","value":"323"}),
                json!({"name":"ds.0.color.2","type":"1","value":"332211"}),
            ]);
        let host = json!({"name":"ds.0.hosts.2","type":"1","value":"third"});
        desired["pages"][0]["widgets"][1]["fields"]
            .as_array_mut()
            .ok_or("consumer fields")?
            .push(host.clone());
        let plan = |desired: &Value| {
            graph_8_0::linked_period::readback_fingerprint(desired)
                .and_then(|content| changes(&target, desired, &content, &links))
        };
        let (params, candidate, differences) = plan(&desired).ok_or("growth patch")?;
        assert_eq!(differences.len(), 3);
        assert_eq!(candidate.raw_api_document(), &desired);
        assert_eq!(params["pages"][0]["widgets"][1]["widgetid"], "7");
        assert_eq!(params["pages"][0]["widgets"][1]["fields"][12], host);
        for (pointer, value) in [
            ("/pages/0/widgets/1/fields/12/value", json!("Third*")),
            ("/pages/0/widgets/1/fields/12/value", json!("replica")),
            ("/pages/0/widgets/1/fields/10/value", json!("third")),
            ("/pages/0/widgets/1/fields/2/value", json!("replaced")),
        ] {
            let mut unrelated = desired.clone();
            *unrelated.pointer_mut(pointer).ok_or("fixture path")? = value;
            assert!(plan(&unrelated).is_none(), "{pointer}");
        }
        desired["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .ok_or("provider fields")?
            .truncate(6);
        assert!(plan(&desired).is_none());
        Ok(())
    }

    #[test]
    fn linked_period_update_readback_detects_identity_access_and_link_changes()
    -> Result<(), &'static str> {
        let (raw, _) = overlaid_target();
        let readback = PortableUpdateReadback::UpdatedLinkedPeriod;
        let expected = readback
            .fingerprint(&snapshot(raw.clone()))
            .ok_or("readback fingerprint")?;
        let mut reordered = raw.clone();
        reordered["pages"][0]["widgets"][0]["fields"]
            .as_array_mut()
            .ok_or("fixture fields")?
            .reverse();
        assert!(readback.matches_fingerprint(&snapshot(reordered), &expected));
        for (pointer, value) in [
            ("/dashboardid", json!("22")),
            ("/userid", json!("91")),
            ("/private", json!("0")),
            ("/users", json!([{"userid":"91","permission":"3"}])),
            ("/userGroups", json!([{"usrgrpid":"91","permission":"3"}])),
            ("/pages/1/dashboard_pageid", json!("44")),
            ("/pages/0/widgets/1/widgetid", json!("66")),
            (
                "/pages/0/widgets/1/fields/0/value",
                json!("ZBCDE._timeperiod"),
            ),
            ("/pages/0/widgets/1/fields/10/value", json!("replica")),
            ("/pages/1/display_period", json!("0")),
        ] {
            let mut changed = raw.clone();
            *changed.pointer_mut(pointer).ok_or("fixture path")? = value;
            assert!(
                !readback.matches_fingerprint(&snapshot(changed), &expected),
                "{pointer}"
            );
        }
        let mut reordered = raw;
        reordered["pages"]
            .as_array_mut()
            .ok_or("fixture pages")?
            .reverse();
        assert!(!readback.matches_fingerprint(&snapshot(reordered), &expected));
        Ok(())
    }
}
