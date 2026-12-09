// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::AtomicU8;

use serde::Deserialize;
use zdashstitch_application::{
    PublishJournal,
    offline_dashboards::UpdateDashboard,
    offline_pages::{OfflinePageStore, UpdatePage},
};
use zdashstitch_core::formats::{
    Layout, ProjectKind, ProjectRoot, Widget, build_typed_package_bytes, read_typed_package_bytes,
};
use zdashstitch_zabbix::{canonical_document, is_zabbix_id};

use super::*;

#[path = "lab_p5_04_graph_repeated_cards.rs"]
mod graph_repeated_cards;
#[path = "lab_p5_04_independent.rs"]
mod independent;
#[path = "lab_p5_04_pattern_cards.rs"]
mod pattern_cards;
#[path = "lab_p5_04_repeated_cards.rs"]
mod repeated_cards;

#[derive(Deserialize)]
struct Fixture {
    username: String,
    userid: String,
    tag: String,
    hosts: [Host; 2],
    replacement_host: Option<Host>,
    #[serde(default)]
    additional_hosts: Vec<Host>,
    pattern: Option<PatternFixture>,
    pattern_cards: Option<pattern_cards::PatternCardFixture>,
    lld: Option<LldFixture>,
    lld_growth: Option<LldGrowthFixture>,
    hidden_user: Option<String>,
    hidden_group: Option<String>,
    independent_roles: Option<[IndependentRoleFixture; 2]>,
    panels: BTreeMap<String, Panel>,
}

#[derive(Deserialize)]
struct IndependentRoleFixture {
    role: String,
    label: String,
    item_ids: [String; 3],
    alternate_ids: Option<[String; 3]>,
    file: String,
}

#[derive(Deserialize)]
struct PatternFixture {
    host_names: [String; 2],
    value: String,
    outside_id: String,
    new_value: Option<String>,
    new_outside_id: Option<String>,
    #[serde(default)]
    reverse_widgets: bool,
}

#[derive(Deserialize)]
struct LldFixture {
    candidates: [String; 2],
    chosen_id: String,
    parent_id: String,
}

#[derive(Deserialize)]
struct LldGrowthFixture {
    itemids: [String; 4],
    template_uuid: String,
    prototype_uuid: String,
    prototype_key: String,
}

#[derive(Deserialize)]
struct Host {
    items: BTreeMap<String, ItemId>,
}

#[derive(Deserialize)]
struct ItemId {
    itemid: String,
}

#[derive(Deserialize)]
struct Panel {
    dashboardid: String,
    pageids: [String; 2],
    clockids: [String; 2],
}

struct MixedProxy {
    client: reqwest::Client,
    upstream: reqwest::Url,
    itemids: [String; 3],
    alternate: [String; 2],
    other_item: String,
    reference_replacements: Option<[String; 4]>,
    host_replacements: Option<[String; 4]>,
    detail_replacements: Option<[String; 2]>,
    outside_match: Option<String>,
    revised_outside_match: Option<String>,
    previous_selected_match: Option<String>,
    second_outside_match: Option<String>,
    revised_second_outside_match: Option<String>,
    lld_origin: Option<(String, String)>,
    lld_growth_item: Option<String>,
    alternate_lld: Option<String>,
    independent_replacements: Option<[String; 2]>,
    independent_expanded_metric: Option<String>,
    sends: AtomicUsize,
    forwarded_requests: AtomicUsize,
    fault: AtomicU8,
    hide_reads: AtomicBool,
    write: StdMutex<Option<ExpectedWrite>>,
    read_order: StdMutex<Option<graph_repeated_cards::ReadOrder>>,
    large_tail_items: Option<[String; 2]>,
    large_tail_mutations: AtomicUsize,
}

struct ExpectedWrite {
    method: &'static str,
    params: Value,
    drop_response: bool,
}

const CLEAN: u8 = 0;
const STALE_DASHBOARD: u8 = 1;
const STALE_GRAPH: u8 = 2;
const STALE_ITEM: u8 = 3;
const EDIT_DENIED: u8 = 4;
const ROLE_CHANGED: u8 = 5;
const VERSION_CHANGED: u8 = 6;
const SHARED_TARGET: u8 = 7;
const STALE_OTHER_ITEM: u8 = 8;
const STALE_DETAILS_GRAPH: u8 = 9;
const WRONG_ITEM_HOST: u8 = 10;
const STALE_REPLACEMENT_GRAPH: u8 = 11;
const STALE_REPLACEMENT_ITEM: u8 = 12;
const STALE_NEW_HOST_GRAPH: u8 = 13;
const STALE_NEW_HOST_ITEM: u8 = 14;
const STALE_DETAIL_ITEM: u8 = 15;
const STALE_NEW_DETAIL_ITEM: u8 = 16;
const STALE_NEW_HOST_DETAIL_ITEM: u8 = 17;
const AMBIGUOUS_EXPANSION_ITEM: u8 = 18;
const HIDDEN_EXPANSION_ITEM: u8 = 19;
const STALE_OUTSIDE_MATCH: u8 = 20;
const INCOMPLETE_MATCH_INVENTORY: u8 = 21;
const STALE_LLD_INSTANCE: u8 = 22;
const MISSING_LLD_PARENT: u8 = 23;
const STALE_ROLE_REPLACEMENT: u8 = 24;
const HIDDEN_ROLE_PREDECESSOR: u8 = 25;
const STALE_OLD_LLD_ITEM: u8 = 26;
const STALE_NEW_LLD_ITEM: u8 = 27;
const STALE_PREVIOUS_INDEPENDENT_ALTERNATE: u8 = 28;
const STALE_PREVIOUS_PATTERN_ITEM: u8 = 29;
const STALE_REVISED_OUTSIDE_MATCH: u8 = 30;
const FULL_APPEND_TARGET: u8 = 31;
const INVALID_APPEND_TARGET: u8 = 32;
const STALE_SECOND_PATTERN: u8 = 33;
const STALE_REVISED_SECOND_PATTERN: u8 = 34;
const STALE_REFERENCE_GRAPH: u8 = 35;
const HIDDEN_REPEATED_ITEM: u8 = 36;
const REPLACED_SHARED_ITEM: u8 = 37;
const MIXED_TITLE_TARGET_ALIAS: u8 = 38;
const HIDDEN_PENULTIMATE_CARD: u8 = 39;
const HIDDEN_TAIL_CARD: u8 = 40;
const COMPOSITION_SOURCES: [usize; 6] = [0, 1, 2, 5, 4, 3];
const SWAPPED_COMPOSITION_SOURCES: [usize; 6] = [0, 1, 2, 3, 4, 5];
const COMPOSITION_SLOTS: &[&str] = &["slot-0", "slot-1"];

async fn proxy_rpc(
    State(proxy): State<Arc<MixedProxy>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let method = body["method"].as_str().expect("method");
    let params = &body["params"];
    let fault = proxy.fault.load(Ordering::SeqCst);
    let expected = if matches!(method, "dashboard.create" | "dashboard.update") {
        assert_eq!(fault, CLEAN);
        let expected = proxy
            .write
            .lock()
            .expect("write guard")
            .take()
            .expect("one scoped write");
        assert_eq!(method, expected.method);
        assert_eq!(*params, expected.params);
        proxy.sends.fetch_add(1, Ordering::SeqCst);
        Some(expected)
    } else {
        assert!(zdashstitch_zabbix::read_only_allowlist().contains(&method));
        if method == "dashboard.get" && proxy.hide_reads.load(Ordering::SeqCst) {
            return StatusCode::SERVICE_UNAVAILABLE.into_response();
        }
        None
    };
    let mut request = proxy.client.post(proxy.upstream.clone()).json(&body);
    if let Some(auth) = headers.get(header::AUTHORIZATION) {
        request = request.header(header::AUTHORIZATION, auth);
    }
    proxy.forwarded_requests.fetch_add(1, Ordering::SeqCst);
    let mut reply: Value = request
        .send()
        .await
        .expect("lab RPC")
        .json()
        .await
        .expect("RPC reply");
    if let Some(expected) = expected {
        let ids = reply["result"]["dashboardids"]
            .as_array()
            .expect("lab accepted scoped write");
        assert!(matches!(ids.as_slice(), [id] if id.as_str().is_some_and(is_zabbix_id)));
        if let Some(order) = proxy.read_order.lock().expect("read order guard").as_mut() {
            assert_eq!(method, "dashboard.create");
            order.observe_create(params, &ids[0]);
        }
        if expected.drop_response {
            proxy.hide_reads.store(true, Ordering::SeqCst);
            return StatusCode::BAD_GATEWAY.into_response();
        }
    }
    match (fault, method) {
        (FULL_APPEND_TARGET | INVALID_APPEND_TARGET, "dashboard.get")
            if params["selectPages"] == "extend" =>
        {
            if let Some(widget) = reply["result"]
                .as_array_mut()
                .and_then(|rows| rows.first_mut())
                .and_then(|row| row["pages"].as_array_mut())
                .and_then(|pages| pages.first_mut())
                .and_then(|page| page["widgets"].as_array_mut())
                .and_then(|widgets| widgets.first_mut())
            {
                if fault == FULL_APPEND_TARGET {
                    widget["width"] = json!("72");
                    widget["height"] = json!("64");
                } else {
                    widget["width"] = Value::Null;
                }
            }
        }
        (STALE_DASHBOARD, "dashboard.get") if params["selectPages"] == "extend" => {
            if let Some(row) = reply["result"]
                .as_array_mut()
                .and_then(|rows| rows.first_mut())
            {
                row["name"] = json!("Other editor changed this panel");
            }
        }
        (SHARED_TARGET, "dashboard.get") if params["selectPages"] == "extend" => {
            for row in reply["result"].as_array_mut().expect("target snapshots") {
                row["users"] = json!([{"userid":"1","permission":"2"}]);
            }
        }
        (EDIT_DENIED, "dashboard.get") if params["editable"] == true => {
            reply["result"] = json!([]);
        }
        (STALE_REFERENCE_GRAPH, "item.get")
            if params["itemids"]
                .as_array()
                .is_some_and(|ids| ids.len() == 2)
                && params["output"]
                    == json!([
                        "itemid",
                        "hostid",
                        "key_",
                        "value_type",
                        "units",
                        "status",
                        "flags"
                    ])
                && params.get("selectDiscoveryData").is_some() =>
        {
            let item = reply["result"]
                .as_array_mut()
                .expect("two graph sources")
                .iter_mut()
                .find(|item| item["itemid"] == proxy.itemids[1])
                .expect("one monitored graph source");
            assert_ne!(item["units"], "changed");
            item["units"] = json!("changed");
        }
        (
            STALE_GRAPH
            | STALE_ITEM
            | STALE_OTHER_ITEM
            | STALE_DETAILS_GRAPH
            | STALE_REPLACEMENT_GRAPH
            | STALE_REPLACEMENT_ITEM
            | STALE_NEW_HOST_GRAPH
            | STALE_NEW_HOST_ITEM
            | STALE_DETAIL_ITEM
            | STALE_NEW_DETAIL_ITEM
            | STALE_NEW_HOST_DETAIL_ITEM,
            "item.get",
        ) if params["itemids"]
            .as_array()
            .is_some_and(|ids| matches!(ids.len(), 1 | 3 | 4 | 6 | 7 | 9))
            && params.get("selectDiscoveryData").is_some() =>
        {
            let id = match fault {
                STALE_GRAPH => &proxy.itemids[1],
                STALE_ITEM => &proxy.itemids[2],
                STALE_OTHER_ITEM => &proxy.other_item,
                STALE_DETAILS_GRAPH => &proxy.alternate[0],
                STALE_REPLACEMENT_GRAPH => {
                    &proxy.reference_replacements.as_ref().expect("replacements")[0]
                }
                STALE_REPLACEMENT_ITEM => {
                    &proxy.reference_replacements.as_ref().expect("replacements")[1]
                }
                STALE_NEW_HOST_GRAPH => {
                    &proxy.host_replacements.as_ref().expect("host replacement")[0]
                }
                STALE_NEW_HOST_ITEM => {
                    &proxy.host_replacements.as_ref().expect("host replacement")[1]
                }
                STALE_DETAIL_ITEM => {
                    &proxy.reference_replacements.as_ref().expect("detail Item")[2]
                }
                STALE_NEW_DETAIL_ITEM => &proxy
                    .detail_replacements
                    .as_ref()
                    .expect("detail replacements")[1],
                STALE_NEW_HOST_DETAIL_ITEM => {
                    &proxy.host_replacements.as_ref().expect("host replacement")[3]
                }
                _ => unreachable!("stale source fault"),
            };
            for item in reply["result"].as_array_mut().expect("sources") {
                if item["itemid"] == id.as_str() {
                    item["units"] = json!("changed");
                }
            }
        }
        (WRONG_ITEM_HOST, "item.get")
            if params["itemids"]
                .as_array()
                .is_some_and(|ids| matches!(ids.len(), 6 | 7))
                && params.get("selectDiscoveryData").is_some() =>
        {
            let rows = reply["result"].as_array_mut().expect("sources");
            let host = rows
                .iter()
                .find(|row| row["itemid"] == proxy.itemids[2])
                .expect("first Item")["hostid"]
                .clone();
            let row = rows
                .iter_mut()
                .find(|row| row["itemid"] == proxy.other_item)
                .expect("second Item");
            assert_ne!(row["hostid"], host);
            row["hostid"] = host;
        }
        (AMBIGUOUS_EXPANSION_ITEM | HIDDEN_EXPANSION_ITEM, "item.get")
            if params["itemids"]
                .as_array()
                .is_some_and(|ids| ids.len() == 9)
                && params.get("selectDiscoveryData").is_some() =>
        {
            let rows = reply["result"].as_array_mut().expect("expansion sources");
            let id = &proxy.host_replacements.as_ref().expect("third host")[1];
            if fault == HIDDEN_EXPANSION_ITEM {
                rows.retain(|row| row["itemid"] != id.as_str());
            } else {
                let duplicate = rows
                    .iter()
                    .find(|row| row["itemid"] == id.as_str())
                    .expect("third host item")
                    .clone();
                rows.push(duplicate);
            }
        }
        (ROLE_CHANGED, "role.get") => {
            if let Some(role) = reply["result"]
                .as_array_mut()
                .and_then(|rows| rows.first_mut())
            {
                role["rules"]["actions"] = json!([{"name":"edit_dashboards","status":"0"}]);
            }
        }
        (
            STALE_OUTSIDE_MATCH
            | INCOMPLETE_MATCH_INVENTORY
            | STALE_REVISED_OUTSIDE_MATCH
            | STALE_PREVIOUS_PATTERN_ITEM
            | STALE_SECOND_PATTERN
            | STALE_REVISED_SECOND_PATTERN,
            "item.get",
        ) if params["search"]["name_resolved"].is_array() => {
            if let Some(rows) = reply["result"].as_array_mut() {
                let target = match fault {
                    STALE_REVISED_OUTSIDE_MATCH => &proxy.revised_outside_match,
                    STALE_PREVIOUS_PATTERN_ITEM => &proxy.previous_selected_match,
                    STALE_SECOND_PATTERN => &proxy.second_outside_match,
                    STALE_REVISED_SECOND_PATTERN => &proxy.revised_second_outside_match,
                    _ => &proxy.outside_match,
                }
                .as_ref()
                .expect("pattern match fixture");
                if fault == INCOMPLETE_MATCH_INVENTORY {
                    rows.retain(|item| item["itemid"] != target.as_str());
                } else if let Some(item) = rows
                    .iter_mut()
                    .find(|item| item["itemid"] == target.as_str())
                {
                    let name = item["name_resolved"].as_str().expect("outside name");
                    item["name_resolved"] = json!(format!("{name} changed"));
                }
            }
        }
        (STALE_LLD_INSTANCE, "item.get") if params.get("selectDiscoveryData").is_some() => {
            let (chosen, _) = proxy.lld_origin.as_ref().expect("LLD fixture");
            if let Some(items) = reply["result"].as_array_mut() {
                for item in items
                    .iter_mut()
                    .filter(|item| item["itemid"] == chosen.as_str())
                {
                    item["discoveryData"]["status"] = json!("1");
                }
            }
        }
        (MISSING_LLD_PARENT, "itemprototype.get") => {
            let (_, parent) = proxy.lld_origin.as_ref().expect("LLD fixture");
            if let Some(items) = reply["result"].as_array_mut() {
                items.retain(|item| item["itemid"] != parent.as_str());
            }
        }
        (STALE_OLD_LLD_ITEM | STALE_NEW_LLD_ITEM, "item.get")
            if params["itemids"]
                .as_array()
                .is_some_and(|ids| ids.len() == 3)
                && params.get("selectDiscoveryData").is_some() =>
        {
            let old = &proxy.lld_origin.as_ref().expect("LLD fixture").0;
            let new = proxy
                .alternate_lld
                .as_ref()
                .expect("alternate LLD instance");
            let stale = if fault == STALE_OLD_LLD_ITEM {
                old
            } else {
                new
            };
            if let Some(items) = reply["result"].as_array_mut() {
                for item in items
                    .iter_mut()
                    .filter(|item| item["itemid"] == stale.as_str())
                {
                    item["discoveryData"]["status"] = json!("1");
                }
            }
        }
        (STALE_ROLE_REPLACEMENT, "item.get")
            if params["itemids"]
                .as_array()
                .is_some_and(|ids| ids.len() == 4)
                && params.get("selectDiscoveryData").is_some() =>
        {
            let replacements = proxy
                .independent_replacements
                .as_ref()
                .expect("role replacements");
            if let Some(items) = reply["result"].as_array_mut() {
                for item in items.iter_mut().filter(|item| {
                    replacements
                        .iter()
                        .any(|replacement| item["itemid"] == replacement.as_str())
                }) {
                    item["units"] = json!("changed source units");
                }
            }
        }
        (STALE_PREVIOUS_INDEPENDENT_ALTERNATE, "item.get")
            if params["itemids"]
                .as_array()
                .is_some_and(|ids| ids.len() == 5)
                && params.get("selectDiscoveryData").is_some() =>
        {
            let previous = proxy
                .independent_expanded_metric
                .as_deref()
                .expect("previous third metric");
            if let Some(rows) = reply["result"].as_array_mut() {
                rows.retain(|row| row["itemid"] != previous);
            }
        }
        (HIDDEN_ROLE_PREDECESSOR, "item.get")
            if params["itemids"]
                .as_array()
                .is_some_and(|ids| ids.len() == 4)
                && params.get("selectDiscoveryData").is_some() =>
        {
            if let Some(items) = reply["result"].as_array_mut() {
                items.retain(|item| item["itemid"] != proxy.itemids[0]);
            }
        }
        (HIDDEN_REPEATED_ITEM, "item.get") => {
            let id = &proxy.host_replacements.as_ref().expect("third host")[1];
            if let Some(rows) = reply["result"].as_array_mut() {
                rows.retain(|row| row["itemid"] != id.as_str());
            }
        }
        (REPLACED_SHARED_ITEM, "item.get") if params.get("selectDiscoveryData").is_some() => {
            let target = proxy
                .lld_growth_item
                .as_deref()
                .unwrap_or(proxy.itemids[2].as_str());
            if let Some(item) = reply["result"]
                .as_array_mut()
                .and_then(|rows| rows.iter_mut().find(|row| row["itemid"] == target))
            {
                item["itemid"] = json!(proxy.itemids[0]);
            }
        }
        (HIDDEN_PENULTIMATE_CARD | HIDDEN_TAIL_CARD, "item.get")
            if params.get("selectDiscoveryData").is_some() =>
        {
            let ids = proxy.large_tail_items.as_ref().expect("scoped tail items");
            let id = &ids[usize::from(fault == HIDDEN_TAIL_CARD)];
            if let Some(rows) = reply["result"].as_array_mut() {
                let before = rows.len();
                rows.retain(|row| row["itemid"] != id.as_str());
                if rows.len() < before {
                    proxy.large_tail_mutations.fetch_add(1, Ordering::SeqCst);
                }
            }
        }
        (MIXED_TITLE_TARGET_ALIAS, "dashboard.get") if params["selectPages"] == "extend" => {
            if let Some(row) = reply["result"].as_array_mut().and_then(|rows| {
                rows.iter_mut()
                    .find(|row| row["dashboardid"] == params["dashboardids"][0])
            }) {
                // This identifier is only written to the proxy response.
                assert_ne!(row["dashboardid"], "9000000000000000000");
                row["dashboardid"] = json!("9000000000000000000");
            }
        }
        (VERSION_CHANGED, "apiinfo.version") => reply["result"] = json!("8.0.1"),
        _ => {}
    }
    if method == "dashboard.get"
        && let Some(order) = proxy.read_order.lock().expect("read order guard").as_mut()
    {
        order.reorder_second_read(params, &mut reply["result"]);
    }
    Json(reply).into_response()
}

impl MixedProxy {
    fn expect_write(&self, method: &'static str, params: Value, drop_response: bool) {
        assert!(
            self.write
                .lock()
                .expect("write guard")
                .replace(ExpectedWrite {
                    method,
                    params,
                    drop_response,
                })
                .is_none()
        );
    }

    fn writes(&self) -> usize {
        self.sends.load(Ordering::SeqCst)
    }

    fn source_ids(&self, composition: bool) -> Vec<String> {
        let mut ids: Vec<_> = self
            .itemids
            .iter()
            .chain(&self.alternate)
            .cloned()
            .collect();
        if composition {
            ids.push(self.other_item.clone());
            if let Some(replacements) = &self.reference_replacements {
                ids.extend(replacements.iter().cloned());
            }
            if let Some(replacements) = &self.host_replacements {
                ids.extend(replacements.iter().cloned());
            }
            if let Some(replacements) = &self.detail_replacements {
                ids.extend(replacements.iter().cloned());
            }
        }
        ids
    }

    fn widget_rows(&self, y: usize) -> [Value; 2] {
        [
            json!({"type":"svggraph","name":"Graph","x":"0","y":y.to_string(),"width":"18","height":"4",
            "view_mode":"0","fields":[
                {"type":"0","name":"ds.0.dataset_type","value":"0"},
                {"type":"4","name":"ds.0.itemids.0","value":self.itemids[0]},
                {"type":"1","name":"ds.0.color.0","value":"FF0000"},
                {"type":"4","name":"ds.0.itemids.1","value":self.itemids[1]},
                {"type":"1","name":"ds.0.color.1","value":"0040FF"}
            ]}),
            json!({"type":"item","name":"Item","x":"18","y":y.to_string(),"width":"12","height":"4",
                "view_mode":"0","fields":[{"type":"4","name":"itemid.0","value":self.itemids[2]}]}),
        ]
    }

    fn composition_pages(&self) -> Value {
        let [graph, item] = self.widget_rows(0);
        let mut other_item = item.clone();
        other_item["name"] = json!("Other Item");
        other_item["x"] = json!("30");
        other_item["fields"][0]["value"] = json!(self.other_item);
        let mut details = graph.clone();
        details["name"] = json!("Details Graph");
        details["fields"][1]["value"] = json!(self.alternate[1]);
        details["fields"][3]["value"] = json!(self.alternate[0]);
        json!([
            {"name":"Metrics","display_period":"0","widgets":[graph,item,other_item]},
            {"name":"Details","display_period":"0","widgets":[details]},
        ])
    }

    fn composition_pages_with_detail(&self, detail_source: Option<usize>) -> Value {
        let mut pages = self.composition_pages();
        if let Some(source) = detail_source {
            let mut item = pages[0]["widgets"][1].clone();
            item["name"] = json!("Details Item");
            item["fields"][0]["value"] = json!(self.source_ids(true)[source]);
            pages[1]["widgets"]
                .as_array_mut()
                .expect("details widgets")
                .push(item);
        }
        pages
    }
}

async fn read_dashboard(app: &App, connection: &str, id: &str) -> Value {
    let service = app.connections.service().expect("connections");
    service
        .lock()
        .await
        .reader()
        .expect("reader")
        .dashboard_snapshot(connection, id)
        .await
        .expect("independent read-back")
        .expect("lab dashboard")
        .raw_api_document()
        .clone()
}

async fn mixed_draft(app: &App, proxy: &MixedProxy, composition: bool) -> OfflineDashboard {
    mixed_draft_with_detail(app, proxy, composition, None, COMPOSITION_SLOTS).await
}

async fn mixed_draft_with_detail(
    app: &App,
    proxy: &MixedProxy,
    composition: bool,
    detail_item: Option<usize>,
    slots: &[&str],
) -> OfflineDashboard {
    let service = app.connections.service().expect("connections");
    let guard = service.lock().await;
    let reader = guard.reader().expect("reader");
    let all = proxy.source_ids(composition);
    let items = reader.items_by_ids(&all).await.expect("fixture items");
    let mut catalogs = serde_json::Map::new();
    let mut refs = Vec::new();
    let mut metrics = Vec::new();
    for (index, id) in all.iter().enumerate() {
        let item = items
            .iter()
            .find(|item| &item.itemid == id)
            .expect("numeric item");
        let (template, origin) = reader
            .portable_item_identity(id)
            .await
            .expect("lineage")
            .expect("inherited item");
        let catalog = format!("metric-{index}");
        let value_type = match item.value_type {
            0 => "numeric_float",
            3 => "numeric_unsigned",
            _ => panic!("numeric fixture"),
        };
        catalogs.insert(catalog.clone(), json!({"format":"zdashstitch.metrics/v1","catalog_id":catalog,
            "export_profile":"portable_with_public_keys","source":{"kind":"manual","template_uuid":template},
            "diagnostics":[],"metrics":[{"id":"probe","name":"Probe","selector":{"kind":"key","value":item.key},
                "value_type":value_type,"origin":"template_item","units":item.units,"uuid":origin}]}));
        refs.push(json!({"id":catalog,"file":format!("metrics/{catalog}.yaml")}));
        metrics.push(json!({"metric":{"catalog":catalog,"metric":"probe"},
            "hosts":{"role":"targets","selection":"slot","slot_id":format!("slot-{}", composition_slot(index))}}));
    }
    drop(guard);
    let mut pages = vec![json!({"id":"page","name":"Metrics","widgets":[
        {"type":"graph","id":"graph","title":"Graph","expansion":"series_per_host",
            "layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4},"series":&metrics[..2]},
        {"type":"item_value","id":"item","title":"Item","expansion":"single",
            "layout":{"mode":"fixed","x":18,"y":0,"w":12,"h":4},
            "metric":metrics[2]["metric"],"hosts":metrics[2]["hosts"]}
    ]})];
    if composition {
        pages[0]["widgets"]
            .as_array_mut()
            .expect("overview widgets")
            .push(json!({
                "type":"item_value","id":"other-item","title":"Other Item","expansion":"single",
                "layout":{"mode":"fixed","x":30,"y":0,"w":12,"h":4},
                "metric":metrics[5]["metric"],"hosts":metrics[5]["hosts"],
            }));
        pages.push(json!({"id":"details","name":"Details","widgets":[
            {"type":"graph","id":"details-graph","title":"Details Graph","expansion":"series_per_host",
                "layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4},"series":[metrics[4],metrics[3]]}
        ]}));
    }
    if let Some(source) = detail_item {
        pages[1]["widgets"]
            .as_array_mut()
            .expect("details widgets")
            .push(json!({
                "type":"item_value","id":"details-item","title":"Details Item","expansion":"single",
                "layout":{"mode":"fixed","x":18,"y":0,"w":12,"h":4},
                "metric":metrics[source]["metric"],"hosts":metrics[source]["hosts"],
            }));
    }
    let bundle = serde_json::from_value(json!({"project":{
        "format":"zdashstitch.project/v2","project_id":"mixed-fixture","kind":"dashboard",
        "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"8.0.0"},
        "catalogs":refs,"roles":{"targets":{"cardinality":"many","slots":slots}},
        "root":{"id":"mixed-fixture","kind":"global","name":"Mixed","pages":pages}
    },"catalogs":catalogs}))
    .expect("mixed portable shape");
    let package = build_typed_package_bytes(&bundle).expect("build portable package");
    let draft = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .save_imported(read_typed_package_bytes(&package).expect("read portable package"))
        .expect("save draft");
    bind_sources(
        app,
        &draft.local_id,
        draft.revision,
        &proxy.itemids[..2],
        &items,
        None,
    )
    .await;
    bind_sources_for(
        app,
        &draft.local_id,
        draft.revision,
        &proxy.itemids[2..],
        &items,
        None,
        (0, 1),
    )
    .await;
    if composition {
        bind_sources_for(
            app,
            &draft.local_id,
            draft.revision,
            &all[5..6],
            &items,
            None,
            (0, 2),
        )
        .await;
        bind_sources_for(
            app,
            &draft.local_id,
            draft.revision,
            &[all[4].clone(), all[3].clone()],
            &items,
            None,
            (1, 0),
        )
        .await;
    }
    if let Some(source) = detail_item {
        bind_sources_for(
            app,
            &draft.local_id,
            draft.revision,
            &all[source..source + 1],
            &items,
            None,
            (1, 1),
        )
        .await;
    }
    draft
}

fn plan_id(plan: &Value) -> &str {
    plan["plan"]["plan_id"].as_str().expect("verified plan ID")
}

async fn confirm_plan(app: &App, root: &str, plan: &Value, name: Option<&str>) -> Value {
    let mut body = json!({"handle":plan["handle"],"plan_id":plan_id(plan),"confirmed":true});
    if let Some(name) = name {
        body["name"] = json!(name);
    }
    let (status, report) = app
        .call("POST", &format!("{root}/publication/confirm"), Some(body))
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert!(report["record_error"].is_null(), "{report}");
    report
}

async fn reconcile(app: &App, proxy: &MixedProxy, operation: &str, sends: usize) {
    proxy.hide_reads.store(false, Ordering::SeqCst);
    let path = format!("/api/publication/journal/{operation}/reconcile");
    proxy.fault.store(VERSION_CHANGED, Ordering::SeqCst);
    let (status, _) = app.call("POST", &path, Some(json!({}))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    proxy.fault.store(CLEAN, Ordering::SeqCst);
    let (status, result) = app.call("POST", &path, Some(json!({}))).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(result["state"], "reconciled_verified", "{result}");
    assert!(result["record_error"].is_null(), "{result}");
    assert_eq!(proxy.writes(), sends);
}

fn check_journal(app: &App, operation: &str, state: &str, sends: u8) {
    let journal = PublishJournal::new(app.storage.path().to_path_buf());
    let entry = journal.entry(operation).expect("durable journal entry");
    assert_eq!(entry.state.as_str(), state);
    assert_eq!(entry.sends, sends);
}

struct RunningFixture {
    fixture: Fixture,
    proxy: Arc<MixedProxy>,
    app: App,
    connection: String,
    proxy_task: tokio::task::JoinHandle<std::io::Result<()>>,
}

async fn start_fixture() -> RunningFixture {
    assert_eq!(env("ZDS_MIXED_AU_ACK"), "isolated-private-fixtures-8.0.0");
    let file = std::fs::read(env("ZDS_MIXED_AU_FIXTURE")).expect("local fixture metadata");
    let fixture: Fixture = serde_json::from_slice(&file).expect("synthetic fixture");
    let reference_replacements = [
        fixture.hosts[1].items.get("zds.au.graph_alt"),
        fixture.hosts[0].items.get("zds.au.item_alt"),
        fixture.hosts[1].items.get("zds.au.item_alt"),
        fixture.hosts[1].items.get("zds.au.details_alt"),
    ]
    .into_iter()
    .map(|entry| entry.map(|item| item.itemid.clone()))
    .collect::<Option<Vec<_>>>()
    .and_then(|items| items.try_into().ok());
    let host_replacements = fixture.replacement_host.as_ref().map(|host| {
        ["graph", "item", "alternate", "item_alt"]
            .map(|key| host.items[&format!("zds.au.{key}")].itemid.clone())
    });
    let [overview_item, details_item] = ["zds.au.item_beta", "zds.au.detail_beta"].map(|key| {
        fixture.hosts[1]
            .items
            .get(key)
            .map(|item| item.itemid.clone())
    });
    let detail_replacements = overview_item
        .zip(details_item)
        .map(|(overview, details)| [overview, details]);
    let (itemids, alternate, other_item) = if let Some([first, second]) = &fixture.independent_roles
    {
        (
            [
                first.item_ids[0].clone(),
                first.item_ids[1].clone(),
                first.item_ids[0].clone(),
            ],
            [second.item_ids[1].clone(), second.item_ids[0].clone()],
            second.item_ids[0].clone(),
        )
    } else {
        (
            [
                fixture.hosts[0].items["zds.au.graph"].itemid.clone(),
                fixture.hosts[1].items["zds.au.graph"].itemid.clone(),
                fixture.hosts[0].items["zds.au.item"].itemid.clone(),
            ],
            [
                fixture.hosts[1].items["zds.au.alternate"].itemid.clone(),
                fixture.hosts[0].items["zds.au.alternate"].itemid.clone(),
            ],
            fixture.hosts[1].items["zds.au.item"].itemid.clone(),
        )
    };
    let upstream = reqwest::Url::parse(&env("ZDS_MIXED_AU_URL")).expect("lab URL");
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    assert!(upstream.path().ends_with("/api_jsonrpc.php"));
    let proxy = Arc::new(MixedProxy {
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .expect("lab transport"),
        upstream,
        itemids,
        alternate,
        other_item,
        reference_replacements,
        host_replacements,
        detail_replacements,
        outside_match: fixture
            .pattern
            .as_ref()
            .map(|pattern| pattern.outside_id.clone()),
        revised_outside_match: fixture
            .pattern
            .as_ref()
            .and_then(|pattern| pattern.new_outside_id.clone()),
        previous_selected_match: fixture.hosts[0]
            .items
            .get("zds.au.old")
            .map(|item| item.itemid.clone()),
        second_outside_match: fixture
            .pattern_cards
            .as_ref()
            .map(|cards| cards.second_outside_id.clone()),
        revised_second_outside_match: fixture
            .pattern_cards
            .as_ref()
            .and_then(|cards| cards.revised_second_outside_id.clone()),
        lld_origin: fixture
            .lld
            .as_ref()
            .map(|lld| (lld.chosen_id.clone(), lld.parent_id.clone())),
        lld_growth_item: fixture
            .lld_growth
            .as_ref()
            .map(|growth| growth.itemids[0].clone()),
        alternate_lld: fixture.lld.as_ref().and_then(|lld| {
            lld.candidates
                .iter()
                .find(|item| **item != lld.chosen_id)
                .cloned()
        }),
        independent_replacements: fixture
            .independent_roles
            .as_ref()
            .map(|[first, second]| [first.item_ids[2].clone(), second.item_ids[2].clone()]),
        independent_expanded_metric: fixture
            .independent_roles
            .as_ref()
            .and_then(|[first, _]| first.alternate_ids.as_ref())
            .map(|ids| ids[2].clone()),
        sends: AtomicUsize::new(0),
        forwarded_requests: AtomicUsize::new(0),
        fault: AtomicU8::new(CLEAN),
        hide_reads: AtomicBool::new(false),
        write: StdMutex::new(None),
        read_order: StdMutex::new(None),
        large_tail_items: match fixture.additional_hosts.as_slice() {
            [.., penultimate, tail] => Some([
                penultimate.items["zds.au.item"].itemid.clone(),
                tail.items["zds.au.item"].itemid.clone(),
            ]),
            _ => None,
        },
        large_tail_mutations: AtomicUsize::new(0),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("fixture proxy");
    let address = format!(
        "http://{}/zabbix",
        listener.local_addr().expect("proxy address")
    );
    let router = Router::new()
        .route("/zabbix/api_jsonrpc.php", post(proxy_rpc))
        .with_state(proxy.clone());
    let proxy_task = tokio::spawn(async move { axum::serve(listener, router).await });
    let app = App::start(default_script()).await;
    let (status, profile) = app
        .call(
            "POST",
            "/api/connections",
            Some(json!({
                "name":"Mixed publication fixture","address":address,
                "auth":{"method":"password","username":fixture.username},"trust":{"kind":"system"}
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let connection = profile["local_id"].as_str().expect("connection").to_owned();
    let prefix = format!("/api/connections/{connection}");
    let (status, connected) = app
        .call(
            "POST",
            &format!("{prefix}/connect"),
            Some(json!({"secret":env("ZDS_MIXED_AU_PASSWORD")})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{connected}");
    {
        let service = app.connections.service().expect("connections");
        let guard = service.lock().await;
        let reader = guard.reader().expect("live reader");
        assert_eq!(reader.capabilities().version.to_string(), "8.0.0");
        assert_eq!(reader.identity().account_userid(), fixture.userid);
    }
    let (status, enabled) = app
        .call(
            "POST",
            &format!("{prefix}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated mixed fixtures"]
async fn lab_p5_04_append_auto_uses_selected_target_coordinates() {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let original = mixed_draft(&app, &proxy, false).await;
    let mut bundle = original.bundle;
    let ProjectRoot::Dashboard(dashboard) = &mut bundle.project.root else {
        panic!("dashboard")
    };
    for widget in &mut dashboard.pages[0].widgets {
        match widget {
            Widget::Graph { layout, .. } => *layout = Layout::Auto { w: 18, h: 4 },
            Widget::ItemValue { layout, .. } => *layout = Layout::Auto { w: 12, h: 4 },
            _ => panic!("unexpected fixture widget"),
        }
    }
    let draft = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .save_imported(bundle)
        .expect("auto draft");
    rebind_pair(&app, &draft, &proxy.itemids).await;
    let root = format!("/api/drafts/{}", draft.local_id);
    for (index, key) in ["clean", "lost"].into_iter().enumerate() {
        let panel = &fixture.panels[key];
        let before = read_dashboard(&app, &connection, &panel.dashboardid).await;
        let append = |widgets| {
            json!({"kind":"append_widgets","dashboardid":panel.dashboardid,
            "pageid":panel.pageids[0],"source_page_id":"page","widgets":widgets})
        };
        let prepare = async |intent: Value| {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({"connection_id":connection,"revision":draft.revision,"intent":intent})),
            )
            .await
        };
        let intent =
            append(json!([{"widget_id":"graph","x":0,"y":4},{"widget_id":"item","x":18,"y":4}]));
        if index == 0 {
            for occupied in [
                append(
                    json!([{"widget_id":"graph","x":0,"y":0},{"widget_id":"item","x":18,"y":4}]),
                ),
                append(json!([{"widget_id":"graph","x":0,"y":4},{"widget_id":"item","x":0,"y":4}])),
            ] {
                let (status, _) = prepare(occupied).await;
                assert_eq!(status, StatusCode::CONFLICT);
                assert_eq!(proxy.writes(), 0);
            }
        }
        let (status, plan) = prepare(intent.clone()).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let [graph, item] = proxy.widget_rows(4);
        proxy.expect_write("dashboard.update", json!({"dashboardid":panel.dashboardid,"pages":[
            {"dashboard_pageid":panel.pageids[0],"widgets":[{"widgetid":panel.clockids[0]},graph,item]},
            {"dashboard_pageid":panel.pageids[1]}
        ]}), index == 1);
        let report = confirm_plan(&app, &root, &plan, None).await;
        let state = if index == 1 {
            "unknown_outcome"
        } else {
            "verified"
        };
        assert_eq!(report["state"], state, "{report}");
        check_journal(&app, plan_id(&plan), state, 1);
        if index == 1 {
            reconcile(&app, &proxy, plan_id(&plan), index + 1).await;
        }
        assert_eq!(proxy.writes(), index + 1);
        let after = read_dashboard(&app, &connection, &panel.dashboardid).await;
        assert_append_readback(before, after, proxy.widget_rows(4));
        assert_eq!(prepare(intent).await.0, StatusCode::CONFLICT);
    }
    let persisted = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .get(&draft.local_id)
        .expect("load")
        .expect("auto draft");
    let ProjectRoot::Dashboard(dashboard) = &persisted.bundle.project.root else {
        panic!("dashboard")
    };
    assert!(
        dashboard.pages[0]
            .widgets
            .iter()
            .all(|widget| matches!(widget.layout(), Layout::Auto { .. }))
    );
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated mixed fixtures"]
async fn lab_p5_04_append_auto_recomputes_from_fresh_target() {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let original = mixed_draft(&app, &proxy, false).await;
    let mut bundle = original.bundle;
    let ProjectRoot::Dashboard(dashboard) = &mut bundle.project.root else {
        panic!("dashboard")
    };
    for widget in &mut dashboard.pages[0].widgets {
        match widget {
            Widget::Graph { layout, .. } => *layout = Layout::Auto { w: 18, h: 4 },
            Widget::ItemValue { layout, .. } => *layout = Layout::Auto { w: 12, h: 4 },
            _ => panic!("unexpected fixture widget"),
        }
    }
    let draft = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .save_imported(bundle)
        .expect("auto draft");
    rebind_pair(&app, &draft, &proxy.itemids).await;
    let root = format!("/api/drafts/{}", draft.local_id);
    for (index, key) in ["clean", "lost"].into_iter().enumerate() {
        let panel = &fixture.panels[key];
        let before = read_dashboard(&app, &connection, &panel.dashboardid).await;
        let widgets = if index == 0 {
            json!([{"widget_id":"graph"},{"widget_id":"item"}])
        } else {
            json!([{"widget_id":"graph","x":0,"y":0},{"widget_id":"item","x":0,"y":0}])
        };
        let intent = json!({"kind":"append_widgets","dashboardid":panel.dashboardid,
            "pageid":panel.pageids[0],"source_page_id":"page","auto_place":true,
            "widgets":widgets});
        let prepare = async || {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({"connection_id":connection,"revision":draft.revision,"intent":intent})),
            )
            .await
        };
        if index == 0 {
            for fault in [FULL_APPEND_TARGET, INVALID_APPEND_TARGET] {
                proxy.fault.store(fault, Ordering::SeqCst);
                let (status, _) = prepare().await;
                proxy.fault.store(CLEAN, Ordering::SeqCst);
                assert_ne!(status, StatusCode::OK);
                assert_eq!(proxy.writes(), 0);
            }
            for invalid in [
                json!({"kind":"append_widgets","dashboardid":panel.dashboardid,"pageid":panel.pageids[0],"source_page_id":"page",
                    "widgets":[{"widget_id":"graph"},{"widget_id":"item"}]}),
                json!({"kind":"append_widgets","dashboardid":panel.dashboardid,"pageid":panel.pageids[0],"source_page_id":"page","auto_place":true,
                    "widgets":[{"widget_id":"graph","x":0},{"widget_id":"item"}]}),
            ] {
                let (status, _) = app.call("POST", &format!("{root}/portable-publication/update-plan"),
                    Some(json!({"connection_id":connection,"revision":draft.revision,"intent":invalid}))).await;
                assert_eq!(status, StatusCode::CONFLICT);
                assert_eq!(proxy.writes(), 0);
            }
            check_update_faults(
                &app,
                &proxy,
                &root,
                prepare,
                &[
                    STALE_DASHBOARD,
                    SHARED_TARGET,
                    EDIT_DENIED,
                    ROLE_CHANGED,
                    VERSION_CHANGED,
                ],
            )
            .await;
        }
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let [mut graph, mut item] = proxy.widget_rows(0);
        graph["x"] = json!("12");
        item["x"] = json!("30");
        proxy.expect_write("dashboard.update", json!({"dashboardid":panel.dashboardid,"pages":[
            {"dashboard_pageid":panel.pageids[0],"widgets":[{"widgetid":panel.clockids[0]},graph,item]},
            {"dashboard_pageid":panel.pageids[1]}
        ]}), index == 1);
        let report = confirm_plan(&app, &root, &plan, None).await;
        let state = if index == 1 {
            "unknown_outcome"
        } else {
            "verified"
        };
        assert_eq!(report["state"], state, "{report}");
        check_journal(&app, plan_id(&plan), state, 1);
        if index == 1 {
            reconcile(&app, &proxy, plan_id(&plan), index + 1).await;
        }
        assert_eq!(proxy.writes(), index + 1);
        let after = read_dashboard(&app, &connection, &panel.dashboardid).await;
        assert_append_readback(before, after, [graph, item]);
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and dedicated mixed fixtures"]
async fn lab_p5_04_portable_history_http_after_restart() {
    let RunningFixture {
        fixture,
        proxy,
        mut app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let mut draft = mixed_draft(&app, &proxy, false).await;
    let root = format!("/api/drafts/{}", draft.local_id);
    let title = format!("ZDashstitch history {}", fixture.tag);
    let widgets = proxy.widget_rows(0);
    let (status, create) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
    }))).await;
    assert_eq!(status, StatusCode::OK, "{create}");
    proxy.expect_write(
        "dashboard.create",
        json!({
            "name":title,"private":"1","display_period":"30","auto_start":"1",
            "pages":[{"name":"Metrics","display_period":"0","widgets":widgets}],
        }),
        false,
    );
    assert_eq!(
        confirm_plan(&app, &root, &create, Some(&title)).await["state"],
        "verified"
    );

    let panel = &fixture.panels["clean"];
    let prepare_update = async |app: &App, root: &str, revision, intent| {
        let (status, plan) = app
            .call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({"connection_id":connection,"revision":revision,"intent":intent})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        plan
    };
    let append_widgets = prepare_update(&app, &root, draft.revision, json!({
        "kind":"append_widgets","dashboardid":panel.dashboardid,"pageid":panel.pageids[0],
        "source_page_id":"page","widgets":[{"widget_id":"graph","x":0,"y":4},{"widget_id":"item","x":18,"y":4}],
    })).await;
    let [graph, item] = proxy.widget_rows(4);
    proxy.expect_write("dashboard.update", json!({"dashboardid":panel.dashboardid,"pages":[
        {"dashboard_pageid":panel.pageids[0],"widgets":[{"widgetid":panel.clockids[0]},graph,item]},
        {"dashboard_pageid":panel.pageids[1]},
    ]}), false);
    assert_eq!(
        confirm_plan(&app, &root, &append_widgets, None).await["state"],
        "verified"
    );

    let mut bundle = draft.bundle.clone();
    let ProjectRoot::Dashboard(source) = bundle.project.root else {
        panic!("dashboard fixture")
    };
    bundle.project.kind = ProjectKind::Page;
    bundle.project.root = ProjectRoot::Page(source.pages.into_iter().next().expect("source page"));
    let page = OfflinePageStore::new(app.storage.path().to_path_buf())
        .save_imported(bundle)
        .expect("save page fixture");
    let page_root = format!("/api/drafts/{}", page.local_id);
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(&proxy.itemids)
            .await
            .expect("items")
    };
    bind_sources(
        &app,
        &page.local_id,
        page.revision,
        &proxy.itemids[..2],
        &items,
        None,
    )
    .await;
    bind_sources_for(
        &app,
        &page.local_id,
        page.revision,
        &proxy.itemids[2..],
        &items,
        None,
        (0, 1),
    )
    .await;
    let page_target = &fixture.panels["page"];
    let before_append = read_dashboard(&app, &connection, &page_target.dashboardid).await;
    let append_page = prepare_update(
        &app,
        &page_root,
        page.revision,
        json!({
            "kind":"append_page","dashboardid":page_target.dashboardid,"after_pageid":page_target.pageids[0],
        }),
    )
    .await;
    proxy.expect_write(
        "dashboard.update",
        append_page_wire(&before_append, 1, "Metrics", &widgets),
        false,
    );
    assert_eq!(
        confirm_plan(&app, &page_root, &append_page, None).await["state"],
        "verified"
    );

    let links_path = format!("{root}/deployments");
    let (_, linked) = app.call("GET", &links_path, None).await;
    let dashboardid = linked["deployments"][0]["dashboard"]["dashboardid"]
        .as_str()
        .expect("created dashboard");
    let before_update = read_dashboard(&app, &connection, dashboardid).await;
    let updated_name = format!("{title} updated");
    draft = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .update(
            &draft.local_id,
            UpdateDashboard {
                expected_revision: draft.revision,
                name: updated_name.clone(),
                page_order: vec!["page".into()],
                append_page_ids: vec![],
                rotation: None,
            },
        )
        .expect("rename draft");
    rebind_pair(&app, &draft, &proxy.itemids).await;
    let update = prepare_update(
        &app,
        &root,
        draft.revision,
        json!({"kind":"update_created","deployment_id":plan_id(&create)}),
    )
    .await;
    let original = &before_update["pages"][0];
    let widget_ids: Vec<_> = original["widgets"]
        .as_array()
        .expect("widgets")
        .iter()
        .map(|widget| json!({"widgetid":widget["widgetid"]}))
        .collect();
    proxy.expect_write(
        "dashboard.update",
        json!({"dashboardid":dashboardid,"name":updated_name,
            "pages":[{"dashboard_pageid":original["dashboard_pageid"],"widgets":widget_ids}],
        }),
        false,
    );
    assert_eq!(
        confirm_plan(&app, &root, &update, None).await["state"],
        "verified"
    );
    assert_eq!(proxy.writes(), 4);
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;

    app.reopen().await;
    assert_eq!(
        app.call("GET", "/api/publication/journal", None).await.0,
        StatusCode::OK
    );
    for (path, source, operations) in [
        (
            links_path,
            draft.local_id,
            vec![
                (&update, "update_created"),
                (&append_widgets, "append_widgets"),
                (&create, "create_dashboard"),
            ],
        ),
        (
            format!("{page_root}/deployments"),
            page.local_id,
            vec![(&append_page, "append_page")],
        ),
    ] {
        let (status, response) = app.call("GET", &path, None).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["recovery"], json!([]));
        if operations.len() == 1 {
            assert_eq!(response["deployments"], json!([]));
        } else {
            assert_eq!(
                response["deployments"][0]["last_operation_id"],
                plan_id(&update)
            );
        }
        let history = &response["history"];
        assert_eq!(history["damaged"], false);
        assert!(history["next_cursor"].is_null());
        let rows = history["items"].as_array().expect("history rows");
        assert_eq!(rows.len(), operations.len());
        for (row, (plan, intent)) in rows.iter().zip(operations) {
            let operation = plan_id(plan);
            let (status, entry) = app
                .call(
                    "GET",
                    &format!("/api/publication/journal/{operation}"),
                    None,
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{entry}");
            assert_eq!(
                row,
                &json!({"operation_id":operation,"intent":intent,"state":"verified",
                    "confirmed_at":entry["confirmed_at"],"target":entry["target"],
                })
            );
            assert_eq!(entry["source"]["local_id"], source);
            assert_eq!(entry["sends"], 1);
        }
    }
    assert_eq!(proxy.writes(), 4);
    proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and dedicated mixed fixtures"]
async fn lab_p5_04_mixed_append_and_linked_update_http() {
    let RunningFixture {
        fixture,
        proxy,
        mut app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let connection = connection.as_str();
    let prefix = format!("/api/connections/{connection}");
    let mut draft = mixed_draft(&app, &proxy, false).await;
    let root = format!("/api/drafts/{}", draft.local_id);
    let update_plan = format!("{root}/portable-publication/update-plan");

    for (index, key) in ["clean", "lost"].into_iter().enumerate() {
        let panel = &fixture.panels[key];
        let before = read_dashboard(&app, connection, &panel.dashboardid).await;
        assert_eq!(before["userid"], fixture.userid);
        assert_eq!(before["private"], "1");
        assert_eq!(before["display_period"], "30");
        assert_eq!(before["auto_start"], "1");
        assert_eq!(before["users"], json!([]));
        assert_eq!(before["userGroups"], json!([]));
        let pages = before["pages"].as_array().expect("fixture pages");
        assert_eq!(pages.len(), 2);
        for (index, page) in pages.iter().enumerate() {
            assert_eq!(page["display_period"], "0");
            assert_eq!(page["dashboard_pageid"], panel.pageids[index]);
            let [clock] = page["widgets"]
                .as_array()
                .expect("fixture widgets")
                .as_slice()
            else {
                panic!("one initial Clock per page")
            };
            assert_eq!(clock["type"], "clock");
            assert_eq!(clock["widgetid"], panel.clockids[index]);
            assert_eq!(clock["fields"], json!([]));
        }
        let append = |widgets| {
            json!({"kind":"append_widgets","dashboardid":panel.dashboardid,
            "pageid":panel.pageids[0],"source_page_id":"page","widgets":widgets})
        };
        let intent =
            append(json!([{"widget_id":"graph","x":0,"y":4},{"widget_id":"item","x":18,"y":4}]));
        let prepare = async |intent: Value| {
            app.call(
                "POST",
                &update_plan,
                Some(json!({
                    "connection_id":connection,"revision":draft.revision,"intent":intent,
                })),
            )
            .await
        };
        if index == 0 {
            for rejected in [
                append(json!([{"widget_id":"item","x":0,"y":0}])),
                append(json!([{"widget_id":"graph","x":0,"y":4},{"widget_id":"item","x":0,"y":4}])),
                json!({"kind":"append_page","dashboardid":panel.dashboardid,"source_page_id":"missing-page"}),
            ] {
                let (status, report) = prepare(rejected.clone()).await;
                assert_eq!(status, StatusCode::CONFLICT, "{rejected}: {report}");
            }
            check_failures(&app, &proxy, &root, || prepare(intent.clone())).await;
        }
        let (status, plan) = prepare(intent.clone()).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(
            plan["plan"]["changes"].as_array().map(Vec::len),
            Some(2),
            "{plan}"
        );
        let [graph, item] = proxy.widget_rows(4);
        let lost = index == 1;
        proxy.expect_write("dashboard.update", json!({"dashboardid":panel.dashboardid,"pages":[
            {"dashboard_pageid":panel.pageids[0],"widgets":[{"widgetid":panel.clockids[0]},graph,item]},
            {"dashboard_pageid":panel.pageids[1]}
        ]}), lost);
        let report = confirm_plan(&app, &root, &plan, None).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(report["state"], state, "{report}");
        check_journal(&app, plan_id(&plan), state, 1);
        assert_eq!(proxy.writes(), index + 1);
        if lost {
            assert_eq!(prepare(intent.clone()).await.0, StatusCode::CONFLICT);
            reconcile(&app, &proxy, plan_id(&plan), index + 1).await;
            check_journal(&app, plan_id(&plan), "reconciled_verified", 1);
        }
        let after = read_dashboard(&app, connection, &panel.dashboardid).await;
        assert_append_readback(before, after, proxy.widget_rows(4));
        assert_eq!(prepare(intent).await.0, StatusCode::CONFLICT);
        assert_eq!(proxy.writes(), index + 1);
    }
    println!("Mixed Append: one verified write and one reconciled write");

    let run_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let title = format!("ZDashstitch mixed update {} {run_id}", fixture.tag);
    let (status, plan) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
    }))).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    proxy.expect_write(
        "dashboard.create",
        json!({
            "name":title,"private":"1","display_period":"30","auto_start":"1",
            "pages":[{"name":"Metrics","display_period":"0","widgets":proxy.widget_rows(0)}]
        }),
        false,
    );
    let report = confirm_plan(&app, &root, &plan, Some(&title)).await;
    assert_eq!(report["state"], "verified", "{report}");
    let entry_path = format!("/api/publication/journal/{}", plan_id(&plan));
    let (status, entry) = app.call("GET", &entry_path, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(entry["state"], "verified");
    assert_eq!(entry["sends"], 1);
    let (status, stored_draft) = app.call("GET", &root, None).await;
    assert_eq!(status, StatusCode::OK);
    app.reopen().await;
    assert_eq!(
        app.call("GET", &entry_path, None).await,
        (StatusCode::OK, entry)
    );
    assert_eq!(
        app.call("GET", &root, None).await,
        (StatusCode::OK, stored_draft)
    );
    let (status, connected) = app
        .call(
            "POST",
            &format!("{prefix}/connect"),
            Some(json!({"secret":env("ZDS_MIXED_AU_PASSWORD")})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{connected}");
    assert_eq!(connected["profile"]["mode"], "read_only");
    let (status, enabled) = app
        .call(
            "POST",
            &format!("{prefix}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{enabled}");
    let (status, links) = app.call("GET", &format!("{root}/deployments"), None).await;
    assert_eq!(status, StatusCode::OK, "{links}");
    let link = &links["deployments"][0];
    let deployment_id = link["deployment_id"].as_str().expect("verified link");
    let dashboardid = link["dashboard"]["dashboardid"]
        .as_str()
        .expect("created target");
    let linked_ids = link["dashboard"]["pages"].clone();
    let mut before = read_dashboard(&app, connection, dashboardid).await;
    assert_eq!(before["userid"], fixture.userid);
    assert_eq!(before["private"], "1");
    assert_eq!(before["users"], json!([]));
    assert_eq!(before["userGroups"], json!([]));
    let (status, access_plan) = app.call("POST", &update_plan, Some(json!({
        "connection_id":connection,"revision":draft.revision,
        "intent":{"kind":"change_access","deployment_id":deployment_id,"access":{"private":false}},
    }))).await;
    assert_eq!(status, StatusCode::OK, "{access_plan}");
    assert_eq!(
        access_plan["plan"]["access_change"]["after"]["private"],
        false
    );
    assert_eq!(proxy.writes(), 3);
    for (index, suffix) in ["verified", "recovered"].into_iter().enumerate() {
        let name = format!("{title} {suffix}");
        draft = OfflineDashboardStore::new(app.storage.path().to_path_buf())
            .update(
                &draft.local_id,
                UpdateDashboard {
                    expected_revision: draft.revision,
                    name: name.clone(),
                    page_order: vec!["page".to_owned()],
                    append_page_ids: Vec::new(),
                    rotation: None,
                },
            )
            .expect("rename local draft");
        rebind_pair(&app, &draft, &proxy.itemids).await;
        let prepare = async || {
            app.call(
                "POST",
                &update_plan,
                Some(json!({
                    "connection_id":connection,"revision":draft.revision,
                    "intent":{"kind":"update_created","deployment_id":deployment_id},
                })),
            )
            .await
        };
        if index == 0 {
            check_failures(&app, &proxy, &root, prepare).await;
            let (status, held) = prepare().await;
            assert_eq!(status, StatusCode::OK, "{held}");
            proxy.fault.store(STALE_DASHBOARD, Ordering::SeqCst);
            let conflict = confirm_plan(&app, &root, &held, None).await;
            assert_eq!(conflict["state"], "conflict");
            assert_eq!(conflict["sent"], false);
            assert_eq!(proxy.writes(), 3);
            let check = format!("{root}/deployments/{deployment_id}/check");
            let (status, changed) = app.call("GET", &check, None).await;
            assert_eq!(status, StatusCode::OK, "{changed}");
            assert_eq!(changed["state"], "changed");
            assert!(
                !changed["remote"]["changes"]
                    .as_array()
                    .expect("remote changes")
                    .is_empty()
            );
            let import = format!("/api/server/{connection}/dashboards/{dashboardid}/import");
            let (status, copy) = app
                .call("POST", &import, Some(json!({"scope":"dashboard"})))
                .await;
            assert_eq!(status, StatusCode::CREATED, "{copy}");
            assert_ne!(copy["local_id"], draft.local_id);
            assert_eq!(copy["name"], "Other editor changed this panel");
            assert_eq!(proxy.writes(), 3);
            proxy.fault.store(CLEAN, Ordering::SeqCst);
            let (status, checked) = app.call("GET", &check, None).await;
            assert_eq!(status, StatusCode::OK, "{checked}");
            assert_eq!(checked["state"], "current");
        }
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let widgets: Vec<_> = before["pages"][0]["widgets"]
            .as_array()
            .expect("linked widgets")
            .iter()
            .map(|widget| json!({"widgetid":widget["widgetid"]}))
            .collect();
        let lost = index == 1;
        proxy.expect_write("dashboard.update", json!({"dashboardid":dashboardid,"name":name,
            "pages":[{"dashboard_pageid":before["pages"][0]["dashboard_pageid"],"widgets":widgets}]
        }), lost);
        let report = confirm_plan(&app, &root, &plan, None).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(report["state"], state, "{report}");
        check_journal(&app, plan_id(&plan), state, 1);
        let sends = index + 4;
        assert_eq!(proxy.writes(), sends);
        if lost {
            assert_eq!(prepare().await.0, StatusCode::CONFLICT);
            reconcile(&app, &proxy, plan_id(&plan), sends).await;
            check_journal(&app, plan_id(&plan), "reconciled_verified", 1);
        }
        let after = read_dashboard(&app, connection, dashboardid).await;
        before["name"] = json!(name);
        assert_eq!(after, before);
        let (status, links) = app.call("GET", &format!("{root}/deployments"), None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        assert_eq!(links["deployments"][0]["source_revision"], draft.revision);
        assert_eq!(links["deployments"][0]["dashboard"]["pages"], linked_ids);
        assert_eq!(links["deployments"][0]["last_operation_id"], plan_id(&plan));
        assert_eq!(prepare().await.0, StatusCode::CONFLICT);
    }
    println!("Mixed linked labels: one verified write and one reconciled write");
    let linked = LinkedTarget {
        dashboardid,
        deployment_id,
        pages: &linked_ids,
    };
    verify_reference_updates(&app, &proxy, connection, draft, linked).await;
    assert_eq!(proxy.writes(), 7);
    println!("Mixed linked sources: one verified write and one reconciled write");
    let _ = app
        .call("POST", &format!("{prefix}/disconnect"), Some(json!({})))
        .await;
    proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and separate private mixed page fixtures"]
async fn lab_p5_04_mixed_append_page_http() {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let draft = mixed_draft(&app, &proxy, false).await;
    let pages = OfflinePageStore::new(app.storage.path().to_path_buf());
    let mut bundle = draft.bundle.clone();
    let ProjectRoot::Dashboard(source) = bundle.project.root else {
        panic!("dashboard-root fixture");
    };
    bundle.project.kind = ProjectKind::Page;
    bundle.project.root = ProjectRoot::Page(source.pages.into_iter().next().expect("source page"));
    let package = build_typed_package_bytes(&bundle).expect("portable page ZIP");
    let page = pages
        .save_imported(read_typed_package_bytes(&package).expect("import page ZIP"))
        .expect("page-root draft");
    let items = {
        let service = app.connections.service().expect("connections");
        let guard = service.lock().await;
        guard
            .reader()
            .expect("reader")
            .items_by_ids(&proxy.itemids)
            .await
            .expect("fixture items")
    };
    bind_sources(
        &app,
        &page.local_id,
        page.revision,
        &proxy.itemids[..2],
        &items,
        None,
    )
    .await;
    bind_sources_for(
        &app,
        &page.local_id,
        page.revision,
        &proxy.itemids[2..],
        &items,
        None,
        (0, 1),
    )
    .await;

    let prepare = async |root: &str, revision, intent: Value| {
        app.call(
            "POST",
            &format!("{root}/portable-publication/update-plan"),
            Some(json!({"connection_id":connection,"revision":revision,"intent":intent})),
        )
        .await
    };
    let panel = &fixture.panels["clean"];
    let before = read_dashboard(&app, &connection, &panel.dashboardid).await;
    let root = format!("/api/drafts/{}", page.local_id);
    let intent = json!({
        "kind":"append_page","dashboardid":panel.dashboardid,"after_pageid":panel.pageids[0]
    });
    let plan_clean = || prepare(&root, page.revision, intent.clone());
    let mut wrong_anchor = intent.clone();
    wrong_anchor["after_pageid"] = json!(fixture.panels["lost"].pageids[0]);
    assert_eq!(
        prepare(&root, page.revision, wrong_anchor).await.0,
        StatusCode::CONFLICT
    );
    proxy.fault.store(SHARED_TARGET, Ordering::SeqCst);
    assert_eq!(plan_clean().await.0, StatusCode::CONFLICT);
    proxy.fault.store(CLEAN, Ordering::SeqCst);
    check_failures(&app, &proxy, &root, plan_clean).await;
    assert_eq!(proxy.writes(), 0);

    let widgets = proxy.widget_rows(0);
    let (status, plan) = plan_clean().await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["plan"]["repeats_append"], false);
    assert_eq!(
        plan["plan"]["changes"],
        json!([
            {"kind":"add_page","name":"Metrics","number":2},
            {"kind":"add_widget","page":"Metrics","name":"Graph","x":0,"y":0},
            {"kind":"add_widget","page":"Metrics","name":"Item","x":18,"y":0},
        ])
    );
    proxy.expect_write(
        "dashboard.update",
        append_page_wire(&before, 1, "Metrics", &widgets),
        false,
    );
    let report = confirm_plan(&app, &root, &plan, None).await;
    assert_eq!(report["state"], "verified", "{report}");
    check_journal(&app, plan_id(&plan), "verified", 1);
    let once = read_dashboard(&app, &connection, &panel.dashboardid).await;
    assert_append_page_readback(&before, &once, 1, "Metrics", &widgets);

    let (status, repeat) = plan_clean().await;
    assert_eq!(status, StatusCode::OK, "{repeat}");
    assert_eq!(repeat["plan"]["repeats_append"], true);
    let confirm_path = format!("{root}/publication/confirm");
    let confirmation = |plan: &Value, ack| {
        json!({
            "handle":plan["handle"],"plan_id":plan_id(plan),"confirmed":true,
            "acknowledge_repeat_append":ack,
        })
    };
    assert_eq!(
        app.call("POST", &confirm_path, Some(confirmation(&repeat, false)))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(proxy.writes(), 1);
    assert_eq!(
        read_dashboard(&app, &connection, &panel.dashboardid).await,
        once
    );

    let (status, repeat) = plan_clean().await;
    assert_eq!(status, StatusCode::OK, "{repeat}");
    assert_eq!(repeat["plan"]["repeats_append"], true);
    proxy.expect_write(
        "dashboard.update",
        append_page_wire(&once, 1, "Metrics", &widgets),
        false,
    );
    let (status, report) = app
        .call("POST", &confirm_path, Some(confirmation(&repeat, true)))
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(report["state"], "verified", "{report}");
    check_journal(&app, plan_id(&repeat), "verified", 1);
    let twice = read_dashboard(&app, &connection, &panel.dashboardid).await;
    assert_append_page_readback(&once, &twice, 1, "Metrics", &widgets);

    let panel = &fixture.panels["lost"];
    let before = read_dashboard(&app, &connection, &panel.dashboardid).await;
    let root = format!("/api/drafts/{}", draft.local_id);
    let intent = json!({
        "kind":"append_page","dashboardid":panel.dashboardid,"source_page_id":"page",
    });
    let (status, plan) = prepare(&root, draft.revision, intent.clone()).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(plan["plan"]["repeats_append"], false);
    proxy.expect_write(
        "dashboard.update",
        append_page_wire(&before, 2, "Metrics", &widgets),
        true,
    );
    let result = confirm_plan(&app, &root, &plan, None).await;
    assert_eq!(result["state"], "unknown_outcome", "{result}");
    check_journal(&app, plan_id(&plan), "unknown_outcome", 1);
    assert_eq!(
        prepare(&root, draft.revision, intent).await.0,
        StatusCode::CONFLICT
    );
    reconcile(&app, &proxy, plan_id(&plan), 3).await;
    check_journal(&app, plan_id(&plan), "reconciled_verified", 1);
    let after = read_dashboard(&app, &connection, &panel.dashboardid).await;
    assert_append_page_readback(&before, &after, 2, "Metrics", &widgets);
    assert_eq!(pages.get(&page.local_id).expect("stored page"), Some(page));
    let dashboards = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    assert_eq!(
        dashboards.get(&draft.local_id).expect("stored dashboard"),
        Some(draft)
    );
    assert_eq!(proxy.writes(), 3);
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!("Mixed page Append: two verified writes and one reconciled write");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and an isolated mixed linked page fixture"]
async fn lab_p5_04_linked_mixed_append_http() {
    verify_linked_mixed_page_append(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 and a dedicated hidden ACL witness"]
async fn lab_p5_04_linked_mixed_page_append_hidden_acl_http() {
    verify_linked_mixed_page_append(true).await;
}

async fn verify_linked_mixed_page_append(hidden_acl: bool) {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let witness = HiddenAclWitness::for_fixture(hidden_acl, &fixture, &proxy);
    let mut draft = mixed_draft(&app, &proxy, false).await;
    let storage = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let page_storage = OfflinePageStore::new(app.storage.path().to_path_buf());
    let root = format!("/api/drafts/{}", draft.local_id);
    let links_path = format!("{root}/deployments");
    let run_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let title = format!("ZDS linked mixed append {} {run_id}", fixture.tag);
    let widgets = proxy.widget_rows(0);
    let (status, creation) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
    }))).await;
    assert_eq!(status, StatusCode::OK, "{creation}");
    proxy.expect_write(
        "dashboard.create",
        json!({
            "name":title,"private":"1","display_period":"30","auto_start":"1",
            "pages":[{"name":"Metrics","display_period":"0","widgets":widgets}],
        }),
        false,
    );
    let report = confirm_plan(&app, &root, &creation, Some(&title)).await;
    assert_eq!(report["state"], "verified", "{report}");
    let deployment_id = plan_id(&creation);
    let (status, links) = app.call("GET", &links_path, None).await;
    assert_eq!(status, StatusCode::OK, "{links}");
    let dashboardid = links["deployments"][0]["dashboard"]["dashboardid"]
        .as_str()
        .expect("created target");
    let mut mapping = links["deployments"][0]["dashboard"]["pages"].clone();
    let mut before = read_dashboard(&app, &connection, dashboardid).await;
    assert_eq!(before["userid"], fixture.userid);
    assert_eq!(before["private"], "1");
    assert_eq!(before["users"], json!([]));
    assert_eq!(before["userGroups"], json!([]));
    if let Some(witness) = &witness {
        witness.attach(dashboardid, &title, &before).await;
        assert_eq!(read_dashboard(&app, &connection, dashboardid).await, before);
    }
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(&proxy.itemids)
            .await
            .expect("items")
    };

    for (index, lost) in [false, true].into_iter().enumerate() {
        let mut bundle = draft.bundle.clone();
        let ProjectRoot::Dashboard(source) = bundle.project.root else {
            panic!("dashboard fixture");
        };
        let mut added = source.pages.first().expect("original page").clone();
        added.name = "Companion".to_owned();
        bundle.project.kind = ProjectKind::Page;
        bundle.project.root = ProjectRoot::Page(added);
        let package = build_typed_package_bytes(&bundle).expect("page ZIP");
        let new_page = page_storage
            .save_imported(read_typed_package_bytes(&package).expect("import page ZIP"))
            .expect("save new source page");
        draft = storage
            .update(
                &draft.local_id,
                UpdateDashboard {
                    expected_revision: draft.revision,
                    name: title.clone(),
                    page_order: source.pages.into_iter().map(|page| page.id).collect(),
                    append_page_ids: vec![new_page.local_id.clone()],
                    rotation: None,
                },
            )
            .expect("append to portable draft");
        for page_index in 0..=index + 1 {
            bind_sources_for(
                &app,
                &draft.local_id,
                draft.revision,
                &proxy.itemids[..2],
                &items,
                None,
                (page_index, 0),
            )
            .await;
            bind_sources_for(
                &app,
                &draft.local_id,
                draft.revision,
                &proxy.itemids[2..],
                &items,
                None,
                (page_index, 1),
            )
            .await;
        }
        let prepare = async || {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({"connection_id":connection,"revision":draft.revision,
                "intent":{"kind":"update_created","deployment_id":deployment_id}})),
            )
            .await
        };
        if index == 0 {
            check_update_faults(
                &app,
                &proxy,
                &root,
                prepare,
                &[
                    STALE_DASHBOARD,
                    SHARED_TARGET,
                    STALE_GRAPH,
                    STALE_ITEM,
                    EDIT_DENIED,
                    ROLE_CHANGED,
                    VERSION_CHANGED,
                ],
            )
            .await;
        }
        let confirm = async |plan: &Value, acknowledged| {
            app.call(
                "POST",
                &format!("{root}/publication/confirm"),
                Some(
                    json!({"handle":plan["handle"],"plan_id":plan_id(plan),"confirmed":true,
                "acknowledge_repeat_append":acknowledged}),
                ),
            )
            .await
        };
        if lost {
            let (status, repeat) = prepare().await;
            assert_eq!(status, StatusCode::OK, "{repeat}");
            assert_eq!(repeat["plan"]["repeats_append"], true);
            let (status, refusal) = confirm(&repeat, false).await;
            assert_eq!(status, StatusCode::CONFLICT, "{refusal}");
            assert_eq!(proxy.writes(), 2);
            assert_eq!(read_dashboard(&app, &connection, dashboardid).await, before);
        }
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(plan["plan"]["repeats_append"], lost);
        assert_eq!(plan["plan"]["removes_content"], false);
        assert_eq!(
            plan["plan"]["changes"],
            json!([
                {"kind":"add_page","name":"Companion","number":index+2},
                {"kind":"add_widget","page":"Companion","name":"Graph","x":0,"y":0},
                {"kind":"add_widget","page":"Companion","name":"Item","x":18,"y":0},
            ])
        );
        proxy.expect_write(
            "dashboard.update",
            append_page_wire(&before, index + 1, "Companion", &widgets),
            lost,
        );
        let (status, result) = confirm(&plan, lost).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(result["state"], state, "{result}");
        assert!(result["record_error"].is_null(), "{result}");
        check_journal(&app, plan_id(&plan), state, 1);
        let sends = index + 2;
        if lost {
            assert_eq!(prepare().await.0, StatusCode::CONFLICT);
            let (status, links) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK, "{links}");
            assert_eq!(links["deployments"][0]["dashboard"]["pages"], mapping);
            reconcile(&app, &proxy, plan_id(&plan), sends).await;
            check_journal(&app, plan_id(&plan), "reconciled_verified", 1);
        }
        let observed = read_dashboard(&app, &connection, dashboardid).await;
        if let Some(witness) = &witness {
            witness.assert_preserved(dashboardid, &observed).await;
        }
        assert_append_page_readback(&before, &observed, index + 1, "Companion", &widgets);
        let (status, links) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
        let deployment = &links["deployments"][0];
        assert_eq!(deployment["deployment_id"], deployment_id);
        assert_eq!(deployment["source_revision"], draft.revision);
        assert_eq!(deployment["last_operation_id"], plan_id(&plan));
        let new_mapping = deployment["dashboard"]["pages"].clone();
        let mut retained = new_mapping.clone();
        let added = retained
            .as_array_mut()
            .expect("mapped pages")
            .pop()
            .expect("new page link");
        assert_eq!(retained, mapping);
        assert_eq!(added["logical_id"], new_page.local_id);
        assert_eq!(
            added["dashboard_pageid"],
            observed["pages"][index + 1]["dashboard_pageid"]
        );
        assert_eq!(added["widgets"][0]["logical_id"], "graph");
        assert_eq!(added["widgets"][1]["logical_id"], "item");
        for widget in 0..2 {
            assert_eq!(
                added["widgets"][widget]["widgetid"],
                observed["pages"][index + 1]["widgets"][widget]["widgetid"]
            );
        }
        assert_eq!(proxy.writes(), sends);
        before = observed;
        mapping = new_mapping;
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!(
        "Linked mixed page: one verified append and one acknowledged repeat reconciled without retry"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact Zabbix 8.0.0 and dedicated numeric Graph and Item fixtures"]
async fn lab_p5_04_linked_mixed_item_append_http() {
    verify_linked_mixed_item_append(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 and a dedicated hidden ACL witness"]
async fn lab_p5_04_linked_mixed_item_append_hidden_acl_http() {
    verify_linked_mixed_item_append(true).await;
}

async fn verify_linked_mixed_item_append(hidden_acl: bool) {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let witness = HiddenAclWitness::for_fixture(hidden_acl, &fixture, &proxy);
    let title = format!(
        "ZDS linked item {} {}",
        fixture.tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis()
    );
    let source = mixed_draft(&app, &proxy, true).await;
    let mut bundle = source.bundle;
    let ProjectRoot::Dashboard(panel) = &mut bundle.project.root else {
        panic!("dashboard");
    };
    panel.name.clone_from(&title);
    panel.pages.truncate(1);
    panel.pages[0].widgets.truncate(2);
    let store = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let mut draft = store
        .save_imported(bundle)
        .expect("mixed pair with portable extra catalog");
    let root = format!("/api/drafts/{}", draft.local_id);
    let editor = format!(
        "/api/library/offline-dashboards/{}/pages/page",
        draft.local_id
    );
    let links_path = format!("{root}/deployments");
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(&proxy.source_ids(true))
            .await
            .expect("numeric items")
    };
    let rebind = async |updated: &OfflineDashboard, new_cards: usize| {
        for (index, ids) in [
            &proxy.itemids[..2],
            &proxy.itemids[2..],
            std::slice::from_ref(&proxy.other_item),
            std::slice::from_ref(&proxy.other_item),
        ]
        .into_iter()
        .take(2 + new_cards)
        .enumerate()
        {
            bind_sources_for(
                &app,
                &updated.local_id,
                updated.revision,
                ids,
                &items,
                None,
                (0, index),
            )
            .await;
        }
    };
    rebind(&draft, 0).await;
    let (status, creation) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
    }))).await;
    assert_eq!(status, StatusCode::OK, "{creation}");
    proxy.expect_write(
        "dashboard.create",
        json!({
            "name":title,"private":"1","display_period":"30","auto_start":"1",
            "pages":[{"name":"Metrics","display_period":"0","widgets":proxy.widget_rows(0)}]
        }),
        false,
    );
    let report = confirm_plan(&app, &root, &creation, Some(&title)).await;
    assert_eq!(report["state"], "verified", "{report}");
    let deployment_id = plan_id(&creation);
    let (status, initial) = app.call("GET", &links_path, None).await;
    assert_eq!(status, StatusCode::OK, "{initial}");
    let dashboardid = initial["deployments"][0]["dashboard"]["dashboardid"]
        .as_str()
        .expect("dashboard ID");
    let mut mapping = initial["deployments"][0]["dashboard"]["pages"].clone();
    let mut before = read_dashboard(&app, &connection, dashboardid).await;
    assert_eq!(before["userid"], fixture.userid);
    assert_eq!(before["private"], "1");
    assert_eq!(before["users"], json!([]));
    assert_eq!(before["userGroups"], json!([]));
    if let Some(witness) = &witness {
        witness.attach(dashboardid, &title, &before).await;
        assert_eq!(read_dashboard(&app, &connection, dashboardid).await, before);
    }

    let (status, lease) = app
        .call(
            "POST",
            &format!("{editor}/edit-session"),
            Some(json!({"take_over":false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let token = lease["token"].as_str().expect("editor lease");
    let host = |slot| json!({"role":"targets","selection":"slot","slot_id":format!("slot-{slot}")});
    let card = |id: Option<&str>, title, catalog, slot, x| {
        let mut row = json!({"kind":"item_value","title":title,"expansion":"single",
            "layout":{"mode":"fixed","x":x,"y":0,"w":12,"h":4},
            "metric":{"catalog_id":format!("metric-{catalog}"),"metric_id":"probe"},"hosts":host(slot),
        });
        if let Some(id) = id {
            row["widget_id"] = json!(id);
        }
        row
    };
    let mut widgets = vec![
        json!({"kind":"graph","widget_id":"graph","title":"Graph",
        "metrics":[{"catalog_id":"metric-0","metric_id":"probe","hosts":host(0)},
                   {"catalog_id":"metric-1","metric_id":"probe","hosts":host(1)}]}),
        card(Some("item"), "Item", 2, 0, 18),
    ];
    let edit = async |current: &OfflineDashboard, choices: &[Value]| {
        let (status, edited) = app
            .editor_call(
                &editor,
                token,
                json!({
                    "expected_revision":current.revision,
                    "page":{"name":"Metrics","catalogs":current.catalog_versions,
                        "roles":current.bundle.project.roles,"widgets":choices},
                }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{edited}");
        store
            .get(&current.local_id)
            .expect("stored draft")
            .expect("updated draft")
    };
    let prepare = async |current: &OfflineDashboard| {
        app.call(
            "POST",
            &format!("{root}/portable-publication/update-plan"),
            Some(json!({
                "connection_id":connection,"revision":current.revision,
                "intent":{"kind":"update_created","deployment_id":deployment_id},
            })),
        )
        .await
    };
    for (index, lost) in [false, true].into_iter().enumerate() {
        let x = 30 + 12 * index;
        widgets.push(card(None, "Other Item", 5, 1, x));
        if index == 0 {
            widgets[1]["title"] = json!("Attempt to edit retained Item");
            let rejected = edit(&draft, &widgets).await;
            rebind(&rejected, 1).await;
            assert_eq!(prepare(&rejected).await.0, StatusCode::CONFLICT);
            assert_eq!(proxy.writes(), 1);
            widgets[1]["title"] = json!("Item");
            draft = rejected;
        }
        draft = edit(&draft, &widgets).await;
        let ProjectRoot::Dashboard(panel) = &draft.bundle.project.root else {
            panic!("dashboard");
        };
        let logical_id = panel.pages[0]
            .widgets
            .last()
            .expect("new logical widget")
            .id();
        widgets.last_mut().expect("new widget choice")["widget_id"] = json!(logical_id);
        rebind(&draft, index + 1).await;
        if index == 0 {
            check_update_faults(
                &app,
                &proxy,
                &root,
                || prepare(&draft),
                &[
                    STALE_DASHBOARD,
                    SHARED_TARGET,
                    STALE_GRAPH,
                    STALE_ITEM,
                    STALE_OTHER_ITEM,
                    EDIT_DENIED,
                    ROLE_CHANGED,
                    VERSION_CHANGED,
                ],
            )
            .await;
        }
        let confirm = async |plan: &Value, ack| {
            app.call(
                "POST",
                &format!("{root}/publication/confirm"),
                Some(json!({
                    "handle":plan["handle"],"plan_id":plan_id(plan),"confirmed":true,
                    "acknowledge_repeat_append":ack,
                })),
            )
            .await
        };
        if lost {
            let (status, repeat) = prepare(&draft).await;
            assert_eq!(status, StatusCode::OK, "{repeat}");
            assert_eq!(repeat["plan"]["repeats_append"], true);
            let (status, refusal) = confirm(&repeat, false).await;
            assert_eq!(status, StatusCode::CONFLICT, "{refusal}");
            assert_eq!(proxy.writes(), 2);
            assert_eq!(read_dashboard(&app, &connection, dashboardid).await, before);
        }
        let (status, plan) = prepare(&draft).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(plan["plan"]["repeats_append"], lost);
        assert_eq!(plan["plan"]["removes_content"], false);
        assert_eq!(
            plan["plan"]["changes"],
            json!([
                {"kind":"add_widget","page":"Metrics","name":"Other Item","x":x,"y":0}
            ])
        );
        let mut addition = proxy.widget_rows(0)[1].clone();
        addition["name"] = json!("Other Item");
        addition["x"] = json!(x.to_string());
        addition["fields"][0]["value"] = json!(proxy.other_item);
        let page = &before["pages"][0];
        let mut wire: Vec<_> = page["widgets"]
            .as_array()
            .expect("existing widgets")
            .iter()
            .map(|widget| json!({"widgetid":widget["widgetid"]}))
            .collect();
        wire.push(addition.clone());
        proxy.expect_write(
            "dashboard.update",
            json!({"dashboardid":dashboardid,"pages":[
                {"dashboard_pageid":page["dashboard_pageid"],"widgets":wire}
            ]}),
            lost,
        );
        let (status, result) = confirm(&plan, lost).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(result["state"], state, "{result}");
        assert!(result["record_error"].is_null(), "{result}");
        check_journal(&app, plan_id(&plan), state, 1);
        let sends = index + 2;
        if lost {
            assert_eq!(prepare(&draft).await.0, StatusCode::CONFLICT);
            let (status, links) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK, "{links}");
            assert_eq!(links["deployments"][0]["dashboard"]["pages"], mapping);
            reconcile(&app, &proxy, plan_id(&plan), sends).await;
            check_journal(&app, plan_id(&plan), "reconciled_verified", 1);
        }
        let observed = read_dashboard(&app, &connection, dashboardid).await;
        if let Some(witness) = &witness {
            witness.assert_preserved(dashboardid, &observed).await;
        }
        let mut retained = observed.clone();
        let mut appended = retained["pages"][0]["widgets"]
            .as_array_mut()
            .expect("widgets")
            .pop()
            .expect("added Item");
        let widgetid = appended
            .as_object_mut()
            .expect("added Item row")
            .remove("widgetid")
            .expect("new ID");
        let id = widgetid.as_str().expect("widget ID string");
        assert!(is_zabbix_id(id) && !id.starts_with('0'));
        assert!(
            before["pages"][0]["widgets"]
                .as_array()
                .expect("retained widgets")
                .iter()
                .all(|widget| widget["widgetid"] != id)
        );
        assert_eq!(retained, before);
        assert_eq!(appended, addition);
        let (status, links) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
        let deployment = &links["deployments"][0];
        assert_eq!(deployment["source_revision"], draft.revision);
        assert_eq!(deployment["last_operation_id"], plan_id(&plan));
        let new_mapping = deployment["dashboard"]["pages"].clone();
        let mut old_mapping = new_mapping.clone();
        let new_link = old_mapping[0]["widgets"]
            .as_array_mut()
            .expect("mapped widgets")
            .pop()
            .expect("new link");
        assert_eq!(old_mapping, mapping);
        assert_eq!(new_link["logical_id"], logical_id);
        assert_eq!(new_link["widgetid"], widgetid);
        assert_eq!(proxy.writes(), sends);
        before = observed;
        mapping = new_mapping;
    }
    let _ = app
        .editor_call(&format!("{editor}/edit-session/release"), token, json!({}))
        .await;
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!("Linked mixed Item: verified append and acknowledged repeat reconciled without retry");
}

fn append_page_wire(before: &Value, index: usize, name: &str, widgets: &[Value]) -> Value {
    let mut pages: Vec<_> = before["pages"]
        .as_array()
        .expect("target pages")
        .iter()
        .map(|page| json!({"dashboard_pageid":page["dashboard_pageid"]}))
        .collect();
    pages.insert(
        index,
        json!({"name":name,"display_period":"0","widgets":widgets}),
    );
    json!({"dashboardid":before["dashboardid"],"pages":pages})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and two populated private targets"]
async fn lab_p5_04_append_selected_item_http() {
    verify_selected_item_append(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0, separate private targets and inherited LLD instances"]
async fn lab_p5_04_append_selected_lld_item_http() {
    verify_selected_item_append(true).await;
}

async fn verify_selected_item_append(discovered: bool) {
    let run = start_fixture().await;
    let app = &run.app;
    let proxy = &run.proxy;
    let connection = &run.connection;
    let (source, itemid, discovered_host) = if discovered {
        let id = run
            .fixture
            .lld
            .as_ref()
            .expect("LLD fixture")
            .chosen_id
            .clone();
        let (source, hostid) = mixed_lld_draft(&run, "ZDS selected LLD item", &id).await;
        (source, id, Some(hostid))
    } else {
        (
            mixed_draft(app, proxy, false).await,
            proxy.itemids[2].clone(),
            None,
        )
    };
    let draft = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .save_imported(source.bundle)
        .expect("independent draft without bindings");
    let root = &format!("/api/drafts/{}", draft.local_id);
    let prepare = |target: &Panel, y: u32| {
        let intent = json!({"kind":"append_widgets","dashboardid":target.dashboardid,
            "pageid":target.pageids[0],"source_page_id":"page","widgets":[{"widget_id":"item","x":0,"y":y}]});
        async move {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({"connection_id":connection,"revision":draft.revision,"intent":intent})),
            )
            .await
        }
    };
    let clean = &run.fixture.panels["clean"];
    assert_eq!(prepare(clean, 6).await.0, StatusCode::CONFLICT);
    if let Some(hostid) = discovered_host {
        confirm_mixed_lld_choice(&run, &draft, &hostid, &itemid).await;
    } else {
        let items = {
            let service = app.connections.service().expect("connections");
            let guard = service.lock().await;
            guard
                .reader()
                .expect("reader")
                .items_by_ids(&proxy.itemids[2..])
                .await
                .expect("only Item source")
        };
        bind_sources_for(
            app,
            &draft.local_id,
            draft.revision,
            &proxy.itemids[2..],
            &items,
            None,
            (0, 1),
        )
        .await;
    }
    assert_eq!(prepare(clean, 0).await.0, StatusCode::CONFLICT);
    assert_eq!(proxy.writes(), 0);
    let faults: &[u8] = if discovered {
        &[
            STALE_DASHBOARD,
            STALE_LLD_INSTANCE,
            MISSING_LLD_PARENT,
            EDIT_DENIED,
        ]
    } else {
        &[STALE_DASHBOARD, STALE_ITEM, EDIT_DENIED, ROLE_CHANGED]
    };
    check_update_faults(app, proxy, root, || prepare(clean, 6), faults).await;
    for (index, target) in [clean, &run.fixture.panels["lost"]].into_iter().enumerate() {
        let before = read_dashboard(app, connection, &target.dashboardid).await;
        let (status, plan) = prepare(target, 6).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(
            plan["plan"]["changes"],
            json!([
                {"kind":"add_widget","page":before["pages"][0]["name"],"name":"Item","x":0,"y":6}
            ])
        );
        let mut item = proxy.widget_rows(6)[1].clone();
        item["x"] = json!("0");
        item["fields"][0]["value"] = json!(itemid);
        let widgets = before["pages"][0]["widgets"]
            .as_array()
            .expect("existing rows");
        let lost = index == 1;
        proxy.expect_write(
            "dashboard.update",
            json!({"dashboardid":target.dashboardid,"pages":[
                {"dashboard_pageid":target.pageids[0],"widgets":[
                    {"widgetid":widgets[0]["widgetid"]},{"widgetid":widgets[1]["widgetid"]},item
                ]},
                {"dashboard_pageid":target.pageids[1]},
            ]}),
            lost,
        );
        let report = confirm_plan(app, root, &plan, None).await;
        if lost {
            assert_eq!(report["state"], "unknown_outcome", "{report}");
            check_journal(app, plan_id(&plan), "unknown_outcome", 1);
            assert_eq!(prepare(target, 6).await.0, StatusCode::CONFLICT);
            reconcile(app, proxy, plan_id(&plan), 2).await;
            check_journal(app, plan_id(&plan), "reconciled_verified", 1);
        } else {
            assert_eq!(report["state"], "verified", "{report}");
            check_journal(app, plan_id(&plan), "verified", 1);
        }
        let after = read_dashboard(app, connection, &target.dashboardid).await;
        assert_append_readback(before, after, [item]);
        assert_eq!(proxy.writes(), index + 1);
    }
    let (_, links) = app.call("GET", &format!("{root}/deployments"), None).await;
    assert_eq!(links["deployments"], json!([]));
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    run.proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0, an isolated Admin owner and a separate ACL witness"]
async fn lab_p5_05_mixed_pair_privacy_http() {
    let run = start_fixture().await;
    let app = &run.app;
    let proxy = &run.proxy;
    let connection = &run.connection;
    let audit = HiddenAclWitness::for_fixture(true, &run.fixture, proxy).expect("ACL witness");
    let draft = mixed_draft(app, proxy, false).await;
    let root = &format!("/api/drafts/{}", draft.local_id);
    let title = format!("ZDS pair privacy {}", run.fixture.tag);
    let (status, create) = app.call(
        "POST", &format!("{root}/portable-publication/plan"),
        Some(json!({"connection_id":connection,"revision":draft.revision,"name":title,"create_another":false})),
    ).await;
    assert_eq!(status, StatusCode::OK, "{create}");
    proxy.expect_write(
        "dashboard.create",
        json!({"name":title,"private":"1","display_period":"30","auto_start":"1",
            "pages":[{"name":"Metrics","display_period":"0","widgets":proxy.widget_rows(0)}]}),
        false,
    );
    assert_eq!(
        confirm_plan(app, root, &create, Some(&title)).await["state"],
        "verified"
    );
    let deployment = plan_id(&create);
    let links = &format!("{root}/deployments");
    let (status, original) = app.call("GET", links, None).await;
    assert_eq!(status, StatusCode::OK, "{original}");
    let mapping = &original["deployments"][0]["dashboard"];
    let id = mapping["dashboardid"].as_str().expect("created dashboard");
    let before = read_dashboard(app, connection, id).await;
    audit.attach(id, &title, &before).await;
    assert_eq!(read_dashboard(app, connection, id).await, before);

    let prepare = |access: Value| async move {
        app.call(
            "POST",
            &format!("{root}/portable-publication/update-plan"),
            Some(json!({"connection_id":connection,"revision":draft.revision,
                "intent":{"kind":"change_access","deployment_id":deployment,"access":access}})),
        )
        .await
    };
    for selection in [
        json!({"private":false,"owner":run.fixture.userid}),
        json!({"private":false,"users":[]}),
        json!({"private":false,"groups":[]}),
    ] {
        assert_eq!(prepare(selection).await.0, StatusCode::CONFLICT);
    }
    let publish = |plan: &Value| {
        let request = json!({"handle":plan["handle"],"plan_id":plan_id(plan),
            "confirmed":true,"acknowledge_public_access":true});
        async move {
            app.call(
                "POST",
                &format!("{root}/publication/confirm"),
                Some(request),
            )
            .await
        }
    };
    let (status, public) = prepare(json!({"private":false})).await;
    assert_eq!(status, StatusCode::OK, "{public}");
    let (status, _) = app
        .call(
            "POST",
            &format!("{root}/publication/confirm"),
            Some(json!({
                "handle":public["handle"],"plan_id":plan_id(&public),"confirmed":true,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(proxy.writes(), 1);
    let (status, public) = prepare(json!({"private":false})).await;
    assert_eq!(status, StatusCode::OK, "{public}");
    assert_eq!(public["plan"]["access_change"]["before"]["private"], true);
    assert_eq!(public["plan"]["access_change"]["after"]["private"], false);
    proxy.expect_write(
        "dashboard.update",
        json!({"dashboardid":id,"private":"0"}),
        false,
    );
    let (status, published) = publish(&public).await;
    assert_eq!(status, StatusCode::OK, "{published}");
    assert_eq!(published["state"], "verified");
    check_journal(app, plan_id(&public), "verified", 1);
    let mut shared = before.clone();
    shared["private"] = json!("0");
    assert_eq!(read_dashboard(app, connection, id).await, shared);
    audit.assert_preserved(id, &shared).await;

    let restore = || prepare(json!({"private":true}));
    check_update_faults(
        app,
        proxy,
        root,
        restore,
        &[STALE_DASHBOARD, STALE_ITEM, EDIT_DENIED, ROLE_CHANGED],
    )
    .await;
    let (status, private) = restore().await;
    assert_eq!(status, StatusCode::OK, "{private}");
    proxy.expect_write(
        "dashboard.update",
        json!({"dashboardid":id,"private":"1"}),
        true,
    );
    let report = confirm_plan(app, root, &private, None).await;
    assert_eq!(report["state"], "unknown_outcome", "{report}");
    check_journal(app, plan_id(&private), "unknown_outcome", 1);
    assert_eq!(restore().await.0, StatusCode::CONFLICT);
    reconcile(app, proxy, plan_id(&private), 3).await;
    check_journal(app, plan_id(&private), "reconciled_verified", 1);
    assert_eq!(read_dashboard(app, connection, id).await, before);
    audit.assert_preserved(id, &before).await;
    let (status, updated) = app.call("GET", links, None).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    let current = &updated["deployments"][0];
    assert_eq!(current["dashboard"]["pages"], mapping["pages"]);
    assert_eq!(current["last_operation_id"], plan_id(&private));
    assert_eq!(proxy.writes(), 3);
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    run.proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and two populated private targets"]
async fn lab_p5_04_append_populated_pair_http() {
    let run = start_fixture().await;
    let draft = mixed_draft(&run.app, &run.proxy, false).await;
    let widgets = run.proxy.widget_rows(0);
    verify_populated_pair_append(run, draft, widgets, &[STALE_DASHBOARD]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0, populated private targets, and an outside match"]
async fn lab_p5_04_append_populated_mask_pair_http() {
    let run = start_fixture().await;
    let draft = mixed_pattern_draft(&run, "ZDS masked pair append").await;
    let widgets = mixed_pattern_widgets(&run);
    verify_populated_pair_append(run, draft, widgets, &[STALE_DASHBOARD, STALE_OUTSIDE_MATCH])
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0, populated targets, and two inherited LLD instances"]
async fn lab_p5_04_append_populated_lld_pair_http() {
    let run = start_fixture().await;
    let id = &run.fixture.lld.as_ref().expect("LLD fixture").chosen_id;
    let (draft, _) = mixed_lld_draft(&run, "ZDS LLD pair append", id).await;
    let mut widgets = run.proxy.widget_rows(0);
    widgets[1]["fields"][0]["value"] = json!(id);
    verify_populated_pair_append(
        run,
        draft,
        widgets,
        &[STALE_DASHBOARD, STALE_LLD_INSTANCE, MISSING_LLD_PARENT],
    )
    .await;
}

async fn verify_populated_pair_append(
    run: RunningFixture,
    draft: OfflineDashboard,
    original_widgets: [Value; 2],
    faults: &[u8],
) {
    let app = &run.app;
    let proxy = &run.proxy;
    let connection = &run.connection;
    let root = &format!("/api/drafts/{}", draft.local_id);
    for whole_page in [true, false] {
        let panel = &run.fixture.panels[if whole_page {
            "append-page-plain"
        } else {
            "append-widgets-plain"
        }];
        let before = read_dashboard(app, connection, &panel.dashboardid).await;
        assert_eq!(before["pages"][0]["widgets"][0]["type"], "svggraph");
        assert_eq!(before["pages"][0]["widgets"][1]["type"], "item");
        assert_eq!(before["pages"][1]["widgets"][0]["type"], "clock");
        let (intent, wire, expected) = if whole_page {
            let widgets = original_widgets.clone();
            (
                json!({"kind":"append_page","dashboardid":panel.dashboardid,
                    "after_pageid":panel.pageids[0],"source_page_id":"page"}),
                append_page_wire(&before, 1, "Metrics", &widgets),
                widgets,
            )
        } else {
            let [first, second] = original_widgets.clone().map(|mut widget| {
                widget["y"] = json!("6");
                widget
            });
            (
                json!({"kind":"append_widgets","dashboardid":panel.dashboardid,
                "pageid":panel.pageids[0],"source_page_id":"page","widgets":[
                    {"widget_id":"graph","x":0,"y":6},{"widget_id":"item","x":18,"y":6}
                ]}),
                json!({"dashboardid":panel.dashboardid,"pages":[
                    {"dashboard_pageid":panel.pageids[0],"widgets":[
                        {"widgetid":before["pages"][0]["widgets"][0]["widgetid"]},
                        {"widgetid":before["pages"][0]["widgets"][1]["widgetid"]},first,second
                    ]},
                    {"dashboard_pageid":panel.pageids[1]},
                ]}),
                [first, second],
            )
        };
        let plan = async || {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({"connection_id":connection,"revision":draft.revision,"intent":intent})),
            )
            .await
        };
        check_update_faults(app, proxy, root, plan, faults).await;
        let (status, plan) = plan().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        proxy.expect_write("dashboard.update", wire, !whole_page);
        let sent = confirm_plan(app, root, &plan, None).await;
        if whole_page {
            assert_eq!(sent["state"], "verified", "{sent}");
            check_journal(app, plan_id(&plan), "verified", 1);
        } else {
            assert_eq!(sent["state"], "unknown_outcome", "{sent}");
            check_journal(app, plan_id(&plan), "unknown_outcome", 1);
            reconcile(app, proxy, plan_id(&plan), 2).await;
            check_journal(app, plan_id(&plan), "reconciled_verified", 1);
        }
        let after = read_dashboard(app, connection, &panel.dashboardid).await;
        if whole_page {
            assert_append_page_readback(&before, &after, 1, "Metrics", &expected);
        } else {
            assert_append_readback(before, after, expected);
        }
        assert_eq!(proxy.writes(), if whole_page { 1 } else { 2 });
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    run.proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and separate source and destination dashboards"]
async fn lab_p5_04_append_page_from_workcopy_http() {
    verify_append_page_from_workcopy(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and isolated source and destination with time-period references"]
async fn lab_p5_04_append_reference_page_from_workcopy_http() {
    verify_append_page_from_workcopy(true).await;
}

async fn verify_append_page_from_workcopy(reference_links: bool) {
    let run = start_fixture().await;
    let app = &run.app;
    let proxy = &run.proxy;
    let connection = &run.connection;
    let source = &run.fixture.panels["source"];
    let target = &run.fixture.panels["destination"];
    assert_ne!(source.dashboardid, target.dashboardid);
    let source_before = read_dashboard(app, connection, &source.dashboardid).await;
    let target_before = read_dashboard(app, connection, &target.dashboardid).await;
    let source_page = &source_before["pages"][1];
    let name = source_page["name"].as_str().expect("chosen page name");
    let (status, imported) = app
        .call(
            "POST",
            &format!(
                "/api/server/{connection}/dashboards/{}/import",
                source.dashboardid
            ),
            Some(json!({"scope":"page","dashboard_pageid":source.pageids[1],"name":name})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{imported}");
    assert_eq!(imported["kind"], "page");
    let workcopy = format!(
        "/api/drafts/{}",
        imported["local_id"].as_str().expect("workcopy")
    );
    let (status, workcopy_before) = app.call("GET", &workcopy, None).await;
    assert_eq!(status, StatusCode::OK, "{workcopy_before}");
    let (status, preview) = app
        .call("GET", &format!("{workcopy}/portable-preview"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["ready"], false, "{preview}");
    assert_eq!(preview["blocker"], "portable_conversion_binding_required");
    let (status, _) = app
        .call(
            "POST",
            &format!("{workcopy}/make-portable"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    let items = {
        let service = app.connections.service().expect("connections");
        let guard = service.lock().await;
        let reader = guard.reader().expect("reader");
        let mut template = None;
        let mut metrics = Vec::new();
        let metrics_to_import = [
            (0, "Graph source", "zds.au.graph"),
            (2, "Item source", "zds.au.item"),
        ];
        for &(index, label, key) in &metrics_to_import[..if reference_links { 1 } else { 2 }] {
            let (template_uuid, item_uuid) = reader
                .portable_item_identity(&proxy.itemids[index])
                .await
                .expect("item lineage")
                .expect("inherited ordinary item");
            if let Some(previous) = template.replace(template_uuid) {
                assert_eq!(template.as_ref(), Some(&previous));
            }
            metrics.push(json!({"uuid":item_uuid,"name":label,"key":key,"value_type":"UNSIGNED"}));
        }
        let export = json!({"zabbix_export":{"version":"8.0","templates":[{
            "uuid":template.expect("template lineage"),"template":"Synthetic transfer metrics","items":metrics,
        }]}});
        let catalog = inspect_template_file("transfer.json", export.to_string().as_bytes())
            .expect("JSON file format")
            .expect("template metrics");
        CatalogLibrary::new(app.storage.path().to_path_buf())
            .save(catalog)
            .expect("local template catalog");
        reader
            .items_by_ids(&proxy.itemids)
            .await
            .expect("source items")
    };
    let bindings = format!("{workcopy}/portable-bindings");
    let (status, setup) = app.call("GET", &bindings, None).await;
    assert_eq!(status, StatusCode::OK, "{setup}");
    let mut choices = Vec::new();
    let source_items = &proxy.itemids[..if reference_links { 2 } else { 3 }];
    for (index, id) in source_items.iter().enumerate() {
        let row = setup["items"]
            .as_array()
            .expect("source evidence")
            .iter()
            .find(|row| row["itemid"] == *id)
            .expect("item entry");
        let [candidate] = row["candidates"]
            .as_array()
            .expect("one catalog match")
            .as_slice()
        else {
            panic!("one exact catalog match");
        };
        choices.push(
            json!({"itemid":id,"catalog":candidate["catalog"],"metric":candidate["metric"],
            "role":"targets","slot":if index == 1 { "second" } else { "first" }}),
        );
    }
    let (status, converted) = app
        .call(
            "POST",
            &bindings,
            Some(json!({
                "revision":setup["revision"],"catalogs":setup["catalogs"],"choices":choices,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{converted}");
    assert_eq!(converted["kind"], "page");
    assert_ne!(converted["local_id"], imported["local_id"]);
    let root = &format!(
        "/api/drafts/{}",
        converted["local_id"].as_str().expect("Page draft")
    );
    let (status, detail) = app.call("GET", root, None).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["storage_kind"], "offline_page");
    assert_eq!(detail["page"]["bundle"]["project"]["kind"], "page");
    let revision = detail["page"]["revision"].as_u64().expect("revision");
    assert_eq!(detail["page"]["bundle"]["project"]["root"]["name"], name);

    let prepare = |anchor: String| async move {
        app.call(
            "POST", &format!("{root}/portable-publication/update-plan"),
            Some(json!({"connection_id":connection,"revision":revision,
                "intent":{"kind":"append_page","dashboardid":target.dashboardid,"after_pageid":anchor}})),
        ).await
    };
    let selected_target = || prepare(target.pageids[0].clone());
    assert_eq!(selected_target().await.0, StatusCode::CONFLICT);
    assert_eq!(proxy.writes(), 0);

    let (status, sources) = app
        .call(
            "GET",
            &format!("{root}/portable-sources?revision={revision}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sources}");
    let sources = sources.as_array().expect("portable source fields");
    let bindings = if reference_links {
        vec![
            (0, "ds.0.itemids.0", 0),
            (0, "ds.0.itemids.1", 1),
            (1, "ds.0.itemids.0", 1),
            (1, "ds.0.itemids.1", 0),
        ]
    } else {
        vec![
            (0, "ds.0.itemids.0", 0),
            (0, "ds.0.itemids.1", 1),
            (1, "itemid.0", 2),
        ]
    };
    assert_eq!(sources.len(), bindings.len());
    for (widget_index, field, item_index) in bindings {
        let id = &proxy.itemids[item_index];
        let entry = sources
            .iter()
            .find(|entry| entry["widget_index"] == widget_index && entry["field_name"] == field)
            .expect("named field");
        let item = items
            .iter()
            .find(|item| item.itemid == *id)
            .expect("corresponding source");
        let review = json!({"revision":revision,"page_index":entry["page_index"],
            "widget_index":entry["widget_index"],"field_index":entry["field_index"],"hostid":item.hostid});
        let (status, preview) = app
            .call(
                "POST",
                &format!("{root}/portable-lld-review"),
                Some(review.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let (status, confirmed) = app
            .call(
                "POST",
                &format!("{root}/portable-lld-confirm"),
                Some(json!({"review":review,"itemid":id,"fingerprint":preview["fingerprint"]})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{confirmed}");
    }
    assert_eq!(
        prepare(source.pageids[1].clone()).await.0,
        StatusCode::CONFLICT
    );
    let faults = if reference_links {
        [
            STALE_DASHBOARD,
            EDIT_DENIED,
            STALE_REFERENCE_GRAPH,
            ROLE_CHANGED,
        ]
        .as_slice()
    } else {
        [STALE_DASHBOARD, EDIT_DENIED].as_slice()
    };
    check_update_faults(app, proxy, root, selected_target, faults).await;
    let (status, plan) = selected_target().await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    assert_eq!(
        plan["plan"]["changes"][0],
        json!({"kind":"add_page","name":name,"number":2})
    );
    let mut widgets = source_page["widgets"]
        .as_array()
        .expect("source widgets")
        .clone();
    for widget in &mut widgets {
        widget
            .as_object_mut()
            .expect("widget")
            .remove("widgetid")
            .expect("source ID");
    }
    if reference_links {
        let changes = plan["plan"]["changes"].as_array().expect("plan changes");
        assert!(
            changes.iter().any(|change| change["kind"] == "field"
                && change["name"] == "reference"
                && change["before"] == "ABCDE"
                && change["after"] == "ZAAAA"),
            "{plan}"
        );
        assert!(
            changes.iter().any(|change| change["kind"] == "field"
                && change["name"] == "time_period._reference"
                && change["before"] == "ABCDE._timeperiod"
                && change["after"] == "ZAAAA._timeperiod"),
            "{plan}"
        );
        for widget in &mut widgets {
            for field in widget["fields"].as_array_mut().expect("fields") {
                match field["name"].as_str() {
                    Some("reference") => field["value"] = json!("ZAAAA"),
                    Some("time_period._reference") => field["value"] = json!("ZAAAA._timeperiod"),
                    _ => {}
                }
            }
        }
    }
    proxy.expect_write(
        "dashboard.update",
        append_page_wire(&target_before, 1, name, &widgets),
        true,
    );
    let report = confirm_plan(app, root, &plan, None).await;
    assert_eq!(report["state"], "unknown_outcome", "{report}");
    check_journal(app, plan_id(&plan), "unknown_outcome", 1);
    assert_eq!(selected_target().await.0, StatusCode::CONFLICT);
    reconcile(app, proxy, plan_id(&plan), 1).await;
    check_journal(app, plan_id(&plan), "reconciled_verified", 1);
    let target_after = read_dashboard(app, connection, &target.dashboardid).await;
    assert_append_page_readback(&target_before, &target_after, 1, name, &widgets);
    assert_eq!(
        read_dashboard(app, connection, &source.dashboardid).await,
        source_before
    );
    assert_eq!(
        app.call("GET", &workcopy, None).await,
        (StatusCode::OK, workcopy_before)
    );
    assert_eq!(proxy.writes(), 1);
    if reference_links {
        let (status, repeat) = selected_target().await;
        assert_eq!(status, StatusCode::OK, "{repeat}");
        assert_eq!(repeat["plan"]["repeats_append"], true, "{repeat}");
        let repeat_confirmation = |plan: Value, acknowledge| async move {
            app.call(
                "POST",
                &format!("{root}/publication/confirm"),
                Some(
                    json!({"handle":plan["handle"],"plan_id":plan_id(&plan),"confirmed":true,
                    "acknowledge_repeat_append":acknowledge}),
                ),
            )
            .await
        };
        assert_eq!(
            repeat_confirmation(repeat, false).await.0,
            StatusCode::CONFLICT
        );
        let (status, repeat) = selected_target().await;
        assert_eq!(status, StatusCode::OK, "{repeat}");
        for widget in &mut widgets {
            for field in widget["fields"].as_array_mut().expect("fields") {
                match field["name"].as_str() {
                    Some("reference") => field["value"] = json!("ZAAAB"),
                    Some("time_period._reference") => field["value"] = json!("ZAAAB._timeperiod"),
                    _ => {}
                }
            }
        }
        proxy.expect_write(
            "dashboard.update",
            append_page_wire(&target_after, 1, name, &widgets),
            false,
        );
        let (status, report) = repeat_confirmation(repeat.clone(), true).await;
        assert_eq!(status, StatusCode::OK, "{report}");
        assert_eq!(report["state"], "verified", "{report}");
        check_journal(app, plan_id(&repeat), "verified", 1);
        let final_target = read_dashboard(app, connection, &target.dashboardid).await;
        assert_append_page_readback(&target_after, &final_target, 1, name, &widgets);
        assert_eq!(proxy.writes(), 2);
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    run.proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and an Admin with isolated ordinary Graph sources"]
async fn lab_p5_04_linked_pair_geometry_http() {
    let run = start_fixture().await;
    let app = &run.app;
    let proxy = &run.proxy;
    let connection = &run.connection;
    let storage = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let draft = mixed_draft(app, proxy, false).await;
    let root = &format!("/api/drafts/{}", draft.local_id);
    let title = format!("ZDS linked pair geometry {}", run.fixture.tag);
    let (status, create) = app
        .call(
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(json!({"connection_id":connection,"revision":draft.revision,
                "name":title,"create_another":false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{create}");
    proxy.expect_write(
        "dashboard.create",
        json!({"name":title,"private":"1","display_period":"30","auto_start":"1",
            "pages":[{"name":"Metrics","display_period":"0","widgets":proxy.widget_rows(0)}]}),
        false,
    );
    assert_eq!(
        confirm_plan(app, root, &create, Some(&title)).await["state"],
        "verified"
    );
    let deployment = plan_id(&create);
    let links = &format!("{root}/deployments");
    let (status, original) = app.call("GET", links, None).await;
    assert_eq!(status, StatusCode::OK, "{original}");
    let mapping = &original["deployments"][0]["dashboard"];
    let dashboardid = mapping["dashboardid"].as_str().expect("server target");
    let mut fingerprint = mapping["fingerprint"].clone();
    let mut expected = read_dashboard(app, connection, dashboardid).await;
    let mut draft = storage
        .update(
            &draft.local_id,
            UpdateDashboard {
                expected_revision: draft.revision,
                name: title,
                page_order: vec!["page".to_owned()],
                append_page_ids: Vec::new(),
                rotation: None,
            },
        )
        .expect("align local dashboard name");
    let mut geometry = [[0, 0, 18, 4], [18, 0, 12, 4]];
    let labels_before = ["Metrics", "Graph", "Item"];
    let (status, rejected) =
        edit_pair_geometry(app, &draft, [[0, 0, 20, 4], geometry[1]], labels_before).await;
    assert!(!status.is_success(), "{rejected}");
    assert_eq!(
        storage.get(&draft.local_id).expect("stored draft"),
        Some(draft.clone())
    );
    assert_eq!(proxy.writes(), 1);
    assert_eq!(read_dashboard(app, connection, dashboardid).await, expected);
    let items = {
        let service = app.connections.service().expect("connections");
        let guard = service.lock().await;
        guard
            .reader()
            .expect("reader")
            .items_by_ids(&proxy.itemids)
            .await
            .expect("source rows")
    };
    for (step, (index, after)) in [(0, [2, 6, 20, 5]), (1, [30, 6, 12, 4]), (0, [3, 12, 22, 5])]
        .into_iter()
        .enumerate()
    {
        let changed_title = (step == 2).then(|| {
            format!(
                "{} arranged",
                expected["name"].as_str().expect("current title")
            )
        });
        let labels = if let Some(title) = &changed_title {
            draft = storage
                .update(
                    &draft.local_id,
                    UpdateDashboard {
                        expected_revision: draft.revision,
                        name: title.clone(),
                        page_order: vec!["page".to_owned()],
                        append_page_ids: Vec::new(),
                        rotation: None,
                    },
                )
                .expect("edit linked draft name");
            ["Arranged metrics", "Moved Graph", "Item"]
        } else {
            labels_before
        };
        let before = geometry[index];
        geometry[index] = after;
        let (status, saved) = edit_pair_geometry(app, &draft, geometry, labels).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        draft = storage
            .get(&draft.local_id)
            .expect("draft file")
            .expect("updated draft");
        bind_sources(
            app,
            &draft.local_id,
            draft.revision,
            &proxy.itemids[..2],
            &items,
            None,
        )
        .await;
        bind_sources_for(
            app,
            &draft.local_id,
            draft.revision,
            &proxy.itemids[2..],
            &items,
            None,
            (0, 1),
        )
        .await;
        let prepare = || async {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({"connection_id":connection,"revision":draft.revision,
                    "intent":{"kind":"update_created","deployment_id":deployment}})),
            )
            .await
        };
        if step != 1 {
            check_update_faults(
                app,
                proxy,
                root,
                prepare,
                &[STALE_DASHBOARD, EDIT_DENIED, ROLE_CHANGED],
            )
            .await;
        }
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let mut differences = Vec::new();
        let mut wire = json!({"dashboardid":dashboardid});
        if let Some(title) = &changed_title {
            differences.extend([
                json!({"kind":"name","object":"dashboard","before":expected["name"],"after":title}),
                json!({"kind":"name","object":"page","before":expected["pages"][0]["name"],"after":labels[0]}),
                json!({"kind":"name","object":"widget","before":expected["pages"][0]["widgets"][index]["name"],"after":labels[index+1]}),
            ]);
            wire["name"] = json!(title);
            expected["name"] = json!(title);
        }
        differences.push(
            json!({"kind":"geometry","page":labels[0],"widget":labels[index+1],
            "before":before,"after":after}),
        );
        assert_eq!(plan["plan"]["changes"], json!(differences));
        let page = &mut expected["pages"][0];
        let pageid = page["dashboard_pageid"].clone();
        let widgets = page["widgets"].as_array_mut().expect("widgets");
        let mut patches: Vec<_> = widgets
            .iter()
            .map(|widget| json!({"widgetid":widget["widgetid"]}))
            .collect();
        for (axis, key) in ["x", "y", "width", "height"].into_iter().enumerate() {
            if before[axis] != after[axis] {
                let coordinate = json!(after[axis].to_string());
                patches[index][key] = coordinate.clone();
                widgets[index][key] = coordinate;
            }
        }
        if changed_title.is_some() {
            patches[index]["name"] = json!(labels[index + 1]);
            widgets[index]["name"] = patches[index]["name"].clone();
        }
        let mut patch = json!({"dashboard_pageid":pageid,"widgets":patches});
        if changed_title.is_some() {
            patch["name"] = json!(labels[0]);
            page["name"] = patch["name"].clone();
        }
        wire["pages"] = json!([patch]);
        let lost = step == 1;
        proxy.expect_write("dashboard.update", wire, lost);
        let result = confirm_plan(app, root, &plan, None).await;
        if lost {
            assert_eq!(result["state"], "unknown_outcome", "{result}");
            check_journal(app, plan_id(&plan), "unknown_outcome", 1);
            reconcile(app, proxy, plan_id(&plan), 3).await;
            check_journal(app, plan_id(&plan), "reconciled_verified", 1);
        } else {
            assert_eq!(result["state"], "verified", "{result}");
            check_journal(app, plan_id(&plan), "verified", 1);
        }
        assert_eq!(proxy.writes(), step + 2);
        assert_eq!(read_dashboard(app, connection, dashboardid).await, expected);
        let (status, updated) = app.call("GET", links, None).await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        let updated_mapping = &updated["deployments"][0]["dashboard"];
        for key in ["dashboardid", "logical_id", "pages"] {
            assert_eq!(updated_mapping[key], mapping[key]);
        }
        assert_ne!(updated_mapping["fingerprint"], fingerprint);
        fingerprint = updated_mapping["fingerprint"].clone();
        assert_eq!(
            updated["deployments"][0]["last_operation_id"],
            plan_id(&plan)
        );
        assert_eq!(updated["deployments"][0]["source_revision"], draft.revision);
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    run.proxy_task.abort();
}

async fn edit_pair_geometry(
    app: &App,
    draft: &OfflineDashboard,
    [graph, item]: [[u32; 4]; 2],
    [page, graph_name, item_name]: [&str; 3],
) -> (StatusCode, Value) {
    let path = format!(
        "/api/library/offline-dashboards/{}/pages/page",
        draft.local_id
    );
    let (status, lease) = app
        .call(
            "POST",
            &format!("{path}/edit-session"),
            Some(json!({"take_over":false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let token = lease["token"].as_str().expect("editor lease");
    let layout = |[x, y, w, h]: [u32; 4]| json!({"mode":"fixed","x":x,"y":y,"w":w,"h":h});
    let host = |slot| json!({"role":"targets","selection":"slot","slot_id":slot});
    let result = app.editor_call(&path, token, json!({
        "expected_revision":draft.revision,"page":{
            "name":page,"catalogs":draft.catalog_versions,"roles":draft.bundle.project.roles,
            "widgets":[
                {"kind":"graph","widget_id":"graph","title":graph_name,"layout":layout(graph),"metrics":[
                    {"catalog_id":"metric-0","metric_id":"probe","hosts":host("slot-0")},
                    {"catalog_id":"metric-1","metric_id":"probe","hosts":host("slot-1")}
                ]},
                {"kind":"item_value","widget_id":"item","title":item_name,"layout":layout(item),"expansion":"single",
                    "metric":{"catalog_id":"metric-2","metric_id":"probe"},"hosts":host("slot-0")},
            ]
        }
    })).await;
    let _ = app
        .editor_call(&format!("{path}/edit-session/release"), token, json!({}))
        .await;
    result
}

fn assert_append_page_readback(
    before: &Value,
    after: &Value,
    index: usize,
    name: &str,
    widgets: &[Value],
) {
    let mut page_ids = BTreeSet::new();
    let mut widget_ids = BTreeSet::new();
    for page in after["pages"].as_array().expect("read-back pages") {
        let id = page["dashboard_pageid"].as_str().expect("page ID");
        assert!(is_zabbix_id(id) && !id.starts_with('0') && page_ids.insert(id));
        for widget in page["widgets"].as_array().expect("read-back widgets") {
            let id = widget["widgetid"].as_str().expect("widget ID");
            assert!(is_zabbix_id(id) && !id.starts_with('0') && widget_ids.insert(id));
        }
    }
    let mut remaining = after.clone();
    let mut added = remaining["pages"]
        .as_array_mut()
        .expect("pages")
        .remove(index);
    assert_eq!(&remaining, before);
    added
        .as_object_mut()
        .expect("new page")
        .remove("dashboard_pageid");
    let sort_fields = |page: &mut Value| {
        for widget in page["widgets"].as_array_mut().expect("widgets") {
            widget["fields"]
                .as_array_mut()
                .expect("fields")
                .sort_by_cached_key(Value::to_string);
        }
    };
    for widget in added["widgets"].as_array_mut().expect("widgets") {
        widget
            .as_object_mut()
            .expect("new widget")
            .remove("widgetid");
    }
    sort_fields(&mut added);
    let mut expected = json!({"name":name,"display_period":"0","widgets":widgets});
    sort_fields(&mut expected);
    assert_eq!(added, expected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact-version Zabbix 8.0.0, a dedicated owner and an outside match"]
async fn lab_p5_04_mixed_pattern_create_http() {
    let run = start_fixture().await;
    let title = format!(
        "ZDS mixed pattern {} {}",
        run.fixture.tag,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock")
            .as_millis()
    );
    let draft = mixed_pattern_draft(&run, &title).await;
    check_mixed_special_create(
        &run,
        &draft,
        &title,
        &[
            STALE_OUTSIDE_MATCH,
            INCOMPLETE_MATCH_INVENTORY,
            STALE_ITEM,
            ROLE_CHANGED,
            VERSION_CHANGED,
        ],
        mixed_pattern_widgets(&run),
    )
    .await;
}

async fn mixed_pattern_draft(run: &RunningFixture, title: &str) -> OfflineDashboard {
    let app = &run.app;
    let pattern = run
        .fixture
        .pattern
        .as_ref()
        .expect("dynamic pattern fixture");
    let [first, second] = &pattern.host_names;
    let selectors = [
        ("ds.0.hosts.0", first),
        ("ds.0.hosts.1", second),
        ("ds.0.items.0", &pattern.value),
    ];
    let mut fields = vec![json!({"name":"ds.0.dataset_type","field_type":0,
        "registry_state":"known","value":{"kind":"integer","value":1}})];
    fields.extend(selectors.iter().map(|(name, value)| {
        json!({"name":name,"field_type":1,"registry_state":"known",
            "value":{"kind":"dynamic_pattern","role":"targets","value":value}})
    }));
    fields.push(
        json!({"name":"ds.0.color","field_type":1,"registry_state":"known",
        "value":{"kind":"string","value":"3366AA"}}),
    );
    let source = mixed_draft(app, &run.proxy, false).await;
    let mut bundle = source.bundle;
    let ProjectRoot::Dashboard(dashboard) = &mut bundle.project.root else {
        panic!("dashboard fixture");
    };
    dashboard.name = title.to_owned();
    dashboard.pages[0].widgets[0] = serde_json::from_value(json!({
        "type":"zabbix","id":"graph","name":"Graph","widget_type":"svggraph",
        "registry_state":"known","layout":{"mode":"fixed","x":0,"y":0,"w":18,"h":4},"fields":fields,
    }))
    .expect("portable pattern widget");
    if pattern.reverse_widgets {
        dashboard.pages[0].widgets.reverse();
    }
    let draft = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .save_imported(bundle)
        .expect("save mixed pattern draft");
    confirm_mixed_pattern_choices(run, &draft, Some(title)).await;
    draft
}

async fn confirm_mixed_pattern_choices(
    run: &RunningFixture,
    draft: &OfflineDashboard,
    new_title: Option<&str>,
) {
    let app = &run.app;
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(&run.proxy.itemids)
            .await
            .expect("fixture items")
    };
    bind_sources_for(
        app,
        &draft.local_id,
        draft.revision,
        &run.proxy.itemids[2..],
        &items,
        None,
        (
            0,
            usize::from(
                !run.fixture
                    .pattern
                    .as_ref()
                    .expect("pattern")
                    .reverse_widgets,
            ),
        ),
    )
    .await;

    let root = format!("/api/drafts/{}", draft.local_id);
    if let Some(title) = new_title {
        let sends = run.proxy.writes();
        let (status, _) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
            "connection_id":run.connection,"revision":draft.revision,"name":title,"create_another":false,
        }))).await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(run.proxy.writes(), sends);
    }

    let pattern = run
        .fixture
        .pattern
        .as_ref()
        .expect("dynamic pattern fixture");
    confirm_mixed_pattern_reviews(run, draft, &pattern.outside_id).await;
}

async fn confirm_mixed_pattern_reviews(
    run: &RunningFixture,
    draft: &OfflineDashboard,
    outside_id: &str,
) {
    let app = &run.app;
    let pattern = run
        .fixture
        .pattern
        .as_ref()
        .expect("dynamic pattern fixture");
    let [first, second] = &pattern.host_names;
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(&run.proxy.itemids[..2])
            .await
            .expect("fixture hosts")
    };
    let root = format!("/api/drafts/{}", draft.local_id);
    let targets: Vec<_> = [first, second].into_iter().enumerate().map(|(index, name)| {
        let id = &run.proxy.itemids[index];
        let item = items.iter().find(|item| item.itemid == *id).expect("pattern item");
        json!({"slot_id":format!("slot-{index}"),"host":{"hostid":item.hostid,"host":name,"name":name}})
    }).collect();
    for field in 1..=3 {
        let review = json!({
            "revision":draft.revision,"page_index":0,"widget_index":usize::from(pattern.reverse_widgets),"field_index":field,"targets":targets,
        });
        let (status, preview) = app
            .call(
                "POST",
                &format!("{root}/portable-pattern-review"),
                Some(review.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{preview}");
        let acknowledge = async |acknowledged| {
            app.call("POST", &format!("{root}/portable-pattern-confirm"), Some(json!({
                "review":review,"fingerprint":preview["fingerprint"],"acknowledge_visible_outside":acknowledged,
            }))).await
        };
        if field == 3 {
            let matches = preview["visible_matches"]
                .as_array()
                .expect("complete item matches");
            assert!(matches.len() >= 3, "expected an outside match");
            assert_eq!(
                matches.iter().filter(|row| row["selected"] == true).count(),
                2
            );
            assert!(
                matches
                    .iter()
                    .any(|row| row["itemid"] == outside_id && row["selected"] == false)
            );
            let (status, rejected) = acknowledge(false).await;
            assert_ne!(status, StatusCode::OK, "{rejected}");
            assert_eq!(rejected["code"], "clone_pattern_decision_required");
        }
        let (status, confirmed) = acknowledge(field == 3).await;
        assert_eq!(status, StatusCode::OK, "{confirmed}");
    }
}

fn mixed_pattern_widgets(run: &RunningFixture) -> [Value; 2] {
    let pattern = run
        .fixture
        .pattern
        .as_ref()
        .expect("dynamic pattern fixture");
    let [first, second] = &pattern.host_names;
    let mut widgets = run.proxy.widget_rows(0);
    widgets[0]["fields"] = json!([
        {"name":"ds.0.dataset_type","type":"0","value":"1"},
        {"name":"ds.0.hosts.0","type":"1","value":first},
        {"name":"ds.0.hosts.1","type":"1","value":second},
        {"name":"ds.0.items.0","type":"1","value":pattern.value},
        {"name":"ds.0.color","type":"1","value":"3366AA"},
    ]);
    if pattern.reverse_widgets {
        widgets.reverse();
    }
    widgets
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact-version Zabbix 8.0.0 and a dedicated complete pattern inventory"]
async fn lab_p5_04_mixed_pattern_update_http() {
    verify_mixed_pattern_update(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact-version Zabbix 8.0.0 and independent old and new pattern inventory"]
async fn lab_p5_04_mixed_pattern_expression_http() {
    verify_mixed_pattern_update(true).await;
}

async fn verify_mixed_pattern_update(edit_expression: bool) {
    let run = start_fixture().await;
    if edit_expression {
        assert!(
            run.proxy.previous_selected_match.is_some(),
            "old selected item fixture"
        );
        assert!(
            run.proxy.outside_match.is_some(),
            "old outside item fixture"
        );
        assert!(
            run.proxy.revised_outside_match.is_some(),
            "new outside item fixture"
        );
        assert_ne!(
            run.proxy.outside_match, run.proxy.revised_outside_match,
            "old and new outside items must be distinct to prove both checks"
        );
    }
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = &run;
    let storage = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    for (index, lost) in [false, true].into_iter().enumerate() {
        let title = format!(
            "ZDS mixed pattern update {} {index} {}",
            fixture.tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_millis()
        );
        let mut draft = mixed_pattern_draft(&run, &title).await;
        let root = format!("/api/drafts/{}", draft.local_id);
        let links_path = format!("{root}/deployments");
        let (status, create) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
            "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
        }))).await;
        assert_eq!(status, StatusCode::OK, "{create}");
        proxy.expect_write("dashboard.create", json!({"name":title,"private":"1","display_period":"30",
            "auto_start":"1","pages":[{"name":"Metrics","display_period":"0","widgets":mixed_pattern_widgets(&run)}],
        }), false);
        let created = confirm_plan(app, &root, &create, Some(&title)).await;
        assert_eq!(created["state"], "verified", "{created}");
        let deployment = plan_id(&create);
        let (status, initial) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{initial}");
        let dashboardid = initial["deployments"][0]["dashboard"]["dashboardid"]
            .as_str()
            .expect("target ID");
        let links = &initial["deployments"][0]["dashboard"]["pages"];
        let before = read_dashboard(app, connection, dashboardid).await;
        assert_eq!(before["userid"], fixture.userid);
        assert_eq!(before["private"], "1");
        assert_eq!(before["users"], json!([]));
        assert_eq!(before["userGroups"], json!([]));

        let path = format!(
            "/api/library/offline-dashboards/{}/pages/page",
            draft.local_id
        );
        let (status, lease) = app
            .call(
                "POST",
                &format!("{path}/edit-session"),
                Some(json!({"take_over":false})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{lease}");
        let token = lease["token"].as_str().expect("edit lease");
        let pattern = fixture.pattern.as_ref().expect("pattern fixture");
        let graph_index = usize::from(pattern.reverse_widgets);
        let item_index = 1 - graph_index;
        let expression =
            edit_expression.then(|| pattern.new_value.as_deref().expect("new expression"));
        let revised_title = if edit_expression {
            "Item"
        } else {
            "Revised Item"
        };
        let mut graph_request = json!({"kind":"preserved","widget_id":"graph"});
        if let Some(expression) = expression {
            graph_request["patterns"] = json!({"ds.0.items.0":expression});
        }
        let item_request = json!({"kind":"item_value","widget_id":"item","title":revised_title,"expansion":"single",
                     "metric":{"catalog_id":"metric-2","metric_id":"probe"},
                     "hosts":{"role":"targets","selection":"slot","slot_id":"slot-0"}});
        let widgets = if pattern.reverse_widgets {
            vec![item_request, graph_request]
        } else {
            vec![graph_request, item_request]
        };
        let request = json!({
            "expected_revision":draft.revision,
            "page":{"name":"Metrics","catalogs":draft.catalog_versions,"roles":draft.bundle.project.roles,
                "widgets":widgets,
            },
        });
        if edit_expression && !lost {
            let (status, refusal) = app.call("POST", &path, Some(request.clone())).await;
            assert_eq!(status, StatusCode::CONFLICT, "{refusal}");
            assert_eq!(refusal["code"], "offline_page_edit_lost");
            let mut stale = request.clone();
            stale["expected_revision"] = json!(draft.revision + 1);
            let (status, refusal) = app.editor_call(&path, token, stale).await;
            assert_eq!(status, StatusCode::CONFLICT, "{refusal}");
            let mut invalid = request.clone();
            invalid["page"]["widgets"][graph_index]["patterns"] =
                json!({"ds.0.items.999":"invented*"});
            let (_, refusal) = app.editor_call(&path, token, invalid).await;
            assert_eq!(refusal["code"], "offline_page_invalid");
        }
        let (status, edited) = app.editor_call(&path, token, request).await;
        assert_eq!(status, StatusCode::OK, "{edited}");
        let _ = app
            .editor_call(&format!("{path}/edit-session/release"), token, json!({}))
            .await;
        let old_draft = draft;
        draft = storage
            .get(&old_draft.local_id)
            .expect("stored draft")
            .expect("edited draft");
        if let Some(expression) = expression {
            let mut expected_project =
                serde_json::to_value(old_draft.bundle.project).expect("old bundle");
            expected_project["root"]["pages"][0]["widgets"][graph_index]["fields"][3]["value"]["value"] =
                json!(expression);
            assert_eq!(
                serde_json::to_value(&draft.bundle.project).expect("saved bundle"),
                expected_project
            );
        }
        let prepare = async || {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({
                    "connection_id":connection,"revision":draft.revision,
                    "intent":{"kind":"update_created","deployment_id":deployment},
                })),
            )
            .await
        };
        if edit_expression {
            let sends = proxy.writes();
            assert_eq!(prepare().await.0, StatusCode::CONFLICT);
            assert_eq!(proxy.writes(), sends);
            confirm_mixed_pattern_reviews(
                &run,
                &draft,
                pattern
                    .new_outside_id
                    .as_deref()
                    .expect("new outside match"),
            )
            .await;
        }
        if !lost {
            check_update_faults(
                app,
                proxy,
                &root,
                prepare,
                &[
                    STALE_DASHBOARD,
                    SHARED_TARGET,
                    STALE_ITEM,
                    EDIT_DENIED,
                    ROLE_CHANGED,
                    VERSION_CHANGED,
                ],
            )
            .await;
            let mut faults = vec![STALE_OUTSIDE_MATCH, INCOMPLETE_MATCH_INVENTORY];
            if edit_expression {
                faults.extend([STALE_PREVIOUS_PATTERN_ITEM, STALE_REVISED_OUTSIDE_MATCH]);
            }
            for fault in faults {
                let (status, plan) = prepare().await;
                assert_eq!(status, StatusCode::OK, "{plan}");
                proxy.fault.store(fault, Ordering::SeqCst);
                let (status, refusal) = app
                    .call(
                        "POST",
                        &format!("{root}/publication/confirm"),
                        Some(json!({
                            "handle":plan["handle"],"plan_id":plan_id(&plan),"confirmed":true,
                        })),
                    )
                    .await;
                proxy.fault.store(CLEAN, Ordering::SeqCst);
                if status == StatusCode::OK {
                    assert_eq!(refusal["state"], "failed_before_send", "{refusal}");
                    check_journal(app, plan_id(&plan), "failed_before_send", 0);
                } else {
                    assert!(
                        matches!(status, StatusCode::CONFLICT | StatusCode::BAD_GATEWAY),
                        "{status}: {refusal}"
                    );
                    assert!(
                        matches!(
                            refusal["code"].as_str(),
                            Some(
                                "portable_pattern_review_changed"
                                    | "clone_pattern_preview_read_failed"
                                    | "clone_pattern_preview_truncated"
                            )
                        ),
                        "{refusal}"
                    );
                    assert!(
                        PublishJournal::new(app.storage.path().to_path_buf())
                            .entry(plan_id(&plan))
                            .is_err()
                    );
                }
                assert_eq!(proxy.writes(), 1);
            }
        }
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let difference = match expression {
            Some(expression) => json!({
                "kind":"field","page":"Metrics","widget":"Graph","name":"ds.0.items.0",
                "before":pattern.value,"after":expression
            }),
            None => json!({"kind":"name","object":"widget","before":"Item","after":revised_title}),
        };
        assert_eq!(plan["plan"]["changes"], json!([difference]));
        let mut expected = before.clone();
        if let Some(expression) = expression {
            let fields = expected["pages"][0]["widgets"][graph_index]["fields"]
                .as_array_mut()
                .expect("Graph fields");
            let mask = fields
                .iter_mut()
                .find(|field| field["name"] == "ds.0.items.0")
                .expect("old mask");
            assert_eq!(mask["value"], pattern.value);
            mask["value"] = json!(expression);
        } else {
            expected["pages"][0]["widgets"][item_index]["name"] = json!(revised_title);
        }
        let page = &expected["pages"][0];
        let mut patches = json!([
            {"widgetid":page["widgets"][0]["widgetid"]},
            {"widgetid":page["widgets"][1]["widgetid"]},
        ]);
        if edit_expression {
            patches[graph_index]["fields"] = page["widgets"][graph_index]["fields"].clone();
        } else {
            patches[item_index]["name"] = json!(revised_title);
        }
        proxy.expect_write(
            "dashboard.update",
            json!({"dashboardid":dashboardid,"pages":[
                {"dashboard_pageid":page["dashboard_pageid"],"widgets":patches}
            ]}),
            lost,
        );
        let result = confirm_plan(app, &root, &plan, None).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(result["state"], state, "{result}");
        check_journal(app, plan_id(&plan), state, 1);
        let sends = 2 * (index + 1);
        if lost {
            assert_eq!(prepare().await.0, StatusCode::CONFLICT);
            let (status, pending) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK, "{pending}");
            assert_eq!(pending["deployments"][0]["last_operation_id"], deployment);
            reconcile(app, proxy, plan_id(&plan), sends).await;
            check_journal(app, plan_id(&plan), "reconciled_verified", 1);
        }
        let mut observed = read_dashboard(app, connection, dashboardid).await;
        if edit_expression {
            sort_dashboard_fields(&mut observed);
            sort_dashboard_fields(&mut expected);
        }
        assert_eq!(observed, expected);
        let (status, published) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{published}");
        assert_eq!(published["deployments"][0]["deployment_id"], deployment);
        assert_eq!(
            published["deployments"][0]["last_operation_id"],
            plan_id(&plan)
        );
        assert_eq!(
            published["deployments"][0]["source_revision"],
            draft.revision
        );
        assert_eq!(&published["deployments"][0]["dashboard"]["pages"], links);
        assert_eq!(proxy.writes(), sends);
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!("Masked Graph: full match revalidation, verified and reconciled without retry");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact-version Zabbix 8.0.0 and a dedicated inherited LLD prototype"]
async fn lab_p5_04_mixed_lld_create_http() {
    let run = start_fixture().await;
    let lld = run.fixture.lld.as_ref().expect("LLD fixture");
    let title = format!("ZDS mixed lld {}", run.fixture.tag);
    let (draft, _) = mixed_lld_draft(&run, &title, &lld.chosen_id).await;
    let mut widgets = run.proxy.widget_rows(0);
    widgets[1]["fields"][0]["value"] = json!(lld.chosen_id);
    check_mixed_special_create(
        &run,
        &draft,
        &title,
        &[
            STALE_LLD_INSTANCE,
            MISSING_LLD_PARENT,
            STALE_GRAPH,
            ROLE_CHANGED,
            VERSION_CHANGED,
        ],
        widgets,
    )
    .await;
}

async fn mixed_lld_draft(
    run: &RunningFixture,
    title: &str,
    initial_id: &str,
) -> (OfflineDashboard, String) {
    let app = &run.app;
    let lld = run.fixture.lld.as_ref().expect("LLD fixture");
    let initial_writes = run.proxy.writes();
    let source = mixed_draft(app, &run.proxy, false).await;
    let (items, chosen, source_key, template_uuid, prototype_uuid) = {
        let service = app.connections.service().expect("connections");
        let guard = service.lock().await;
        let reader = guard.reader().expect("reader");
        let items = reader
            .items_by_ids(&run.proxy.itemids[..2])
            .await
            .expect("Graph sources");
        let discovered = reader
            .items_by_ids(&lld.candidates)
            .await
            .expect("discovered candidates");
        let chosen = discovered
            .iter()
            .find(|item| item.itemid == initial_id)
            .expect("chosen instance")
            .clone();
        let source = discovered
            .iter()
            .find(|item| item.itemid != initial_id)
            .expect("original instance");
        let discovery = chosen.discovery.as_ref().expect("live discovery");
        assert_eq!(discovery.parent_itemid, lld.parent_id);
        let (template_uuid, prototype_uuid) = reader
            .portable_prototype_identity(&discovery.parent_itemid)
            .await
            .expect("prototype identity read")
            .expect("prototype lineage");
        (
            items,
            chosen,
            source.key.clone(),
            template_uuid,
            prototype_uuid,
        )
    };
    let mut bundle = source.bundle;
    bundle.catalogs.insert("metric-2".to_owned(), serde_json::from_value(json!({
        "format":"zdashstitch.metrics/v1","catalog_id":"metric-2",
        "export_profile":"portable_with_public_keys","source":{"kind":"manual","template_uuid":template_uuid},
        "diagnostics":[],"metrics":[{
            "id":"probe","name":"LLD probe","selector":{"kind":"key","value":chosen.discovery.as_ref().expect("discovery").prototype_key},
            "value_type":"numeric_unsigned","origin":"lld_prototype","units":chosen.units,"uuid":prototype_uuid,
        }],
    })).expect("portable prototype catalog"));
    let ProjectRoot::Dashboard(dashboard) = &mut bundle.project.root else {
        panic!("dashboard fixture");
    };
    dashboard.name = title.to_owned();
    dashboard.pages[0].widgets[1] = serde_json::from_value(json!({
        "type":"zabbix","id":"item","name":"Item","widget_type":"item","registry_state":"known",
        "layout":{"mode":"fixed","x":18,"y":0,"w":12,"h":4},
        "fields":[{
            "name":"itemid.0","field_type":4,"registry_state":"known",
            "value":{"kind":"lld_instance","catalog":"metric-2","metric":"probe","source_key":source_key,
                "hosts":{"role":"targets","selection":"slot","slot_id":"slot-0"}},
        }],
    })).expect("portable discovered Item");
    let package = build_typed_package_bytes(&bundle).expect("portable ZIP");
    let draft = OfflineDashboardStore::new(app.storage.path().to_path_buf())
        .save_imported(read_typed_package_bytes(&package).expect("reopen portable ZIP"))
        .expect("save discovered draft");
    bind_sources_for(
        app,
        &draft.local_id,
        draft.revision,
        &run.proxy.itemids[..2],
        &items,
        None,
        (0, 0),
    )
    .await;
    let root = format!("/api/drafts/{}", draft.local_id);
    let (status, _) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":run.connection,"revision":draft.revision,"name":title,"create_another":false,
    }))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(run.proxy.writes(), initial_writes);
    assert_ne!(chosen.key, source_key);
    confirm_mixed_lld_choice(run, &draft, &chosen.hostid, initial_id).await;
    (draft, chosen.hostid)
}

async fn confirm_mixed_lld_choice(
    run: &RunningFixture,
    draft: &OfflineDashboard,
    hostid: &str,
    selected_id: &str,
) {
    let app = &run.app;
    let lld = run.fixture.lld.as_ref().expect("LLD fixture");
    let root = format!("/api/drafts/{}", draft.local_id);
    let review = json!({"revision":draft.revision,"page_index":0,"widget_index":1,
        "field_index":0,"hostid":hostid});
    let (status, preview) = app
        .call(
            "POST",
            &format!("{root}/portable-lld-review"),
            Some(review.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    let candidates = preview["candidates"].as_array().expect("two alternatives");
    let offered: BTreeSet<_> = candidates
        .iter()
        .map(|row| row["itemid"].as_str().expect("candidate ID"))
        .collect();
    assert_eq!(offered, lld.candidates.iter().map(String::as_str).collect());
    let (status, invalid) = app
        .call(
            "POST",
            &format!("{root}/portable-lld-confirm"),
            Some(json!({
                "review":review,"itemid":run.proxy.itemids[2],"fingerprint":preview["fingerprint"],
            })),
        )
        .await;
    assert_ne!(status, StatusCode::OK, "{invalid}");
    let (status, confirmed) = app
        .call(
            "POST",
            &format!("{root}/portable-lld-confirm"),
            Some(json!({
                "review":review,"itemid":selected_id,"fingerprint":preview["fingerprint"],
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{confirmed}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires exact-version Zabbix 8.0.0 and two current instances of a dedicated LLD prototype"]
async fn lab_p5_04_mixed_lld_update_http() {
    let run = start_fixture().await;
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = &run;
    let lld = fixture.lld.as_ref().expect("LLD fixture");
    let alternate = proxy
        .alternate_lld
        .as_deref()
        .expect("other current instance");
    for (index, (old, next)) in [
        (lld.chosen_id.as_str(), alternate),
        (alternate, &lld.chosen_id),
    ]
    .into_iter()
    .enumerate()
    {
        let lost = index == 1;
        let title = format!(
            "ZDS mixed lld update {} {index} {}",
            fixture.tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_millis()
        );
        let (draft, hostid) = mixed_lld_draft(&run, &title, old).await;
        let root = format!("/api/drafts/{}", draft.local_id);
        let links_path = format!("{root}/deployments");
        let (status, creation) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
            "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
        }))).await;
        assert_eq!(status, StatusCode::OK, "{creation}");
        let mut widgets = proxy.widget_rows(0);
        widgets[1]["fields"][0]["value"] = json!(old);
        proxy.expect_write("dashboard.create", json!({"name":title,"private":"1","display_period":"30",
            "auto_start":"1","pages":[{"name":"Metrics","display_period":"0","widgets":widgets}],
        }), false);
        let created = confirm_plan(app, &root, &creation, Some(&title)).await;
        assert_eq!(created["state"], "verified", "{created}");
        let deployment = plan_id(&creation);
        let (status, linked) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{linked}");
        let dashboardid = linked["deployments"][0]["dashboard"]["dashboardid"]
            .as_str()
            .expect("target ID");
        let links = &linked["deployments"][0]["dashboard"]["pages"];
        let before = read_dashboard(app, connection, dashboardid).await;
        assert_eq!(before["userid"], fixture.userid);
        assert_eq!(before["private"], "1");
        assert_eq!(before["users"], json!([]));
        assert_eq!(before["userGroups"], json!([]));
        let prepare = async || {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({
                    "connection_id":connection,"revision":draft.revision,
                    "intent":{"kind":"update_created","deployment_id":deployment},
                })),
            )
            .await
        };
        assert_eq!(prepare().await.0, StatusCode::CONFLICT);
        confirm_mixed_lld_choice(&run, &draft, &hostid, next).await;
        if !lost {
            check_update_faults(
                app,
                proxy,
                &root,
                prepare,
                &[
                    STALE_DASHBOARD,
                    SHARED_TARGET,
                    STALE_GRAPH,
                    STALE_OLD_LLD_ITEM,
                    STALE_NEW_LLD_ITEM,
                    EDIT_DENIED,
                    ROLE_CHANGED,
                    VERSION_CHANGED,
                ],
            )
            .await;
            let (status, proof) = prepare().await;
            assert_eq!(status, StatusCode::OK, "{proof}");
            proxy.fault.store(MISSING_LLD_PARENT, Ordering::SeqCst);
            let (status, refused) = app
                .call(
                    "POST",
                    &format!("{root}/publication/confirm"),
                    Some(json!({
                        "handle":proof["handle"],"plan_id":plan_id(&proof),"confirmed":true,
                    })),
                )
                .await;
            proxy.fault.store(CLEAN, Ordering::SeqCst);
            if status == StatusCode::OK {
                assert_eq!(refused["state"], "failed_before_send", "{refused}");
                check_journal(app, plan_id(&proof), "failed_before_send", 0);
            } else {
                assert_eq!(status, StatusCode::CONFLICT, "{refused}");
                assert!(
                    matches!(
                        refused["code"].as_str(),
                        Some("portable_lld_review_changed" | "portable_lld_identity_unavailable")
                    ),
                    "{refused}"
                );
            }
            assert_eq!(proxy.writes(), 1);
        }
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let changes = plan["plan"]["changes"]
            .as_array()
            .expect("direct Item change");
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0]["name"], "itemid.0");
        let mut expected = before.clone();
        expected["pages"][0]["widgets"][1]["fields"][0]["value"] = json!(next);
        let page = &expected["pages"][0];
        proxy.expect_write("dashboard.update", json!({"dashboardid":dashboardid,"pages":[
            {"dashboard_pageid":page["dashboard_pageid"],"widgets":[
                {"widgetid":page["widgets"][0]["widgetid"]},
                {"widgetid":page["widgets"][1]["widgetid"],"fields":page["widgets"][1]["fields"]},
            ]}
        ]}), lost);
        let outcome = confirm_plan(app, &root, &plan, None).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(outcome["state"], state, "{outcome}");
        check_journal(app, plan_id(&plan), state, 1);
        let sends = 2 * (index + 1);
        if lost {
            assert_eq!(prepare().await.0, StatusCode::CONFLICT);
            let (status, pending) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK, "{pending}");
            assert_eq!(pending["deployments"][0]["last_operation_id"], deployment);
            reconcile(app, proxy, plan_id(&plan), sends).await;
            check_journal(app, plan_id(&plan), "reconciled_verified", 1);
        }
        assert_eq!(read_dashboard(app, connection, dashboardid).await, expected);
        let (status, linked) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{linked}");
        assert_eq!(linked["deployments"][0]["deployment_id"], deployment);
        assert_eq!(
            linked["deployments"][0]["last_operation_id"],
            plan_id(&plan)
        );
        assert_eq!(&linked["deployments"][0]["dashboard"]["pages"], links);
        assert_eq!(proxy.writes(), sends);
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!(
        "Direct LLD Item: explicitly reselected both directions, verified and reconciled, unchanged Graph and ACL"
    );
}

async fn check_mixed_special_create(
    run: &RunningFixture,
    draft: &OfflineDashboard,
    title: &str,
    faults: &[u8],
    widgets: [Value; 2],
) {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = run;
    let root = format!("/api/drafts/{}", draft.local_id);
    let links_path = format!("{root}/deployments");
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let prepare = async |name: &str, another: bool, access: Option<Value>| {
        let mut request = json!({"connection_id":connection,"revision":draft.revision,
            "name":name,"create_another":another});
        if let Some(access) = access {
            request["access"] = access;
        }
        app.call(
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(request),
        )
        .await
    };
    let first_name = format!("{title} {stamp} clean");
    let public = prepare(&first_name, false, Some(json!({"private":false}))).await;
    assert_eq!(public.0, StatusCode::CONFLICT, "{}", public.1);
    for &fault in faults {
        let (status, plan) = prepare(&first_name, false, None).await;
        assert_eq!(status, StatusCode::OK, "fault {fault}, {plan}");
        proxy.fault.store(fault, Ordering::SeqCst);
        let (status, report) = app.call("POST", &format!("{root}/publication/confirm"), Some(json!({
            "handle":plan["handle"],"plan_id":plan_id(&plan),"confirmed":true,"name":first_name,
        }))).await;
        proxy.fault.store(CLEAN, Ordering::SeqCst);
        if fault == VERSION_CHANGED && status == StatusCode::CONFLICT {
            assert!(
                PublishJournal::new(app.storage.path().to_path_buf())
                    .entry(plan_id(&plan))
                    .is_err()
            );
        } else {
            assert_eq!(status, StatusCode::OK, "fault {fault}, {report}");
            assert_eq!(
                report["state"], "failed_before_send",
                "fault {fault}, {report}"
            );
            check_journal(app, plan_id(&plan), "failed_before_send", 0);
        }
        assert_eq!(proxy.writes(), 0);
    }

    let mut published_ids = [BTreeSet::new(), BTreeSet::new(), BTreeSet::new()];
    for (index, (name, lost)) in [(first_name, false), (format!("{title} {stamp} lost"), true)]
        .into_iter()
        .enumerate()
    {
        let (status, plan) = prepare(&name, lost, None).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let request = json!({"name":name,"private":"1","display_period":"30","auto_start":"1",
            "pages":[{"name":"Metrics","display_period":"0","widgets":widgets}]});
        proxy.expect_write("dashboard.create", request.clone(), lost);
        let report = confirm_plan(app, &root, &plan, Some(&name)).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(report["state"], state, "{report}");
        check_journal(app, plan_id(&plan), state, 1);
        let sends = index + 1;
        if lost {
            let (status, links) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK, "{links}");
            assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
            assert_eq!(links["recovery"].as_array().map(Vec::len), Some(1));
            reconcile(app, proxy, plan_id(&plan), sends).await;
            check_journal(app, plan_id(&plan), "reconciled_verified", 1);
        }
        let (status, links) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        assert_eq!(links["deployments"].as_array().map(Vec::len), Some(sends));
        assert_eq!(links["recovery"].as_array().map(Vec::len), Some(0));
        let link = links["deployments"]
            .as_array()
            .expect("deployments")
            .iter()
            .find(|link| link["deployment_id"] == plan_id(&plan))
            .expect("new deployment");
        assert_eq!(link["source_revision"], draft.revision);
        assert_eq!(link["last_operation_id"], plan_id(&plan));
        let observed_id = |ids: &mut BTreeSet<String>, id: &Value| {
            let id = id.as_str().expect("assigned ID");
            assert!(is_zabbix_id(id) && !id.starts_with('0') && ids.insert(id.to_owned()));
            id.to_owned()
        };
        let dashboardid = observed_id(&mut published_ids[0], &link["dashboard"]["dashboardid"]);
        let raw = read_dashboard(app, connection, &dashboardid).await;
        assert_eq!(raw["dashboardid"], dashboardid);
        assert_eq!(raw["userid"], fixture.userid);
        assert_eq!(raw["users"], json!([]));
        assert_eq!(raw["userGroups"], json!([]));
        let [page] = link["dashboard"]["pages"]
            .as_array()
            .expect("deployed pages")
            .as_slice()
        else {
            panic!("one deployed page");
        };
        assert_eq!(page["logical_id"], "page");
        assert_eq!(
            observed_id(&mut published_ids[1], &page["dashboard_pageid"]),
            raw["pages"][0]["dashboard_pageid"]
        );
        let used_widgets = page["widgets"].as_array().expect("deployed widget IDs");
        assert_eq!(used_widgets.len(), 2);
        for (index, (logical_id, widget)) in
            ["graph", "item"].into_iter().zip(used_widgets).enumerate()
        {
            assert_eq!(widget["logical_id"], logical_id);
            assert_eq!(
                observed_id(&mut published_ids[2], &widget["widgetid"]),
                raw["pages"][0]["widgets"][index]["widgetid"]
            );
        }
        assert_composition_content(raw, request);
        for intent in [
            json!({"kind":"update_created","deployment_id":plan_id(&plan)}),
            json!({"kind":"change_access","deployment_id":plan_id(&plan),"access":{"private":false}}),
        ] {
            let (status, blocked) = app
                .call(
                    "POST",
                    &format!("{root}/portable-publication/update-plan"),
                    Some(json!({
                        "connection_id":connection,"revision":draft.revision,"intent":intent,
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::CONFLICT, "{blocked}");
        }
        assert_eq!(proxy.writes(), sends);
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!("Mixed special Create: verified and read-only recovery after a lost reply");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and isolated mixed composition sources"]
async fn lab_p5_04_mixed_composition_create_http() {
    verify_composition_create(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 and a distinct detail Item source"]
async fn lab_p5_04_mixed_composition_detail_http() {
    verify_composition_create(true).await;
}

async fn verify_composition_create(detail_item: bool) {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let detail_source = detail_item.then_some(7);
    let draft = mixed_draft_with_detail(&app, &proxy, true, detail_source, COMPOSITION_SLOTS).await;
    let storage = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let root = format!("/api/drafts/{}", draft.local_id);
    let links_path = format!("{root}/deployments");
    let variant = if detail_item { "detail" } else { "base" };
    let title = format!("ZDS mixed composition {} {variant}", fixture.tag);
    let prepare = async |name: &str, another: bool, access: Option<Value>| {
        let mut body = json!({
            "connection_id":connection,"revision":draft.revision,"name":name,"create_another":another,
        });
        if let Some(access) = access {
            body["access"] = access;
        }
        app.call(
            "POST",
            &format!("{root}/portable-publication/plan"),
            Some(body),
        )
        .await
    };
    let public = prepare(&title, false, Some(json!({"private":false}))).await;
    assert_eq!(public.0, StatusCode::CONFLICT, "{}", public.1);
    proxy.fault.store(WRONG_ITEM_HOST, Ordering::SeqCst);
    let same_host = prepare(&title, false, None).await;
    proxy.fault.store(CLEAN, Ordering::SeqCst);
    assert_eq!(same_host.0, StatusCode::CONFLICT, "{}", same_host.1);

    let mut unsupported = draft.bundle.clone();
    let ProjectRoot::Dashboard(panel) = &mut unsupported.project.root else {
        panic!("dashboard fixture");
    };
    panel.pages.truncate(1);
    let unsupported = storage
        .save_imported(unsupported)
        .expect("valid one-page draft");
    let (status, report) = app.call(
        "POST", &format!("/api/drafts/{}/portable-publication/plan", unsupported.local_id),
        Some(json!({
            "connection_id":connection,"revision":unsupported.revision,"name":title,"create_another":false,
        })),
    ).await;
    assert_eq!(status, StatusCode::CONFLICT, "{report}");
    assert_eq!(report["code"], "portable_create_item_unverified");

    let faults = [
        STALE_GRAPH,
        STALE_ITEM,
        STALE_OTHER_ITEM,
        STALE_DETAILS_GRAPH,
        ROLE_CHANGED,
        VERSION_CHANGED,
    ];
    for fault in faults
        .into_iter()
        .chain(detail_item.then_some(STALE_REPLACEMENT_ITEM))
    {
        let (status, plan) = prepare(&title, false, None).await;
        assert_eq!(status, StatusCode::OK, "fault {fault}, {plan}");
        proxy.fault.store(fault, Ordering::SeqCst);
        let (status, report) = app.call(
            "POST", &format!("{root}/publication/confirm"),
            Some(json!({"handle":plan["handle"],"plan_id":plan_id(&plan),"confirmed":true,"name":title})),
        ).await;
        proxy.fault.store(CLEAN, Ordering::SeqCst);
        if fault == VERSION_CHANGED && status == StatusCode::CONFLICT {
            assert!(
                PublishJournal::new(app.storage.path().to_path_buf())
                    .entry(plan_id(&plan))
                    .is_err()
            );
        } else {
            assert_eq!(status, StatusCode::OK, "fault {fault}, {report}");
            assert_eq!(
                report["state"], "failed_before_send",
                "fault {fault}, {report}"
            );
            check_journal(&app, plan_id(&plan), "failed_before_send", 0);
        }
        assert_eq!(proxy.writes(), 0);
    }

    let mut dashboard_ids = BTreeSet::new();
    let mut page_ids = BTreeSet::new();
    let mut widget_ids = BTreeSet::new();
    for (index, suffix) in ["verified", "lost"].into_iter().enumerate() {
        let name = format!("{title} {suffix}");
        let lost = index == 1;
        let (status, plan) = prepare(&name, lost, None).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let request = json!({
            "name":name,"private":"1","display_period":"30","auto_start":"1",
            "pages":proxy.composition_pages_with_detail(detail_source),
        });
        proxy.expect_write("dashboard.create", request.clone(), lost);
        let report = confirm_plan(&app, &root, &plan, Some(&name)).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(report["state"], state, "{report}");
        check_journal(&app, plan_id(&plan), state, 1);
        if lost {
            let (status, links) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK, "{links}");
            assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
            assert_eq!(links["recovery"].as_array().map(Vec::len), Some(1));
            reconcile(&app, &proxy, plan_id(&plan), 2).await;
            check_journal(&app, plan_id(&plan), "reconciled_verified", 1);
        }
        let (status, links) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        assert_eq!(
            links["deployments"].as_array().map(Vec::len),
            Some(index + 1)
        );
        assert_eq!(links["recovery"].as_array().map(Vec::len), Some(0));
        let link = links["deployments"]
            .as_array()
            .expect("verified deployments")
            .iter()
            .find(|row| row["deployment_id"] == plan_id(&plan))
            .expect("operation link");
        assert_eq!(link["project_id"], draft.local_id);
        assert_eq!(link["root_id"], draft.local_id);
        assert_eq!(link["source_revision"], draft.revision);
        assert_eq!(link["target_server_version"], "8.0.0");
        assert_eq!(link["last_operation_id"], plan_id(&plan));
        let dashboardid = link["dashboard"]["dashboardid"]
            .as_str()
            .expect("created ID");
        assert!(
            is_zabbix_id(dashboardid)
                && !dashboardid.starts_with('0')
                && dashboard_ids.insert(dashboardid.to_owned())
        );
        let raw = read_dashboard(&app, &connection, dashboardid).await;
        assert_eq!(raw["userid"], fixture.userid);
        assert_eq!(raw["dashboardid"], dashboardid);
        assert_eq!(raw["users"], json!([]));
        assert_eq!(raw["userGroups"], json!([]));
        let mapped = &link["dashboard"]["pages"];
        assert!(matches!(mapped.as_array().map(Vec::len), Some(2)));
        let details_ids = if detail_item {
            &["details-graph", "details-item"][..]
        } else {
            &["details-graph"][..]
        };
        for (index, (page, ids)) in [
            ("page", &["graph", "item", "other-item"][..]),
            ("details", details_ids),
        ]
        .into_iter()
        .enumerate()
        {
            let source = &raw["pages"][index];
            let map = &mapped[index];
            let id = source["dashboard_pageid"].as_str().expect("page ID");
            assert!(is_zabbix_id(id) && !id.starts_with('0') && page_ids.insert(id.to_owned()));
            assert_eq!(map["dashboard_pageid"], id);
            assert_eq!(map["logical_id"], page);
            let widgets = map["widgets"].as_array().expect("mapped widgets");
            assert_eq!(widgets.len(), ids.len());
            for (position, (widget, logical)) in widgets.iter().zip(ids).enumerate() {
                let id = source["widgets"][position]["widgetid"]
                    .as_str()
                    .expect("widget ID");
                assert!(
                    is_zabbix_id(id) && !id.starts_with('0') && widget_ids.insert(id.to_owned())
                );
                assert_eq!(widget["logical_id"], *logical);
                assert_eq!(widget["widgetid"], id);
            }
        }
        assert_composition_content(raw, request);
        let update = async |intent| {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({
                    "connection_id":connection,"revision":draft.revision,"intent":intent,
                })),
            )
            .await
        };
        let (status, report) = update(
            json!({"kind":"change_access","deployment_id":plan_id(&plan),"access":{"private":false}})
        ).await;
        assert_eq!(status, StatusCode::CONFLICT, "{report}");
        assert_eq!(proxy.writes(), index + 1);
    }
    assert_eq!(
        storage.get(&draft.local_id).expect("stored draft"),
        Some(draft)
    );
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!(
        "Mixed composition Create {variant}: two verified deployments, one recovered without retry"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires an authorized Zabbix 8.0.0 laboratory and isolated mixed composition sources"]
async fn lab_p5_04_mixed_composition_labels_http() {
    verify_composition_labels(false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and an isolated mixed composition with a detail Item"]
async fn lab_p5_04_mixed_detail_labels_http() {
    verify_composition_labels(true).await;
}

async fn verify_composition_labels(detail_item: bool) {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let detail_source = detail_item.then_some(8);
    let mut draft =
        mixed_draft_with_detail(&app, &proxy, true, detail_source, COMPOSITION_SLOTS).await;
    let storage = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let root = format!("/api/drafts/{}", draft.local_id);
    let links_path = format!("{root}/deployments");
    let run_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let title = format!("ZDS mixed labels {} {run_id}", fixture.tag);
    let (status, plan) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
    }))).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    proxy.expect_write("dashboard.create", json!({
        "name":title,"private":"1","display_period":"30","auto_start":"1","pages":proxy.composition_pages_with_detail(detail_source),
    }), false);
    let result = confirm_plan(&app, &root, &plan, Some(&title)).await;
    assert_eq!(result["state"], "verified", "{result}");
    check_journal(&app, plan_id(&plan), "verified", 1);

    let deployment_id = plan_id(&plan);
    let (status, links) = app.call("GET", &links_path, None).await;
    assert_eq!(status, StatusCode::OK, "{links}");
    let initial = &links["deployments"][0];
    assert_eq!(initial["deployment_id"], deployment_id);
    let dashboardid = initial["dashboard"]["dashboardid"]
        .as_str()
        .expect("dashboard ID");
    let mapping = &initial["dashboard"]["pages"];
    let mut before = read_dashboard(&app, &connection, dashboardid).await;
    assert_eq!(before["userid"], fixture.userid);
    assert_eq!(before["private"], "1");
    assert_eq!(before["users"], json!([]));
    assert_eq!(before["userGroups"], json!([]));
    let update = async |revision, intent| {
        app.call(
            "POST",
            &format!("{root}/portable-publication/update-plan"),
            Some(json!({
                "connection_id":connection,"revision":revision,"intent":intent,
            })),
        )
        .await
    };
    let intent = json!({"kind":"update_created","deployment_id":deployment_id});
    assert_eq!(
        update(
            draft.revision,
            json!({
                "kind":"change_access","deployment_id":deployment_id,"access":{"private":false},
            })
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    for index in 0..2 {
        let mut expected = before.clone();
        let mut payload = json!({"dashboardid":dashboardid,"name":before["name"],"pages":[]});
        if index == 0 {
            expected["name"] = json!(format!("{title} renamed"));
            payload["name"] = expected["name"].clone();
        }
        for (page_index, page) in expected["pages"]
            .as_array_mut()
            .expect("pages")
            .iter_mut()
            .enumerate()
        {
            let mut patch = json!({"dashboard_pageid":page["dashboard_pageid"],"widgets":[]});
            if index == 0 || page_index == 1 {
                page["name"] = json!(format!(
                    "{} renamed",
                    page["name"].as_str().expect("page name")
                ));
                patch["name"] = page["name"].clone();
            }
            for (widget_index, widget) in page["widgets"]
                .as_array_mut()
                .expect("widgets")
                .iter_mut()
                .enumerate()
            {
                let mut widget_patch = json!({"widgetid":widget["widgetid"]});
                if index == 0 || (page_index == 0 && widget_index == 2) {
                    widget["name"] = json!(format!(
                        "{} renamed",
                        widget["name"].as_str().expect("widget title")
                    ));
                    widget_patch["name"] = widget["name"].clone();
                }
                patch["widgets"]
                    .as_array_mut()
                    .expect("widget patch list")
                    .push(widget_patch);
            }
            payload["pages"]
                .as_array_mut()
                .expect("page patch list")
                .push(patch);
        }
        if index == 0 {
            draft = edit_composition_draft(
                &storage,
                &draft,
                &expected,
                SWAPPED_COMPOSITION_SOURCES,
                detail_source,
            );
            bind_edited_composition(
                &app,
                &proxy,
                &draft,
                SWAPPED_COMPOSITION_SOURCES,
                detail_source,
            )
            .await;
            let (status, report) = update(draft.revision, intent.clone()).await;
            assert_eq!(status, StatusCode::CONFLICT, "{report}");
            assert_eq!(proxy.writes(), 1);
        }
        draft = edit_composition_draft(
            &storage,
            &draft,
            &expected,
            COMPOSITION_SOURCES,
            detail_source,
        );
        bind_edited_composition(&app, &proxy, &draft, COMPOSITION_SOURCES, detail_source).await;
        let prepare = || update(draft.revision, intent.clone());
        if index == 0 {
            let mut faults = vec![
                STALE_DASHBOARD,
                SHARED_TARGET,
                STALE_GRAPH,
                STALE_ITEM,
                STALE_OTHER_ITEM,
                STALE_DETAILS_GRAPH,
                EDIT_DENIED,
                ROLE_CHANGED,
                VERSION_CHANGED,
            ];
            faults.extend(detail_item.then_some(STALE_DETAIL_ITEM));
            check_update_faults(&app, &proxy, &root, prepare, &faults).await;
        }
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let changes = plan["plan"]["changes"].as_array().expect("name changes");
        assert_eq!(
            changes.len(),
            if index == 0 {
                7 + usize::from(detail_item)
            } else {
                2
            }
        );
        assert!(changes.iter().all(|change| change["kind"] == "name"));
        assert_eq!(plan["plan"]["removes_content"], false);
        let lost = index == 1;
        proxy.expect_write("dashboard.update", payload, lost);
        let result = confirm_plan(&app, &root, &plan, None).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(result["state"], state, "{result}");
        check_journal(&app, plan_id(&plan), state, 1);
        if lost {
            let (status, links) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK);
            assert_ne!(links["deployments"][0]["source_revision"], draft.revision);
            assert_eq!(prepare().await.0, StatusCode::CONFLICT);
            reconcile(&app, &proxy, plan_id(&plan), index + 2).await;
            check_journal(&app, plan_id(&plan), "reconciled_verified", 1);
        }
        before = read_dashboard(&app, &connection, dashboardid).await;
        assert_eq!(before, expected);
        let (status, links) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
        let link = &links["deployments"][0];
        assert_eq!(link["deployment_id"], deployment_id);
        assert_eq!(link["last_operation_id"], plan_id(&plan));
        assert_eq!(link["source_revision"], draft.revision);
        assert_eq!(link["dashboard"]["dashboardid"], dashboardid);
        assert_eq!(&link["dashboard"]["pages"], mapping);
        assert_eq!(proxy.writes(), index + 2);
        assert_eq!(prepare().await.0, StatusCode::CONFLICT);
    }
    assert_eq!(
        storage.get(&draft.local_id).expect("stored draft"),
        Some(draft)
    );
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!("Mixed composition labels: one verified update and one reconciled update");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 with a dedicated account and alternate composition sources"]
async fn lab_p5_04_mixed_composition_sources_http() {
    verify_composition_reference_updates(false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 with a dedicated account and three synthetic composition hosts"]
async fn lab_p5_04_mixed_composition_host_http() {
    verify_composition_reference_updates(true, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 with extra detail source fixtures"]
async fn lab_p5_04_mixed_detail_sources_http() {
    verify_composition_reference_updates(false, true).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 with three synthetic hosts including detail sources"]
async fn lab_p5_04_mixed_detail_host_http() {
    verify_composition_reference_updates(true, true).await;
}

async fn verify_composition_reference_updates(replace_host: bool, detail_item: bool) {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    assert!(proxy.reference_replacements.is_some());
    if replace_host {
        assert!(proxy.host_replacements.is_some());
    }
    let detail_source = detail_item.then_some(8);
    let mut draft =
        mixed_draft_with_detail(&app, &proxy, true, detail_source, COMPOSITION_SLOTS).await;
    let storage = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let root = format!("/api/drafts/{}", draft.local_id);
    let links_path = format!("{root}/deployments");
    let run_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let title = format!("ZDS composition update {} {run_id}", fixture.tag);
    let (status, plan) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
        "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
    }))).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    proxy.expect_write("dashboard.create", json!({
        "name":title,"private":"1","display_period":"30","auto_start":"1","pages":proxy.composition_pages_with_detail(detail_source),
    }), false);
    let result = confirm_plan(&app, &root, &plan, Some(&title)).await;
    assert_eq!(result["state"], "verified", "{result}");
    let deployment_id = plan_id(&plan);
    let (status, links) = app.call("GET", &links_path, None).await;
    assert_eq!(status, StatusCode::OK, "{links}");
    let original = &links["deployments"][0];
    assert_eq!(original["deployment_id"], deployment_id);
    let mapping = &original["dashboard"]["pages"];
    let dashboardid = original["dashboard"]["dashboardid"]
        .as_str()
        .expect("verified dashboard");
    let mut before = read_dashboard(&app, &connection, dashboardid).await;
    assert_eq!(before["userid"], fixture.userid);
    assert_eq!(before["private"], "1");
    assert_eq!(before["users"], json!([]));
    assert_eq!(before["userGroups"], json!([]));
    let update = async |revision| {
        app.call(
            "POST",
            &format!("{root}/portable-publication/update-plan"),
            Some(json!({
                "connection_id":connection,"revision":revision,
                "intent":{"kind":"update_created","deployment_id":deployment_id},
            })),
        )
        .await
    };
    let invalid_choices = match (replace_host, detail_item) {
        (true, false) => &[
            ([0, 10, 2, 5, 4, 12], None),
            ([0, 10, 2, 13, 4, 12], None),
            ([0, 10, 7, 11, 4, 12], None),
        ][..],
        (false, false) => &[([0, 6, 8, 7, 4, 9], None), ([4, 6, 7, 8, 0, 9], None)],
        (true, true) => &[
            ([0, 10, 2, 11, 4, 12], Some(8)),
            ([0, 10, 2, 13, 4, 12], Some(11)),
            ([0, 10, 7, 11, 4, 12], Some(13)),
        ],
        (false, true) => &[
            ([0, 6, 14, 7, 4, 9], Some(15)),
            ([4, 6, 7, 14, 0, 9], Some(15)),
        ],
    };
    for &(invalid, invalid_detail) in invalid_choices {
        draft = edit_composition_draft(&storage, &draft, &before, invalid, invalid_detail);
        bind_edited_composition(&app, &proxy, &draft, invalid, invalid_detail).await;
        let (status, report) = update(draft.revision).await;
        assert_eq!(status, StatusCode::CONFLICT, "{report}");
        assert_eq!(proxy.writes(), 1);
    }

    let choices = match (replace_host, detail_item) {
        (true, false) => [([0, 10, 2, 11, 4, 12], None), (COMPOSITION_SOURCES, None)],
        (false, false) => [([0, 6, 7, 8, 4, 9], None), ([0, 1, 2, 8, 4, 9], None)],
        (true, true) => [
            ([0, 10, 2, 11, 4, 12], Some(13)),
            (COMPOSITION_SOURCES, Some(8)),
        ],
        (false, true) => [
            ([0, 6, 7, 14, 4, 9], Some(15)),
            ([0, 1, 2, 14, 4, 9], Some(8)),
        ],
    };
    for (index, (sources, detail_source)) in choices.into_iter().enumerate() {
        draft = edit_composition_draft(&storage, &draft, &before, sources, detail_source);
        bind_edited_composition(&app, &proxy, &draft, sources, detail_source).await;
        let prepare = || update(draft.revision);
        if index == 0 {
            let (old_item, new_graph, new_item) = if replace_host {
                (STALE_OTHER_ITEM, STALE_NEW_HOST_GRAPH, STALE_NEW_HOST_ITEM)
            } else {
                (STALE_ITEM, STALE_REPLACEMENT_GRAPH, STALE_REPLACEMENT_ITEM)
            };
            let mut faults = vec![
                STALE_DASHBOARD,
                SHARED_TARGET,
                STALE_GRAPH,
                old_item,
                new_graph,
                new_item,
                EDIT_DENIED,
                ROLE_CHANGED,
                VERSION_CHANGED,
            ];
            if detail_item {
                faults.extend([
                    STALE_DETAIL_ITEM,
                    if replace_host {
                        STALE_NEW_HOST_DETAIL_ITEM
                    } else {
                        STALE_NEW_DETAIL_ITEM
                    },
                ]);
            }
            check_update_faults(&app, &proxy, &root, prepare, &faults).await;
        }
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let changes = plan["plan"]["changes"].as_array().expect("field changes");
        let change_count = if replace_host {
            3
        } else if index == 0 {
            4
        } else {
            2
        };
        assert_eq!(changes.len(), change_count + usize::from(detail_item));
        for change in changes {
            assert_eq!(change["kind"], "field");
            let before = change["before"].as_str().expect("visible original metric");
            let after = change["after"]
                .as_str()
                .expect("visible replacement metric");
            if replace_host {
                let (before_host, before_metric) =
                    before.split_once(" / ").expect("original host label");
                let (after_host, after_metric) =
                    after.split_once(" / ").expect("replacement host label");
                assert_ne!(before_host, after_host);
                assert_eq!(before_metric, after_metric);
            } else {
                assert!(before.starts_with("Synthetic ") && after.starts_with("Synthetic "));
            }
        }
        let (payload, mut expected) =
            composition_sources_update(&proxy, &before, sources, detail_source);
        let lost = index == 1;
        proxy.expect_write("dashboard.update", payload, lost);
        let result = confirm_plan(&app, &root, &plan, None).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(result["state"], state, "{result}");
        check_journal(&app, plan_id(&plan), state, 1);
        if lost {
            let (status, links) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK);
            assert_ne!(links["deployments"][0]["source_revision"], draft.revision);
            assert_eq!(prepare().await.0, StatusCode::CONFLICT);
            reconcile(&app, &proxy, plan_id(&plan), index + 2).await;
            check_journal(&app, plan_id(&plan), "reconciled_verified", 1);
        }
        before = read_dashboard(&app, &connection, dashboardid).await;
        let mut observed = before.clone();
        sort_dashboard_fields(&mut observed);
        sort_dashboard_fields(&mut expected);
        assert_eq!(observed, expected);
        let (status, links) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
        let link = &links["deployments"][0];
        assert_eq!(link["deployment_id"], deployment_id);
        assert_eq!(link["last_operation_id"], plan_id(&plan));
        assert_eq!(link["source_revision"], draft.revision);
        assert_eq!(link["dashboard"]["dashboardid"], dashboardid);
        assert_eq!(&link["dashboard"]["pages"], mapping);
        assert_eq!(prepare().await.0, StatusCode::CONFLICT);
        assert_eq!(proxy.writes(), index + 2);
    }
    assert_eq!(
        storage.get(&draft.local_id).expect("stored draft"),
        Some(draft)
    );
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!("Mixed composition references: one verified and one reconciled without retry");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 with dedicated two-to-three-host fixture"]
async fn lab_p5_04_mixed_host_expansion_http() {
    verify_mixed_host_expansion(false, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 and a dedicated hidden ACL witness"]
async fn lab_p5_04_mixed_host_expansion_hidden_acl_http() {
    verify_mixed_host_expansion(true, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized exact-version Zabbix 8.0.0 and a dedicated third-host fixture"]
async fn lab_p5_04_mixed_host_expansion_new_slot_http() {
    verify_mixed_host_expansion(true, true).await;
}

struct HiddenAclWitness<'a> {
    proxy: &'a MixedProxy,
    session: String,
    user: &'a str,
    group: &'a str,
}

impl<'a> HiddenAclWitness<'a> {
    fn for_fixture(enabled: bool, fixture: &'a Fixture, proxy: &'a MixedProxy) -> Option<Self> {
        enabled.then(|| Self {
            proxy,
            session: env("ZDS_MIXED_ACL_WITNESS_SESSION"),
            user: fixture
                .hidden_user
                .as_deref()
                .expect("dedicated invisible user"),
            group: fixture
                .hidden_group
                .as_deref()
                .expect("dedicated invisible user group"),
        })
    }

    async fn rpc(&self, method: &str, params: Value) -> Value {
        let reply: Value = self
            .proxy
            .client
            .post(self.proxy.upstream.clone())
            .bearer_auth(&self.session)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
            .send()
            .await
            .expect("ACL witness RPC")
            .json()
            .await
            .expect("ACL witness reply");
        assert!(
            reply.get("error").is_none(),
            "privileged witness refused {method}"
        );
        reply["result"].clone()
    }

    async fn snapshot(&self, dashboardid: &str) -> Value {
        let rows = self
            .rpc(
                "dashboard.get",
                json!({"dashboardids":[dashboardid],"output":"extend",
                    "selectPages":"extend","selectUsers":"extend","selectUserGroups":"extend",
                }),
            )
            .await;
        let [panel] = rows.as_array().expect("witness dashboard rows").as_slice() else {
            panic!("one independently visible fixture dashboard");
        };
        assert_eq!(panel["dashboardid"], dashboardid);
        panel.clone()
    }

    async fn attach(&self, dashboardid: &str, expected_name: &str, actor_before: &Value) {
        let pristine = self.snapshot(dashboardid).await;
        assert_eq!(pristine["name"], expected_name);
        assert_eq!(pristine["userid"], actor_before["userid"]);
        assert_eq!(pristine["private"], "1");
        assert_eq!(pristine["users"], json!([]));
        assert_eq!(pristine["userGroups"], json!([]));
        let response = self
            .rpc(
                "dashboard.update",
                json!({
                    "dashboardid":dashboardid,"users":[{"userid":self.user,"permission":"2"}],
                    "userGroups":[{"usrgrpid":self.group,"permission":"3"}],
                }),
            )
            .await;
        assert_eq!(response["dashboardids"], json!([dashboardid]));
        self.assert_preserved(dashboardid, actor_before).await;
    }

    async fn assert_preserved(&self, dashboardid: &str, actor_view: &Value) {
        let mut complete = self.snapshot(dashboardid).await;
        assert_eq!(
            complete["users"],
            json!([{"userid":self.user,"permission":"2"}])
        );
        assert_eq!(
            complete["userGroups"],
            json!([{"usrgrpid":self.group,"permission":"3"}])
        );
        assert_eq!(actor_view["users"], json!([]));
        assert_eq!(actor_view["userGroups"], json!([]));
        complete["users"] = json!([]);
        complete["userGroups"] = json!([]);
        assert_eq!(
            canonical_document(&complete),
            canonical_document(actor_view)
        );
    }
}

async fn verify_mixed_host_expansion(hidden_acl: bool, append_slot: bool) {
    let RunningFixture {
        fixture,
        proxy,
        app,
        connection,
        proxy_task,
    } = start_fixture().await;
    let witness = HiddenAclWitness::for_fixture(hidden_acl, &fixture, &proxy);
    let third_host = proxy
        .host_replacements
        .as_ref()
        .expect("third-host fixture");
    let storage = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let mut new_widget_ids = BTreeSet::new();
    for (index, lost) in [false, true].into_iter().enumerate() {
        let initial_slots = if append_slot {
            COMPOSITION_SLOTS
        } else {
            &["slot-0", "slot-1", "slot-2"]
        };
        let mut draft = mixed_draft_with_detail(&app, &proxy, true, None, initial_slots).await;
        assert_eq!(
            draft.bundle.project.roles["targets"]
                .slots
                .as_ref()
                .map(Vec::len),
            Some(initial_slots.len())
        );
        let root = format!("/api/drafts/{}", draft.local_id);
        let links_path = format!("{root}/deployments");
        let run_id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("fixture clock")
            .as_millis();
        let title = format!("ZDS host expansion {} {run_id}", fixture.tag);
        let (status, creation) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
            "connection_id":connection,"revision":draft.revision,"name":title,"create_another":false,
        }))).await;
        assert_eq!(status, StatusCode::OK, "{creation}");
        proxy.expect_write("dashboard.create", json!({
            "name":title,"private":"1","display_period":"30","auto_start":"1","pages":proxy.composition_pages(),
        }), false);
        let result = confirm_plan(&app, &root, &creation, Some(&title)).await;
        assert_eq!(result["state"], "verified", "{result}");
        let deployment_id = plan_id(&creation);
        let (status, links) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        let initial = &links["deployments"][0];
        assert_eq!(initial["deployment_id"], deployment_id);
        let dashboardid = initial["dashboard"]["dashboardid"]
            .as_str()
            .expect("dashboard");
        let initial_mapping = &initial["dashboard"]["pages"];
        let before = read_dashboard(&app, &connection, dashboardid).await;
        assert_eq!(before["userid"], fixture.userid);
        assert_eq!(before["private"], "1");
        assert_eq!(before["users"], json!([]));
        assert_eq!(before["userGroups"], json!([]));
        if let Some(witness) = &witness {
            witness.attach(dashboardid, &title, &before).await;
            assert_eq!(read_dashboard(&app, &connection, dashboardid).await, before);
        }
        let rows = proxy.source_ids(true);
        let third_indices = std::array::from_fn(|index| {
            rows.iter()
                .position(|id| id == &third_host[index])
                .expect("third source catalog")
        });
        draft =
            edit_host_expansion(&app, &storage, &draft, &title, third_indices, append_slot).await;
        let items = {
            let service = app.connections.service().expect("connections");
            service
                .lock()
                .await
                .reader()
                .expect("reader")
                .items_by_ids(&rows)
                .await
                .expect("items")
        };
        for (address, ids) in [
            (
                (0, 0),
                vec![rows[0].clone(), rows[1].clone(), third_host[0].clone()],
            ),
            ((0, 1), vec![rows[2].clone()]),
            ((0, 2), vec![rows[5].clone()]),
            ((0, 3), vec![third_host[1].clone()]),
            (
                (1, 0),
                vec![rows[4].clone(), rows[3].clone(), third_host[2].clone()],
            ),
        ] {
            bind_sources_for(
                &app,
                &draft.local_id,
                draft.revision,
                &ids,
                &items,
                None,
                address,
            )
            .await;
        }
        let prepare = async || {
            app.call(
                "POST",
                &format!("{root}/portable-publication/update-plan"),
                Some(json!({
                    "connection_id":connection,"revision":draft.revision,
                    "intent":{"kind":"update_created","deployment_id":deployment_id},
                })),
            )
            .await
        };
        if index == 0 {
            for fault in [
                AMBIGUOUS_EXPANSION_ITEM,
                HIDDEN_EXPANSION_ITEM,
                EDIT_DENIED,
                SHARED_TARGET,
            ] {
                proxy.fault.store(fault, Ordering::SeqCst);
                let (status, report) = prepare().await;
                proxy.fault.store(CLEAN, Ordering::SeqCst);
                assert_eq!(status, StatusCode::CONFLICT, "fault {fault}: {report}");
                assert_eq!(proxy.writes(), 1);
            }
            let (status, report) = app.call("POST", &format!("{root}/portable-publication/plan"), Some(json!({
                "connection_id":connection,"revision":draft.revision,"name":format!("{title} independent"),"create_another":true,
            }))).await;
            assert_eq!(status, StatusCode::CONFLICT, "{report}");
            check_update_faults(
                &app,
                &proxy,
                &root,
                prepare,
                &[
                    STALE_DASHBOARD,
                    SHARED_TARGET,
                    STALE_GRAPH,
                    STALE_ITEM,
                    STALE_NEW_HOST_GRAPH,
                    STALE_NEW_HOST_ITEM,
                    EDIT_DENIED,
                    ROLE_CHANGED,
                    VERSION_CHANGED,
                ],
            )
            .await;
        }
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let changes = plan["plan"]["changes"].as_array().expect("changes");
        assert_eq!(changes.len(), 5);
        let added = changes
            .iter()
            .filter(|row| row["kind"] == "add_widget")
            .collect::<Vec<_>>();
        assert!(matches!(added.as_slice(), [row] if row["name"] == "Third Item" && row["x"] == 42));
        let thirds = changes
            .iter()
            .filter(|row| row["name"] == "ds.0.itemids.2")
            .collect::<Vec<_>>();
        assert_eq!(thirds.len(), 2);
        assert!(thirds.iter().all(|row| {
            row["before"].is_null()
                && row["after"]
                    .as_str()
                    .is_some_and(|name| name.contains(" / Synthetic "))
        }));
        assert_eq!(plan["plan"]["removes_content"], false);

        let (payload, mut expected) = host_expansion_wire(&proxy, &before);
        proxy.expect_write("dashboard.update", payload, lost);
        let report = confirm_plan(&app, &root, &plan, None).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(report["state"], state, "{report}");
        check_journal(&app, plan_id(&plan), state, 1);
        let sends = index * 2 + 2;
        if lost {
            assert_eq!(prepare().await.0, StatusCode::CONFLICT);
            let (status, links) = app.call("GET", &links_path, None).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(
                &links["deployments"][0]["dashboard"]["pages"],
                initial_mapping
            );
            reconcile(&app, &proxy, plan_id(&plan), sends).await;
            check_journal(&app, plan_id(&plan), "reconciled_verified", 1);
        }
        let mut observed = read_dashboard(&app, &connection, dashboardid).await;
        if let Some(witness) = &witness {
            witness.assert_preserved(dashboardid, &observed).await;
        }
        let id = observed["pages"][0]["widgets"][3]
            .as_object_mut()
            .expect("new widget")
            .remove("widgetid")
            .expect("allocated ID");
        let id = id.as_str().expect("string ID");
        assert!(is_zabbix_id(id) && !id.starts_with('0') && new_widget_ids.insert(id.to_owned()));
        let old_id = before["pages"]
            .as_array()
            .expect("pages")
            .iter()
            .flat_map(|page| page["widgets"].as_array().expect("widgets"))
            .any(|widget| widget["widgetid"] == id);
        assert!(!old_id);
        sort_dashboard_fields(&mut observed);
        sort_dashboard_fields(&mut expected);
        assert_eq!(observed, expected);
        let (status, links) = app.call("GET", &links_path, None).await;
        assert_eq!(status, StatusCode::OK, "{links}");
        let deployment = &links["deployments"][0];
        assert_eq!(deployment["deployment_id"], deployment_id);
        assert_eq!(deployment["last_operation_id"], plan_id(&plan));
        assert_eq!(deployment["source_revision"], draft.revision);
        assert_eq!(deployment["dashboard"]["dashboardid"], dashboardid);
        let mut mapping = deployment["dashboard"]["pages"].clone();
        let new = mapping[0]["widgets"]
            .as_array_mut()
            .expect("deployed overview")
            .pop()
            .expect("new deployment widget");
        assert_eq!(new["logical_id"], "third-item");
        assert_eq!(new["widgetid"], id);
        assert_eq!(&mapping, initial_mapping);
        assert_eq!(prepare().await.0, StatusCode::CONFLICT);
        assert_eq!(proxy.writes(), sends);
    }
    let _ = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/disconnect"),
            Some(json!({})),
        )
        .await;
    proxy_task.abort();
    println!("Mixed host expansion: one verified and one reconciled without retry");
    if hidden_acl {
        println!("Super Admin independently verified the retained hidden user and group ACL");
    }
}

async fn edit_host_expansion(
    app: &App,
    storage: &OfflineDashboardStore,
    current: &OfflineDashboard,
    name: &str,
    [third_graph, third_item, third_detail]: [usize; 3],
    append_slot: bool,
) -> OfflineDashboard {
    let mut draft = storage
        .update(
            &current.local_id,
            UpdateDashboard {
                expected_revision: current.revision,
                name: name.into(),
                page_order: vec!["page".into(), "details".into()],
                append_page_ids: Vec::new(),
                rotation: None,
            },
        )
        .expect("keep deployed name in local draft");
    let host = |slot| json!({"role":"targets","selection":"slot","slot_id":format!("slot-{slot}")});
    let graph = |id, title, catalogs: [usize; 3]| {
        json!({
            "kind":"graph","widget_id":id,"title":title,
            "metrics":catalogs.into_iter().enumerate().map(|(slot,source)| json!({
                "catalog_id":format!("metric-{source}"),"metric_id":"probe","hosts":host(slot),
            })).collect::<Vec<_>>(),
        })
    };
    let item = |id, title, source, slot, x| {
        json!({
            "kind":"item_value","widget_id":id,"title":title,"expansion":"single",
            "layout":{"mode":"fixed","x":x,"y":0,"w":12,"h":4},
            "metric":{"catalog_id":format!("metric-{source}"),"metric_id":"probe"},"hosts":host(slot),
        })
    };
    for (page_id, name, widgets) in [
        (
            "page",
            "Metrics",
            vec![
                graph("graph", "Graph", [0, 1, third_graph]),
                item("item", "Item", 2, 0, 18),
                item("other-item", "Other Item", 5, 1, 30),
                item("third-item", "Third Item", third_item, 2, 42),
            ],
        ),
        (
            "details",
            "Details",
            vec![graph(
                "details-graph",
                "Details Graph",
                [4, 3, third_detail],
            )],
        ),
    ] {
        let mut request = json!({
            "expected_revision":draft.revision,"page":{
                "name":name,"catalogs":draft.catalog_versions,"roles":draft.bundle.project.roles,"widgets":widgets,
            },
        });
        let path = format!(
            "/api/library/offline-dashboards/{}/pages/{page_id}",
            draft.local_id
        );
        let (status, lease) = app
            .call(
                "POST",
                &format!("{path}/edit-session"),
                Some(json!({"take_over":false})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{lease}");
        let token = lease["token"].as_str().expect("page editor lease");
        let append = append_slot && page_id == "page";
        if append {
            assert_eq!(
                request["page"]["roles"]["targets"]["slots"],
                json!(["slot-0", "slot-1"])
            );
            request["page"]["roles"]["targets"]["slots"] = json!(["slot-1", "slot-0", "slot-2"]);
            let (status, rejected) = app.editor_call(&path, token, request.clone()).await;
            assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
            assert_eq!(rejected["code"], "offline_dashboard_sources_conflict");
            request["page"]["roles"]["targets"]["slots"] = json!(["slot-0", "slot-1", "slot-2"]);
            let mut stale = request.clone();
            stale["expected_revision"] = json!(draft.revision - 1);
            let (status, rejected) = app.editor_call(&path, token, stale).await;
            assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
            assert_eq!(
                storage.get(&draft.local_id).expect("stored draft"),
                Some(draft.clone())
            );
        }
        let (status, saved) = app.editor_call(&path, token, request).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(
            saved["bundle"]["project"]["roles"]["targets"]["slots"],
            json!(["slot-0", "slot-1", "slot-2"])
        );
        let _ = app
            .editor_call(&format!("{path}/edit-session/release"), token, json!({}))
            .await;
        let current = draft;
        draft = storage
            .get(&current.local_id)
            .expect("draft lookup")
            .expect("expanded local draft");
        if append {
            let (ProjectRoot::Dashboard(before), ProjectRoot::Dashboard(after)) =
                (&current.bundle.project.root, &draft.bundle.project.root)
            else {
                panic!("dashboard fixtures");
            };
            assert_eq!(before.pages[1], after.pages[1]);
            assert_eq!(current.bundle.catalogs, draft.bundle.catalogs);
        }
    }
    draft
}

fn host_expansion_wire(proxy: &MixedProxy, before: &Value) -> (Value, Value) {
    let third = proxy.host_replacements.as_ref().expect("third host");
    let mut expected = before.clone();
    let mut payload_pages = Vec::new();
    for (index, page) in expected["pages"]
        .as_array_mut()
        .expect("target pages")
        .iter_mut()
        .enumerate()
    {
        let mut patches = Vec::new();
        let widgets = page["widgets"].as_array_mut().expect("target widgets");
        for widget in &mut *widgets {
            let mut patch = json!({"widgetid":widget["widgetid"]});
            if widget["type"] == "svggraph" {
                let mut fields = proxy.composition_pages()[index]["widgets"][0]["fields"].clone();
                fields.as_array_mut().expect("graph fields").extend([
                    json!({"type":"4","name":"ds.0.itemids.2","value":third[if index == 0 {0} else {2}]}),
                    json!({"type":"1","name":"ds.0.color.2","value":"00B85C"}),
                ]);
                widget["fields"] = fields.clone();
                patch["fields"] = fields;
            }
            patches.push(patch);
        }
        if index == 0 {
            let [_, mut item] = proxy.widget_rows(0);
            item["x"] = json!("42");
            item["name"] = json!("Third Item");
            item["fields"][0]["value"] = json!(third[1]);
            widgets.push(item.clone());
            patches.push(item);
        }
        payload_pages.push(json!({"dashboard_pageid":page["dashboard_pageid"],"widgets":patches}));
    }
    (
        json!({"dashboardid":before["dashboardid"],"pages":payload_pages}),
        expected,
    )
}

fn composition_sources_update(
    proxy: &MixedProxy,
    before: &Value,
    sources: [usize; 6],
    detail_source: Option<usize>,
) -> (Value, Value) {
    let mut expected = before.clone();
    let mut payload_pages: Vec<_> = before["pages"]
        .as_array()
        .expect("target pages")
        .iter()
        .map(|page| {
            let widgets: Vec<_> = page["widgets"]
                .as_array()
                .expect("target widgets")
                .iter()
                .map(|widget| json!({"widgetid":widget["widgetid"]}))
                .collect();
            json!({"dashboard_pageid":page["dashboard_pageid"],"widgets":widgets})
        })
        .collect();
    let ids = proxy.source_ids(true);
    let fixture = proxy.composition_pages_with_detail(detail_source);
    let references = [
        (0, 0, "ds.0.itemids.1", sources[1]),
        (0, 1, "itemid.0", sources[2]),
        (0, 2, "itemid.0", sources[3]),
        (1, 0, "ds.0.itemids.1", sources[5]),
    ];
    for (page, widget, key, source) in references
        .into_iter()
        .chain(detail_source.map(|source| (1, 1, "itemid.0", source)))
    {
        let fields = &mut expected["pages"][page]["widgets"][widget]["fields"];
        let actual = fields
            .as_array_mut()
            .expect("fields")
            .iter_mut()
            .find(|field| field["name"] == key)
            .expect("source field");
        if actual["value"] != ids[source] {
            actual["value"] = json!(ids[source]);
            let mut wire_fields = fixture[page]["widgets"][widget]["fields"].clone();
            let wire = wire_fields
                .as_array_mut()
                .expect("fields")
                .iter_mut()
                .find(|field| field["name"] == key)
                .expect("wire source field");
            wire["value"] = actual["value"].clone();
            payload_pages[page]["widgets"][widget]["fields"] = wire_fields;
        }
    }
    (
        json!({"dashboardid":before["dashboardid"],"pages":payload_pages}),
        expected,
    )
}

fn sort_dashboard_fields(raw: &mut Value) {
    for page in raw["pages"].as_array_mut().expect("pages") {
        for widget in page["widgets"].as_array_mut().expect("widgets") {
            widget["fields"]
                .as_array_mut()
                .expect("fields")
                .sort_by_cached_key(Value::to_string);
        }
    }
}

fn composition_slot(catalog_index: usize) -> usize {
    usize::from(matches!(catalog_index, 1 | 3 | 5 | 6 | 8..=15))
}

fn edit_composition_draft(
    storage: &OfflineDashboardStore,
    current: &OfflineDashboard,
    labels: &Value,
    [
        graph_first,
        graph_second,
        item_first,
        item_second,
        details_first,
        details_second,
    ]: [usize; 6],
    detail_source: Option<usize>,
) -> OfflineDashboard {
    let mut draft = storage
        .update(
            &current.local_id,
            UpdateDashboard {
                expected_revision: current.revision,
                name: labels["name"].as_str().expect("dashboard name").to_owned(),
                page_order: vec!["page".into(), "details".into()],
                append_page_ids: Vec::new(),
                rotation: None,
            },
        )
        .expect("update local dashboard");
    let host = |source| json!({"role":"targets","selection":"slot","slot_id":format!("slot-{}",composition_slot(source))});
    let graph = |widget: &Value, logical, ids: [usize; 2]| {
        json!({
            "kind":"graph","widget_id":logical,"title":widget["name"],
            "metrics":ids.into_iter().map(|index| json!({
                "catalog_id":format!("metric-{index}"),"metric_id":"probe","hosts":host(index),
            })).collect::<Vec<_>>(),
        })
    };
    let item = |widget: &Value, logical, source| {
        json!({
            "kind":"item_value","widget_id":logical,"title":widget["name"],"expansion":"single",
            "metric":{"catalog_id":format!("metric-{source}"),"metric_id":"probe"},"hosts":host(source),
        })
    };
    let overview = &labels["pages"][0]["widgets"];
    let detail = &labels["pages"][1]["widgets"];
    let mut detail_widgets = vec![graph(
        &detail[0],
        "details-graph",
        [details_first, details_second],
    )];
    if let Some(source) = detail_source {
        detail_widgets.push(item(&detail[1], "details-item", source));
    }
    for (index, (page_id, widgets)) in [
        (
            "page",
            vec![
                graph(&overview[0], "graph", [graph_first, graph_second]),
                item(&overview[1], "item", item_first),
                item(&overview[2], "other-item", item_second),
            ],
        ),
        ("details", detail_widgets),
    ]
    .into_iter()
    .enumerate()
    {
        let request: UpdatePage = serde_json::from_value(json!({
            "expected_revision":draft.revision,"page":{
                "name":labels["pages"][index]["name"],"catalogs":draft.catalog_versions,
                "roles":draft.bundle.project.roles,"widgets":widgets,
            },
        }))
        .expect("edit portable page request");
        storage
            .update_page(&draft.local_id, page_id, request)
            .expect("edit portable labels");
        draft = storage
            .get(&draft.local_id)
            .expect("read draft")
            .expect("updated draft");
    }
    draft
}

async fn bind_edited_composition(
    app: &App,
    proxy: &MixedProxy,
    draft: &OfflineDashboard,
    [
        graph_first,
        graph_second,
        item_first,
        item_second,
        details_first,
        details_second,
    ]: [usize; 6],
    detail_source: Option<usize>,
) {
    let ids = proxy.source_ids(true);
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(&ids)
            .await
            .expect("sources")
    };
    let bindings = [
        (
            (0, 0),
            vec![ids[graph_first].clone(), ids[graph_second].clone()],
        ),
        ((0, 1), vec![ids[item_first].clone()]),
        ((0, 2), vec![ids[item_second].clone()]),
        (
            (1, 0),
            vec![ids[details_first].clone(), ids[details_second].clone()],
        ),
    ];
    for (address, binding) in bindings
        .into_iter()
        .chain(detail_source.map(|source| ((1, 1), vec![ids[source].clone()])))
    {
        bind_sources_for(
            app,
            &draft.local_id,
            draft.revision,
            &binding,
            &items,
            None,
            address,
        )
        .await;
    }
}

fn assert_composition_content(mut observed: Value, mut expected: Value) {
    let raw = observed.as_object_mut().expect("read-back dashboard");
    for key in ["dashboardid", "userid", "users", "userGroups", "uuid"] {
        raw.remove(key);
    }
    for content in [&mut observed, &mut expected] {
        for page in content["pages"].as_array_mut().expect("pages") {
            page.as_object_mut()
                .expect("page")
                .remove("dashboard_pageid");
            for widget in page["widgets"].as_array_mut().expect("widgets") {
                widget.as_object_mut().expect("widget").remove("widgetid");
                widget["fields"]
                    .as_array_mut()
                    .expect("fields")
                    .sort_by_cached_key(Value::to_string);
            }
        }
    }
    assert_eq!(observed, expected);
}

async fn rebind_pair(app: &App, draft: &OfflineDashboard, itemids: &[String; 3]) {
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(itemids)
            .await
            .expect("source items")
    };
    bind_sources(
        app,
        &draft.local_id,
        draft.revision,
        &itemids[..2],
        &items,
        None,
    )
    .await;
    bind_sources_for(
        app,
        &draft.local_id,
        draft.revision,
        &itemids[2..],
        &items,
        None,
        (0, 1),
    )
    .await;
}

struct LinkedTarget<'a> {
    dashboardid: &'a str,
    deployment_id: &'a str,
    pages: &'a Value,
}

async fn verify_reference_updates(
    app: &App,
    proxy: &MixedProxy,
    connection: &str,
    mut draft: OfflineDashboard,
    linked: LinkedTarget<'_>,
) {
    let storage = OfflineDashboardStore::new(app.storage.path().to_path_buf());
    let root = format!("/api/drafts/{}", draft.local_id);
    let update_plan = format!("{root}/portable-publication/update-plan");
    let sources: Vec<_> = proxy
        .itemids
        .iter()
        .chain(&proxy.alternate)
        .cloned()
        .collect();
    let items = {
        let service = app.connections.service().expect("connections");
        service
            .lock()
            .await
            .reader()
            .expect("reader")
            .items_by_ids(&sources)
            .await
            .expect("sources")
    };
    for (index, choices) in [[3, 4], [1, 2]].into_iter().enumerate() {
        let moved = index == 1;
        let page_name = if moved {
            "Rearranged metrics"
        } else {
            "Metrics"
        };
        let graph_name = if moved { "Rearranged graph" } else { "Graph" };
        let layout = if moved { [3, 8, 20, 5] } else { [0, 0, 18, 4] };
        if moved {
            draft = storage
                .update(
                    &draft.local_id,
                    UpdateDashboard {
                        expected_revision: draft.revision,
                        name: format!("{} rearranged", draft.summary().expect("draft title").name),
                        page_order: vec!["page".to_owned()],
                        append_page_ids: Vec::new(),
                        rotation: None,
                    },
                )
                .expect("rename the dashboard alongside the source edit");
        }
        let selection = |slot: usize| json!({"role":"targets","selection":"slot","slot_id":format!("slot-{slot}")});
        let request: UpdatePage = serde_json::from_value(json!({
            "expected_revision":draft.revision,"page":{
                "name":page_name,"catalogs":draft.catalog_versions,"roles":draft.bundle.project.roles,
                "widgets":[
                    {"kind":"graph","widget_id":"graph","title":graph_name,"layout":{"mode":"fixed","x":layout[0],"y":layout[1],"w":layout[2],"h":layout[3]},
                        "metrics":[{"catalog_id":"metric-0","metric_id":"probe","hosts":selection(0)},
                            {"catalog_id":format!("metric-{}",choices[0]),"metric_id":"probe","hosts":selection(1)}]},
                    {"kind":"item_value","widget_id":"item","title":"Item","layout":{"mode":"fixed","x":18,"y":0,"w":12,"h":4},
                        "metric":{"catalog_id":format!("metric-{}",choices[1]),"metric_id":"probe"},
                        "hosts":selection(0),"expansion":"single"}
                ]
            }
        })).expect("local source edit");
        storage
            .update_page(&draft.local_id, "page", request)
            .expect("edit local source pair");
        draft = storage
            .get(&draft.local_id)
            .expect("read draft")
            .expect("edited draft");
        let graph = [sources[0].clone(), sources[choices[0]].clone()];
        let item = std::slice::from_ref(&sources[choices[1]]);
        bind_sources(app, &draft.local_id, draft.revision, &graph, &items, None).await;
        bind_sources_for(
            app,
            &draft.local_id,
            draft.revision,
            item,
            &items,
            None,
            (0, 1),
        )
        .await;
        let prepare = async || {
            app.call(
                "POST",
                &update_plan,
                Some(json!({
                    "connection_id":connection,"revision":draft.revision,
                    "intent":{"kind":"update_created","deployment_id":linked.deployment_id},
                })),
            )
            .await
        };
        if index == 0 {
            check_failures(app, proxy, &root, prepare).await;
        } else {
            check_update_faults(
                app,
                proxy,
                &root,
                prepare,
                &[STALE_DASHBOARD, STALE_ITEM, EDIT_DENIED],
            )
            .await;
        }
        let mut expected = read_dashboard(app, connection, linked.dashboardid).await;
        let mut payload = json!({"dashboardid":linked.dashboardid});
        if moved {
            let title = draft.summary().expect("updated draft title").name;
            payload["name"] = json!(title);
            expected["name"] = json!(title);
            expected["pages"][0]["name"] = json!(page_name);
        }
        let pageid = expected["pages"][0]["dashboard_pageid"].clone();
        let widgets = expected["pages"][0]["widgets"]
            .as_array_mut()
            .expect("paired widgets");
        for (widget, field, chosen) in [
            ("svggraph", "ds.0.itemids.1", choices[0]),
            ("item", "itemid.0", choices[1]),
        ] {
            let row = widgets
                .iter_mut()
                .find(|row| row["type"] == widget)
                .expect("linked widget");
            let field = row["fields"]
                .as_array_mut()
                .expect("fields")
                .iter_mut()
                .find(|row| row["name"] == field)
                .expect("linked field");
            field["value"] = json!(sources[chosen]);
        }
        let mut wire: Vec<_> = widgets
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let mut fields = proxy.widget_rows(0)[index]["fields"].clone();
                let name = if index == 0 {
                    "ds.0.itemids.1"
                } else {
                    "itemid.0"
                };
                fields
                    .as_array_mut()
                    .expect("wire fields")
                    .iter_mut()
                    .find(|field| field["name"] == name)
                    .expect("wire field")["value"] = json!(sources[choices[index]]);
                json!({"widgetid":row["widgetid"], "fields":fields})
            })
            .collect();
        let mut page_patch = json!({"dashboard_pageid":pageid});
        if moved {
            page_patch["name"] = json!(page_name);
            widgets[0]["name"] = json!(graph_name);
            wire[0]["name"] = json!(graph_name);
            for (key, value) in ["x", "y", "width", "height"].into_iter().zip(layout) {
                let value = json!(value.to_string());
                widgets[0][key] = value.clone();
                wire[0][key] = value;
            }
        }
        page_patch["widgets"] = json!(wire);
        payload["pages"] = json!([page_patch]);
        let (status, plan) = prepare().await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let changes = plan["plan"]["changes"].as_array().expect("preview fields");
        let kinds: Vec<_> = changes
            .iter()
            .map(|row| row["kind"].as_str().expect("change kind"))
            .collect();
        if moved {
            assert_eq!(
                kinds,
                ["name", "name", "name", "geometry", "field", "field"]
            );
        } else {
            assert_eq!(kinds, ["field", "field"]);
        }
        let lost = moved;
        proxy.expect_write("dashboard.update", payload, lost);
        let result = confirm_plan(app, &root, &plan, None).await;
        let state = if lost { "unknown_outcome" } else { "verified" };
        assert_eq!(result["state"], state, "{result}");
        check_journal(app, plan_id(&plan), state, 1);
        let sends = 6 + index;
        assert_eq!(proxy.writes(), sends);
        if lost {
            assert_eq!(prepare().await.0, StatusCode::CONFLICT);
            reconcile(app, proxy, plan_id(&plan), sends).await;
            check_journal(app, plan_id(&plan), "reconciled_verified", 1);
        }
        let after = read_dashboard(app, connection, linked.dashboardid).await;
        assert_eq!(canonical_document(&after), canonical_document(&expected));
        let (status, links) = app.call("GET", &format!("{root}/deployments"), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(links["deployments"][0]["source_revision"], draft.revision);
        assert_eq!(&links["deployments"][0]["dashboard"]["pages"], linked.pages);
        assert_eq!(links["deployments"][0]["last_operation_id"], plan_id(&plan));
    }
}

async fn check_failures<F, Fut>(app: &App, proxy: &MixedProxy, root: &str, prepare: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = (StatusCode, Value)>,
{
    check_update_faults(
        app,
        proxy,
        root,
        prepare,
        &[
            STALE_DASHBOARD,
            STALE_GRAPH,
            STALE_ITEM,
            EDIT_DENIED,
            ROLE_CHANGED,
            VERSION_CHANGED,
        ],
    )
    .await;
}

async fn check_update_faults<F, Fut>(
    app: &App,
    proxy: &MixedProxy,
    root: &str,
    prepare: F,
    faults: &[u8],
) where
    F: Fn() -> Fut,
    Fut: Future<Output = (StatusCode, Value)>,
{
    let sends = proxy.writes();
    for &fault in faults {
        let (status, plan) = prepare().await;
        assert_eq!(
            status,
            StatusCode::OK,
            "after {sends} sends, fault {fault}: {plan}"
        );
        proxy.fault.store(fault, Ordering::SeqCst);
        let (status, report) = app
            .call(
                "POST",
                &format!("{root}/publication/confirm"),
                Some(json!({
                    "handle":plan["handle"],"plan_id":plan_id(&plan),"confirmed":true,
                })),
            )
            .await;
        proxy.fault.store(CLEAN, Ordering::SeqCst);
        let rejected_before_journal = match fault {
            VERSION_CHANGED => status == StatusCode::CONFLICT,
            STALE_OUTSIDE_MATCH
            | STALE_PREVIOUS_PATTERN_ITEM
            | STALE_REVISED_OUTSIDE_MATCH
            | STALE_SECOND_PATTERN
            | STALE_REVISED_SECOND_PATTERN
            | INCOMPLETE_MATCH_INVENTORY => {
                matches!(status, StatusCode::CONFLICT | StatusCode::BAD_GATEWAY)
                    && matches!(
                        report["code"].as_str(),
                        Some(
                            "portable_pattern_review_changed"
                                | "clone_pattern_preview_read_failed"
                                | "clone_pattern_preview_truncated"
                        )
                    )
            }
            STALE_LLD_INSTANCE | MISSING_LLD_PARENT => {
                status == StatusCode::CONFLICT
                    && matches!(
                        report["code"].as_str(),
                        Some("portable_lld_review_changed" | "portable_lld_identity_unavailable")
                    )
            }
            _ => false,
        };
        if rejected_before_journal {
            assert!(
                PublishJournal::new(app.storage.path().to_path_buf())
                    .entry(plan_id(&plan))
                    .is_err()
            );
        } else {
            assert_eq!(status, StatusCode::OK, "fault {fault}, {report}");
            let state = if matches!(fault, STALE_DASHBOARD | SHARED_TARGET) {
                "conflict"
            } else {
                "failed_before_send"
            };
            assert_eq!(report["state"], state, "fault {fault}, {report}");
            check_journal(app, plan_id(&plan), state, 0);
        }
        assert_eq!(proxy.writes(), sends);
    }
}

fn assert_append_readback<const COUNT: usize>(
    before: Value,
    mut after: Value,
    expected: [Value; COUNT],
) {
    let first_new = before["pages"][0]["widgets"]
        .as_array()
        .expect("existing widgets")
        .len();
    let mut assigned = BTreeSet::new();
    for page in before["pages"].as_array().expect("existing pages") {
        for widget in page["widgets"].as_array().expect("existing widgets") {
            assert!(assigned.insert(widget["widgetid"].as_str().expect("old ID").to_owned()));
        }
    }
    let widgets = after["pages"][0]["widgets"]
        .as_array_mut()
        .expect("appended rows");
    assert_eq!(widgets.len(), first_new + expected.len());
    for (actual, expected) in widgets[first_new..].iter_mut().zip(expected) {
        let id = actual
            .as_object_mut()
            .expect("widget row")
            .remove("widgetid")
            .expect("server ID");
        assert!(id.as_str().is_some_and(|id| is_zabbix_id(id)
            && !id.starts_with('0')
            && assigned.insert(id.to_owned())));
        let canonical =
            |widget: Value| canonical_document(&json!({"pages":[{"widgets":[widget]}]}));
        assert_eq!(canonical(actual.clone()), canonical(expected));
    }
    widgets.truncate(first_new);
    assert_eq!(after, before);
}
