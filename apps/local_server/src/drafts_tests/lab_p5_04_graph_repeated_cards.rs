// SPDX-License-Identifier: MIT OR Apache-2.0

//! Opt-in tests for an authorized Zabbix 8.0.0 lab with synthetic fixtures.
//!
//! Set `ZDS_MIXED_AU_ACK` to `isolated-private-fixtures-8.0.0`. Set
//! `ZDS_MIXED_AU_URL` to the lab API through loopback, pass synthetic fixture
//! metadata via `ZDS_MIXED_AU_FIXTURE`, and supply the dedicated publisher's
//! password through `ZDS_MIXED_AU_PASSWORD` in the test process environment.
//! The three fixture hosts inherit numeric items under the keys
//! `zds.au.graph`, `zds.au.alternate`, `zds.au.item` and `zds.au.item_alt`.
//! Supply the synthetic user group ID in `hidden_group` for the ACL refusal test.
//! The history test also requires a `history` array with three freshly seeded
//! `{itemid, clock, value}` rows per card source. Represent these fields as
//! strings, as returned by the Zabbix API.
//!
//! The fixture runner owns remote provisioning and cleanup. It disables its
//! hosts and publisher group after success or failure and retains the private
//! panels. A forced stop can leave remote objects and temporary fixture files.
//! Use the runner's recorded IDs and verify their names before disabling the
//! corresponding synthetic objects.

use super::*;

#[path = "lab_p5_04_graph_title_update.rs"]
mod graph_title_update;
#[path = "lab_p5_04_large_shared_cards.rs"]
mod large_shared_cards;

// The declaration order must survive instead of sorting by slot ID.
const SLOTS: [&str; 3] = ["slot-z", "slot-a", "slot-m"];
const CARDS: &str = "Repeated item";

#[derive(Clone, Copy)]
struct Geometry {
    graph_size: [u16; 2],
    card_size: [u16; 2],
    card_positions: &'static [[u16; 2]],
}

const BASELINE: Geometry = Geometry {
    graph_size: [18, 4],
    card_size: [12, 4],
    card_positions: &[[18, 0], [30, 0], [42, 0]],
};
const RESIZED: Geometry = Geometry {
    graph_size: [22, 5],
    card_size: [14, 4],
    card_positions: &[[22, 0], [36, 0]],
};
const WRAPPED: Geometry = Geometry {
    graph_size: [30, 6],
    card_size: [16, 6],
    card_positions: &[[30, 0], [46, 0], [0, 6]],
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Exercise {
    Baseline,
    ReorderedReadback,
    Geometry,
    SharedSources,
    SharedHistory,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sharing {
    Separate,
    DistinctGraphKeys,
    Full,
    Partial,
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and three isolated hosts with two inherited numeric metrics"]
async fn lab_p5_04_graph_repeated_cards_http() {
    exercise_graph_repeated_cards(Exercise::Baseline).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and three isolated hosts with two inherited numeric metrics"]
async fn lab_p5_04_graph_repeated_cards_reordered_readback_http() {
    exercise_graph_repeated_cards(Exercise::ReorderedReadback).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and three isolated hosts with two inherited numeric metrics"]
async fn lab_p5_04_graph_repeated_cards_geometry_http() {
    exercise_graph_repeated_cards(Exercise::Geometry).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and three isolated hosts with an inherited numeric metric"]
async fn lab_p5_04_graph_repeated_cards_shared_sources_http() {
    exercise_graph_repeated_cards(Exercise::SharedSources).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and three isolated hosts with freshly seeded history"]
async fn lab_p5_04_graph_repeated_cards_seeded_history_http() {
    exercise_graph_repeated_cards(Exercise::SharedHistory).await;
}

async fn exercise_graph_repeated_cards(exercise: Exercise) {
    let mut run = start_fixture().await;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let prefix = format!("/api/connections/{}", run.connection);
    let mut saved = Vec::new();
    let cases: &[_] = match exercise {
        Exercise::Baseline => &[
            (2, false, BASELINE),
            (3, false, BASELINE),
            (2, true, BASELINE),
            (3, true, BASELINE),
        ],
        Exercise::ReorderedReadback => &[(2, false, BASELINE), (3, true, BASELINE)],
        Exercise::Geometry => &[(2, false, RESIZED), (3, false, WRAPPED)],
        Exercise::SharedSources => &[
            (2, false, BASELINE),
            (3, false, BASELINE),
            (2, true, BASELINE),
            (3, true, BASELINE),
        ],
        Exercise::SharedHistory => &[(3, false, BASELINE)],
    };
    for &(count, lose_response, geometry) in cases {
        let name = format!(
            "ZDS graph and cards {} {stamp} {count} {lose_response}",
            run.fixture.tag
        );
        let before = run.proxy.writes();
        let shared = matches!(exercise, Exercise::SharedSources | Exercise::SharedHistory);
        let sharing = if shared {
            Sharing::Full
        } else {
            Sharing::Separate
        };
        let (draft, ids, items) =
            graph_and_cards_draft(&run, count, geometry, sharing, &name).await;
        let app = &run.app;
        let root = format!("/api/drafts/{}", draft.local_id);
        let plan_path = format!("{root}/portable-publication/plan");
        let body = json!({
            "connection_id":run.connection, "revision":draft.revision,
            "name":name, "create_another":false
        });
        if exercise == Exercise::Geometry && count == 2 {
            reject_invalid_geometry_edits(app, &draft).await;
            reject_full_grid(&run, &format!("{name} full grid")).await;
            assert_eq!(run.proxy.writes(), before);
        }
        bind_sources(
            app,
            &draft.local_id,
            draft.revision,
            &ids[..2],
            &items,
            None,
        )
        .await;
        if !lose_response && exercise == Exercise::Baseline {
            bind_sources_for(
                app,
                &draft.local_id,
                draft.revision,
                &ids[2..ids.len() - 1],
                &items,
                None,
                (0, 1),
            )
            .await;
            let (status, rejected) = app.call("POST", &plan_path, Some(body.clone())).await;
            assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
            assert!(rejected["handle"].is_null());
            assert_eq!(run.proxy.writes(), before);
        }
        if exercise == Exercise::SharedSources && !lose_response && count == 2 {
            check_independent_shared_reviews(app, &draft, &items, &ids[2..], &plan_path, &body)
                .await;
            reject_partial_sharing(&run, &format!("{name} partial")).await;
            assert_eq!(run.proxy.writes(), before);
        }
        bind_sources_for(
            app,
            &draft.local_id,
            draft.revision,
            &ids[2..],
            &items,
            None,
            (0, 1),
        )
        .await;
        if exercise == Exercise::SharedSources && !lose_response {
            reject_replaced_shared_item(&run, &root, &plan_path, &body).await;
            assert_eq!(run.proxy.writes(), before);
        }
        if !lose_response && exercise == Exercise::Baseline {
            let group = run
                .fixture
                .hidden_group
                .as_deref()
                .expect("synthetic group");
            for access in [
                json!({"private":false}),
                json!({"private":true,"owner":"1"}),
                json!({"private":true,"users":[{"id":"1","permission":"read_only"}]}),
                json!({"private":true,"groups":[{"id":group,"permission":"read_only"}]}),
            ] {
                let mut request = body.clone();
                request["access"] = access;
                let (status, rejected) = app.call("POST", &plan_path, Some(request)).await;
                assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
                assert!(rejected["handle"].is_null());
                assert_eq!(run.proxy.writes(), before);
            }

            let faults: &[_] = if count == 3 {
                &[HIDDEN_REPEATED_ITEM, ROLE_CHANGED, VERSION_CHANGED]
            } else {
                &[ROLE_CHANGED, VERSION_CHANGED]
            };
            for &fault in faults {
                let (status, plan) = app.call("POST", &plan_path, Some(body.clone())).await;
                assert_eq!(status, StatusCode::OK, "{plan}");
                run.proxy.fault.store(fault, Ordering::SeqCst);
                let (status, rejected) = app
                    .call(
                        "POST",
                        &format!("{root}/publication/confirm"),
                        Some(json!({
                            "handle":plan["handle"], "plan_id":plan_id(&plan),
                            "confirmed":true, "name":name
                        })),
                    )
                    .await;
                run.proxy.fault.store(CLEAN, Ordering::SeqCst);
                if status == StatusCode::OK {
                    assert_eq!(
                        rejected["state"], "failed_before_send",
                        "{fault}: {rejected}"
                    );
                    check_journal(app, plan_id(&plan), "failed_before_send", 0);
                } else {
                    assert_eq!(status, StatusCode::CONFLICT, "{fault}: {rejected}");
                    assert!(
                        PublishJournal::new(app.storage.path().to_path_buf())
                            .entry(plan_id(&plan))
                            .is_err()
                    );
                }
                assert_eq!(run.proxy.writes(), before);
            }
        }

        let mut request = body;
        if (count == 2) != lose_response {
            request["access"] = json!({"private":true,"users":[],"groups":[]});
        }
        let (status, plan) = app.call("POST", &plan_path, Some(request)).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        let operation = plan_id(&plan).to_owned();
        let expected = expected_dashboard(&run.proxy, &name, &ids, geometry);
        if exercise == Exercise::ReorderedReadback {
            let observation = ReadOrder {
                name: name.clone(),
                first_read_by_name: lose_response,
                dashboardid: None,
                first: None,
                reordered: false,
            };
            assert!(
                run.proxy
                    .read_order
                    .lock()
                    .expect("read order guard")
                    .replace(observation)
                    .is_none()
            );
        }
        run.proxy
            .expect_write("dashboard.create", expected.clone(), lose_response);
        let report = confirm_plan(app, &root, &plan, Some(&name)).await;
        assert_eq!(run.proxy.writes(), before + 1);
        let link_path = format!("{root}/deployments");
        let final_state = if lose_response {
            assert_eq!(report["state"], "unknown_outcome", "{report}");
            check_journal(app, &operation, "unknown_outcome", 1);
            let (status, report) = app
                .call("POST", &format!("{prefix}/disconnect"), Some(json!({})))
                .await;
            assert_eq!(status, StatusCode::OK, "{report}");
            run.app.reopen().await;
            check_journal(&run.app, &operation, "unknown_outcome", 1);
            let (status, links) = run.app.call("GET", &link_path, None).await;
            assert_eq!(status, StatusCode::OK, "{links}");
            assert_eq!(links["deployments"], json!([]));
            assert_eq!(links["recovery"].as_array().map(Vec::len), Some(1));
            assert_eq!(links["recovery"][0]["operation_id"], operation);
            assert_eq!(links["recovery"][0]["state"], "unknown_outcome");
            assert_eq!(links["recovery"][0]["sends"], 1);
            run.proxy.hide_reads.store(false, Ordering::SeqCst);
            let (status, report) = run
                .app
                .call(
                    "POST",
                    &format!("{prefix}/connect"),
                    Some(json!({"secret":env("ZDS_MIXED_AU_PASSWORD")})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{report}");
            assert_eq!(report["connected"], true);
            assert_eq!(report["profile"]["mode"], "read_only");
            reconcile(&run.app, &run.proxy, &operation, before + 1).await;
            "reconciled_verified"
        } else {
            assert_eq!(report["state"], "verified", "{report}");
            "verified"
        };
        check_journal(&run.app, &operation, final_state, 1);
        if exercise == Exercise::ReorderedReadback {
            let observation = run
                .proxy
                .read_order
                .lock()
                .expect("read order guard")
                .take()
                .expect("scoped read order observation");
            assert!(
                observation.reordered,
                "mapping did not see the reordered snapshot"
            );
        }
        // The proxy leaves this independent server read intact.
        let link = verify_read_back(&run, &link_path, &draft, &operation, &expected, count).await;
        if exercise == Exercise::SharedHistory {
            verify_seeded_history(&run, &ids).await;
        }
        saved.push((link_path, link, operation, final_state));

        if lose_response && count == 2 {
            let (status, report) = run
                .app
                .call(
                    "POST",
                    &format!("{prefix}/enable-writes"),
                    Some(json!({"confirmed":true})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{report}");
        }
    }
    let (status, report) = run
        .app
        .call("POST", &format!("{prefix}/disconnect"), Some(json!({})))
        .await;
    assert_eq!(status, StatusCode::OK, "{report}");
    run.app.reopen().await;
    for (path, link, operation, state) in saved {
        let (status, reopened) = run.app.call("GET", &path, None).await;
        assert_eq!(status, StatusCode::OK, "{reopened}");
        assert_eq!(reopened["deployments"], json!([link]));
        assert_eq!(reopened["recovery"], json!([]));
        check_journal(&run.app, &operation, state, 1);
    }
    assert_eq!(run.proxy.writes(), cases.len());
    run.proxy_task.abort();
}

#[derive(Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
struct HistorySample {
    itemid: String,
    clock: String,
    value: String,
}

async fn lab_rpc(
    proxy: &MixedProxy,
    method: &str,
    params: Value,
    session: Option<&str>,
) -> Result<Value, reqwest::Error> {
    let request = proxy.client.post(proxy.upstream.clone()).json(&json!({
        "jsonrpc":"2.0","id":1,"method":method,"params":params
    }));
    let request = if let Some(session) = session {
        request.bearer_auth(session)
    } else {
        request
    };
    request.send().await?.error_for_status()?.json().await
}

async fn verify_seeded_history(run: &RunningFixture, ids: &[String]) {
    let card_ids = &ids[2..];
    assert_eq!(&card_ids[..2], &ids[..2]);
    let fixture: Value = serde_json::from_slice(
        &std::fs::read(env("ZDS_MIXED_AU_FIXTURE")).expect("synthetic fixture"),
    )
    .expect("fixture metadata");
    let mut expected: Vec<HistorySample> =
        serde_json::from_value(fixture["history"].clone()).expect("seeded history metadata");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("test clock")
        .as_secs();
    let cutoff = now - 300;
    assert_eq!(expected.len(), card_ids.len() * 3);
    for itemid in card_ids {
        let clocks: BTreeSet<_> = expected
            .iter()
            .filter(|row| row.itemid == *itemid)
            .map(|row| row.clock.parse::<u64>().expect("Unix timestamp"))
            .collect();
        assert_eq!(clocks.len(), 3);
        assert!(clocks.iter().all(|clock| (cutoff..=now).contains(clock)));
    }

    let login = lab_rpc(
        &run.proxy,
        "user.login",
        json!({
            "username":run.fixture.username,"password":env("ZDS_MIXED_AU_PASSWORD")
        }),
        None,
    )
    .await
    .expect("independent lab session");
    let session = login["result"].as_str().expect("lab login result");
    let result = lab_rpc(
        &run.proxy,
        "history.get",
        json!({
            "history":3,"itemids":card_ids,"output":["itemid","clock","value"],"time_from":cutoff,
            "limit":expected.len()+1
        }),
        Some(session),
    )
    .await;
    let logout = lab_rpc(&run.proxy, "user.logout", json!([]), Some(session)).await;
    assert_eq!(logout.expect("lab logout")["result"], true);
    let mut observed: Vec<HistorySample> =
        serde_json::from_value(result.expect("lab history read")["result"].clone())
            .expect("history rows");
    expected.sort();
    observed.sort();
    assert_eq!(observed, expected);
}

pub(super) struct ReadOrder {
    name: String,
    first_read_by_name: bool,
    dashboardid: Option<String>,
    first: Option<Value>,
    reordered: bool,
}

impl ReadOrder {
    pub(super) fn observe_create(&mut self, params: &Value, id: &Value) {
        assert_eq!(params["name"], self.name);
        let id = id.as_str().expect("scoped dashboard ID");
        assert!(self.dashboardid.replace(id.to_owned()).is_none());
    }

    pub(super) fn reorder_second_read(&mut self, params: &Value, result: &mut Value) {
        let Some(id) = self.dashboardid.as_deref() else {
            return;
        };
        let by_id = params["dashboardids"] == json!([id]);
        let by_name = params["filter"]["name"] == json!([self.name]);
        if self.reordered
            || !(by_id || by_name)
            || !["selectPages", "selectUsers", "selectUserGroups"]
                .iter()
                .all(|&key| params[key] == "extend")
        {
            return;
        }
        let Some(document) = result
            .as_array_mut()
            .and_then(|rows| rows.iter_mut().find(|row| row["dashboardid"] == id))
        else {
            return;
        };
        assert_eq!(document["name"], self.name);
        let Some(first) = self.first.as_ref() else {
            if self.first_read_by_name {
                assert!(
                    by_name,
                    "expected read-back by exact name after the lost create response"
                );
            } else {
                assert!(by_id, "expected read-back by the created dashboard ID");
            }
            self.first = Some(document.clone());
            return;
        };
        assert!(by_id, "expected the mapping read by dashboard ID");
        let widgets = document["pages"][0]["widgets"]
            .as_array_mut()
            .expect("scoped widgets");
        widgets.reverse();
        let graph = widgets
            .iter_mut()
            .find(|widget| widget["type"] == "svggraph")
            .expect("scoped graph");
        graph["fields"]
            .as_array_mut()
            .expect("scoped graph fields")
            .reverse();
        assert_ne!(&*document, first);
        assert_eq!(canonical_document(document), canonical_document(first));
        self.reordered = true;
    }
}

async fn graph_and_cards_draft(
    run: &RunningFixture,
    count: usize,
    geometry: Geometry,
    sharing: Sharing,
    name: &str,
) -> (
    OfflineDashboard,
    Vec<String>,
    Vec<zdashstitch_zabbix::ItemDetails>,
) {
    graph_and_cards_draft_for_slots(run, &SLOTS[..count], geometry, sharing, name).await
}

async fn graph_and_cards_draft_for_slots(
    run: &RunningFixture,
    slots: &[&str],
    geometry: Geometry,
    sharing: Sharing,
    name: &str,
) -> (
    OfflineDashboard,
    Vec<String>,
    Vec<zdashstitch_zabbix::ItemDetails>,
) {
    let count = slots.len();
    let third = run
        .fixture
        .replacement_host
        .as_ref()
        .expect("third synthetic host");
    let mut ids = run.proxy.itemids[..2].to_vec();
    if sharing == Sharing::DistinctGraphKeys {
        ids[1] = run.fixture.hosts[1].items["zds.au.alternate"]
            .itemid
            .clone();
    }
    ids.extend(
        run.fixture
            .hosts
            .iter()
            .chain(std::iter::once(third))
            .chain(&run.fixture.additional_hosts)
            .take(count)
            .map(|host| host.items["zds.au.item"].itemid.clone()),
    );
    assert_eq!(ids.len(), count + 2);
    assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), ids.len());
    let service = run.app.connections.service().expect("connections");
    let guard = service.lock().await;
    let reader = guard.reader().expect("live reader");
    let items = reader.items_by_ids(&ids).await.expect("fixture items");
    assert_eq!(items.len(), ids.len());
    let ordered: Vec<_> = ids
        .iter()
        .map(|id| {
            items
                .iter()
                .find(|item| item.itemid == *id)
                .expect("fixture item")
        })
        .collect();
    assert_eq!(
        ordered[2..]
            .iter()
            .map(|item| &item.hostid)
            .collect::<BTreeSet<_>>()
            .len(),
        count
    );
    assert_eq!(ordered[0].hostid, ordered[2].hostid);
    assert_eq!(ordered[1].hostid, ordered[3].hostid);
    let mut catalogs = serde_json::Map::new();
    let mut refs = Vec::new();
    let mut groups = vec![("cards", &ordered[2..])];
    match sharing {
        Sharing::Full => {}
        Sharing::DistinctGraphKeys => {
            groups.push(("graph", &ordered[..1]));
            groups.push(("graph-second", &ordered[1..2]));
        }
        Sharing::Separate | Sharing::Partial => groups.push(("graph", &ordered[..2])),
    }
    for (id, sources) in groups {
        let item = sources[0];
        let identity = reader
            .portable_item_identity(&item.itemid)
            .await
            .expect("fixture lineage")
            .expect("inherited fixture metric");
        for source in &sources[1..] {
            assert_eq!(
                (&source.key, source.value_type, &source.units),
                (&item.key, item.value_type, &item.units)
            );
            assert_eq!(
                reader
                    .portable_item_identity(&source.itemid)
                    .await
                    .expect("fixture lineage")
                    .as_ref(),
                Some(&identity)
            );
        }
        let value_type = match item.value_type {
            0 => "numeric_float",
            3 => "numeric_unsigned",
            _ => panic!("numeric fixture"),
        };
        let (template, origin) = identity;
        catalogs.insert(id.to_owned(), json!({
            "format":"zdashstitch.metrics/v1","catalog_id":id,
            "export_profile":"portable_with_public_keys","source":{"kind":"manual","template_uuid":template},
            "diagnostics":[],"metrics":[{"id":"probe","name":"Probe","selector":{"kind":"key","value":item.key},
                "value_type":value_type,"origin":"template_item","units":item.units,"uuid":origin}]
        }));
        refs.push(json!({"id":id,"file":format!("metrics/{id}.yaml")}));
    }
    drop(guard);
    let series = slots[..2]
        .iter()
        .enumerate()
        .map(|(index, slot)| {
            let catalog = if sharing == Sharing::Full || (sharing == Sharing::Partial && index == 0)
            {
                ids[index] = ids[index + 2].clone();
                "cards"
            } else if sharing == Sharing::DistinctGraphKeys && index == 1 {
                "graph-second"
            } else {
                "graph"
            };
            json!({"metric":{"catalog":catalog,"metric":"probe"},
            "hosts":{"role":"targets","selection":"slot","slot_id":slot}})
        })
        .collect::<Vec<_>>();
    let [graph_width, graph_height] = geometry.graph_size;
    let [card_width, card_height] = geometry.card_size;
    let bundle = serde_json::from_value(json!({"project":{
        "format":"zdashstitch.project/v2","project_id":"graph-and-cards-fixture","kind":"dashboard",
        "provenance":{"kind":"local"},"declared_compatibility":{"minimum":"8.0.0"},
        "catalogs":refs,"roles":{"targets":{"cardinality":"many","slots":slots}},
        "root":{"id":"graph-and-cards-fixture","kind":"global","name":name,"pages":[
            {"id":"page","name":"Metrics","widgets":[
                {"type":"graph","id":"graph","title":"Graph","expansion":"series_per_host",
                 "layout":{"mode":"fixed","x":0,"y":0,"w":graph_width,"h":graph_height},"series":series},
                {"type":"item_value","id":"repeated","title":CARDS,"expansion":"widget_per_host",
                 "layout":{"mode":"auto","w":card_width,"h":card_height},"metric":{"catalog":"cards","metric":"probe"},
                 "hosts":{"role":"targets","selection":"all"}}
            ]}
        ]}
    },"catalogs":catalogs})).expect("mixed portable shape");
    let package = build_typed_package_bytes(&bundle).expect("build portable package");
    let draft = OfflineDashboardStore::new(run.app.storage.path().to_path_buf())
        .save_imported(read_typed_package_bytes(&package).expect("read portable package"))
        .expect("save mixed draft");
    (draft, ids, items)
}

async fn reject_invalid_geometry_edits(app: &App, draft: &OfflineDashboard) {
    let path = format!(
        "/api/library/offline-dashboards/{}/pages/page",
        draft.local_id
    );
    let (status, before) = app.call("GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "{before}");
    let (status, lease) = app
        .call(
            "POST",
            &format!("{path}/edit-session"),
            Some(json!({"take_over":false})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{lease}");
    let token = lease["token"].as_str().expect("editor lease");
    let [graph_width, graph_height] = RESIZED.graph_size;
    let [card_width, card_height] = RESIZED.card_size;
    let normal_graph = json!({"mode":"fixed","x":0,"y":0,"w":graph_width,"h":graph_height});
    let normal_cards = json!({"mode":"auto","w":card_width,"h":card_height});
    let graph_metrics: Vec<_> = SLOTS[..2]
        .iter()
        .map(|slot| {
            json!({"catalog_id":"graph","metric_id":"probe",
                "hosts":{"role":"targets","selection":"slot","slot_id":slot}})
        })
        .collect();
    for (label, graph, cards) in [
        (
            "overlap",
            normal_graph,
            json!({"mode":"fixed","x":0,"y":0,"w":card_width,"h":card_height}),
        ),
        (
            "bounds",
            json!({"mode":"fixed","x":71,"y":0,"w":2,"h":4}),
            normal_cards,
        ),
    ] {
        let (status, rejected) = app.editor_call(&path, token, json!({
            "expected_revision":draft.revision,"page":{
                "name":"Metrics","catalogs":draft.catalog_versions,"roles":draft.bundle.project.roles,
                "widgets":[
                    {"kind":"graph","widget_id":"graph","title":"Graph","layout":graph,"metrics":graph_metrics},
                    {"kind":"item_value","widget_id":"repeated","title":CARDS,"layout":cards,
                     "expansion":"widget_per_host","metric":{"catalog_id":"cards","metric_id":"probe"},
                     "hosts":{"role":"targets","selection":"all"}}
                ]
            }
        })).await;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{label}: {rejected}"
        );
        assert_eq!(
            rejected["code"], "offline_page_invalid",
            "{label}: {rejected}"
        );
    }
    let (status, released) = app
        .editor_call(&format!("{path}/edit-session/release"), token, json!({}))
        .await;
    assert_eq!(status, StatusCode::OK, "{released}");
    let (status, after) = app.call("GET", &path, None).await;
    assert_eq!(status, StatusCode::OK, "{after}");
    assert_eq!(after, before);
}

async fn reject_full_grid(run: &RunningFixture, name: &str) {
    let geometry = Geometry {
        graph_size: [72, 64],
        ..RESIZED
    };
    let (draft, ids, items) =
        graph_and_cards_draft(run, 2, geometry, Sharing::Separate, name).await;
    let app = &run.app;
    let revision = draft.revision;
    let local_id = &draft.local_id;
    bind_sources(app, local_id, revision, &ids[..2], &items, None).await;
    bind_sources_for(app, local_id, revision, &ids[2..], &items, None, (0, 1)).await;
    let (status, rejected) = app
        .call(
            "POST",
            &format!("/api/drafts/{local_id}/portable-publication/plan"),
            Some(json!({"connection_id":run.connection, "revision":revision, "name":name, "create_another":false})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["code"], "no_layout_space", "{rejected}");
    assert!(rejected["handle"].is_null());
}

async fn check_independent_shared_reviews(
    app: &App,
    draft: &OfflineDashboard,
    items: &[zdashstitch_zabbix::ItemDetails],
    cards: &[String],
    plan_path: &str,
    body: &Value,
) {
    let root = format!("/api/drafts/{}", draft.local_id);
    let review_path = format!("{root}/portable-lld-review");
    let confirm_path = format!("{root}/portable-lld-confirm");
    let review = |widget, field, id: &str| {
        let host = &items
            .iter()
            .find(|item| item.itemid == id)
            .expect("fixture item")
            .hostid;
        json!({"revision":draft.revision,"page_index":0,"widget_index":widget,"field_index":field,"hostid":host})
    };
    let preview = async |review: &Value| {
        let (status, result) = app.call("POST", &review_path, Some(review.clone())).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        assert!(result["fingerprint"].is_string());
        result
    };
    let other_card = review(1, 1, &cards[1]);
    let other_preview = preview(&other_card).await;
    let (status, confirmed) = app
        .call(
            "POST",
            &confirm_path,
            Some(json!({
                "review":other_card,"itemid":cards[1],"fingerprint":other_preview["fingerprint"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{confirmed}");

    let (status, missing) = app.call("POST", plan_path, Some(body.clone())).await;
    assert_eq!(status, StatusCode::CONFLICT, "{missing}");
    assert_eq!(missing["code"], "portable_lld_binding_missing");
    assert!(missing["handle"].is_null());

    let card = review(1, 0, &cards[0]);
    let graph = review(0, 0, &cards[0]);
    let graph_preview = preview(&graph).await;
    let card_preview = preview(&card).await;
    assert_ne!(graph_preview["fingerprint"], card_preview["fingerprint"]);
    let (status, wrong_address) = app
        .call(
            "POST",
            &confirm_path,
            Some(json!({
                "review":card,"itemid":cards[0],"fingerprint":graph_preview["fingerprint"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{wrong_address}");
    assert_eq!(wrong_address["code"], "portable_lld_review_changed");
    let (status, still_missing) = app.call("POST", plan_path, Some(body.clone())).await;
    assert_eq!(status, StatusCode::CONFLICT, "{still_missing}");
    assert_eq!(still_missing["code"], "portable_lld_binding_missing");
    assert!(still_missing["handle"].is_null());
}

async fn reject_partial_sharing(run: &RunningFixture, name: &str) {
    let (draft, ids, items) = graph_and_cards_draft(run, 2, BASELINE, Sharing::Partial, name).await;
    let app = &run.app;
    let revision = draft.revision;
    let local_id = &draft.local_id;
    assert_eq!(ids[0], ids[2]);
    assert_ne!(ids[1], ids[3]);
    bind_sources(app, local_id, revision, &ids[..2], &items, None).await;
    bind_sources_for(app, local_id, revision, &ids[2..], &items, None, (0, 1)).await;
    let (status, rejected) = app.call("POST", &format!("/api/drafts/{local_id}/portable-publication/plan"), Some(json!({
        "connection_id":run.connection, "revision":revision, "name":name, "create_another":false
    }))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["code"], "portable_materialization_unsupported");
    assert!(rejected["handle"].is_null());
}

async fn reject_replaced_shared_item(
    run: &RunningFixture,
    root: &str,
    plan_path: &str,
    body: &Value,
) {
    let app = &run.app;
    let (status, plan) = app.call("POST", plan_path, Some(body.clone())).await;
    assert_eq!(status, StatusCode::OK, "{plan}");
    run.proxy
        .fault
        .store(REPLACED_SHARED_ITEM, Ordering::SeqCst);
    let report = confirm_plan(app, root, &plan, body["name"].as_str()).await;
    run.proxy.fault.store(CLEAN, Ordering::SeqCst);
    assert_eq!(report["state"], "failed_before_send", "{report}");
    check_journal(app, plan_id(&plan), "failed_before_send", 0);
}

fn expected_dashboard(proxy: &MixedProxy, name: &str, ids: &[String], geometry: Geometry) -> Value {
    let [mut graph, _] = proxy.widget_rows(0);
    graph["fields"][1]["value"] = json!(ids[0]);
    graph["fields"][3]["value"] = json!(ids[1]);
    let card_ids = &ids[2..];
    let [graph_width, graph_height] = geometry.graph_size;
    graph["width"] = json!(graph_width.to_string());
    graph["height"] = json!(graph_height.to_string());
    let mut widgets = vec![graph];
    let [width, height] = geometry.card_size.map(|size| size.to_string());
    widgets.extend(
        card_ids
            .iter()
            .zip(&geometry.card_positions[..card_ids.len()])
            .map(|(id, [x, y])| {
                json!({
                    "type":"item", "name":CARDS, "x":x.to_string(),
                    "y":y.to_string(), "width":width, "height":height, "view_mode":"0",
                    "fields":[{"name":"itemid.0", "type":"4", "value":id}]
                })
            }),
    );
    json!({
        "name":name, "private":"1", "display_period":"30", "auto_start":"1",
        "pages":[{"name":"Metrics", "display_period":"0", "widgets":widgets}]
    })
}

async fn verify_read_back(
    run: &RunningFixture,
    link_path: &str,
    draft: &OfflineDashboard,
    operation: &str,
    expected: &Value,
    count: usize,
) -> Value {
    verify_read_back_for_slots(run, link_path, draft, operation, expected, &SLOTS[..count]).await
}

async fn verify_read_back_for_slots(
    run: &RunningFixture,
    link_path: &str,
    draft: &OfflineDashboard,
    operation: &str,
    expected: &Value,
    slots: &[&str],
) -> Value {
    let count = slots.len();
    let (status, links) = run.app.call("GET", link_path, None).await;
    assert_eq!(status, StatusCode::OK, "{links}");
    assert_eq!(links["deployments"].as_array().map(Vec::len), Some(1));
    assert_eq!(links["recovery"], json!([]));
    let link = &links["deployments"][0];
    assert_eq!(link["last_operation_id"], operation);
    assert_eq!(link["source_revision"], draft.revision);
    let id = link["dashboard"]["dashboardid"]
        .as_str()
        .expect("published dashboard");
    assert!(is_zabbix_id(id));
    let observed = read_dashboard(&run.app, &run.connection, id).await;
    for key in ["name", "private", "display_period", "auto_start"] {
        assert_eq!(observed[key], expected[key], "{key}");
    }
    assert_eq!(observed["userid"], run.fixture.userid);
    assert_eq!(observed["users"], json!([]));
    assert_eq!(observed["userGroups"], json!([]));
    assert_eq!(observed["pages"].as_array().map(Vec::len), Some(1));
    let page = &observed["pages"][0];
    let mapped = &link["dashboard"]["pages"][0];
    assert_eq!(mapped["logical_id"], "page");
    assert_eq!(mapped["dashboard_pageid"], page["dashboard_pageid"]);
    assert!(page["dashboard_pageid"].as_str().is_some_and(is_zabbix_id));
    assert_eq!(page["name"], expected["pages"][0]["name"]);
    assert_eq!(
        page["display_period"],
        expected["pages"][0]["display_period"]
    );
    let remote_widgets = page["widgets"].as_array().expect("read-back widgets");
    let mapped_widgets = mapped["widgets"].as_array().expect("deployed instances");
    assert_eq!(remote_widgets.len(), count + 1);
    assert_eq!(mapped_widgets.len(), count + 1);
    let expected_widgets = expected["pages"][0]["widgets"]
        .as_array()
        .expect("planned widgets");
    let instances = [("graph", None)]
        .into_iter()
        .chain(slots.iter().map(|&slot| ("repeated", Some(slot))));
    let mut ids = BTreeSet::new();
    for ((logical, slot), widget) in instances.zip(expected_widgets) {
        let actual = remote_widgets
            .iter()
            .find(|row| row["x"] == widget["x"] && row["y"] == widget["y"])
            .expect("widget at planned position");
        let instance = mapped_widgets
            .iter()
            .find(|row| row["logical_id"] == logical && row["slot_id"].as_str() == slot)
            .expect("deployed instance");
        let widgetid = actual["widgetid"].as_str().expect("published widget ID");
        assert!(is_zabbix_id(widgetid) && ids.insert(widgetid));
        assert_eq!(instance["widgetid"], widgetid);
        let mut with_id = widget.clone();
        with_id["widgetid"] = json!(widgetid);
        let canonical_widget =
            |widget: &Value| canonical_document(&json!({"pages":[{"widgets":[widget]}]}));
        assert_eq!(
            canonical_widget(actual),
            canonical_widget(&with_id),
            "{logical} {slot:?}"
        );
    }
    link.clone()
}
