// SPDX-License-Identifier: MIT OR Apache-2.0

use super::*;

#[path = "lab_p5_04_shared_cards_timings.rs"]
mod shared_cards_timings;

// The fixture describes the first three hosts as usual, then the remaining
// synthetic hosts in additional_hosts. Their order defines the card slots.
const SLOTS: [&str; 16] = [
    "node-z", "node-a", "node-m", "node-b", "node-y", "node-c", "node-x", "node-d", "node-w",
    "node-e", "node-v", "node-f", "node-u", "node-g", "node-t", "node-h",
];
const WRAPPED: Geometry = Geometry {
    graph_size: [30, 6],
    card_size: [14, 6],
    card_positions: &[
        [30, 0],
        [44, 0],
        [58, 0],
        [0, 6],
        [14, 6],
        [28, 6],
        [42, 6],
        [56, 6],
        [0, 12],
        [14, 12],
        [28, 12],
        [42, 12],
        [56, 12],
        [0, 18],
        [14, 18],
        [28, 18],
    ],
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and eight isolated synthetic hosts"]
async fn lab_p5_04_large_shared_cards_http() {
    exercise_large_shared_cards(
        &[(4, false), (8, false), (4, true), (8, true)],
        Sharing::Full,
        Some(NegativeCase {
            count: 4,
            missing_cards: &[0],
            faults: &[REPLACED_SHARED_ITEM, ROLE_CHANGED, VERSION_CHANGED],
        }),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and seven isolated synthetic hosts"]
async fn lab_p5_04_mid_shared_cards_http() {
    exercise_large_shared_cards(
        &[(5, false), (6, false), (7, false), (7, true)],
        Sharing::Full,
        Some(NegativeCase {
            count: 7,
            missing_cards: &[6],
            faults: &[
                HIDDEN_PENULTIMATE_CARD,
                HIDDEN_TAIL_CARD,
                ROLE_CHANGED,
                VERSION_CHANGED,
            ],
        }),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and sixteen isolated synthetic hosts"]
async fn lab_p5_04_upper_shared_cards_http() {
    exercise_large_shared_cards(
        &[(9, false), (16, false), (16, true)],
        Sharing::Full,
        Some(NegativeCase {
            count: 16,
            missing_cards: &[15, 14],
            faults: &[
                HIDDEN_PENULTIMATE_CARD,
                HIDDEN_TAIL_CARD,
                ROLE_CHANGED,
                VERSION_CHANGED,
            ],
        }),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and sixteen isolated synthetic hosts"]
async fn lab_p5_04_intermediate_shared_cards_http() {
    let cases: Vec<_> = (10..=15).map(|count| (count, false)).collect();
    exercise_large_shared_cards(&cases, Sharing::Full, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and sixteen isolated synthetic CPU/MEM hosts"]
async fn lab_p5_04_large_disjoint_cards_http() {
    exercise_large_shared_cards(
        &[(4, false), (16, false), (16, true)],
        Sharing::Separate,
        None,
    )
    .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and sixteen isolated synthetic CPU/MEM hosts"]
async fn lab_p5_04_intermediate_disjoint_cards_http() {
    let cases: Vec<_> = (5..=15).map(|count| (count, false)).collect();
    exercise_large_cards(&cases, Sharing::Separate, None, false).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and sixteen isolated hosts with three exact metrics"]
async fn lab_p5_04_distinct_graph_keys_http() {
    let cases: Vec<_> = (4..=16)
        .map(|count| (count, false))
        .chain([(16, true)])
        .collect();
    exercise_large_cards(
        &cases,
        Sharing::DistinctGraphKeys,
        Some(NegativeCase {
            count: 4,
            missing_cards: &[0],
            faults: &[REPLACED_SHARED_ITEM, STALE_DETAILS_GRAPH],
        }),
        true,
    )
    .await;
}

#[derive(Clone, Copy)]
struct NegativeCase {
    count: usize,
    missing_cards: &'static [usize],
    faults: &'static [u8],
}

async fn exercise_large_shared_cards(
    cases: &[(usize, bool)],
    sharing: Sharing,
    negative: Option<NegativeCase>,
) {
    exercise_large_cards(cases, sharing, negative, sharing == Sharing::Separate).await;
}

async fn exercise_large_cards(
    cases: &[(usize, bool)],
    sharing: Sharing,
    negative: Option<NegativeCase>,
    check_disjoint_failures: bool,
) {
    let mut run = start_fixture().await;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    let connection_path = format!("/api/connections/{}", run.connection);
    let mut verified = Vec::new();
    for (case_index, &(count, lose_response)) in cases.iter().enumerate() {
        let name = format!(
            "ZDS shared cards {} {stamp} {count} {lose_response}",
            run.fixture.tag
        );
        let before = run.proxy.writes();
        let slots = &SLOTS[..count];
        let (draft, ids, items) =
            graph_and_cards_draft_for_slots(&run, slots, WRAPPED, sharing, &name).await;
        if sharing == Sharing::Full {
            assert_eq!(&ids[..2], &ids[2..4]);
        } else {
            assert_eq!(ids.iter().collect::<BTreeSet<_>>().len(), count + 2);
            let second_key = if sharing == Sharing::DistinctGraphKeys {
                "zds.au.alternate"
            } else {
                "zds.au.graph"
            };
            for (id, key) in ids.iter().zip(
                ["zds.au.graph", second_key]
                    .into_iter()
                    .chain(std::iter::repeat("zds.au.item")),
            ) {
                assert!(
                    items
                        .iter()
                        .any(|item| item.itemid == *id && item.key == key)
                );
            }
        }
        verify_enabled_hosts(&run, &ids[2..], &items).await;
        let root = format!("/api/drafts/{}", draft.local_id);
        let plan_path = format!("{root}/portable-publication/plan");
        let body = create_body(&run, &draft, &name);
        let failures = negative.filter(|case| count == case.count && !lose_response);
        confirm_each_address(
            &run,
            &draft,
            &ids,
            &items,
            failures.map(|case| (plan_path.as_str(), &body, case.missing_cards[0])),
        )
        .await;
        if let Some(case) = failures {
            for &index in &case.missing_cards[1..] {
                reject_missing_address(&run, slots, &format!("{name} missing {index}"), index)
                    .await;
            }
            reject_partial_sharing(&run, slots, &format!("{name} partial")).await;
            reject_drift(&run, &root, &plan_path, &body, before, case.faults).await;
        }
        assert_eq!(run.proxy.writes(), before);
        let (status, plan) = run.app.call("POST", &plan_path, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{plan}");
        assert_eq!(plan["plan"]["write_requests"], 1);
        let operation = plan_id(&plan).to_owned();
        let expected = expected_dashboard(&run.proxy, &name, &ids, WRAPPED);
        run.proxy
            .expect_write("dashboard.create", expected.clone(), lose_response);
        let result = confirm_plan(&run.app, &root, &plan, Some(&name)).await;
        assert_eq!(run.proxy.writes(), before + 1);
        let link_path = format!("{root}/deployments");
        let state = if lose_response {
            assert_eq!(result["state"], "unknown_outcome", "{result}");
            check_journal(&run.app, &operation, "unknown_outcome", 1);
            let (status, result) = run
                .app
                .call(
                    "POST",
                    &format!("{connection_path}/disconnect"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{result}");
            run.app.reopen().await;
            check_journal(&run.app, &operation, "unknown_outcome", 1);
            let (status, pending) = run.app.call("GET", &link_path, None).await;
            assert_eq!(status, StatusCode::OK, "{pending}");
            assert_eq!(pending["deployments"], json!([]));
            assert_eq!(pending["recovery"].as_array().map(Vec::len), Some(1));
            assert_eq!(pending["recovery"][0]["operation_id"], operation);
            assert_eq!(pending["recovery"][0]["sends"], 1);
            run.proxy.hide_reads.store(false, Ordering::SeqCst);
            let (status, result) = run
                .app
                .call(
                    "POST",
                    &format!("{connection_path}/connect"),
                    Some(json!({
                        "secret":env("ZDS_MIXED_AU_PASSWORD")
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{result}");
            assert_eq!(result["profile"]["mode"], "read_only");
            reconcile(&run.app, &run.proxy, &operation, before + 1).await;
            "reconciled_verified"
        } else {
            assert_eq!(result["state"], "verified", "{result}");
            "verified"
        };
        check_journal(&run.app, &operation, state, 1);
        let link =
            verify_read_back_for_slots(&run, &link_path, &draft, &operation, &expected, slots)
                .await;
        verify_enabled_hosts(&run, &ids[2..], &items).await;
        verified.push((link_path, link, operation, state));
        if sharing == Sharing::Separate && !check_disjoint_failures {
            eprintln!(
                "Verified disjoint Create: {count} cards, {} proofs",
                ids.len()
            );
        }
        if lose_response && case_index + 1 < cases.len() {
            let (status, result) = run
                .app
                .call(
                    "POST",
                    &format!("{connection_path}/enable-writes"),
                    Some(json!({"confirmed":true})),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{result}");
        }
    }
    if check_disjoint_failures {
        let (status, result) = run
            .app
            .call(
                "POST",
                &format!("{connection_path}/enable-writes"),
                Some(json!({"confirmed":true})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let before = run.proxy.writes();
        reject_disjoint_failures(
            &run,
            &format!("ZDS disjoint checks {} {stamp}", run.fixture.tag),
            before,
            sharing,
        )
        .await;
        assert_eq!(run.proxy.writes(), before);
    }
    let (status, result) = run
        .app
        .call(
            "POST",
            &format!("{connection_path}/disconnect"),
            Some(json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");
    run.app.reopen().await;
    for (path, link, operation, state) in verified {
        let (status, reopened) = run.app.call("GET", &path, None).await;
        assert_eq!(status, StatusCode::OK, "{reopened}");
        assert_eq!(reopened["deployments"], json!([link]));
        assert_eq!(reopened["recovery"], json!([]));
        check_journal(&run.app, &operation, state, 1);
    }
    assert_eq!(run.proxy.writes(), cases.len());
    run.proxy_task.abort();
}

async fn reject_disjoint_failures(
    run: &RunningFixture,
    name: &str,
    sends: usize,
    sharing: Sharing,
) {
    reject_partial_sharing(run, &SLOTS, &format!("{name} partial")).await;

    let swapped = format!("{name} swapped");
    let swapped_sources = if sharing == Sharing::DistinctGraphKeys {
        sharing
    } else {
        Sharing::Full
    };
    let (draft, mut ids, items) =
        graph_and_cards_draft_for_slots(run, &SLOTS, WRAPPED, swapped_sources, &swapped).await;
    let mut bundle = draft.bundle;
    let ProjectRoot::Dashboard(root) = &mut bundle.project.root else {
        panic!("dashboard draft");
    };
    let Widget::Graph { series, .. } = &mut root.pages[0].widgets[0] else {
        panic!("explicit graph");
    };
    series.swap(0, 1);
    ids.swap(0, 1);
    let draft = OfflineDashboardStore::new(run.app.storage.path().to_path_buf())
        .save_imported(bundle)
        .expect("save swapped test draft");
    if swapped_sources == Sharing::Full {
        assert_eq!(ids[0], ids[3]);
        assert_eq!(ids[1], ids[2]);
    }
    confirm_each_address(run, &draft, &ids, &items, None).await;
    let (status, rejected) = run
        .app
        .call(
            "POST",
            &format!("/api/drafts/{}/portable-publication/plan", draft.local_id),
            Some(create_body(run, &draft, &swapped)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["code"], "portable_create_item_unverified");
    assert!(rejected["handle"].is_null());

    let drift = format!("{name} drift");
    let (draft, ids, items) =
        graph_and_cards_draft_for_slots(run, &SLOTS, WRAPPED, sharing, &drift).await;
    confirm_each_address(run, &draft, &ids, &items, None).await;
    let root = format!("/api/drafts/{}", draft.local_id);
    let path = format!("{root}/portable-publication/plan");
    reject_drift(
        run,
        &root,
        &path,
        &create_body(run, &draft, &drift),
        sends,
        &[HIDDEN_TAIL_CARD, ROLE_CHANGED, VERSION_CHANGED],
    )
    .await;
}

fn create_body(run: &RunningFixture, draft: &OfflineDashboard, name: &str) -> Value {
    json!({"connection_id":run.connection, "revision":draft.revision,"name":name,"create_another":false})
}

async fn verify_enabled_hosts(
    run: &RunningFixture,
    card_ids: &[String],
    items: &[zdashstitch_zabbix::ItemDetails],
) {
    let hosts: BTreeSet<_> = card_ids
        .iter()
        .map(|id| {
            items
                .iter()
                .find(|item| item.itemid == *id)
                .expect("fixture metric")
                .hostid
                .as_str()
        })
        .collect();
    assert_eq!(hosts.len(), card_ids.len());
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
    let observed = lab_rpc(
        &run.proxy,
        "host.get",
        json!({
            "hostids":hosts,"output":["hostid","status"]
        }),
        Some(session),
    )
    .await;
    let logout = lab_rpc(&run.proxy, "user.logout", json!([]), Some(session)).await;
    assert_eq!(logout.expect("lab logout")["result"], true);
    let report = observed.expect("lab host inventory");
    let rows = report["result"].as_array().expect("lab hosts");
    assert_eq!(rows.len(), hosts.len());
    assert_eq!(
        rows.iter()
            .map(|row| row["hostid"].as_str().expect("host ID"))
            .collect::<BTreeSet<_>>(),
        hosts
    );
    assert!(rows.iter().all(|row| row["status"] == "0"));
}

async fn confirm_each_address(
    run: &RunningFixture,
    draft: &OfflineDashboard,
    ids: &[String],
    items: &[zdashstitch_zabbix::ItemDetails],
    test_missing: Option<(&str, &Value, usize)>,
) {
    let app = &run.app;
    let root = format!("/api/drafts/{}", draft.local_id);
    let review_path = format!("{root}/portable-lld-review");
    let confirm_path = format!("{root}/portable-lld-confirm");
    let confirm = async |review: &Value, id: &str, fingerprint: &str| {
        app.call(
            "POST",
            &confirm_path,
            Some(json!({
                "review":review,"itemid":id,"fingerprint":fingerprint
            })),
        )
        .await
    };
    let reject_wrong_address = async |review: &Value, id: &str, graph_fingerprint: &str| {
        let (status, result) = confirm(review, id, graph_fingerprint).await;
        assert_eq!(status, StatusCode::CONFLICT, "{result}");
        assert_eq!(result["code"], "portable_lld_review_changed");
    };
    let mut fingerprints = BTreeSet::new();
    let mut graph_fingerprint = None;
    let mut missing_card = None;
    let missing_index = test_missing.map(|(_, _, index)| index);
    let mut confirmed = 0;
    for (widget, itemids) in [&ids[..2], &ids[2..]].into_iter().enumerate() {
        for (field, id) in itemids.iter().enumerate() {
            let host = &items
                .iter()
                .find(|item| item.itemid == *id)
                .expect("bound host")
                .hostid;
            let review = json!({
                "revision":draft.revision,"page_index":0,"widget_index":widget,"field_index":field,"hostid":host
            });
            let (status, result) = app.call("POST", &review_path, Some(review.clone())).await;
            assert_eq!(status, StatusCode::OK, "{result}");
            let fingerprint = result["fingerprint"].as_str().expect("address fingerprint");
            assert!(
                fingerprints.insert(fingerprint.to_owned()),
                "reused review fingerprint"
            );
            if widget == 0 && field == 0 && missing_index.is_some() {
                graph_fingerprint = Some(fingerprint.to_owned());
            }
            if widget == 1 && missing_index == Some(field) {
                missing_card = Some((review, id, fingerprint.to_owned()));
                continue;
            }
            // Prove address isolation for the shared A source before binding
            // its card. The deliberately missing card may be at the tail.
            if widget == 1 && field == 0 && missing_index.is_some() {
                reject_wrong_address(
                    &review,
                    id,
                    graph_fingerprint.as_deref().expect("Graph review"),
                )
                .await;
            }
            let (status, result) = confirm(&review, id, fingerprint).await;
            assert_eq!(status, StatusCode::OK, "{result}");
            confirmed += 1;
        }
    }
    if let Some((path, body, index)) = test_missing {
        let before = run.proxy.writes();
        let (review, id, fingerprint) = missing_card.expect("unconfirmed card address");
        for attempt in 0..=usize::from(index == 0) {
            let (status, result) = app.call("POST", path, Some(body.clone())).await;
            assert_eq!(status, StatusCode::CONFLICT, "{result}");
            assert_eq!(result["code"], "portable_lld_binding_missing");
            assert!(result["handle"].is_null());
            if index == 0 && attempt == 0 {
                reject_wrong_address(
                    &review,
                    id,
                    graph_fingerprint.as_deref().expect("Graph review"),
                )
                .await;
            }
        }
        let (status, result) = confirm(&review, id, &fingerprint).await;
        assert_eq!(status, StatusCode::OK, "{result}");
        confirmed += 1;
        assert_eq!(run.proxy.writes(), before);
    }
    assert_eq!(confirmed, ids.len());
    assert_eq!(fingerprints.len(), ids.len());
}

async fn reject_partial_sharing(run: &RunningFixture, slots: &[&str], name: &str) {
    let (draft, ids, items) =
        graph_and_cards_draft_for_slots(run, slots, WRAPPED, Sharing::Partial, name).await;
    assert_eq!(ids[0], ids[2]);
    assert_ne!(ids[1], ids[3]);
    confirm_each_address(run, &draft, &ids, &items, None).await;
    let (status, rejected) = run
        .app
        .call(
            "POST",
            &format!("/api/drafts/{}/portable-publication/plan", draft.local_id),
            Some(create_body(run, &draft, name)),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{rejected}");
    assert_eq!(rejected["code"], "portable_create_item_unverified");
    assert!(rejected["handle"].is_null());
}

async fn reject_missing_address(run: &RunningFixture, slots: &[&str], name: &str, index: usize) {
    let (draft, ids, items) =
        graph_and_cards_draft_for_slots(run, slots, WRAPPED, Sharing::Full, name).await;
    let path = format!("/api/drafts/{}/portable-publication/plan", draft.local_id);
    let body = create_body(run, &draft, name);
    confirm_each_address(run, &draft, &ids, &items, Some((&path, &body, index))).await;
}

async fn reject_drift(
    run: &RunningFixture,
    root: &str,
    path: &str,
    body: &Value,
    sends: usize,
    faults: &[u8],
) {
    for &fault in faults {
        let (status, plan) = run.app.call("POST", path, Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "fault {fault}: {plan}");
        let tail_mutations = run.proxy.large_tail_mutations.load(Ordering::SeqCst);
        run.proxy.fault.store(fault, Ordering::SeqCst);
        let (status, result) = run.app.call("POST", &format!("{root}/publication/confirm"), Some(json!({
            "handle":plan["handle"],"plan_id":plan_id(&plan),"confirmed":true,"name":body["name"]
        }))).await;
        run.proxy.fault.store(CLEAN, Ordering::SeqCst);
        if matches!(fault, HIDDEN_PENULTIMATE_CARD | HIDDEN_TAIL_CARD) {
            assert!(
                run.proxy.large_tail_mutations.load(Ordering::SeqCst) > tail_mutations,
                "fault {fault}: test proxy never hid the requested item"
            );
        }
        if status == StatusCode::OK {
            assert_eq!(
                result["state"], "failed_before_send",
                "fault {fault}: {result}"
            );
            check_journal(&run.app, plan_id(&plan), "failed_before_send", 0);
        } else {
            assert_eq!(status, StatusCode::CONFLICT, "fault {fault}: {result}");
            assert!(
                PublishJournal::new(run.app.storage.path().to_path_buf())
                    .entry(plan_id(&plan))
                    .is_err()
            );
        }
        assert_eq!(run.proxy.writes(), sends);
    }
}
