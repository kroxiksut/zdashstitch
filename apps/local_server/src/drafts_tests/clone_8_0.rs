// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

const IDS: [&str; 6] = ["40001", "40002", "40003", "40004", "40005", "40006"];

fn host(id: &str) -> Value {
    let name = match id {
        "40001" => "Prod A",
        "40002" => "Prod B",
        "40003" => "Pilot A",
        "40004" => "Pilot B",
        "40005" => "Pilot C",
        "40006" => "Pilot external",
        _ => panic!("unexpected host ID: {id}"),
    };
    json!({"hostid":id,"host":format!("test-{id}"),"name":name})
}

fn item(id: &str, owner: &str, key: &str, prototype: Option<&str>) -> Value {
    json!({
        "itemid": id, "hostid": owner, "key_": key, "name": key,
        "value_type": "0", "units": "", "templateid": "0",
        "status": "0",
        "flags": if prototype.is_some() { "4" } else { "0" },
        "discoveryData": prototype.map(|id| json!({"parent_itemid":id,"key_":"test.lld[{#DB}]","status":"0"})),
    })
}

pub(super) fn lookup(state: &Value, method: &str, params: &Value) -> Value {
    let filter = |values: Vec<Value>, query: &str, field: &str| -> Value {
        let accepted = params[query].as_array();
        json!(
            values
                .into_iter()
                .filter(|entry| { accepted.is_none_or(|ids| ids.contains(&entry[field])) })
                .collect::<Vec<_>>()
        )
    };
    match method {
        "host.get" => {
            let wildcard_search = params["searchWildcardsEnabled"] == true;
            let all_pattern_hosts = wildcard_search && params["search"].is_null();
            let picker_search = params["selectParentTemplates"].is_array();
            if (all_pattern_hosts || picker_search)
                && state["hosts_truncated"] == true
                && params["countOutput"] != true
            {
                return json!(
                    (0..101)
                        .map(|n| json!({"hostid":format!("{}",60000+n),
                        "host":format!("test-{n}"), "name":"Test node"}))
                        .collect::<Vec<_>>()
                );
            }
            if wildcard_search {
                let ids = if all_pattern_hosts {
                    IDS.as_slice()
                } else {
                    assert_eq!(params["search"]["name"], json!(["Pilot*"]));
                    &IDS[2..]
                };
                if params["countOutput"] == true {
                    assert!(params.get("limit").is_none());
                    return json!(ids.len().to_string());
                }
                let mut hosts: Vec<_> = ids.iter().map(|id| host(id)).collect();
                if state["short_hosts"] == true {
                    hosts.pop();
                }
                if state["duplicate_hosts"] == true {
                    hosts[1] = hosts[0].clone();
                }
                return json!(hosts);
            }
            let hosts = IDS
                .iter()
                .filter(|id| !(state["hidden"] == true && **id == "40005"))
                .map(|id| host(id))
                .collect();
            filter(hosts, "hostids", "hostid")
        }
        "item.get" if params["searchWildcardsEnabled"] == true => {
            assert_eq!(params["search"]["name_resolved"], json!(["CPU*"]));
            assert_eq!(params["filter"]["value_type"], json!([0, 3]));
            assert_eq!(params["inheritedTags"], true);
            assert_eq!(params["webitems"], true);
            assert_eq!(params["evaltype"], 2);
            assert_eq!(
                params["tags"],
                json!([
                    {"tag":"component","operator":1,"value":"storage"},
                    {"tag":"ignored","operator":5,"value":""}
                ])
            );
            if params["countOutput"] == true {
                assert!(params.get("limit").is_none());
                return json!("2");
            }
            if state["items_truncated"] == true {
                return json!(
                    (0..501)
                        .map(|n| json!({"itemid":format!("{}",70000+n),
                    "hostid":"40003","name_resolved":format!("CPU {n}"),"value_type":"3"}))
                        .collect::<Vec<_>>()
                );
            }
            let mut items = vec![
                json!({"itemid":"30301","hostid":"40003","name_resolved":"CPU selected","value_type":"0"}),
                json!({"itemid":"30601","hostid":"40006","name_resolved":
                    if state["pattern_stale"] == true { "CPU changed" } else { "CPU external" },
                    "value_type":"3"}),
            ];
            if state["short_items"] == true {
                items.pop();
            }
            if state["duplicate_items"] == true {
                items[1] = items[0].clone();
            }
            json!(items)
        }
        "item.get" => {
            let mut all = vec![
                item("30001", "40001", "test.rate", None),
                item("30002", "40002", "test.lld[prod]", Some("51002")),
                item("30301", "40003", "test.rate", None),
                item("30501", "40005", "test.rate", None),
                item("30402", "40004", "test.lld[prod]", Some("51006")),
            ];
            if state["lld_stale"] != true {
                all.push(item("30401", "40004", "test.lld[pilot]", Some("51004")));
            }
            if let Some(id) = state["disabled_item"].as_str() {
                for row in all.iter_mut().filter(|item| item["itemid"] == id) {
                    row["status"] = json!("1");
                }
            }
            if let Some(id) = state["hidden_item"].as_str() {
                all.retain(|item| item["itemid"] != id);
            }
            if params["hostids"].is_array() {
                filter(all, "hostids", "hostid")
            } else {
                filter(all, "itemids", "itemid")
            }
        }
        "itemprototype.get" => {
            let proto = |id, owner, parent| {
                json!({
                    "itemid":id,"hostid":owner,"templateid":parent,"key_":"test.lld[{#DB}]",
                    "name":"Test LLD","value_type":"0","units":""
                })
            };
            filter(
                vec![
                    proto("51002", "40002", "55000"),
                    proto("51004", "40004", "55000"),
                    proto("51006", "40004", "55001"),
                    proto("55000", "59000", "0"),
                ],
                "itemids",
                "itemid",
            )
        }
        _ => panic!("unexpected lookup method: {method}"),
    }
}

fn clone_source() -> Value {
    let mut base = dashboard("Synthetic 8.0");
    base["pages"][0]["widgets"][0]["type"] = json!("svggraph");
    base["pages"][0]["widgets"][0]["fields"] = json!([
        {"name":"ds.0.dataset_type","type":"0","value":"0"},
        {"name":"ds.0.color.0","type":"1","value":"AABBCC"},
        {"name":"ds.0.color.1","type":"1","value":"CDAA00"},
        {"name":"ds.0.itemids.0","type":"4","value":"30001"},
        {"name":"ds.0.itemids.1","type":"4","value":"30002"},
        {"name":"ds.1.hosts.0","type":"1","value":"Pilot*"},
        {"name":"ds.1.items.0","type":"1","value":"CPU*"},
        {"name":"ds.1.item_tags_evaltype","type":"0","value":"2"},
        {"name":"ds.1.item_tags.0.tag","type":"1","value":"component"},
        {"name":"ds.1.item_tags.0.operator","type":"0","value":"1"},
        {"name":"ds.1.item_tags.0.value","type":"1","value":"storage"},
        {"name":"ds.1.item_tags.1.tag","type":"1","value":"ignored"},
        {"name":"ds.1.item_tags.1.operator","type":"0","value":"5"},
        {"name":"ds.1.item_tags.1.value","type":"1","value":""}
    ]);
    base
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clone_8_0_reviews_visible_scope_and_builds_three_rows_locally() {
    let source = clone_source();
    let app = App::start(Script {
        snapshots: VecDeque::from([json!([source])]),
        list: json!({"clone_8_0": true}),
        methods: Vec::new(),
    })
    .await;
    let connection = app.connect().await;
    let (status, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/501/import"),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{imported}");
    let id = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("missing local ID"));
    let path = format!("/api/drafts/{id}/clone");
    let (status, setup) = app.call("GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "{setup}");
    assert_eq!(setup["review_visible_patterns"], true);
    assert_eq!(setup["growth_samples"].as_array().map(Vec::len), Some(2));

    let mut input = json!({
        "revision":setup["revision"], "source_fingerprint":setup["source_fingerprint"],
        "name":"Synthetic Pilot", "hosts":{"40001":"40003","40002":"40004"},
        "growth":{"sample":setup["growth_samples"][0]["field"],"target_hostid":"40005"}
    });
    let (status, bindings) = app
        .call(
            "POST",
            &format!("{path}/review-bindings"),
            Some(input.clone()),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{bindings}");
    let row = &bindings["lld_rows"][0];
    assert_eq!(row["prototype_key"], "test.lld[{#DB}]");
    assert_eq!(row["candidates"].as_array().map(Vec::len), Some(1));
    assert_eq!(row["candidates"][0]["itemid"], "30401");
    input["lld_choices"] = json!([{
        "field": row["field"], "slot_id": row["slot_id"], "itemid":"30401", "fingerprint":row["fingerprint"]
    }]);

    let set_flag = |key: &str, value: bool| {
        app.script
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list[key] = json!(value);
    };
    let pattern_path = format!("{path}/preview-pattern");
    let mut decisions = Vec::new();
    for pattern in setup["patterns"]
        .as_array()
        .unwrap_or_else(|| panic!("missing patterns"))
    {
        let request = json!({"setup":input,"field":pattern["field"],"target_pattern":pattern["source_pattern"]});
        let (status, review) = app.call("POST", &pattern_path, Some(request.clone())).await;
        assert_eq!(status, StatusCode::OK, "{review}");
        assert_eq!(review["truncated"], false);
        let matches = review["matches"]
            .as_array()
            .unwrap_or_else(|| panic!("missing matches"));
        if pattern["kind"] == "item" {
            assert_eq!(matches.len(), 2);
            assert!(
                matches
                    .iter()
                    .any(|item| item["name"] == "CPU selected" && item["outside"] == false)
            );
            assert!(
                matches
                    .iter()
                    .any(|item| item["name"] == "CPU external" && item["outside"] == true)
            );
            for flag in ["hosts_truncated", "items_truncated"] {
                set_flag(flag, true);
                let (_, rejected) = app.call("POST", &pattern_path, Some(request.clone())).await;
                assert_eq!(
                    rejected["code"], "clone_pattern_preview_truncated",
                    "{rejected}"
                );
                set_flag(flag, false);
            }
        } else {
            assert_eq!(matches.len(), 4);
        }
        let inventory_faults: &[_] = if pattern["kind"] == "item" {
            &[
                "short_hosts",
                "duplicate_hosts",
                "short_items",
                "duplicate_items",
            ]
        } else {
            &["short_hosts", "duplicate_hosts"]
        };
        for flag in inventory_faults {
            set_flag(flag, true);
            let (_, rejected) = app.call("POST", &pattern_path, Some(request.clone())).await;
            assert_eq!(
                rejected["code"], "clone_pattern_preview_read_failed",
                "{flag}: {rejected}"
            );
            set_flag(flag, false);
        }
        decisions.push(json!({"field":pattern["field"],"decision":{
            "action":"replace", "target_pattern":pattern["source_pattern"], "fingerprint":review["fingerprint"]
        }}));
    }
    assert_eq!(decisions.len(), 2);
    let growth_path = format!("{path}/preview-growth");
    input["pattern_choices"] = json!(decisions);
    let (_, rejected) = app.call("POST", &growth_path, Some(input.clone())).await;
    assert_eq!(
        rejected["code"], "clone_pattern_decision_required",
        "{rejected}"
    );
    for decision in input["pattern_choices"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("missing decisions"))
    {
        decision["decision"]["acknowledge_visible_outside"] = true.into();
    }
    for (flag, code) in [
        ("lld_stale", "clone_lld_selection_stale"),
        ("pattern_stale", "clone_pattern_preview_stale"),
        ("hidden", "clone_target_not_visible"),
    ] {
        set_flag(flag, true);
        let (_, rejected) = app.call("POST", &growth_path, Some(input.clone())).await;
        assert_eq!(rejected["code"], code, "{rejected}");
        set_flag(flag, false);
    }
    let (status, preview) = app.call("POST", &growth_path, Some(input.clone())).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["before"].as_array().map(Vec::len), Some(2));
    assert_eq!(preview["after"][0]["host"], "Pilot A");
    assert_eq!(preview["after"][1]["key"], "test.lld[pilot]");
    assert_eq!(preview["after"][2]["host"], "Pilot C");
    input["growth_fingerprint"] = preview["fingerprint"].clone();
    let (status, saved) = app.call("POST", &path, Some(input)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let clone_id = saved["clone_id"]
        .as_str()
        .unwrap_or_else(|| panic!("missing clone ID"));
    let service =
        zdashstitch_application::workcopy::WorkcopyService::new(app.storage.path().to_path_buf());
    let clone = service
        .open_clone_workcopy(clone_id)
        .unwrap_or_else(|error| panic!("{error}"));
    let fields = clone.local().raw_api_document()["pages"][0]["widgets"][0]["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("missing fields"));
    assert!(
        fields
            .iter()
            .any(|field| field["name"] == "ds.0.itemids.2" && field["value"] == "30501")
    );
    assert!(fields.iter().any(|field| field["name"] == "ds.0.color.2"));
    for tag in source["pages"][0]["widgets"][0]["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|field| {
            field["name"]
                .as_str()
                .is_some_and(|name| name.contains(".item_tags"))
        })
    {
        assert!(fields.contains(tag), "{tag}");
    }
    let active = app
        .connections
        .service()
        .unwrap_or_else(|| panic!("connection"));
    let guard = active.lock().await;
    let reader = guard.reader().unwrap_or_else(|| panic!("reader"));
    use zdashstitch_application::clone_mapping::{
        CloneBindingCheck, CloneCheckReason, CloneRevalidationContext,
        revalidate_clone_mapping_state,
    };
    let stored = clone.draft().mapping();
    let context = CloneRevalidationContext {
        connection_id: connection,
        server_identity_fingerprint: reader.identity().fingerprint().to_owned(),
        server_version: reader.capabilities().version.to_string(),
        local_fingerprint: clone.local().fingerprint().to_owned(),
    };
    let base = clone.draft().base();
    let checked = revalidate_clone_mapping_state(reader, base, stored, &context)
        .await
        .unwrap_or_else(|error| panic!("revalidation: {error}"));
    assert_eq!(&checked, stored);
    set_flag("pattern_stale", true);
    set_flag("lld_stale", true);
    let changed = revalidate_clone_mapping_state(reader, base, stored, &context)
        .await
        .unwrap_or_else(|error| panic!("stale revalidation: {error}"));
    assert!(changed.pattern_decisions.iter().any(|decision| {
        decision.check == CloneBindingCheck::Stale
            && decision.check_reason == Some(CloneCheckReason::PatternChanged)
    }));
    assert!(
        changed
            .mappings
            .iter()
            .flat_map(|mapping| &mapping.references)
            .flat_map(|reference| &reference.targets)
            .any(|target| {
                target.check == CloneBindingCheck::Invalid
                    && target.check_reason == Some(CloneCheckReason::CandidateNotVisible)
            })
    );
    assert!(
        saved["blocked"].is_string()
            || saved["missing_contracts"]
                .as_array()
                .is_some_and(|c| !c.is_empty()),
        "{saved}"
    );
    assert_reads_only(&app.methods());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn keep_pair_growth_reopens_and_rechecks_each_of_three_items() {
    let mut source = clone_source();
    source["pages"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("pages"))
        .truncate(1);
    source["pages"][0]["widgets"][0]["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fields"))
        .retain(|f| {
            f["name"]
                .as_str()
                .is_some_and(|name| name.starts_with("ds.0."))
        });
    let mut second = source["pages"][0]["widgets"][0].clone();
    second["widgetid"] = json!("99002");
    second["x"] = json!("36");
    for field in second["fields"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("fields"))
    {
        if field["name"] == "ds.0.itemids.0" {
            field["value"] = json!("30301");
        }
        if field["name"] == "ds.0.itemids.1" {
            field["value"] = json!("30401");
        }
    }
    source["pages"][0]["widgets"]
        .as_array_mut()
        .unwrap_or_else(|| panic!("widgets"))
        .push(second);
    let mut app = App::start(Script {
        snapshots: VecDeque::from([json!([source])]),
        list: json!({"clone_8_0":true, "kept_growth":true}),
        methods: vec![],
    })
    .await;
    let connection = app.connect().await;
    let (_, imported) = app
        .call(
            "POST",
            &format!("/api/server/{connection}/dashboards/501/import"),
            Some(json!({"scope":"dashboard"})),
        )
        .await;
    let id = imported["local_id"]
        .as_str()
        .unwrap_or_else(|| panic!("source draft"));
    let path = format!("/api/drafts/{id}/clone");
    let (_, setup) = app.call("GET", &path, None).await;
    assert_eq!(setup["keep_pair_growth"], true);
    let mut input = json!({"revision":setup["revision"], "source_fingerprint":setup["source_fingerprint"],
        "name":"Synthetic kept pair", "hosts":{"40001":null,"40002":null,"40003":null,"40004":null},
        "growth":{"sample":setup["growth_samples"][0]["field"],"target_hostid":"40005"}});
    let growth = format!("{path}/preview-growth");
    for duplicate in ["40001", "40002"] {
        input["growth"]["target_hostid"] = json!(duplicate);
        assert_ne!(
            app.call("POST", &growth, Some(input.clone())).await.0,
            StatusCode::OK
        );
    }
    input["growth"]["target_hostid"] = json!("40005");
    let (status, preview) = app.call("POST", &growth, Some(input.clone())).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["after"][0], preview["before"][0]);
    assert_eq!(preview["after"][1], preview["before"][1]);
    assert_eq!(preview["after"][2]["host"], "Pilot C");
    input["growth_fingerprint"] = preview["fingerprint"].clone();
    let (status, saved) = app.call("POST", &path, Some(input)).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let service =
        zdashstitch_application::workcopy::WorkcopyService::new(app.storage.path().to_owned());
    let id = saved["clone_id"]
        .as_str()
        .unwrap_or_else(|| panic!("clone draft"));
    let branch = service
        .open_clone_workcopy(id)
        .unwrap_or_else(|error| panic!("reopen: {error}"));
    let fields = branch.local().raw_api_document()["pages"][0]["widgets"][0]["fields"]
        .as_array()
        .unwrap_or_else(|| panic!("fields"));
    for (name, value) in [
        ("itemids.0", "30001"),
        ("itemids.1", "30002"),
        ("itemids.2", "30501"),
        ("color.0", "AABBCC"),
        ("color.1", "CDAA00"),
        ("color.2", "3156A3"),
    ] {
        assert!(
            fields
                .iter()
                .any(|f| f["name"] == format!("ds.0.{name}") && f["value"] == value)
        );
    }
    let saved_mapping = serde_json::to_value(branch.draft().mapping())
        .unwrap_or_else(|error| panic!("mapping: {error}"));
    assert!(
        saved_mapping["mappings"]
            .as_array()
            .unwrap_or_else(|| panic!("mappings"))
            .iter()
            .all(|m| m["decision"] == "keep_source"
                && m["references"]
                    .as_array()
                    .unwrap_or_else(|| panic!("references"))
                    .iter()
                    .all(|r| r["targets"] == json!([])))
    );
    app.reopen().await;
    let (status, reconnected) = app
        .call(
            "POST",
            &format!("/api/connections/{connection}/connect"),
            Some(json!({"secret": TOKEN})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reconnected}");
    let hosts_path = format!(
        "{path}/{id}/growth/hosts?search=&expected_local_fingerprint={}",
        saved["local_fingerprint"]
            .as_str()
            .unwrap_or_else(|| panic!("fingerprint"))
    );
    let (status, found) = app.call("GET", &hosts_path, None).await;
    assert_eq!(status, StatusCode::OK, "{found}");
    let hosts = found["hosts"]
        .as_array()
        .unwrap_or_else(|| panic!("hosts: {found}"));
    for (host_id, reason) in [
        ("40001", "source"),
        ("40002", "source"),
        ("40005", "selected"),
    ] {
        assert_eq!(
            hosts
                .iter()
                .find(|h| h["hostid"] == host_id)
                .unwrap_or_else(|| panic!("missing {host_id}"))["unavailable_reason"],
            reason
        );
    }
    assert!(
        hosts
            .iter()
            .find(|h| h["hostid"] == "40006")
            .unwrap_or_else(|| panic!("free host"))["unavailable_reason"]
            .is_null()
    );
    let stale = format!(
        "{path}/{id}/growth/hosts?search=&expected_local_fingerprint={}",
        "0".repeat(64)
    );
    let calls = app.methods().len();
    assert_eq!(app.call("GET", &stale, None).await.0, StatusCode::CONFLICT);
    assert_eq!(
        app.methods().len(),
        calls,
        "stale search must not call Zabbix"
    );
    app.script
        .lock()
        .unwrap_or_else(|error| panic!("script: {error}"))
        .list["hosts_truncated"] = json!(true);
    let (status, limited) = app.call("GET", &hosts_path, None).await;
    assert_eq!(status, StatusCode::OK, "{limited}");
    assert_eq!(limited["truncated"], true);
    assert_eq!(
        limited["hosts"]
            .as_array()
            .unwrap_or_else(|| panic!("hosts"))
            .len(),
        100
    );
    app.script
        .lock()
        .unwrap_or_else(|error| panic!("script: {error}"))
        .list["hosts_truncated"] = json!(false);
    let active = app
        .connections
        .service()
        .unwrap_or_else(|| panic!("service"));
    let guard = active.lock().await;
    let reader = guard.reader().unwrap_or_else(|| panic!("reader"));
    let _preview = service
        .revalidate_clone_preview(reader, id)
        .await
        .unwrap_or_else(|error| panic!("fresh evidence: {error}"));
    for mode in ["disabled_item", "hidden_item"] {
        for item in ["30001", "30002", "30501"] {
            app.script
                .lock()
                .unwrap_or_else(|error| panic!("script: {error}"))
                .list[mode] = json!(item);
            assert!(
                service.revalidate_clone_preview(reader, id).await.is_err(),
                "{mode} {item}"
            );
        }
        app.script
            .lock()
            .unwrap_or_else(|error| panic!("script: {error}"))
            .list[mode] = Value::Null;
    }
    drop(guard);
    let journal = app.storage.path().join("journal");
    assert!(std::fs::create_dir_all(&journal).is_ok());
    assert!(std::fs::write(journal.join("zds-unknown.jsonl"), "invalid\n").is_ok());
    let growth_path = format!("{path}/{id}/growth");
    let (status, refused) = app.call("GET", &growth_path, None).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "journal_damaged");
    let body = json!({"expected_local_fingerprint":saved["local_fingerprint"], "growth": {
        "sample":setup["growth_samples"][0]["field"], "target_hostid":"40005"
    }});
    let (status, refused) = app.call("POST", &growth_path, Some(body)).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(refused["code"], "journal_damaged");
    assert_reads_only(&app.methods());
}
