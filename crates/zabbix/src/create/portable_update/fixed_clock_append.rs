// SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};

use super::{PortableUpdateReadback, graph_8_0, is_private_owner, placeholder_ids, rect, text};
use crate::create::clone_8_0::portable_fixed;
use crate::create::{CreateRejection, CreateRejectionCode};
use crate::dashboard_access::SharingRole;
use crate::{ReadWriteGateway, VersionedDashboardSnapshot, is_valid_dashboard_name};

const CONTRACT: &str = "append_portable_fixed_global_view_clock_page_8_0_0";
// Requires a separate laboratory contract, including subsequent linked Update.
pub(super) const VERIFIED: bool = true;

fn clock_page(page: &Value, stored: bool) -> Option<()> {
    let page_fields = ["name", "display_period", "widgets", "dashboard_pageid"];
    let widget_fields = [
        "type",
        "name",
        "x",
        "y",
        "width",
        "height",
        "view_mode",
        "fields",
        "widgetid",
    ];
    let [widget] = page["widgets"].as_array()?.as_slice() else {
        return None;
    };
    if !graph_8_0::allowed_keys(
        page,
        if stored {
            &page_fields
        } else {
            &page_fields[..3]
        },
        &[],
    ) || !graph_8_0::allowed_keys(
        widget,
        if stored {
            &widget_fields
        } else {
            &widget_fields[..8]
        },
        &[],
    ) || !page["name"].as_str().is_some_and(is_valid_dashboard_name)
        || text(page.get("display_period")).as_deref() != Some("0")
        || widget["type"] != "clock"
        || !widget["name"].is_string()
        || text(widget.get("view_mode")).as_deref() != Some("0")
        || !widget["fields"].as_array().is_some_and(Vec::is_empty)
    {
        return None;
    }
    rect(widget)?;
    Some(())
}

pub(super) fn retained_fixed_page(raw: &Value) -> Option<Value> {
    let retained = retained_page_with_clock(raw)?;
    portable_fixed::readback_fingerprint(&retained)?;
    Some(retained)
}

pub(super) fn retained_page_with_clock(raw: &Value) -> Option<Value> {
    let [fixed, clock] = raw["pages"].as_array()?.as_slice() else {
        return None;
    };
    clock_page(clock, true)?;
    graph_8_0::unique_composition_ids(raw)?;
    let mut retained = raw.clone();
    retained["pages"] = json!([fixed]);
    Some(retained)
}

pub(super) fn fingerprint(snapshot: &VersionedDashboardSnapshot) -> Option<String> {
    let raw = snapshot.raw_api_document();
    let access = crate::DashboardAccessState::read(raw)?;
    is_private_owner(raw, &access.owner).then_some(())?;
    graph_8_0::exact_version(snapshot.server_version()).then_some(())?;
    retained_fixed_page(raw)?;
    let mut observed = raw.clone();
    observed["pages"][1]
        .as_object_mut()?
        .remove("dashboard_pageid")?;
    observed["pages"][1]["widgets"][0]
        .as_object_mut()?
        .remove("widgetid")?;
    VersionedDashboardSnapshot::from_adapter_raw(
        snapshot.connection_id().to_owned(),
        snapshot.server_version().clone(),
        observed,
    )
    .ok()?
    .fingerprint_with_canonical_order(b"zdashstitch-fixed-global-view-clock-append-8.0.0\0")
    .ok()
}

struct Insertion {
    params: Value,
    expected: Value,
}

pub(super) struct ScopedAppend {
    role: SharingRole,
    authority: String,
    attempted: AtomicBool,
}

impl ScopedAppend {
    pub(super) async fn recheck(&self, gateway: &ReadWriteGateway) -> bool {
        let context = gateway.publication_context();
        context.is_live_authenticated()
            && context.binding_fingerprint() == self.authority
            && matches!(gateway.reader().matches_live_version().await, Ok(true))
            && matches!(gateway.reader().eight_zero_sharing_role().await,
                Ok(Some(role)) if role == self.role && !role.super_admin)
    }

    pub(super) fn reserve_send(&self) -> bool {
        !self.attempted.swap(true, Ordering::AcqRel)
    }
}

impl ReadWriteGateway {
    pub fn portable_fixed_clock_append_contract_ready(&self) -> bool {
        VERIFIED && graph_8_0::exact_version(&self.capabilities().version)
    }

    /// Validate the complete private dashboard and an independent Clock page.
    pub async fn verify_eight_zero_portable_fixed_clock_append(
        &self,
        target: VersionedDashboardSnapshot,
        clock: &Value,
        anchor: &str,
    ) -> Result<super::VerifiedPortableUpdate, CreateRejection> {
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with("contract", CONTRACT)
        };
        let reader = self.reader();
        let context = self.publication_context();
        let raw = target.raw_api_document();
        if !self.portable_fixed_clock_append_contract_ready()
            || !context.is_live_authenticated()
            || self.capabilities().version != *target.server_version()
            || !is_private_owner(raw, reader.identity().account_userid())
            || !self
                .portable_target_is_editable(target.dashboard_id())
                .await
        {
            return Err(unverified());
        }
        let role = reader
            .eight_zero_sharing_role()
            .await
            .ok()
            .flatten()
            .filter(|role| !role.super_admin)
            .ok_or_else(unverified)?;
        let before = super::fixed_global_view::fingerprint(&target).ok_or_else(unverified)?;
        let change = insertion(raw, clock, anchor).ok_or_else(unverified)?;
        let candidate = VersionedDashboardSnapshot::from_adapter_raw(
            target.connection_id().to_owned(),
            target.server_version().clone(),
            change.expected,
        )
        .map_err(|_| unverified())?;
        let readback = PortableUpdateReadback::AppendedFixedGlobalViewClockPage;
        let expected = readback.fingerprint(&candidate).ok_or_else(unverified)?;
        let proof = ScopedAppend {
            role,
            authority: context.binding_fingerprint().to_owned(),
            attempted: AtomicBool::new(false),
        };
        if !matches!(
            reader.dashboard_snapshot(target.connection_id(), target.dashboard_id()).await,
            Ok(Some(current)) if super::fixed_global_view::fingerprint(&current).as_deref() == Some(&before),
        ) || !proof.recheck(self).await
        {
            return Err(unverified());
        }
        let name = clock["name"].as_str().ok_or_else(unverified)?.to_owned();
        Ok(super::VerifiedPortableUpdate {
            target,
            graphs: Vec::new(),
            params: change.params,
            expected,
            readback,
            differences: vec![super::PortableUpdateDifference::AddPage { name, number: 2 }],
            repeats_append: false,
            access: None,
            previous_mixed_sources: None,
            fixed_clock_append: Some(proof),
        })
    }
}

fn insertion(target: &Value, clock: &Value, anchor: &str) -> Option<Insertion> {
    clock_page(clock, false)?;
    let access = crate::DashboardAccessState::read(target)?;
    is_private_owner(target, &access.owner).then_some(())?;
    portable_fixed::readback_fingerprint(target)?;
    graph_8_0::unique_composition_ids(target)?;
    let [fixed] = target["pages"].as_array()?.as_slice() else {
        return None;
    };
    if fixed["dashboard_pageid"] != anchor {
        return None;
    }
    let widget_ids = fixed["widgets"]
        .as_array()?
        .iter()
        .filter_map(|widget| widget["widgetid"].as_str());
    let mut added = clock.clone();
    added["dashboard_pageid"] = json!(placeholder_ids(std::iter::once(anchor), 1)?.pop()?);
    added["widgets"][0]["widgetid"] = json!(placeholder_ids(widget_ids, 1)?.pop()?);
    let mut expected = target.clone();
    expected["pages"] = json!([fixed, added]);
    let params =
        json!({"dashboardid":target["dashboardid"],"pages":[{"dashboard_pageid":anchor},clock]});
    Some(Insertion { params, expected })
}

#[allow(clippy::expect_used)]
#[cfg(test)]
pub(in crate::create) fn run_candidate_checks(mut target: Value) {
    target["private"] = json!("1");
    target["userid"] = json!("3");
    target["users"] = json!([]);
    target["userGroups"] = json!([]);
    let clock = json!({"name":"Clock page","display_period":"0","widgets":[
        {"type":"clock","name":"Clock","x":"0","y":"0","width":"18","height":"4","view_mode":"0","fields":[]}
    ]});
    let anchor = target["pages"][0]["dashboard_pageid"]
        .as_str()
        .expect("existing page ID");
    let append = insertion(&target, &clock, anchor).expect("Clock append candidate");
    assert_eq!(
        append.params,
        json!({"dashboardid":target["dashboardid"],"pages":[
            {"dashboard_pageid":anchor},clock,
        ]})
    );
    assert_eq!(
        retained_fixed_page(&append.expected).as_ref(),
        Some(&target)
    );
    assert!(insertion(&target, &clock, "90").is_none());
    assert!(insertion(&append.expected, &clock, anchor).is_none());
    for (field, value) in [
        (
            "fields",
            json!([{"name":"clock_type","type":"0","value":"1"}]),
        ),
        ("view_mode", json!("1")),
        ("type", json!("svggraph")),
        ("widgetid", json!("90")),
    ] {
        let mut changed = clock.clone();
        changed["widgets"][0][field] = value;
        assert!(insertion(&target, &changed, anchor).is_none(), "{field}");
    }
    let snapshot = |raw| {
        VersionedDashboardSnapshot::from_adapter_raw(
            "connection".into(),
            "8.0.0".parse().expect("version"),
            raw,
        )
        .expect("snapshot")
    };
    let expected =
        fingerprint(&snapshot(append.expected.clone())).expect("full Append read-back fingerprint");
    let mut observed = append.expected;
    observed["pages"][1]["dashboard_pageid"] = json!("96");
    observed["pages"][1]["widgets"][0]["widgetid"] = json!("97");
    assert!(
        PortableUpdateReadback::UpdatedFixedGlobalViewGraph
            .fingerprint(&snapshot(observed.clone()))
            .is_some()
    );
    let update_before = PortableUpdateReadback::UpdatedFixedGlobalViewGraph
        .fingerprint(&snapshot(observed.clone()))
        .expect("all existing IDs");
    let mut different_ids = observed.clone();
    different_ids["pages"][1]["dashboard_pageid"] = json!("99");
    assert_ne!(
        PortableUpdateReadback::UpdatedFixedGlobalViewGraph.fingerprint(&snapshot(different_ids)),
        Some(update_before)
    );
    let old_widgets = observed["pages"][0]["widgets"]
        .as_array_mut()
        .expect("old widgets");
    old_widgets.reverse();
    for widget in old_widgets {
        widget["fields"].as_array_mut().expect("fields").reverse();
    }
    assert_eq!(
        fingerprint(&snapshot(observed.clone())),
        Some(expected.clone())
    );
    for (path, value) in [
        ("/dashboardid", json!("51")),
        ("/userid", json!("4")),
        ("/private", json!("0")),
        ("/users", json!([{"userid":"20","permission":"2"}])),
        ("/pages/0/dashboard_pageid", json!("41")),
        ("/pages/0/widgets/0/widgetid", json!("91")),
        (
            "/pages/0/widgets/0/name",
            json!("Changed retained widget name"),
        ),
        ("/pages/1/dashboard_pageid", json!(anchor)),
        (
            "/pages/1/widgets/0/widgetid",
            observed["pages"][0]["widgets"][0]["widgetid"].clone(),
        ),
        ("/pages/1/widgets/0/x", json!("1")),
    ] {
        let mut changed = observed.clone();
        *changed.pointer_mut(path).expect("fixture field") = value;
        assert_ne!(
            fingerprint(&snapshot(changed)).as_deref(),
            Some(expected.as_str()),
            "{path}"
        );
    }
    observed["pages"].as_array_mut().expect("pages").swap(0, 1);
    assert!(fingerprint(&snapshot(observed)).is_none());
    assert!(
        PortableUpdateReadback::UpdatedFixedGlobalViewGraph
            .fingerprint(&snapshot(target))
            .is_some()
    );
    assert_eq!(
        serde_json::from_value::<PortableUpdateReadback>(
            json!({"kind":"appended_fixed_global_view_clock_page"})
        )
        .expect("readback kind"),
        PortableUpdateReadback::AppendedFixedGlobalViewClockPage,
    );
}
