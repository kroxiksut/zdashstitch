// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[path = "lab_clone_8_0/added_card.rs"]
mod added_card;
#[path = "lab_clone_8_0/fixed_graph.rs"]
mod fixed_graph;
#[path = "lab_clone_8_0/portable_fixed_update.rs"]
#[allow(clippy::expect_used)]
mod portable_fixed_update;
#[path = "lab_clone_8_0/replace_host.rs"]
mod replace_host;

struct Lab {
    upstream: reqwest::Url,
    client: reqwest::Client,
    title: String,
    source: String,
    sends: AtomicUsize,
    drop_response: AtomicBool,
    hide_copy: AtomicBool,
    stale: AtomicBool,
    role_revoked: AtomicBool,
    extended: Option<Value>,
    changed_evidence: AtomicUsize,
    fixed_update: std::sync::Mutex<Option<portable_fixed_update::ExpectedUpdate>>,
}

async fn proxy(
    State(lab): State<Arc<Lab>>,
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Response {
    let method = body["method"]
        .as_str()
        .unwrap_or_else(|| panic!("API method"));
    let dashboard_create = method == "dashboard.create";
    let dashboard_update = method == "dashboard.update";
    if let Some(fixture) = lab
        .extended
        .as_ref()
        .filter(|f| f["clickhouse_reference"] == true)
    {
        assert_ne!(
            method, "usermacro.get",
            "reference proof must not read macros"
        );
        assert!(body["params"].get("selectMacros").is_none());
        let lineage = fixture["reference_lineage"]
            .as_object()
            .unwrap_or_else(|| panic!("named ClickHouse lineages"));
        let check_chain = |slot: &str| {
            for field in ["host", "leaf", "master", "parent", "master_parent"] {
                let id = lineage.get(slot).and_then(|chain| chain[field].as_str());
                assert!(
                    id.is_some_and(|id| id != "0" && zdashstitch_zabbix::is_zabbix_id(id)),
                    "incomplete ClickHouse lineage {slot}.{field}"
                );
            }
        };
        check_chain("prior");
        let update = &fixture["portable_update"];
        if update.is_object() {
            check_chain("next");
            let prior = &fixture["reference_lineage"]["prior"];
            let next = &fixture["reference_lineage"]["next"];
            assert_eq!(prior["host"], update["old_hostid"]);
            assert_eq!(prior["leaf"], update["old_itemid"]);
            assert_eq!(next["host"], update["hostid"]);
            assert_eq!(next["leaf"], update["itemid"]);
        }
        let params = &body["params"];
        let nonempty_ids = |key| params[key].as_array().is_some_and(|ids| !ids.is_empty());
        let host_inventory = params["hostids"]
            .as_array()
            .is_some_and(|hosts| lineage.values().any(|chain| hosts.contains(&chain["host"])));
        if method == "host.get" {
            assert!(
                nonempty_ids("hostids")
                    || nonempty_ids("groupids")
                    || params == &json!({"output": ["hostid"], "limit": 1})
                    || params == &json!({"output": ["hostid", "host", "name", "status"]})
                    || params["search"]
                        .as_object()
                        .is_some_and(|search| !search.is_empty()),
                "unfiltered host inventory: output {:?}, limit {:?}",
                params["output"],
                params["limit"]
            );
            const HOST_FIELDS: &[&str] = &[
                "hostid",
                "host",
                "name",
                "status",
                "maintenance_status",
                "monitored_by",
                "proxyid",
                "proxy_groupid",
                "assigned_proxyid",
                "tls_connect",
            ];
            assert!(
                params["countOutput"] == true
                    || params["output"].as_array().is_some_and(|fields| fields
                        .iter()
                        .all(|field| HOST_FIELDS.iter().any(|name| field == *name)))
            );
            assert!(params.as_object().is_some_and(|params| params.iter().all(|(key, value)| {
                match key.as_str() {
                    "hostids" | "groupids" | "output" | "limit" | "countOutput"
                    | "search" | "searchByAny" | "searchWildcardsEnabled" | "sortfield" => true,
                    "selectParentTemplates" => matches!(value,
                        Value::Array(fields) if fields.iter().all(|field| field == "templateid" || field == "name")),
                    "selectHostGroups" => value == &json!(["name"]),
                    "selectInterfaces" if !host_inventory && nonempty_ids("hostids") => {
                        value == &json!(["interfaceid", "type", "useip", "ip", "dns", "port"])
                    }
                    _ => false,
                }
            })), "unexpected ClickHouse host selector");
        }
        if method == "item.get" {
            assert!(
                nonempty_ids("hostids")
                    || nonempty_ids("itemids")
                    || params == &json!({"output": ["itemid"], "limit": 1})
                    || params
                        == &json!({
                            "output": ["itemid", "hostid", "key_", "name", "value_type"], "limit": 1
                        }),
                "unfiltered item inventory: output {:?}, limit {:?}",
                params["output"],
                params["limit"]
            );
            let fields = params["output"].as_array();
            assert!(params["countOutput"] == true || fields.is_some());
            let forbidden = [
                "url",
                "query_fields",
                "headers",
                "http_proxy",
                "follow_redirects",
                "username",
                "password",
                "ssl_key_password",
                "posts",
                "authtype",
            ];
            assert!(fields.is_none_or(|fields| {
                fields
                    .iter()
                    .all(|field| !forbidden.iter().any(|name| field == *name))
            }));
            let references_requested = |keys: &[&str]| {
                params["itemids"].as_array().is_some_and(|ids| {
                    lineage
                        .values()
                        .any(|chain| keys.iter().any(|key| ids.contains(&chain[*key])))
                })
            };
            let exact_target = references_requested(&["leaf", "master"]);
            let exact_reference =
                exact_target || references_requested(&["parent", "master_parent"]);
            if exact_reference || host_inventory {
                assert!(
                    fields.is_none_or(|fields| fields.iter().all(|field| field != "name_resolved"))
                );
            }
            if host_inventory {
                const INVENTORY: &[&str] = &[
                    "itemid",
                    "hostid",
                    "key_",
                    "name",
                    "value_type",
                    "units",
                    "flags",
                    "templateid",
                    "status",
                    "state",
                ];
                let exact = params.get("filter").is_some();
                if exact {
                    assert_eq!(params["hostids"].as_array().map(Vec::len), Some(1));
                    assert_eq!(params["webitems"], true);
                    assert!(params["filter"].as_object().is_some_and(|filter| {
                        filter.len() == 1
                            && filter.iter().all(|(field, value)| {
                                matches!(field.as_str(), "key_" | "name")
                                    && value.as_str().is_some_and(|value| !value.is_empty())
                            })
                    }));
                    assert!(params["countOutput"] == true || params["limit"] == 3);
                    assert!(params.get("selectDiscoveryData").is_none());
                }
                assert!(
                    params["countOutput"] == true
                        || fields.is_some_and(|fields| {
                            fields
                                .iter()
                                .all(|field| INVENTORY.iter().any(|name| field == *name))
                        })
                );
                assert!(
                    params
                        .as_object()
                        .is_some_and(|params| params.iter().all(|(key, value)| {
                            match key.as_str() {
                                "hostids" | "output" | "webitems" | "sortfield" | "limit"
                                | "countOutput" => true,
                                "filter" => exact,
                                "selectDiscoveryData" if !exact => {
                                    value == &json!(["parent_itemid", "key_", "status"])
                                }
                                _ => false,
                            }
                        })),
                    "unexpected ClickHouse item inventory selector"
                );
            }
            // Source conversion can also read a shared template item by ID.
            // The chosen host rows and the exact publication lineage reads use
            // only identity metadata.
            if exact_target
                || (exact_reference
                    && (params["limit"] == 2
                        || lab
                            .fixed_update
                            .lock()
                            .unwrap_or_else(|_| panic!("Update scope"))
                            .is_some()))
            {
                let identity = [
                    "itemid",
                    "hostid",
                    "key_",
                    "units",
                    "value_type",
                    "status",
                    "state",
                    "flags",
                    "type",
                    "templateid",
                    "uuid",
                    "master_itemid",
                ];
                assert!(
                    params["countOutput"] == true
                        || fields.is_some_and(|fields| {
                            fields
                                .iter()
                                .all(|field| identity.iter().any(|name| field == *name))
                        }),
                    "unexpected ClickHouse identity output fields: {fields:?}"
                );
                assert!(
                    params
                        .as_object()
                        .is_some_and(|params| params.keys().all(|key| {
                            matches!(
                                key.as_str(),
                                "itemids" | "webitems" | "output" | "limit" | "countOutput"
                            )
                        }))
                );
            }
        }
    }
    let replace_fixture = lab
        .extended
        .as_ref()
        .filter(|fixture| fixture["replace_host"] == true);
    if dashboard_create {
        let params = &body["params"];
        assert!(
            params["name"]
                .as_str()
                .is_some_and(|name| name.starts_with(&lab.title))
        );
        assert!(params.get("dashboardid").is_none());
        let restoring = params["name"]
            .as_str()
            .is_some_and(|name| name.ends_with("HTTP restored"));
        match &lab.extended {
            Some(fixture) if restoring && fixture["super_admin"] == true => {
                assert_eq!(params["userid"], fixture["owner"]);
                assert_eq!(params["users"].as_array().map(Vec::len), Some(2));
                assert_eq!(params["userGroups"].as_array().map(Vec::len), Some(2));
            }
            _ => assert!(params.get("userid").is_none()),
        }
        let composite = lab
            .extended
            .as_ref()
            .is_some_and(|fixture| fixture.get("mode").is_some());
        assert_eq!(
            params["pages"].as_array().map(Vec::len),
            Some(
                if lab
                    .extended
                    .as_ref()
                    .is_some_and(|f| f["kept_pair"] == true && f.get("source_pages").is_none())
                    || (restoring && !composite)
                    || lab
                        .extended
                        .as_ref()
                        .is_some_and(|fixture| fixture["mode"] == "global-view")
                {
                    1
                } else {
                    2
                }
            )
        );
        for page in params["pages"]
            .as_array()
            .unwrap_or_else(|| panic!("pages"))
        {
            assert!(page.get("dashboard_pageid").is_none());
            for widget in page["widgets"]
                .as_array()
                .unwrap_or_else(|| panic!("widgets"))
            {
                assert!(widget.get("widgetid").is_none());
            }
        }
        if let Some(fixture) = lab.extended.as_ref().filter(|f| f["kept_pair"] == true) {
            if let Some(auto_start) = fixture.get("auto_start") {
                assert_eq!(params["auto_start"], *auto_start);
                assert_eq!(params["private"], 1);
                assert_eq!(params["users"], json!([]));
                assert_eq!(params["userGroups"], json!([]));
            }
            let widget_index = fixture["grow_widget_index"].as_u64().unwrap_or(0) as usize;
            let fields = params["pages"][0]["widgets"][widget_index]["fields"]
                .as_array()
                .unwrap_or_else(|| panic!("outgoing fields"));
            for (index, expected) in fixture["items"]
                .as_array()
                .unwrap_or_else(|| panic!("expected items"))
                .iter()
                .enumerate()
            {
                assert!(fields.iter().any(
                    |f| f["name"] == format!("ds.0.itemids.{index}") && f["value"] == *expected
                ));
            }
            if let Some(source_pages) = fixture.get("source_pages") {
                assert_eq!(fields.len(), 7);
                assert_eq!(
                    fields
                        .iter()
                        .filter(|f| f["name"] == "ds.0.color.2")
                        .count(),
                    1
                );
                let mut actual = params["pages"].clone();
                let mut expected = source_pages.clone();
                actual[0]["widgets"][widget_index]["fields"]
                    .as_array_mut()
                    .unwrap_or_else(|| panic!("grown fields"))
                    .retain(|f| {
                        !matches!(f["name"].as_str(), Some("ds.0.itemids.2" | "ds.0.color.2"))
                    });
                for pages in [&mut actual, &mut expected] {
                    pages[0]["widgets"][widget_index]["fields"]
                        .as_array_mut()
                        .unwrap_or_else(|| panic!("retained fields"))
                        .sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));
                }
                assert!(
                    actual == expected,
                    "dashboard.create changed retained content"
                );
            }
        }
        if let Some(fixture) = lab.extended.as_ref().filter(|f| f["two_growths"] == true) {
            assert_eq!(params["auto_start"], "0");
            assert_eq!(params["private"], 1);
            assert_eq!(params["users"], json!([]));
            assert_eq!(params["userGroups"], json!([]));
            let mut retained = params["pages"].clone();
            let mut source = fixture["source_pages"].clone();
            for (index, group) in fixture["growth_groups"]
                .as_array()
                .unwrap_or_else(|| panic!("two groups"))
                .iter()
                .enumerate()
            {
                let fields = retained[0]["widgets"][index]["fields"]
                    .as_array_mut()
                    .unwrap_or_else(|| panic!("grown fields"));
                assert_eq!(fields.len(), 7);
                for (slot, item) in group["items"]
                    .as_array()
                    .unwrap_or_else(|| panic!("ordered items"))
                    .iter()
                    .enumerate()
                {
                    assert!(
                        fields
                            .iter()
                            .any(|field| field["name"] == format!("ds.0.itemids.{slot}")
                                && field["value"] == *item)
                    );
                }
                assert!(fields.iter().any(|field| field["name"] == "ds.0.color.2"
                    && field["value"] == group["added_color"]));
                fields.retain(|field| {
                    !matches!(
                        field["name"].as_str(),
                        Some("ds.0.itemids.2" | "ds.0.color.2")
                    )
                });
                let source_fields = source[0]["widgets"][index]["fields"]
                    .as_array_mut()
                    .unwrap_or_else(|| panic!("retained fields"));
                for fields in [fields, source_fields] {
                    fields.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
                }
            }
            assert!(
                retained == source,
                "unchanged original pages and retained fields"
            );
        }
        lab.sends.fetch_add(1, Ordering::SeqCst);
    } else if dashboard_update && portable_fixed_update::check_write(&lab, &body["params"]) {
        lab.sends.fetch_add(1, Ordering::SeqCst);
    } else if dashboard_update {
        let fixture = replace_fixture.unwrap_or_else(|| panic!("no authorized update target"));
        let params = &body["params"];
        assert_eq!(params["dashboardid"], lab.source);
        assert!(params.as_object().is_some_and(|params| params.len() == 2));
        let pages = params["pages"]
            .as_array()
            .unwrap_or_else(|| panic!("pages"));
        assert_eq!(Some(pages.len() as u64), fixture["pages"].as_u64());
        for page in &pages[..2] {
            assert!(
                page["dashboard_pageid"]
                    .as_str()
                    .is_some_and(zdashstitch_zabbix::is_zabbix_id)
            );
            let widgets = page["widgets"]
                .as_array()
                .unwrap_or_else(|| panic!("widgets"));
            assert_eq!(widgets.len(), 2);
            assert!(widgets.iter().all(|widget| {
                widget["widgetid"]
                    .as_str()
                    .is_some_and(zdashstitch_zabbix::is_zabbix_id)
            }));
        }
        assert!(pages[2..].iter().all(|page| {
            page.as_object()
                .is_some_and(|page| page.len() == 1 && page.contains_key("dashboard_pageid"))
        }));
        lab.sends.fetch_add(1, Ordering::SeqCst);
    } else {
        assert!(
            zdashstitch_zabbix::read_only_allowlist().contains(&method),
            "unexpected method {method}"
        );
    }
    if method == "dashboard.get"
        && lab.hide_copy.load(Ordering::SeqCst)
        && (body["params"]["filter"]["name"].is_array()
            || (replace_fixture.is_some() && body["params"]["dashboardids"] == json!([lab.source]))
            || portable_fixed_update::is_target_read(&lab, &body["params"]))
    {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    let mut request = lab.client.post(lab.upstream.clone()).json(&body);
    if let Some(authorization) = headers.get(header::AUTHORIZATION) {
        request = request.header(header::AUTHORIZATION, authorization);
    }
    let mut envelope: Value = request
        .send()
        .await
        .unwrap_or_else(|_| panic!("lab API transport"))
        .json()
        .await
        .unwrap_or_else(|_| panic!("lab JSON-RPC envelope"));
    portable_fixed_update::observe_read(&lab, method, &body["params"], &mut envelope);
    if let Some(fixture) = lab
        .extended
        .as_ref()
        .filter(|f| f["clickhouse_reference"] == true)
        && method == "item.get"
        && let Some(rows) = envelope["result"].as_array_mut()
    {
        let prior = &fixture["reference_lineage"]["prior"];
        let next = &fixture["reference_lineage"]["next"];
        for item in rows {
            match lab.changed_evidence.load(Ordering::SeqCst) {
                106 if item["itemid"] == prior["leaf"] && item.get("master_itemid").is_some() => {
                    item["master_itemid"] = prior["master_parent"].clone();
                }
                107 if item["itemid"] == prior["master_parent"] && item.get("uuid").is_some() => {
                    item["uuid"] = json!("0123456789abcdef0123456789abcdef");
                }
                108 if item["itemid"] == prior["master_parent"] && item.get("hostid").is_some() => {
                    item["hostid"] = prior["host"].clone();
                }
                117 if item["itemid"] == next["leaf"] && item.get("master_itemid").is_some() => {
                    item["master_itemid"] = prior["master"].clone();
                }
                122 if item["itemid"] == next["master_parent"] && item.get("uuid").is_some() => {
                    item["uuid"] = json!("fedcba9876543210fedcba9876543210");
                }
                123 if item["itemid"] == next["master_parent"] && item.get("hostid").is_some() => {
                    item["hostid"] = next["host"].clone();
                }
                _ => {}
            }
        }
    }
    if let Some(fixture) = lab
        .extended
        .as_ref()
        .filter(|fixture| fixture["template_metrics"] == true)
        && method == "item.get"
        && body["params"]["output"] == json!(["itemid", "hostid", "templateid", "uuid"])
        && let Some(rows) = envelope["result"].as_array_mut()
        && let Some(item) = rows
            .iter_mut()
            .find(|item| item["itemid"] == fixture["portable_items"][0]["source"])
    {
        match lab.changed_evidence.load(Ordering::SeqCst) {
            103 => item["hostid"] = fixture["portable_items"][1]["host"].clone(),
            104 => item["templateid"] = fixture["http_parent"].clone(),
            _ => {}
        }
    }
    if lab.changed_evidence.load(Ordering::SeqCst) == 105
        && method == "host.get"
        && body["params"]["selectParentTemplates"] == json!(["templateid"])
        && let Some(hosts) = envelope["result"].as_array_mut()
    {
        for host in hosts {
            host["monitored_by"] = json!("2");
        }
    }
    if let Some(fixture) = lab
        .extended
        .as_ref()
        .filter(|fixture| fixture["portable_fixed"] == true)
        && method == "item.get"
        && body["params"]["itemids"].is_array()
        && body["params"]["selectPreprocessing"] == json!(["type"])
        && let Some(rows) = envelope["result"].as_array_mut()
        && let Some(item) = rows
            .iter_mut()
            .find(|item| item["itemid"] == fixture["portable_items"][0]["target"])
    {
        match lab.changed_evidence.load(Ordering::SeqCst) {
            101 => {
                item["hostid"] = fixture["portable_hosts"]
                    .get(
                        fixture["portable_items"][1]["host"]
                            .as_str()
                            .unwrap_or_default(),
                    )
                    .cloned()
                    .unwrap_or(Value::Null)
            }
            102 => item["units"] = json!("synthetic-inconsistent-units"),
            _ => {}
        }
    }
    if method == "dashboard.get"
        && lab
            .extended
            .as_ref()
            .is_some_and(|fixture| fixture["portable_fixed"] == true)
        && body["params"]["filter"]["name"] == json!([format!("{} HTTP portable fixed", lab.title)])
        && let Some(dashboards) = envelope["result"].as_array_mut()
    {
        for dashboard in dashboards {
            if let Some(widgets) = dashboard["pages"][0]["widgets"].as_array_mut() {
                widgets.reverse();
            }
        }
    }
    if (dashboard_create || dashboard_update) && lab.drop_response.swap(false, Ordering::SeqCst) {
        assert_eq!(
            envelope["result"]["dashboardids"].as_array().map(Vec::len),
            Some(1)
        );
        lab.hide_copy.store(true, Ordering::SeqCst);
        return StatusCode::BAD_GATEWAY.into_response();
    }
    if method == "dashboard.get"
        && lab.stale.load(Ordering::SeqCst)
        && (body["params"]["dashboardids"] == json!([lab.source])
            || lab.extended.as_ref().is_some_and(|fixture| {
                body["params"]["dashboardids"] == json!([fixture["simple"]])
            }))
        && let Some(source) = envelope["result"]
            .as_array_mut()
            .and_then(|rows| rows.first_mut())
    {
        if lab
            .extended
            .as_ref()
            .is_some_and(|fixture| body["params"]["dashboardids"] == json!([fixture["simple"]]))
        {
            source["private"] = json!("0");
        } else if lab
            .extended
            .as_ref()
            .is_some_and(|fixture| fixture.get("source_pages").is_some())
            && let Some(second_page) = source["pages"]
                .as_array_mut()
                .and_then(|pages| pages.get_mut(1))
        {
            second_page["name"] = json!("Changed second page observation");
        } else {
            source["name"] = json!("Changed source observation");
        }
    }
    if method == "role.get" && lab.role_revoked.load(Ordering::SeqCst) {
        for row in envelope["result"].as_array_mut().into_iter().flatten() {
            row["rules"]["api.access"] = json!("0");
        }
    }
    if let Some(fixture) = &lab.extended {
        match (lab.changed_evidence.load(Ordering::SeqCst), method) {
            (60 | 61, "item.get") if body["params"]["selectPreprocessing"].is_array() => {
                let dependent = fixture["dependent_top"] == true;
                let item = if dependent {
                    &fixture["dependent_chain"]["middle"]
                } else {
                    &fixture["top_column_target"]
                };
                if let Some(row) = envelope["result"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .find(|row| row["itemid"] == *item)
                    && lab.changed_evidence.fetch_add(1, Ordering::SeqCst) == 61
                {
                    if dependent {
                        row["preprocessing"][0]["params"] = json!("$.changed");
                    } else {
                        row["units"] = json!("ms");
                    }
                }
            }
            (52, "item.get")
                if fixture["ambiguous_item"].is_string()
                    && body["params"]["hostids"][0] == fixture["new_host"] =>
            {
                for row in envelope["result"].as_array_mut().into_iter().flatten() {
                    if row["itemid"] == fixture["ambiguous_item"] {
                        row["key_"] = fixture["ambiguous_key"].clone();
                    }
                }
            }
            (41, "item.get")
                if matches!(
                    fixture["mode"].as_str(),
                    Some("added-card" | "added-widgets" | "global-view")
                ) =>
            {
                if let Some(rows) = envelope["result"].as_array_mut() {
                    rows.retain(|row| row["itemid"] != fixture["added_item"]);
                }
            }
            (42, "host.get")
                if matches!(
                    fixture["mode"].as_str(),
                    Some("added-card" | "added-widgets" | "global-view")
                ) =>
            {
                if let Some(rows) = envelope["result"].as_array_mut() {
                    rows.retain(|row| row["hostid"] != fixture["added_host"]);
                }
            }
            (43, "item.get")
                if matches!(
                    fixture["mode"].as_str(),
                    Some("added-widgets" | "global-view")
                ) =>
            {
                if let Some(rows) = envelope["result"].as_array_mut() {
                    rows.retain(|row| row["itemid"] != fixture["graph_rows"][1]["itemid"]);
                }
            }
            (44, "host.get")
                if matches!(
                    fixture["mode"].as_str(),
                    Some("added-widgets" | "global-view")
                ) =>
            {
                if let Some(rows) = envelope["result"].as_array_mut() {
                    rows.retain(|row| row["hostid"] != fixture["graph_rows"][1]["hostid"]);
                }
            }
            (45 | 46, "item.get") if fixture["mode"] == "global-view" => {
                let id = if lab.changed_evidence.load(Ordering::SeqCst) == 45 {
                    &fixture["top_item"]
                } else {
                    &fixture["masked_graph_item"]
                };
                if let Some(rows) = envelope["result"].as_array_mut() {
                    rows.retain(|row| row["itemid"] != *id);
                }
            }
            (47, "host.get") if fixture["mode"] == "global-view" => {
                for row in envelope["result"].as_array_mut().into_iter().flatten() {
                    if row["hostid"] == fixture["base_host"] {
                        row["status"] = json!("1");
                    }
                }
            }
            (48, "dashboard.get") if fixture["mode"] == "global-view" => {
                for row in envelope["result"].as_array_mut().into_iter().flatten() {
                    if row["dashboardid"] != lab.source
                        && row["name"].as_str().is_some_and(|name| {
                            name.starts_with(&lab.title) && name.ends_with("HTTP restored")
                        })
                        && let Some(widgets) = row["pages"][0]["widgets"].as_array_mut()
                    {
                        widgets.reverse();
                    }
                }
            }
            (24, "dashboard.get")
                if fixture.get("source_pages").is_some()
                    && body["params"]["dashboardids"] == json!([lab.source])
                    && body["params"]["selectPages"] == "extend" =>
            {
                if let Some(source) = envelope["result"]
                    .as_array_mut()
                    .and_then(|rows| rows.first_mut())
                {
                    source["pages"][1]["widgets"][0]["type"] = json!("synthetic_unknown");
                }
            }
            (21..=23, "item.get") if fixture["kept_pair"] == true => {
                let index = lab.changed_evidence.load(Ordering::SeqCst) - 21;
                for row in envelope["result"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .filter(|row| row["itemid"] == fixture["items"][index])
                {
                    row["status"] = json!("1");
                }
            }
            (change @ 25..=29, "item.get") if fixture.get("neighbor_item").is_some() => {
                let id = if change <= 27 {
                    &fixture["items"][2]
                } else {
                    &fixture["neighbor_item"]
                };
                if let Some(items) = envelope["result"].as_array_mut() {
                    if matches!(change, 25 | 28) {
                        items.retain(|item| item["itemid"] != *id);
                    } else if let Some(item) = items.iter_mut().find(|item| item["itemid"] == *id) {
                        let (field, observed) = match change {
                            26 | 29 => ("units", "changed unit"),
                            _ => ("value_type", "0"),
                        };
                        item[field] = json!(observed);
                    }
                }
            }
            (change @ 30..=37, "item.get") if fixture["two_growths"] == true => {
                let slot = (change - 30).min(5);
                let id = &fixture["growth_groups"][slot / 3]["items"][slot % 3];
                if let Some(rows) = envelope["result"].as_array_mut() {
                    if change == 36 {
                        rows.retain(|row| row["itemid"] != *id);
                    } else if let Some(row) = rows.iter_mut().find(|row| row["itemid"] == *id) {
                        if change == 37 {
                            row["units"] = json!("changed unit");
                        } else {
                            row["status"] = json!("1");
                        }
                    }
                }
            }
            (1 | 9, "item.get")
                if body["params"]["selectDiscoveryData"]
                    .as_array()
                    .is_some_and(|fields| fields.contains(&json!("status"))) =>
            {
                for item in envelope["result"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .filter(|item| {
                        let changed = lab.changed_evidence.load(Ordering::SeqCst);
                        if changed == 9 {
                            item["itemid"] == fixture["target_items"][2]
                        } else {
                            item["itemid"] == fixture["lld_target"]
                                || item["itemid"] == fixture["target_items"][1]
                        }
                    })
                {
                    item["discoveryData"]["status"] = json!("1");
                }
            }
            (2, "item.get") if !body["params"]["search"]["name_resolved"].is_null() => {
                for item in envelope["result"]
                    .as_array_mut()
                    .into_iter()
                    .flatten()
                    .filter(|item| item["hostid"] == fixture["external"])
                {
                    item["name_resolved"] = json!("Changed external match");
                }
            }
            (3, "apiinfo.version") => envelope["result"] = json!("8.0.1"),
            (4, "user.checkAuthentication") if envelope["result"].is_object() => {
                envelope["result"]["userid"] = json!("999999999");
            }
            (5, "dashboard.get") if body["params"]["editable"] == true => {
                envelope["result"] = json!([])
            }
            (6, "host.get") if body["params"]["countOutput"] == true => {
                let old = envelope["result"]
                    .as_str()
                    .and_then(|count| count.parse::<u32>().ok())
                    .unwrap_or_else(|| panic!("host count evidence"));
                envelope["result"] = json!((old + 1).to_string());
            }
            (7, "host.get") if body["params"]["limit"] == 501 => {
                envelope["result"] = json!((1..=501).map(|index| json!({
                    "hostid":format!("9000{index}"),"host":"Over-limit synthetic","name":"Over-limit synthetic"
                })).collect::<Vec<_>>());
            }
            (8, "item.get") => {
                if let Some(items) = envelope["result"].as_array_mut() {
                    items.retain(|item| item["itemid"] != fixture["ordinary_item"]);
                }
            }
            (10, "item.get") if body["params"]["countOutput"] == true => {
                let count = envelope["result"]
                    .as_str()
                    .and_then(|count| count.parse::<u32>().ok())
                    .unwrap_or_else(|| panic!("item count evidence"));
                envelope["result"] = json!((count + 1).to_string());
            }
            (11, "item.get") if body["params"]["selectDiscoveryData"].is_array() => {
                lab.role_revoked.store(true, Ordering::SeqCst);
            }
            (13, "item.get") if body["params"]["selectDiscoveryData"].is_array() => {
                lab.changed_evidence.store(14, Ordering::SeqCst);
            }
            (14, "user.checkAuthentication") if envelope["result"].is_object() => {
                envelope["result"]["username"] = json!("Renamed synthetic account");
            }
            (12, "item.get") => {
                for item in envelope["result"].as_array_mut().into_iter().flatten() {
                    if item["itemid"] == fixture["lld_target"] {
                        item["status"] = json!("1");
                    }
                }
            }
            _ => {}
        }
    }
    Json(envelope).into_response()
}

fn env(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("missing lab setting {name}"))
}

async fn restart(app: &mut App, connection: &str) {
    let handle = ConnectionsHandle::new(ConnectionService::new(
        app._config.path().join("config"),
        Box::new(MemoryCredentialStore::default()),
    ));
    let initial = LocalSecurity::initialize(PORT).unwrap_or_else(|_| panic!("new local session"));
    let drafts = DraftsHandle::at(app.storage.path().to_path_buf());
    let api = connections::routes(handle.clone())
        .merge(routes(handle.clone(), drafts.clone()))
        .merge(super::super::publication_routes(
            handle.clone(),
            drafts,
            Arc::new(super::super::PlanRegistry::default()),
        ));
    app.router = build_router_with_api("missing-ui", initial.security, api);
    app.connections = handle;
    app.enter(&initial.code).await;
    let (status, profile) = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/connect"),
            Some(json!({"secret":env("ZDS_CLONE_PASSWORD")})),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "read-only reconnect: {}",
        profile["code"]
    );
    assert_eq!(profile["profile"]["mode"], "read_only");
}

fn growth_sample<'a>(setup: &'a Value, fixture: &Value) -> &'a Value {
    setup["growth_samples"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|sample| {
            sample["hostid"] == fixture["grow_source"]
                && fixture.get("grow_widget_index").is_none_or(|index| {
                    sample["field"]["widget"]["page_index"] == 0
                        && sample["field"]["widget"]["widget_index"] == *index
                })
        })
        .unwrap_or_else(|| panic!("two-row Graph growth sample"))
}

async fn save_growth(app: &App, path: &str, name: &str, fixture: &Value) -> Value {
    let (status, setup) = app.call("GET", path, None).await;
    assert_eq!(status, StatusCode::OK, "clone setup: {}", setup["code"]);
    let sample = growth_sample(&setup, fixture);
    let mut setup_input = json!({
        "revision":setup["revision"], "source_fingerprint":setup["source_fingerprint"],
        "name":name,"hosts":fixture["mapping"],
        "growth":{"sample":sample["field"],"target_hostid":fixture["grow_target"]},
    });
    if fixture.get("lld_target").is_some() {
        let (status, review) = app
            .call(
                "POST",
                &format!("{path}/review-bindings"),
                Some(setup_input.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "LLD candidates: {}", review["code"]);
        let [row] = review["lld_rows"].as_array().map_or(&[][..], Vec::as_slice) else {
            panic!("one manually selected LLD candidate");
        };
        assert!(row["candidates"].as_array().is_some_and(|candidates| {
            candidates
                .iter()
                .any(|item| item["itemid"] == fixture["lld_target"])
        }));
        setup_input["lld_choices"] = json!([{
            "field":row["field"],"slot_id":row["slot_id"],"itemid":fixture["lld_target"],"fingerprint":row["fingerprint"]
        }]);
        if fixture["super_admin"] == true {
            let mut decisions = vec![];
            for mask in setup["patterns"].as_array().into_iter().flatten() {
                let field_name = mask["field"]["field_name"].as_str().unwrap_or_default();
                let target_pattern = match field_name {
                    "ds.0.hosts.0" => &fixture["target_names"][0],
                    "ds.0.hosts.1" => &fixture["target_names"][1],
                    "ds.0.items.0" => &fixture["item_mask"],
                    _ => panic!("unexpected mask field"),
                };
                let (status, preview) = app.call("POST", &format!("{path}/preview-pattern"),
                    Some(json!({"setup":setup_input,"field":mask["field"],"target_pattern":target_pattern}))).await;
                assert_eq!(status, StatusCode::OK, "mask review: {}", preview["code"]);
                assert_eq!(preview["truncated"], false);
                if field_name == "ds.0.items.0" {
                    assert!(
                        preview["matches"]
                            .as_array()
                            .is_some_and(|rows| rows.iter().any(|row| row["outside"] == true))
                    );
                }
                decisions.push(json!({"field":mask["field"],"decision":{"action":"replace",
                    "target_pattern":target_pattern,"fingerprint":preview["fingerprint"],"acknowledge_visible_outside":true}}));
            }
            assert_eq!(decisions.len(), 3);
            setup_input["pattern_choices"] = json!(decisions);
        }
    }
    let (status, growth) = app
        .call(
            "POST",
            &format!("{path}/preview-growth"),
            Some(setup_input.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "clone growth: {}", growth["code"]);
    assert_eq!(growth["after"].as_array().map(Vec::len), Some(3));
    if fixture.get("source_pages").is_some() {
        assert_eq!(growth["before"].as_array().map(Vec::len), Some(2));
        assert_eq!(growth["after"][0], growth["before"][0]);
        assert_eq!(growth["after"][1], growth["before"][1]);
    }
    setup_input["growth_fingerprint"] = growth["fingerprint"].clone();
    let (status, branch) = app.call("POST", path, Some(setup_input)).await;
    assert_eq!(status, StatusCode::OK, "clone save: {}", branch["code"]);
    branch
}

async fn stage(app: &App, path: &str, name: &str, fixture: &Value) -> (String, Value) {
    let branch = save_growth(app, path, name, fixture).await;
    assert!(
        branch["blocked"].is_null(),
        "clone blocked: {}",
        branch["blocked"]
    );
    assert_eq!(branch["missing_contracts"], json!([]));
    let id = branch["clone_id"]
        .as_str()
        .unwrap_or_else(|| panic!("saved clone identifier"));
    (format!("{path}/{id}/plan"), branch["kept_digest"].clone())
}

#[derive(Clone, Copy)]
enum FixtureKind {
    Basic,
    Extended,
    Composite,
    MultiWorkcopy,
    ReplaceHost,
    KeptPair,
    KeptPairMultipage,
    KeptPairIndependent,
    KeptPairTwoGrowths,
}

async fn connect_lab(
    kind: FixtureKind,
) -> (
    App,
    Arc<Lab>,
    tokio::task::JoinHandle<std::io::Result<()>>,
    String,
    Value,
) {
    let (ack, title_prefix) = match kind {
        FixtureKind::Extended => (
            "exact-8.0.0-extended-clone-fixture",
            "ZDashstitch Clone Extended ",
        ),
        FixtureKind::KeptPair => ("exact-8.0.0-kept-pair-fixture", "ZDashstitch Keep Pair "),
        FixtureKind::KeptPairMultipage => (
            "exact-8.0.0-kept-pair-multipage-fixture",
            "ZDashstitch Keep Multipage ",
        ),
        FixtureKind::KeptPairIndependent => (
            "exact-8.0.0-kept-pair-independent-fixture",
            "ZDashstitch Keep Independent ",
        ),
        FixtureKind::KeptPairTwoGrowths => (
            "exact-8.0.0-kept-pair-two-growths-fixture",
            "ZDashstitch Keep Two Growths ",
        ),
        FixtureKind::Basic => ("exact-8.0.0-clone-fixture", "ZDashstitch clone 8.0 "),
        FixtureKind::Composite => (
            "exact-8.0.0-composite-fixture",
            "ZDashstitch Composite Clone ",
        ),
        FixtureKind::MultiWorkcopy => (
            "exact-8.0.0-workcopy-multi-fixture",
            "ZDashstitch Workcopy Multi ",
        ),
        FixtureKind::ReplaceHost => ("exact-8.0.0-replace-host-fixture", "ZDashstitch Z80-P2-03 "),
    };
    assert_eq!(env("ZDS_CLONE_ACK"), ack);
    let upstream =
        reqwest::Url::parse(&env("ZDS_CLONE_URL")).unwrap_or_else(|_| panic!("lab loopback URL"));
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    assert!(upstream.username().is_empty() && upstream.password().is_none());
    assert_eq!(upstream.path(), "/zabbix/api_jsonrpc.php");
    let fixture: Value =
        serde_json::from_str(&env("ZDS_CLONE_FIXTURE")).unwrap_or_else(|_| panic!("lab fixture"));
    let title = fixture["title"]
        .as_str()
        .unwrap_or_else(|| panic!("lab title"))
        .to_owned();
    assert!(title.starts_with(title_prefix));
    let source = fixture["source"]
        .as_str()
        .unwrap_or_else(|| panic!("lab source"))
        .to_owned();
    assert!(zdashstitch_zabbix::is_zabbix_id(&source));
    let lab = Arc::new(Lab {
        upstream,
        client: reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap_or_else(|_| panic!("lab HTTP client")),
        title: title.clone(),
        source: source.clone(),
        sends: AtomicUsize::new(0),
        drop_response: AtomicBool::new(false),
        hide_copy: AtomicBool::new(false),
        stale: AtomicBool::new(false),
        role_revoked: AtomicBool::new(false),
        extended: (!matches!(kind, FixtureKind::Basic)).then(|| fixture.clone()),
        changed_evidence: AtomicUsize::new(0),
        fixed_update: std::sync::Mutex::new(None),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|_| panic!("proxy listener"));
    let address = format!(
        "http://{}/zabbix",
        listener
            .local_addr()
            .unwrap_or_else(|_| panic!("proxy port"))
    );
    let proxy = Router::new()
        .route("/zabbix/api_jsonrpc.php", post(proxy))
        .with_state(lab.clone());
    let proxy_task = tokio::spawn(async move { axum::serve(listener, proxy).await });
    let app = App::start(default_script()).await;
    let (status, profile) = app.call("POST", "/api/connections", Some(json!({
        "name":"Zabbix 8.0.0 Clone laboratory", "address":address,
        "auth":{"method":"password","username":env("ZDS_CLONE_USER")}, "trust":{"kind":"system"}
    }))).await;
    assert_eq!(status, StatusCode::CREATED);
    let connection = profile["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("connection identifier"))
        .to_owned();
    let prefix = format!("/api/connections/{connection}");
    let (status, response) = app
        .call(
            "POST",
            &format!("{prefix}/connect"),
            Some(json!({"secret":env("ZDS_CLONE_PASSWORD")})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "connect: {}", response["code"]);
    assert_eq!(
        response["profile"]["mode"],
        "read_only",
        "connection checks: {:?}",
        response["report"]["steps"].as_array().map(|steps| steps
            .iter()
            .filter_map(|step| step["code"].as_str())
            .collect::<Vec<_>>())
    );
    (app, lab, proxy_task, connection, fixture)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a dedicated, explicitly authorized Zabbix 8.0.0 full Clone fixture"]
async fn lab_z80_clone_http() {
    let (mut app, lab, proxy_task, connection, fixture) = connect_lab(FixtureKind::Basic).await;
    let connection = connection.as_str();
    let title = &lab.title;
    let source = &lab.source;
    let super_admin = fixture["super_admin"] == true;
    let prefix = format!("/api/connections/{connection}");
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{source}/import"),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import: {}", imported["code"]);
    let local = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("source workcopy"));
    let path = format!("/api/drafts/{local}/clone");
    let confirm = format!("/api/drafts/{local}/publication/confirm");
    let (private_path, kept) = stage(&app, &path, &format!("{title} HTTP private"), &fixture).await;
    let private_input = json!({"kept_digest":kept,"copy_source_access":false});
    assert_ne!(
        app.call("POST", &private_path, Some(private_input.clone()))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    assert_eq!(
        app.call(
            "POST",
            &format!("{prefix}/enable-writes"),
            Some(json!({"confirmed":true}))
        )
        .await
        .0,
        StatusCode::OK
    );
    let (status, plan) = app
        .call("POST", &private_path, Some(private_input.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "private plan: {}", plan["code"]);
    assert!(plan["access"].is_null());
    let confirmation = |plan: &Value, kept: &Value, ack| {
        json!({
            "handle":plan["handle"], "plan_id":plan["plan_id"],"name":plan["name"],
            "kept_digest":kept,"confirmed":true,"acknowledge_public_access":ack
        })
    };
    if !super_admin {
        lab.stale.store(true, Ordering::SeqCst);
        let (_, stale) = app
            .call("POST", &confirm, Some(confirmation(&plan, &kept, false)))
            .await;
        lab.stale.store(false, Ordering::SeqCst);
        assert_eq!(stale["invalidated"], "source_changed");
        let (status, role_plan) = app
            .call("POST", &private_path, Some(private_input.clone()))
            .await;
        assert_eq!(status, StatusCode::OK, "role plan: {}", role_plan["code"]);
        lab.role_revoked.store(true, Ordering::SeqCst);
        let (_, denied) = app
            .call(
                "POST",
                &confirm,
                Some(confirmation(&role_plan, &kept, false)),
            )
            .await;
        lab.role_revoked.store(false, Ordering::SeqCst);
        assert_ne!(denied["sent"], true);
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    }
    let (_, plan) = app.call("POST", &private_path, Some(private_input)).await;
    let body = confirmation(&plan, &kept, false);
    let (_, verified) = app.call("POST", &confirm, Some(body.clone())).await;
    assert_eq!(
        verified["state"], "verified",
        "private create code: {}",
        verified["code"]
    );
    assert!(verified["record_error"].is_null());
    assert_eq!(verified["clone_source_check"], "current");
    assert_eq!(
        app.call("POST", &confirm, Some(body)).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);

    let (sharing_path, kept) = stage(&app, &path, &format!("{title} HTTP sharing"), &fixture).await;
    let sharing_input = json!({"kept_digest":kept});
    let (status, plan) = app
        .call("POST", &sharing_path, Some(sharing_input.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "sharing plan: {}", plan["code"]);
    assert_eq!(plan["access_visible_only"], !super_admin);
    assert_eq!(plan["access"]["private"], false);
    assert_eq!(
        plan["access"]["users"].as_array().map(Vec::len),
        Some(if super_admin { 2 } else { 1 })
    );
    assert_eq!(
        plan["access"]["groups"].as_array().map(Vec::len),
        Some(if super_admin { 2 } else { 1 })
    );
    assert_eq!(
        app.call("POST", &confirm, Some(confirmation(&plan, &kept, false)))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    let (status, plan) = app.call("POST", &sharing_path, Some(sharing_input)).await;
    assert_eq!(status, StatusCode::OK, "sharing replan: {}", plan["code"]);
    lab.drop_response.store(true, Ordering::SeqCst);
    let body = confirmation(&plan, &kept, true);
    let (_, unknown) = app.call("POST", &confirm, Some(body.clone())).await;
    assert_eq!(unknown["state"], "unknown_outcome");
    assert_eq!(
        app.call("POST", &confirm, Some(body)).await.0,
        StatusCode::NOT_FOUND
    );
    lab.hide_copy.store(false, Ordering::SeqCst);
    restart(&mut app, connection).await;
    let operation = plan["plan_id"]
        .as_str()
        .unwrap_or_else(|| panic!("operation ID"));
    let reconcile = format!("/api/publication/journal/{operation}/reconcile");
    for attempt in 0..2 {
        let (status, recovered) = app.call("POST", &reconcile, Some(json!({}))).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "reconciliation: {}",
            recovered["code"]
        );
        assert_eq!(recovered["state"], "reconciled_verified");
        assert!(recovered["record_error"].is_null());
        if attempt == 0 {
            assert_eq!(recovered["clone_source_check"], "current");
        }
    }
    let path = format!("{}/comparison", sharing_path.trim_end_matches("/plan"));
    let (status, comparison) = app.call("GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "comparison: {}", comparison["code"]);
    assert_eq!(comparison["observation"], "verified_read_back");
    assert_eq!(comparison["access"][1], comparison["access"][2]);
    assert_eq!(comparison["access"][1]["private"], false);
    assert_eq!(lab.sends.load(Ordering::SeqCst), 2);
    proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires dedicated 8.0.0 LLD, dynamic mask and owner-sharing laboratory fixtures"]
async fn lab_z80_extended_clone_http() {
    let (mut app, lab, proxy_task, connection, fixture) = connect_lab(FixtureKind::Extended).await;
    let title = &lab.title;
    let super_admin = fixture["super_admin"] == true;
    let enable = format!("/api/connections/{connection}/enable-writes");
    let admit = async |app: &App| {
        let (status, response) = app
            .call("POST", &enable, Some(json!({"confirmed":true})))
            .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "enable writes: {}",
            response["code"]
        );
    };
    let import = async |app: &App, source: &Value| {
        let source = source
            .as_str()
            .unwrap_or_else(|| panic!("source fixture ID"));
        let (status, imported) = app
            .call(
                "POST",
                &format!("/api/server/{connection}/dashboards/{source}/import"),
                Some(json!({"scope":"dashboard"})),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "import: {}", imported["code"]);
        imported["local_id"]
            .as_str()
            .unwrap_or_else(|| panic!("workcopy ID"))
            .to_owned()
    };
    let clone_local = import(&app, &fixture["source"]).await;
    let clone_path = format!("/api/drafts/{clone_local}/clone");
    let clone_confirm = format!("/api/drafts/{clone_local}/publication/confirm");
    let (plan_path, digest) = stage(
        &app,
        &clone_path,
        &format!("{title} HTTP extended"),
        &fixture,
    )
    .await;
    let request = json!({"kept_digest":digest,"copy_source_access":false});
    assert_ne!(
        app.call("POST", &plan_path, Some(request.clone())).await.0,
        StatusCode::OK
    );
    admit(&app).await;
    if fixture["over_cap"] == true {
        let (status, blocked) = app.call("POST", &plan_path, Some(request)).await;
        assert_ne!(
            status,
            StatusCode::OK,
            "51 rows must exceed the renderer bound"
        );
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        assert_eq!(blocked["code"], "write_contract_unverified");
        proxy_task.abort();
        return;
    }
    let plan = async |app: &App, url: &str, input: Value| {
        let (status, response) = app.call("POST", url, Some(input)).await;
        assert_eq!(status, StatusCode::OK, "plan: {}", response["code"]);
        response
    };
    let clone_body = |plan: &Value, digest: Value| {
        json!({
            "handle":plan["handle"],"plan_id":plan["plan_id"],"name":plan["name"],"kept_digest":digest,"confirmed":true
        })
    };
    for variant in [1, 2, 3, 4, 6, 7] {
        if matches!(variant, 2 | 6 | 7) && !super_admin {
            continue;
        }
        let held = plan(&app, &plan_path, request.clone()).await;
        lab.changed_evidence.store(variant, Ordering::SeqCst);
        let (_, refused) = app
            .call(
                "POST",
                &clone_confirm,
                Some(clone_body(&held, digest.clone())),
            )
            .await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
        assert_ne!(refused["sent"], true);
        assert_eq!(
            lab.sends.load(Ordering::SeqCst),
            0,
            "stale evidence variant {variant}"
        );
    }
    let held = plan(&app, &plan_path, request.clone()).await;
    lab.role_revoked.store(true, Ordering::SeqCst);
    let (_, refused) = app
        .call(
            "POST",
            &clone_confirm,
            Some(clone_body(&held, digest.clone())),
        )
        .await;
    lab.role_revoked.store(false, Ordering::SeqCst);
    assert_ne!(refused["sent"], true);
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);

    let held = plan(&app, &plan_path, request).await;
    let body = clone_body(&held, digest);
    let (_, verified) = app.call("POST", &clone_confirm, Some(body.clone())).await;
    assert_eq!(
        verified["state"], "verified",
        "Clone evidence: {}",
        verified["evidence"]
    );
    assert_eq!(verified["clone_source_check"], "current");
    assert_eq!(
        app.call("POST", &clone_confirm, Some(body)).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);

    let (lost_path, digest) = stage(
        &app,
        &clone_path,
        &format!("{title} HTTP extended lost"),
        &fixture,
    )
    .await;
    let held = plan(
        &app,
        &lost_path,
        json!({"kept_digest":digest,"copy_source_access":false}),
    )
    .await;
    lab.drop_response.store(true, Ordering::SeqCst);
    let (_, unknown) = app
        .call("POST", &clone_confirm, Some(clone_body(&held, digest)))
        .await;
    assert_eq!(unknown["state"], "unknown_outcome");
    lab.hide_copy.store(false, Ordering::SeqCst);
    restart(&mut app, &connection).await;
    let reconcile = async |app: &App, operation: &Value| {
        let operation = operation.as_str().unwrap_or_else(|| panic!("journal ID"));
        let (status, result) = app
            .call(
                "POST",
                &format!("/api/publication/journal/{operation}/reconcile"),
                Some(json!({})),
            )
            .await;
        assert_eq!(
            status,
            StatusCode::OK,
            "read-only recovery: {}",
            result["code"]
        );
        assert_eq!(
            result["state"], "reconciled_verified",
            "read-only recovery: {}",
            result["evidence"]
        );
        assert!(result["record_error"].is_null());
    };
    reconcile(&app, &held["plan_id"]).await;
    assert_eq!(lab.sends.load(Ordering::SeqCst), 2);

    let copy_local = import(&app, &fixture["simple"]).await;
    let copy_path = format!("/api/drafts/{copy_local}/publication");
    let (status, mut input) = app
        .call("GET", &format!("{copy_path}/copy-source"), None)
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "saved snapshot revision: {}",
        input["code"]
    );
    input["action"] = json!("save_as_copy");
    input["name"] = json!(format!("{title} HTTP restored"));
    input["restore_source_access"] = json!(true);
    admit(&app).await;
    let url = format!("{copy_path}/plan");
    let confirm = format!("{copy_path}/confirm");
    let restore_body = |held: &Value| {
        json!({
            "handle":held["handle"],"plan_id":held["plan"]["plan_id"],"name":input["name"],"confirmed":true
        })
    };
    let held = plan(&app, &url, input.clone()).await;
    assert_eq!(held["plan"]["access_visible_only"], !super_admin);
    assert_eq!(
        &held["plan"]["access"]["owner"],
        if super_admin {
            &fixture["owner"]
        } else {
            &fixture["actor"]
        }
    );
    assert_eq!(
        held["plan"]["access"]["users"].as_array().map(Vec::len),
        Some(if super_admin { 2 } else { 1 })
    );
    lab.stale.store(true, Ordering::SeqCst);
    let (_, refused) = app.call("POST", &confirm, Some(restore_body(&held))).await;
    lab.stale.store(false, Ordering::SeqCst);
    assert_ne!(refused["sent"], true);
    if super_admin {
        let held = plan(&app, &url, input.clone()).await;
        lab.changed_evidence.store(5, Ordering::SeqCst);
        let (_, refused) = app.call("POST", &confirm, Some(restore_body(&held))).await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
        assert_ne!(refused["sent"], true);
    }
    assert_eq!(lab.sends.load(Ordering::SeqCst), 2);
    let held = plan(&app, &url, input.clone()).await;
    lab.drop_response.store(true, Ordering::SeqCst);
    let body = restore_body(&held);
    let (_, unknown) = app.call("POST", &confirm, Some(body.clone())).await;
    assert_eq!(unknown["state"], "unknown_outcome");
    assert_eq!(
        app.call("POST", &confirm, Some(body)).await.0,
        StatusCode::NOT_FOUND
    );
    lab.hide_copy.store(false, Ordering::SeqCst);
    restart(&mut app, &connection).await;
    reconcile(&app, &held["plan"]["plan_id"]).await;
    reconcile(&app, &held["plan"]["plan_id"]).await;
    assert_eq!(lab.sends.load(Ordering::SeqCst), 3);
    proxy_task.abort();
}

async fn composite_clone_stage(
    app: &App,
    path: &str,
    lab: &Lab,
    fixture: &Value,
) -> (String, Value) {
    let (status, setup) = app.call("GET", path, None).await;
    assert_eq!(status, StatusCode::OK, "clone setup: {}", setup["code"]);
    let mut input = json!({
        "revision":setup["revision"],"source_fingerprint":setup["source_fingerprint"],
        "name":format!("{} HTTP composite", lab.title),"hosts":fixture["mapping"]
    });
    let (status, review) = app
        .call(
            "POST",
            &format!("{path}/review-bindings"),
            Some(input.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "LLD review: {}", review["code"]);
    let rows = review["lld_rows"]
        .as_array()
        .unwrap_or_else(|| panic!("LLD rows"));
    assert_eq!(rows.len(), 2);
    let items = fixture["target_items"]
        .as_array()
        .unwrap_or_else(|| panic!("target items"));
    let choices: Vec<_> = rows.iter().zip(items).enumerate().map(|(index, (row, item))| {
        assert!(row["field"]["field_name"].as_str().is_some_and(|name| name.ends_with(&format!(".{index}"))));
        assert!(row["candidates"].as_array().is_some_and(|rows| rows.iter().any(|row| row["itemid"] == *item)));
        json!({"field":row["field"],"slot_id":row["slot_id"],"itemid":item,"fingerprint":row["fingerprint"]})
    }).collect();
    input["lld_choices"] = json!(choices);
    let mut decisions = vec![];
    for mask in setup["patterns"].as_array().into_iter().flatten() {
        let field_name = mask["field"]["field_name"]
            .as_str()
            .unwrap_or_else(|| panic!("mask field"));
        let target_pattern = match field_name {
            "ds.0.hosts.0" | "ds.1.hosts.0" | "problemhosts.0" => {
                fixture["target_names"][0].clone()
            }
            "ds.0.hosts.1" | "ds.1.hosts.1" => fixture["target_names"][1].clone(),
            "ds.0.items.0" | "or.0.items.0" => fixture["masks"][0].clone(),
            "ds.1.items.0" => fixture["masks"][1].clone(),
            "or.0.hosts.0" => json!("*"),
            _ => panic!("unexpected mask field"),
        };
        let (status, preview) = app
            .call(
                "POST",
                &format!("{path}/preview-pattern"),
                Some(json!({"setup":input,"field":mask["field"],"target_pattern":target_pattern})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "mask review: {}", preview["code"]);
        assert_eq!(preview["truncated"], false);
        if field_name == "ds.0.items.0" {
            assert!(
                preview["matches"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().any(|row| row["outside"] == true))
            );
        }
        decisions.push(json!({"field":mask["field"],"decision":{"action":"replace",
            "target_pattern":target_pattern,"fingerprint":preview["fingerprint"],"acknowledge_visible_outside":true}}));
    }
    assert_eq!(
        decisions.len(),
        match fixture["variant"]
            .as_str()
            .unwrap_or_else(|| panic!("variant"))
        {
            "lld" => 0,
            "tagged" => 3,
            "override" | "paired" => 6,
            _ => panic!("unexpected variant"),
        }
    );
    input["pattern_choices"] = json!(decisions);
    let (status, branch) = app.call("POST", path, Some(input)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "composite Clone stage: {}",
        branch["code"]
    );
    assert!(
        branch["blocked"].is_null(),
        "clone blocked: {}",
        branch["blocked"]
    );
    let id = branch["clone_id"]
        .as_str()
        .unwrap_or_else(|| panic!("saved clone ID"));
    (format!("{path}/{id}/plan"), branch["kept_digest"].clone())
}

async fn composite_plan(app: &App, path: &str, input: &Value) -> Value {
    let (status, result) = app.call("POST", path, Some(input.clone())).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "plan: {} {}",
        result["code"],
        result["params"]
    );
    result
}

async fn composite_reconcile(app: &App, id: &Value) {
    let id = id.as_str().unwrap_or_else(|| panic!("journal ID"));
    let (status, result) = app
        .call(
            "POST",
            &format!("/api/publication/journal/{id}/reconcile"),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "restart reconcile: {}",
        result["code"]
    );
    assert_eq!(
        result["state"], "reconciled_verified",
        "restart reconcile: {}",
        result["evidence"]
    );
    assert!(result["record_error"].is_null());
}

async fn composite_clone_http(
    app: &mut App,
    lab: &Lab,
    connection: &str,
    local: &str,
    fixture: &Value,
) {
    let path = format!("/api/drafts/{local}/clone");
    let confirm = format!("/api/drafts/{local}/publication/confirm");
    let (url, digest) = composite_clone_stage(app, &path, lab, fixture).await;
    let input = json!({"kept_digest":digest,"copy_source_access":false});
    if fixture["mode"] == "paired-cap" {
        let (status, blocked) = app.call("POST", &url, Some(input)).await;
        assert_ne!(status, StatusCode::OK);
        assert_eq!(blocked["code"], "write_contract_unverified");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        return;
    }
    let body = |held: &Value| {
        json!({
            "handle":held["handle"],"plan_id":held["plan_id"],"name":held["name"],
            "kept_digest":digest,"confirmed":true
        })
    };
    for evidence in [1, 3, 4, 6, 7] {
        if matches!(evidence, 6 | 7) && fixture["variant"] == "lld" {
            continue;
        }
        let held = composite_plan(app, &url, &input).await;
        lab.changed_evidence.store(evidence, Ordering::SeqCst);
        let (_, refused) = app.call("POST", &confirm, Some(body(&held))).await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
        assert_ne!(refused["sent"], true);
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0, "variant {evidence}");
    }
    let held = composite_plan(app, &url, &input).await;
    lab.role_revoked.store(true, Ordering::SeqCst);
    let (_, refused) = app.call("POST", &confirm, Some(body(&held))).await;
    lab.role_revoked.store(false, Ordering::SeqCst);
    assert_ne!(refused["sent"], true);
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    let held = composite_plan(app, &url, &input).await;
    let lose = matches!(fixture["variant"].as_str(), Some("lld" | "paired"));
    lab.drop_response.store(lose, Ordering::SeqCst);
    let (_, result) = app.call("POST", &confirm, Some(body(&held))).await;
    if lose {
        assert_eq!(
            result["state"], "unknown_outcome",
            "lost: {}",
            result["evidence"]
        );
        lab.hide_copy.store(false, Ordering::SeqCst);
        restart(app, connection).await;
        composite_reconcile(app, &held["plan_id"]).await;
    } else {
        assert_eq!(result["state"], "verified", "copy: {}", result["evidence"]);
        assert_eq!(result["clone_source_check"], "current");
    }
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
}

async fn edited_workcopy_copy_http(
    app: &mut App,
    lab: &Lab,
    connection: &str,
    local: &str,
    fixture: &Value,
) {
    let path = format!("/api/drafts/{local}");
    if fixture.get("empty_source").is_some() {
        let (status, empty) = app.call("POST", &format!("{path}/replace-host/calculate"), Some(json!({
            "source_hostid":fixture["empty_source"],"target_hostid":fixture["ordinary_target"],
            "scope":{"kind":"dashboard"}
        }))).await;
        assert_eq!(status, StatusCode::OK, "calculate no-op: {}", empty["code"]);
        assert_eq!(empty["base_fingerprint"], empty["local_fingerprint"]);
        let input = json!({
            "revision":empty["revision"],"base_fingerprint":empty["base_fingerprint"],
            "local_fingerprint":empty["local_fingerprint"],"action":"save_as_copy",
            "name":format!("{} HTTP no-op", lab.title)
        });
        let (status, refused) = app
            .call("POST", &format!("{path}/publication/plan"), Some(input))
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(refused["params"]["reason"], "bindings_changed");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        let seq = empty["operation"]["seq"]
            .as_u64()
            .unwrap_or_else(|| panic!("no-op operation ID"));
        assert_eq!(
            app.call(
                "POST",
                &format!("{path}/replace-host/operations/{seq}/remove"),
                Some(json!({}))
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    let (status, calculation) = app.call("POST", &format!("{path}/replace-host/calculate"), Some(json!({
        "source_hostid":fixture["ordinary_source"],"target_hostid":fixture["ordinary_target"],
        "scope":{"kind":"dashboard"}
    }))).await;
    assert_eq!(status, StatusCode::OK, "calculate: {}", calculation["code"]);
    assert_ne!(
        calculation["base_fingerprint"],
        calculation["local_fingerprint"]
    );
    assert_eq!(
        calculation["changes"].as_array().map(Vec::len),
        Some(fixture["expected_changes"].as_u64().unwrap_or(1) as usize)
    );
    let publication = format!("{path}/publication");
    let (status, mut input) = app
        .call("GET", &format!("{publication}/copy-source"), None)
        .await;
    assert_eq!(status, StatusCode::OK, "copy source: {}", input["code"]);
    assert_eq!(input["base_fingerprint"], calculation["base_fingerprint"]);
    assert_eq!(input["local_fingerprint"], calculation["local_fingerprint"]);
    input["action"] = json!("save_as_copy");
    let target_name = format!("{} HTTP restored", lab.title);
    input["name"] = json!(target_name);
    input["restore_source_access"] = json!(true);
    let url = format!("{publication}/plan");
    let confirm = format!("{publication}/confirm");
    let body = |held: &Value| {
        json!({
            "handle":held["handle"],"plan_id":held["plan"]["plan_id"],"name":target_name,"confirmed":true
        })
    };
    let super_admin = fixture["super_admin"] == true;
    let held = composite_plan(app, &url, &input).await;
    assert_eq!(held["plan"]["access_visible_only"], !super_admin);
    assert_eq!(held["plan"]["access"]["owner"], fixture["owner"]);
    assert_eq!(
        held["plan"]["access"]["users"].as_array().map(Vec::len),
        Some(if super_admin { 2 } else { 1 })
    );
    if fixture["mode"] == "save-direct" || fixture["direct"] == true {
        let (_, result) = app.call("POST", &confirm, Some(body(&held))).await;
        assert_eq!(
            result["state"], "verified",
            "read-back: {}",
            result["evidence"]
        );
        assert_eq!(result["clone_source_check"], "current");
        assert!(result["record_error"].is_null());
        assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
        return;
    }
    let (status, renamed) = app
        .call(
            "POST",
            &format!("{path}/rename"),
            Some(json!({"name":"Edited copy revision"})),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "change local revision: {}",
        renamed["code"]
    );
    let (_, refused) = app.call("POST", &confirm, Some(body(&held))).await;
    assert_ne!(refused["sent"], true);
    let (status, refreshed) = app
        .call("GET", &format!("{publication}/copy-source"), None)
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "refresh copy source: {}",
        refreshed["code"]
    );
    assert_ne!(input["revision"], refreshed["revision"]);
    input["revision"] = refreshed["revision"].clone();
    let held = composite_plan(app, &url, &input).await;
    lab.stale.store(true, Ordering::SeqCst);
    let (_, refused) = app.call("POST", &confirm, Some(body(&held))).await;
    lab.stale.store(false, Ordering::SeqCst);
    assert_ne!(refused["sent"], true);
    for evidence in [8, 5] {
        if evidence == 5 && !super_admin {
            continue;
        }
        let held = composite_plan(app, &url, &input).await;
        lab.changed_evidence.store(evidence, Ordering::SeqCst);
        let (_, refused) = app.call("POST", &confirm, Some(body(&held))).await;
        lab.changed_evidence.store(0, Ordering::SeqCst);
        assert_ne!(refused["sent"], true);
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    }
    let held = composite_plan(app, &url, &input).await;
    lab.drop_response.store(true, Ordering::SeqCst);
    let (_, result) = app.call("POST", &confirm, Some(body(&held))).await;
    assert_eq!(
        result["state"], "unknown_outcome",
        "lost: {}",
        result["evidence"]
    );
    assert_eq!(
        app.call("POST", &confirm, Some(body(&held))).await.0,
        StatusCode::NOT_FOUND
    );
    lab.hide_copy.store(false, Ordering::SeqCst);
    restart(app, connection).await;
    composite_reconcile(app, &held["plan"]["plan_id"]).await;
    composite_reconcile(app, &held["plan"]["plan_id"]).await;
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the authorized 8.0.0 composite Clone and edited copy laboratory fixtures"]
async fn lab_z80_composite_clone_http() {
    let (mut app, lab, proxy_task, connection, fixture) = connect_lab(FixtureKind::Composite).await;
    let saving = matches!(
        fixture["mode"].as_str(),
        Some("save-admin" | "save-super" | "save-direct")
    );
    let source = if saving {
        &fixture["simple"]
    } else {
        &fixture["source"]
    };
    let source = source.as_str().unwrap_or_else(|| panic!("source ID"));
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{source}/import"),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import: {}", imported["code"]);
    let local = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("workcopy ID"));
    let (status, enabled) = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "enable writes: {}", enabled["code"]);
    if saving {
        edited_workcopy_copy_http(&mut app, &lab, &connection, local, &fixture).await;
    } else {
        composite_clone_http(&mut app, &lab, &connection, local, &fixture).await;
    }
    proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the authorized 8.0.0 multi-field ReplaceHost laboratory fixture"]
async fn lab_z80_multi_workcopy_http() {
    let (mut app, lab, proxy_task, connection, fixture) =
        connect_lab(FixtureKind::MultiWorkcopy).await;
    let source = fixture["source"]
        .as_str()
        .unwrap_or_else(|| panic!("source ID"));
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{source}/import"),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import: {}", imported["code"]);
    let local = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("workcopy ID"));
    let (status, enabled) = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "enable writes: {}", enabled["code"]);
    edited_workcopy_copy_http(&mut app, &lab, &connection, local, &fixture).await;
    proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the authorized 8.0.0 multi-LLD and explicit ordering laboratory fixture"]
async fn lab_z80_multi_clone_http() {
    let (mut app, lab, proxy_task, connection, fixture) =
        connect_lab(FixtureKind::MultiWorkcopy).await;
    let source = fixture["source"]
        .as_str()
        .unwrap_or_else(|| panic!("source ID"));
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{source}/import"),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import: {}", imported["code"]);
    let local = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("workcopy ID"));
    let clone = format!("/api/drafts/{local}/clone");
    let (status, setup) = app.call("GET", &clone, None).await;
    assert_eq!(status, StatusCode::OK, "clone setup: {}", setup["code"]);
    let mut input = json!({
        "revision":setup["revision"],"source_fingerprint":setup["source_fingerprint"],
        "name":format!("{} HTTP explicit order", lab.title),"hosts":fixture["mapping"]
    });
    let (status, review) = app
        .call(
            "POST",
            &format!("{clone}/review-bindings"),
            Some(input.clone()),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "review bindings: {}",
        review["code"]
    );
    let rows = review["lld_rows"]
        .as_array()
        .unwrap_or_else(|| panic!("LLD rows"));
    assert_eq!(rows.len(), 3);
    let expected = fixture["expected_lld"]
        .as_object()
        .unwrap_or_else(|| panic!("expected LLD order"));
    let mut used = BTreeSet::new();
    let choices:Vec<_> = rows.iter().map(|row|{
        let field = row["field"]["field_name"].as_str().unwrap_or_else(|| panic!("LLD field name"));
        assert!(used.insert(field));
        let item = expected.get(field).unwrap_or_else(|| panic!("unexpected dataset slot"));
        assert!(row["candidates"].as_array().is_some_and(|items| items.iter().any(|candidate| candidate["itemid"]==*item)));
        json!({"field":row["field"],"slot_id":row["slot_id"],"itemid":item,"fingerprint":row["fingerprint"]})
    }).collect();
    input["lld_choices"] = json!(choices);
    let (status, branch) = app.call("POST", &clone, Some(input)).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "stage Clone: {} {}",
        branch["code"],
        branch["params"]
    );
    assert!(
        branch["blocked"].is_null(),
        "blocked: {}",
        branch["blocked"]
    );
    let clone_id = branch["clone_id"]
        .as_str()
        .unwrap_or_else(|| panic!("saved clone"));
    let (status, enabled) = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "enable writes: {}", enabled["code"]);
    let request = json!({"kept_digest":branch["kept_digest"],"copy_source_access":false});
    let plan_path = format!("{clone}/{clone_id}/plan");
    let confirm = format!("/api/drafts/{local}/publication/confirm");
    let body = |held: &Value| {
        json!({"handle":held["handle"],"plan_id":held["plan_id"],
        "name":held["name"],"kept_digest":branch["kept_digest"],"confirmed":true})
    };
    let held = composite_plan(&app, &plan_path, &request).await;
    lab.changed_evidence.store(9, Ordering::SeqCst);
    let (_, refused) = app.call("POST", &confirm, Some(body(&held))).await;
    lab.changed_evidence.store(0, Ordering::SeqCst);
    assert_ne!(refused["sent"], true);
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    let held = composite_plan(&app, &plan_path, &request).await;
    let lose = fixture["variant"] == "reverse";
    lab.drop_response.store(lose, Ordering::SeqCst);
    let (_, result) = app.call("POST", &confirm, Some(body(&held))).await;
    if lose {
        assert_eq!(
            result["state"], "unknown_outcome",
            "lost: {}",
            result["evidence"]
        );
        lab.hide_copy.store(false, Ordering::SeqCst);
        restart(&mut app, &connection).await;
        composite_reconcile(&app, &held["plan_id"]).await;
    } else {
        assert_eq!(
            result["state"], "verified",
            "read-back: {}",
            result["evidence"]
        );
        assert_eq!(result["clone_source_check"], "current");
    }
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the authorized exact 8.0.0 two-row memory fixture"]
async fn lab_z80_keep_pair_growth_http() {
    keep_pair_growth_http(FixtureKind::KeptPair).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the authorized exact 8.0.0 two-page memory fixture"]
async fn lab_z80_keep_pair_growth_multipage_http() {
    reject_unknown_widget_in_source(FixtureKind::KeptPairMultipage).await;
    keep_pair_growth_http(FixtureKind::KeptPairMultipage).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the authorized exact 8.0.0 independent two-Graph fixture"]
async fn lab_z80_keep_pair_growth_independent_graphs_http() {
    reject_unknown_widget_in_source(FixtureKind::KeptPairIndependent).await;
    keep_pair_growth_http(FixtureKind::KeptPairIndependent).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the authorized exact 8.0.0 independent two-growth fixture"]
async fn lab_z80_clone_growth_hosts_after_reopen() {
    let (mut app, lab, proxy_task, connection, fixture) =
        connect_lab(FixtureKind::KeptPairTwoGrowths).await;
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{}/import", lab.source),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import {}", imported["code"]);
    let local = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("source draft"));
    let path = format!("/api/drafts/{local}/clone");
    let (status, setup) = app.call("GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "setup {}", setup["code"]);
    let source_id = fixture["grow_source"]
        .as_str()
        .unwrap_or_else(|| panic!("source host"));
    let source_name = setup["hosts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|h| h["hostid"] == source_id)
        .and_then(|h| h["name"].as_str())
        .unwrap_or_else(|| panic!("source name"));
    let saved = save_growth(&app, &path, &lab.title, &fixture).await;
    let id = saved["clone_id"]
        .as_str()
        .unwrap_or_else(|| panic!("clone"));
    restart(&mut app, &connection).await;
    let (status, reopened) = app.call("GET", &format!("{path}/{id}"), None).await;
    assert_eq!(status, StatusCode::OK, "reopen {}", reopened["code"]);
    let fingerprint = reopened["local_fingerprint"]
        .as_str()
        .unwrap_or_else(|| panic!("fingerprint"));
    for (host_id, name, reason) in [
        (&fixture["grow_source"], source_name, Some("source")),
        (
            &fixture["grow_target"],
            fixture["target_name"]
                .as_str()
                .unwrap_or_else(|| panic!("target name")),
            Some("selected"),
        ),
        (
            &fixture["growth_groups"][1]["grow_target"],
            fixture["growth_groups"][1]["target_name"]
                .as_str()
                .unwrap_or_else(|| panic!("free name")),
            None,
        ),
    ] {
        let mut query = reqwest::Url::parse("http://localhost/").unwrap_or_else(|_| panic!("url"));
        query
            .query_pairs_mut()
            .append_pair("search", name)
            .append_pair("expected_local_fingerprint", fingerprint);
        let uri = format!(
            "{path}/{id}/growth/hosts?{}",
            query.query().unwrap_or_default()
        );
        let (status, found) = app.call("GET", &uri, None).await;
        assert_eq!(status, StatusCode::OK, "search {}", found["code"]);
        let row = found["hosts"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|row| row["hostid"] == *host_id)
            .unwrap_or_else(|| panic!("expected host missing"));
        assert_eq!(row["unavailable_reason"].as_str(), reason);
    }
    let stale = format!(
        "{path}/{id}/growth/hosts?search=&expected_local_fingerprint={}",
        "0".repeat(64)
    );
    assert_eq!(app.call("GET", &stale, None).await.0, StatusCode::CONFLICT);
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    proxy_task.abort();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires the authorized exact 8.0.0 independent two-growth fixture"]
async fn lab_z80_keep_pair_two_growths_same_clone_http() {
    let kind = FixtureKind::KeptPairTwoGrowths;
    reject_unknown_widget_in_source(kind).await;
    let (mut app, lab, proxy_task, connection, fixture) = connect_lab(kind).await;
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{}/import", lab.source),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import {}", imported["code"]);
    let local = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("source draft"));
    let path = format!("/api/drafts/{local}/clone");
    let saved = save_growth(&app, &path, &lab.title, &fixture).await;
    assert_eq!(saved["blocked"], Value::Null);
    assert_eq!(saved["can_extend_growth"], true);
    assert_eq!(saved["growth"].as_array().map(Vec::len), Some(1));
    let clone_id = saved["clone_id"]
        .as_str()
        .unwrap_or_else(|| panic!("clone ID"));
    let branch = format!("{path}/{clone_id}");
    let growth_path = format!("{branch}/growth");
    let plan_path = format!("{branch}/plan");
    let confirm_path = format!("/api/drafts/{local}/publication/confirm");
    let enable_path = format!("/api/connections/{connection}/enable-writes");

    restart(&mut app, &connection).await;
    let (status, reopened) = app.call("GET", &branch, None).await;
    assert_eq!(status, StatusCode::OK, "reopen 3+2 {}", reopened["code"]);
    assert_eq!(reopened["growth"], saved["growth"]);
    let (status, enabled) = app
        .call("POST", &enable_path, Some(json!({"confirmed":true})))
        .await;
    assert_eq!(status, StatusCode::OK, "enable {}", enabled["code"]);
    let old_request = json!({"kept_digest":saved["kept_digest"],"copy_source_access":true});
    let old_plan = composite_plan(&app, &plan_path, &old_request).await;

    let (status, options) = app.call("GET", &growth_path, None).await;
    assert_eq!(
        status,
        StatusCode::OK,
        "extension options {}",
        options["code"]
    );
    assert_eq!(options.as_array().map(Vec::len), Some(2));
    let second = &fixture["growth_groups"][1];
    let sample = options
        .as_array()
        .into_iter()
        .flatten()
        .find(|sample| sample["hostid"] == second["grow_source"])
        .unwrap_or_else(|| panic!("sample from the second graph"));
    assert_eq!(sample["field"]["widget"]["widget_index"], 1);
    let input = json!({"expected_local_fingerprint":reopened["local_fingerprint"],"growth":{
        "sample":sample["field"],"target_hostid":second["grow_target"]}});
    for host in [&fixture["grow_target"], &second["grow_source"]] {
        let mut invalid = input.clone();
        invalid["growth"]["target_hostid"] = host.clone();
        assert_ne!(
            app.call("POST", &growth_path, Some(invalid)).await.0,
            StatusCode::OK
        );
    }
    let (status, preview) = app.call("POST", &growth_path, Some(input.clone())).await;
    assert_eq!(status, StatusCode::OK, "preview 3+3 {}", preview["code"]);
    assert_eq!(preview["before"].as_array().map(Vec::len), Some(2));
    assert_eq!(preview["after"].as_array().map(Vec::len), Some(3));
    assert_eq!(preview["before"][0], preview["after"][0]);
    assert_eq!(preview["before"][1], preview["after"][1]);
    assert_eq!(preview["after"][2]["key"], second["key"]);
    assert_eq!(preview["after"][2]["host"], second["target_name"]);
    let mut stale_preview = input.clone();
    stale_preview["growth_fingerprint"] = json!("old preview");
    let (status, refused) = app.call("POST", &growth_path, Some(stale_preview)).await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(refused["code"], "clone_growth_preview_required");

    let mut commit = input;
    commit["growth_fingerprint"] = preview["fingerprint"].clone();
    let (status, saved_twice) = app.call("POST", &growth_path, Some(commit.clone())).await;
    assert_eq!(status, StatusCode::OK, "save 3+3 {}", saved_twice["code"]);
    assert_eq!(saved_twice["clone_id"], clone_id);
    assert_eq!(saved_twice["blocked"], Value::Null);
    assert_eq!(saved_twice["can_extend_growth"], false);
    assert_eq!(saved_twice["growth"].as_array().map(Vec::len), Some(2));
    assert_eq!(saved_twice["growth"][0], saved["growth"][0]);
    assert_eq!(saved_twice["growth"][1]["before"], preview["before"]);
    assert_eq!(saved_twice["growth"][1]["after"], preview["after"]);
    assert_ne!(
        saved_twice["local_fingerprint"],
        reopened["local_fingerprint"]
    );
    assert_ne!(
        app.call("POST", &growth_path, Some(commit)).await.0,
        StatusCode::OK
    );
    let confirmation = |plan: &Value, saved: &Value| {
        json!({"handle":plan["handle"],"plan_id":plan["plan_id"],"name":plan["name"],
        "kept_digest":saved["kept_digest"],"confirmed":true,"acknowledge_public_access":false})
    };
    let (_, stale_plan) = app
        .call("POST", &confirm_path, Some(confirmation(&old_plan, &saved)))
        .await;
    assert_ne!(stale_plan["sent"], true);
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0, "old plan invalidated");

    restart(&mut app, &connection).await;
    let (status, reopened) = app.call("GET", &branch, None).await;
    assert_eq!(status, StatusCode::OK, "reopen 3+3 {}", reopened["code"]);
    for key in [
        "clone_id",
        "local_fingerprint",
        "growth",
        "targets",
        "pages",
        "widgets",
    ] {
        assert_eq!(reopened[key], saved_twice[key]);
    }
    assert_eq!(reopened["pages"], 2);
    assert_eq!(reopened["widgets"], 3);
    assert_eq!(
        app.call("POST", &enable_path, Some(json!({"confirmed":true})))
            .await
            .0,
        StatusCode::OK
    );
    let request = json!({"kept_digest":reopened["kept_digest"],"copy_source_access":true});
    for change in [24, 30, 31, 32, 33, 34, 35, 36, 37] {
        lab.changed_evidence.store(change, Ordering::SeqCst);
        assert_ne!(
            app.call("POST", &plan_path, Some(request.clone())).await.0,
            StatusCode::OK,
            "plan drift {change}"
        );
        lab.changed_evidence.store(0, Ordering::SeqCst);
        let plan = composite_plan(&app, &plan_path, &request).await;
        lab.changed_evidence.store(change, Ordering::SeqCst);
        let (_, refused) = app
            .call("POST", &confirm_path, Some(confirmation(&plan, &reopened)))
            .await;
        assert_ne!(refused["sent"], true, "send drift {change}");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        lab.changed_evidence.store(0, Ordering::SeqCst);
    }
    for fault in [&lab.stale, &lab.role_revoked] {
        fault.store(true, Ordering::SeqCst);
        assert_ne!(
            app.call("POST", &plan_path, Some(request.clone())).await.0,
            StatusCode::OK
        );
        fault.store(false, Ordering::SeqCst);
        let plan = composite_plan(&app, &plan_path, &request).await;
        fault.store(true, Ordering::SeqCst);
        let (_, refused) = app
            .call("POST", &confirm_path, Some(confirmation(&plan, &reopened)))
            .await;
        assert_ne!(refused["sent"], true);
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        fault.store(false, Ordering::SeqCst);
    }
    let plan = composite_plan(&app, &plan_path, &request).await;
    let (_, sent) = app
        .call("POST", &confirm_path, Some(confirmation(&plan, &reopened)))
        .await;
    assert_eq!(
        sent["state"], "verified",
        "create/read-back {}",
        sent["code"]
    );
    assert_eq!(sent["clone_source_check"], "current");
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    let _ = app
        .call("POST", &confirm_path, Some(confirmation(&plan, &reopened)))
        .await;
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    proxy_task.abort();
}

async fn reject_unknown_widget_in_source(kind: FixtureKind) {
    let (app, lab, proxy_task, connection, fixture) = connect_lab(kind).await;
    lab.changed_evidence.store(24, Ordering::SeqCst);
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{}/import", lab.source),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import {}", imported["code"]);
    let local = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("source draft"));
    let path = format!("/api/drafts/{local}/clone");
    let branch = save_growth(&app, &path, &format!("{} unknown", lab.title), &fixture).await;
    assert_eq!(branch["pages"], 2);
    assert_eq!(branch["widgets"], 3);
    assert_eq!(branch["blocked"], "write_contract_unverified");
    let (status, _) = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK);
    let id = branch["clone_id"]
        .as_str()
        .unwrap_or_else(|| panic!("saved clone identifier"));
    let (status, plan) = app
        .call(
            "POST",
            &format!("{path}/{id}/plan"),
            Some(json!({"copy_source_access":true})),
        )
        .await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(plan["code"], "write_contract_unverified");
    assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    proxy_task.abort();
}

async fn keep_pair_growth_http(kind: FixtureKind) {
    let (mut app, lab, proxy_task, connection, fixture) = connect_lab(kind).await;
    let independent = matches!(kind, FixtureKind::KeptPairIndependent);
    let multipage = independent || matches!(kind, FixtureKind::KeptPairMultipage);
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/{}/import", lab.source),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "import {}", imported["code"]);
    let local = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("source draft"));
    let path = format!("/api/drafts/{local}/clone");
    let confirm = format!("/api/drafts/{local}/publication/confirm");
    let (_, setup) = app.call("GET", &path, None).await;
    assert_eq!(setup["keep_pair_growth"], true);
    if multipage {
        assert_eq!(setup["growth_samples"].as_array().map(Vec::len), Some(4));
    }
    let sample = growth_sample(&setup, &fixture);
    for duplicate in fixture["mapping"]
        .as_object()
        .unwrap_or_else(|| panic!("kept hosts"))
        .keys()
    {
        let input = json!({"revision":setup["revision"],"source_fingerprint":setup["source_fingerprint"],
            "name":lab.title,"hosts":fixture["mapping"],"growth":{"sample":sample["field"],"target_hostid":duplicate}});
        assert_ne!(
            app.call("POST", &format!("{path}/preview-growth"), Some(input))
                .await
                .0,
            StatusCode::OK
        );
    }
    if independent {
        let input = json!({"revision":setup["revision"],"source_fingerprint":setup["source_fingerprint"],
            "name":lab.title,"hosts":fixture["mapping"],"growth":{"sample":sample["field"],"target_hostid":fixture["incompatible_host"]}});
        let (status, rejected) = app
            .call("POST", &format!("{path}/preview-growth"), Some(input))
            .await;
        assert_ne!(status, StatusCode::OK);
        assert_eq!(rejected["code"], "clone_growth_metric_incompatible");
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
    }
    let (plan_path, kept) = stage(&app, &path, &lab.title, &fixture).await;
    restart(&mut app, &connection).await;
    let branch_path = plan_path
        .strip_suffix("/plan")
        .unwrap_or_else(|| panic!("clone plan path"));
    let (status, reopened) = app.call("GET", branch_path, None).await;
    assert_eq!(status, StatusCode::OK, "reopen {}", reopened["code"]);
    assert_eq!(reopened["name"], lab.title);
    assert_eq!(reopened["kept_digest"], kept);
    assert_eq!(reopened["blocked"], Value::Null);
    if multipage {
        assert_eq!(reopened["pages"], 2);
        assert_eq!(reopened["widgets"], 3);
    }
    let (status, enabled) = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/enable-writes"),
            Some(json!({"confirmed":true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "enable {}", enabled["code"]);
    let rotation_off = fixture["auto_start"] == "0";
    let request = json!({"kept_digest":kept,"copy_source_access":rotation_off});
    let confirmation = |plan: &Value| json!({"handle":plan["handle"],"plan_id":plan["plan_id"],"name":plan["name"],"kept_digest":kept,"confirmed":true,"acknowledge_public_access":false});
    let last_change = if independent {
        29
    } else if multipage {
        24
    } else {
        23
    };
    for change in 21..=last_change {
        lab.changed_evidence.store(change, Ordering::SeqCst);
        assert_ne!(
            app.call("POST", &plan_path, Some(request.clone())).await.0,
            StatusCode::OK,
            "plan allowed changed evidence {change}"
        );
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        lab.changed_evidence.store(0, Ordering::SeqCst);
        let (status, plan) = app.call("POST", &plan_path, Some(request.clone())).await;
        assert_eq!(status, StatusCode::OK, "fresh plan {}", plan["code"]);
        lab.changed_evidence.store(change, Ordering::SeqCst);
        let (_, rejected) = app.call("POST", &confirm, Some(confirmation(&plan))).await;
        assert_ne!(
            rejected["sent"], true,
            "sent with changed evidence {change}"
        );
        assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
        lab.changed_evidence.store(0, Ordering::SeqCst);
    }
    if rotation_off {
        for (issue, fault) in [
            ("changed source", &lab.stale),
            ("revoked role", &lab.role_revoked),
        ] {
            fault.store(true, Ordering::SeqCst);
            assert_ne!(
                app.call("POST", &plan_path, Some(request.clone())).await.0,
                StatusCode::OK,
                "plan allowed {issue}"
            );
            assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
            fault.store(false, Ordering::SeqCst);

            let (status, plan) = app.call("POST", &plan_path, Some(request.clone())).await;
            assert_eq!(status, StatusCode::OK, "before {issue} {}", plan["code"]);
            fault.store(true, Ordering::SeqCst);
            let (_, rejected) = app.call("POST", &confirm, Some(confirmation(&plan))).await;
            assert_ne!(rejected["sent"], true, "sent with {issue}");
            assert_eq!(lab.sends.load(Ordering::SeqCst), 0);
            fault.store(false, Ordering::SeqCst);
        }
    }
    let (status, plan) = app.call("POST", &plan_path, Some(request.clone())).await;
    assert_eq!(status, StatusCode::OK, "final plan {}", plan["code"]);
    let (_, sent) = app.call("POST", &confirm, Some(confirmation(&plan))).await;
    assert_eq!(
        sent["state"], "verified",
        "create/read-back {}",
        sent["code"]
    );
    assert_eq!(sent["clone_source_check"], "current");
    assert_eq!(lab.sends.load(Ordering::SeqCst), 1);
    let (status, collision) = app.call("POST", &plan_path, Some(request)).await;
    assert_ne!(status, StatusCode::OK);
    assert_eq!(
        lab.sends.load(Ordering::SeqCst),
        1,
        "duplicate {}",
        collision["code"]
    );
    proxy_task.abort();
}
