// SPDX-License-Identifier: MIT OR Apache-2.0

use std::time::Instant;

use super::*;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires authorized Zabbix 8.0.0 and eight isolated synthetic hosts"]
async fn lab_p5_04_shared_cards_plan_confirm_timings() {
    let run = start_fixture().await;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("fixture clock")
        .as_millis();
    for count in [2, 8] {
        let name = format!("ZDS timing {} {stamp} {count}", run.fixture.tag);
        let slots = &SLOTS[..count];
        let (draft, ids, items) =
            graph_and_cards_draft_for_slots(&run, slots, WRAPPED, Sharing::Full, &name).await;
        verify_enabled_hosts(&run, &ids[2..], &items).await;
        confirm_each_address(&run, &draft, &ids, &items, None).await;
        let root = format!("/api/drafts/{}", draft.local_id);
        let prepare = format!("{root}/portable-publication/plan");
        let body = create_body(&run, &draft, &name);
        let before = run.proxy.writes();
        let (status, warmup) = run.app.call("POST", &prepare, Some(body.clone())).await;
        assert_eq!(status, StatusCode::OK, "{warmup}");
        discard_plan(&run.app, &root, &warmup).await;
        assert_eq!(run.proxy.writes(), before);

        for sample in 1..=3 {
            let (plan, timing) = measured_post(&run, &prepare, body.clone()).await;
            assert_eq!(plan["plan"]["write_requests"], 1);
            assert_eq!(timing.writes, 0);
            report(count, "plan", sample, timing);
            if sample < 3 {
                discard_plan(&run.app, &root, &plan).await;
                continue;
            }

            let expected = expected_dashboard(&run.proxy, &name, &ids, WRAPPED);
            run.proxy
                .expect_write("dashboard.create", expected.clone(), false);
            let operation = plan_id(&plan);
            let (outcome, timing) = measured_post(
                &run,
                &format!("{root}/publication/confirm"),
                json!({
                    "handle":plan["handle"],"plan_id":operation,"confirmed":true,"name":name
                }),
            )
            .await;
            assert_eq!(outcome["state"], "verified", "{outcome}");
            assert!(outcome["record_error"].is_null(), "{outcome}");
            assert_eq!(timing.writes, 1);
            report(count, "confirm", 1, timing);

            check_journal(&run.app, operation, "verified", 1);
            verify_read_back_for_slots(
                &run,
                &format!("{root}/deployments"),
                &draft,
                operation,
                &expected,
                slots,
            )
            .await;
            assert_eq!(run.proxy.writes(), before + 1);
        }
    }
    assert_eq!(run.proxy.writes(), 2);
    run.proxy_task.abort();
}

async fn discard_plan(app: &App, root: &str, plan: &Value) {
    let (status, reply) = app
        .call(
            "POST",
            &format!("{root}/publication/discard"),
            Some(json!({
                "handle":plan["handle"]
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(reply["discarded"], true);
}

struct Timing {
    millis: f64,
    forwarded: usize,
    writes: usize,
}

async fn measured_post(run: &RunningFixture, path: &str, body: Value) -> (Value, Timing) {
    let requests = run.proxy.forwarded_requests.load(Ordering::SeqCst);
    let writes = run.proxy.writes();
    let start = Instant::now();
    let (status, reply) = run.app.call("POST", path, Some(body)).await;
    let millis = start.elapsed().as_secs_f64() * 1000.0;
    let forwarded = run.proxy.forwarded_requests.load(Ordering::SeqCst) - requests;
    let writes = run.proxy.writes() - writes;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert!(forwarded > 0);
    (
        reply,
        Timing {
            millis,
            forwarded,
            writes,
        },
    )
}

fn report(cards: usize, phase: &str, sample: usize, timing: Timing) {
    println!(
        "mixed-cards={} phase={} sample={} elapsed_ms={:.2} forwarded_rpc={} writes={}",
        cards, phase, sample, timing.millis, timing.forwarded, timing.writes
    );
}
