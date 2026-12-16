// SPDX-License-Identifier: MIT OR Apache-2.0

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::{Value, json};
use zdashstitch_core::formats::ValueType;

use super::global_view;
use crate::create::{
    CreateRejection, CreateRejectionCode, CreateRequirements, VerifiedDashboardCreate,
    content_fingerprint_with_domain, graph_8_0,
};
use crate::dashboard_access::SharingRole;
use crate::{
    ReadMethod, ReadOnlyGateway, ReadWriteGateway, VersionedDashboardSnapshot,
    is_valid_dashboard_name, is_zabbix_id,
};

mod template_metrics;

const TRAPPER_CONTRACT: &str = "create_portable_fixed_global_view_8_0_0";
const ACTIVE_AGENT_CONTRACT: &str = "create_portable_fixed_global_view_active_agent_8_0_0";
const TEMPLATE_METRICS_CONTRACT: &str = "create_portable_fixed_global_view_template_metrics_8_0_0";

fn fingerprint(document: &Value) -> Option<String> {
    content_fingerprint_with_domain(document, b"zdashstitch-portable-fixed-global-view-8.0.0\0")
}

pub(in crate::create) fn readback_fingerprint(document: &Value) -> Option<String> {
    global_view::portable_fixed_readback_shape(document)
        .then(|| fingerprint(document))
        .flatten()
}

impl VersionedDashboardSnapshot {
    /// A fixed Global view page has a create-only portable contract, even when
    /// the target dashboard contains other pages.
    pub fn check_portable_update_scope(&self) -> Result<(), CreateRejection> {
        if !graph_8_0::exact_version(self.server_version()) {
            return Ok(());
        }
        let target = self.raw_api_document();
        let Some(pages) = target["pages"].as_array() else {
            return Ok(());
        };
        // Dashboard rotation and page presentation can change independently of
        // the protected widget composition. Use the recognizer's defaults for
        // those values and retain the target's actual IDs and complete widgets.
        let mut isolated = json!({
            "dashboardid": target["dashboardid"],
            "name": "",
            "auto_start": 1,
            "display_period": 30,
            "pages": [{"name": "", "display_period": 0}],
        });
        for page in pages {
            isolated["pages"][0]["dashboard_pageid"] = page["dashboard_pageid"].clone();
            isolated["pages"][0]["widgets"] = page["widgets"].clone();
            if global_view::portable_fixed_readback_shape(&isolated) {
                return Err(
                    CreateRejection::new(CreateRejectionCode::ContractUnverified)
                        .with("contract", "update_portable_fixed_global_view_8_0_0"),
                );
            }
        }
        Ok(())
    }
}

/// Exact target metadata independently confirmed from a portable catalog binding.
#[derive(PartialEq, Eq)]
pub struct FixedGlobalViewItem {
    pub hostid: String,
    pub key: String,
    pub units: String,
    pub value_type: ValueType,
    /// Portable template UUID and metric UUID, in that order.
    pub template_identity: Option<(String, String)>,
}

pub(in crate::create) struct ScopedCreate {
    bindings: BTreeMap<String, FixedGlobalViewItem>,
    card: String,
    top_host: String,
    top_names: Vec<String>,
    evidence: Evidence,
    attempted: AtomicBool,
}

#[derive(PartialEq, Eq)]
struct Evidence {
    role: SharingRole,
    profile: Profile,
    items: Vec<Value>,
    hosts: Vec<Value>,
    top_columns: Vec<Value>,
}

#[derive(PartialEq, Eq)]
enum Profile {
    Plain(ItemKind),
    InheritedMetrics(template_metrics::Evidence),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ItemKind {
    Trapper,
    ActiveAgent,
}

const ITEM_FIELDS: &[&str] = &[
    "itemid",
    "hostid",
    "name_resolved",
    "key_",
    "units",
    "value_type",
    "status",
    "state",
    "flags",
    "type",
    "templateid",
    "delay",
    "valuemapid",
    "interfaceid",
];

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn positive_id(value: &Value) -> Option<&str> {
    value.as_str().filter(|id| *id != "0" && is_zabbix_id(id))
}

fn plain_item_kind(item: &Value) -> Option<ItemKind> {
    let ordinary = item["itemid"]
        .as_str()
        .is_some_and(|id| id != "0" && is_zabbix_id(id))
        && item["hostid"]
            .as_str()
            .is_some_and(|id| id != "0" && is_zabbix_id(id))
        && item["key_"].as_str().is_some_and(|key| !key.is_empty())
        && item["name_resolved"]
            .as_str()
            .is_some_and(|name| !name.is_empty())
        && item["units"].is_string()
        && item["templateid"] == "0"
        && item["valuemapid"] == "0"
        && item["interfaceid"] == "0"
        && matches!(number(&item["value_type"]), Some(0 | 3))
        && number(&item["status"]) == Some(0)
        && number(&item["state"]) == Some(0)
        && number(&item["flags"]) == Some(0)
        && item["preprocessing"].as_array().is_some_and(Vec::is_empty);
    if !ordinary {
        return None;
    }
    match (number(&item["type"]), item["delay"].as_str()) {
        (Some(2), Some("0")) => Some(ItemKind::Trapper),
        (Some(7), Some(delay))
            if delay
                .strip_suffix(['s', 'm', 'h'])
                .unwrap_or(delay)
                .parse::<u32>()
                .is_ok_and(|seconds| seconds > 0) =>
        {
            Some(ItemKind::ActiveAgent)
        }
        _ => None,
    }
}

fn matches_binding(item: &Value, id: &str, binding: &FixedGlobalViewItem) -> bool {
    item["itemid"] == id
        && item["hostid"] == binding.hostid
        && item["key_"] == binding.key
        && item["units"] == binding.units
        && matches!(
            (number(&item["value_type"]), binding.value_type),
            (Some(0), ValueType::NumericFloat) | (Some(3), ValueType::NumericUnsigned)
        )
}

async fn read_evidence(
    reader: &ReadOnlyGateway,
    bindings: &BTreeMap<String, FixedGlobalViewItem>,
    card: &str,
    top_host: &str,
    top_names: &[String],
) -> crate::Result<Option<Evidence>> {
    if !graph_8_0::exact_version(&reader.capabilities().version)
        || !reader.matches_live_version().await?
    {
        return Ok(None);
    }
    let Some(role) = reader.eight_zero_sharing_role().await? else {
        return Ok(None);
    };
    if role.super_admin {
        return Ok(None);
    }
    let mut items = reader
        .bounded_inventory_rows(
            ReadMethod::ItemGet,
            json!({
                "itemids": bindings.keys().collect::<Vec<_>>(),
                "webitems": true,
                "output": ITEM_FIELDS,
                "selectPreprocessing": ["type"],
            }),
            bindings.len(),
            true,
        )
        .await?;
    items.sort_by(|left, right| left["itemid"].as_str().cmp(&right["itemid"].as_str()));
    if items.len() != bindings.len()
        || items
            .iter()
            .zip(bindings)
            .any(|(item, (id, binding))| !matches_binding(item, id, binding))
    {
        return Ok(None);
    }
    let Some(card_item) = items.iter().find(|item| item["itemid"] == card) else {
        return Ok(None);
    };
    let Some(item_kind) = plain_item_kind(card_item) else {
        return Ok(None);
    };
    let profile = if bindings
        .values()
        .all(|binding| binding.template_identity.is_none())
    {
        if items
            .iter()
            .any(|item| plain_item_kind(item) != Some(item_kind))
        {
            return Ok(None);
        }
        Profile::Plain(item_kind)
    } else {
        if item_kind != ItemKind::Trapper || bindings[card].template_identity.is_some() {
            return Ok(None);
        }
        let Some(proof) = template_metrics::verify(
            reader,
            items
                .iter()
                .zip(bindings.values())
                .filter(|(item, _)| item["itemid"] != card),
        )
        .await?
        else {
            return Ok(None);
        };
        Profile::InheritedMetrics(proof)
    };
    let hostids = items
        .iter()
        .filter_map(|item| item["hostid"].as_str())
        .chain(std::iter::once(top_host))
        .collect::<BTreeSet<_>>();
    let mut hosts = reader
        .bounded_inventory_rows(
            ReadMethod::HostGet,
            json!({"hostids": hostids, "output": ["hostid", "host", "name", "status", "maintenance_status"]}),
            hostids.len(),
            true,
        )
        .await?;
    hosts.sort_by(|left, right| left["hostid"].as_str().cmp(&right["hostid"].as_str()));
    if hosts.len() != hostids.len()
        || hosts.iter().zip(hostids).any(|(host, id)| {
            host["hostid"] != id
                || host["host"].as_str().is_none_or(str::is_empty)
                || host["name"].as_str().is_none_or(str::is_empty)
                || number(&host["status"]) != Some(0)
                || number(&host["maintenance_status"]) != Some(0)
        })
    {
        return Ok(None);
    }
    let mut top_columns = Vec::with_capacity(top_names.len());
    for name in top_names {
        // Match the exact name used by Top hosts, including web items.
        // Count before filtering by item type so another matching row blocks creation.
        let rows = reader
            .bounded_inventory_rows(
                ReadMethod::ItemGet,
                json!({
                    "hostids": [top_host],
                    "monitored": true,
                    "webitems": true,
                    "filter": {"name_resolved": name, "status": 0},
                    "output": ITEM_FIELDS,
                    "selectPreprocessing": ["type"],
                    "limit": 2,
                }),
                1,
                true,
            )
            .await?;
        let [item] = rows.as_slice() else {
            return Ok(None);
        };
        if item["hostid"] != top_host
            || item["name_resolved"] != name.as_str()
            || plain_item_kind(item) != Some(item_kind)
            || items
                .iter()
                .any(|direct| direct["itemid"] == item["itemid"] && direct != item)
        {
            return Ok(None);
        }
        top_columns.extend(rows);
    }
    if reader.eight_zero_sharing_role().await?.as_ref() != Some(&role) {
        return Ok(None);
    }
    Ok(Some(Evidence {
        role,
        profile,
        items,
        hosts,
        top_columns,
    }))
}

impl ScopedCreate {
    pub(in crate::create) fn contract(&self) -> &'static str {
        match self.evidence.profile {
            Profile::Plain(ItemKind::Trapper) => TRAPPER_CONTRACT,
            Profile::Plain(ItemKind::ActiveAgent) => ACTIVE_AGENT_CONTRACT,
            Profile::InheritedMetrics(_) => TEMPLATE_METRICS_CONTRACT,
        }
    }

    pub(in crate::create) async fn recheck(&self, reader: &ReadOnlyGateway) -> bool {
        matches!(
            read_evidence(reader, &self.bindings, &self.card, &self.top_host, &self.top_names).await,
            Ok(Some(current)) if current == self.evidence
        )
    }

    pub(in crate::create) fn reserve_send(&self) -> bool {
        !self.attempted.swap(true, Ordering::AcqRel)
    }
}

impl ReadWriteGateway {
    /// Create a private dashboard for the independently verified fixed Global view composition.
    pub async fn verify_eight_zero_portable_fixed_global_view(
        &self,
        document: &Value,
        bindings: BTreeMap<String, FixedGlobalViewItem>,
        connection_id: &str,
        local_fingerprint: &str,
        name: &str,
    ) -> Result<VerifiedDashboardCreate, CreateRejection> {
        let contract = if bindings
            .values()
            .any(|binding| binding.template_identity.is_some())
        {
            TEMPLATE_METRICS_CONTRACT
        } else {
            TRAPPER_CONTRACT
        };
        let unverified = || {
            CreateRejection::new(CreateRejectionCode::ContractUnverified).with("contract", contract)
        };
        let context = self.publication_context();
        if !context.is_live_authenticated()
            || !graph_8_0::exact_version(&context.capabilities().version)
            || !is_valid_dashboard_name(name)
        {
            return Err(unverified());
        }
        let global_view::PortableFixedSources {
            item_value,
            graph_items: [first, second],
            top_host,
            top_names,
        } = global_view::portable_fixed_sources(document).ok_or_else(unverified)?;
        let card = bindings.get(&item_value).ok_or_else(unverified)?;
        let graph_first = bindings.get(&first).ok_or_else(unverified)?;
        let graph_second = bindings.get(&second).ok_or_else(unverified)?;
        if bindings.len() != 3
            || item_value == first
            || item_value == second
            || graph_first.hostid == graph_second.hostid
            || card.hostid != top_host
            || (graph_first.hostid != top_host && graph_second.hostid != top_host)
        {
            return Err(unverified());
        }
        let evidence = read_evidence(self.reader(), &bindings, &item_value, &top_host, &top_names)
            .await
            .map_err(|_| unverified())?
            .ok_or_else(unverified)?;
        if !evidence
            .top_columns
            .first()
            .is_some_and(|column| column["itemid"] == item_value)
        {
            return Err(unverified());
        }
        let widgets = document["pages"][0]["widgets"]
            .as_array()
            .ok_or_else(unverified)?;
        let reference_definitions = widgets
            .iter()
            .filter_map(|widget| widget["fields"].as_array())
            .flatten()
            .filter(|field| field["name"] == "reference")
            .count();
        let mut params = document.clone();
        params["name"] = json!(name);
        params["private"] = json!("1");
        let content_fingerprint = fingerprint(&params).ok_or_else(unverified)?;
        Ok(VerifiedDashboardCreate {
            portable: true,
            scoped_graph: None,
            scoped_clone: None,
            scoped_portable_fixed: Some(ScopedCreate {
                bindings,
                card: item_value,
                top_host,
                top_names,
                evidence,
                attempted: AtomicBool::new(false),
            }),
            access: None,
            connection_id: connection_id.to_owned(),
            source_dashboardid: String::new(),
            server_version: context.capabilities().version.clone(),
            authority_fingerprint: context.binding_fingerprint().to_owned(),
            local_fingerprint: local_fingerprint.to_owned(),
            name: name.to_owned(),
            create_params: params,
            content_fingerprint,
            requirements: CreateRequirements {
                contracts: Default::default(),
                unknown_widgets: Vec::new(),
                page_count: 1,
                widget_count: widgets.len(),
                reference_definitions,
                reference_consumers: 0,
                links_outside_page: Vec::new(),
            },
        })
    }
}
