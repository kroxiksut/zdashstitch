// SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::{Mutex, PoisonError};

use zdashstitch_core::formats::{ItemExpansion, ProjectRoot, Widget};

use super::*;
use crate::{
    CreatePlanError, LocalSession, PlanInvalidReason, PortableCreateRequest,
    connections::{
        AuthInput, ConnectRequest, ConnectionService, MemoryCredentialStore, ProfileInput,
        TrustInput,
    },
    offline_dashboards::{OfflineDashboard, OfflineDashboardStore},
    offline_pages::{CreatePage, MetricChoice, SeriesChoice, UpdatePage, WidgetChoice},
    plan_portable_dashboard,
    portable_lld_review::{
        PortableLldConfirmRequest, PortableLldReopenRequest, PortableLldReviewRequest, mixed_draft,
    },
    portable_update::{
        PortableUpdateConfirmation, PortableUpdateIntent, PortableUpdateRequest,
        plan_portable_update,
    },
    publish_portable_dashboard_plan,
    workcopy::store::{CrashPoint, fail},
};

const TITLE: &str = "Updated memory trend";
const NEXT_TITLE: &str = "Final memory trend";
const NAME: &str = "Repeated items";

#[derive(Default)]
struct Mock {
    dashboard: Mutex<Option<Value>>,
    requests: AtomicUsize,
    creates: AtomicUsize,
    updates: AtomicUsize,
}

impl Mock {
    fn snapshot(&self) -> Option<Value> {
        self.dashboard
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

async fn rpc(State(mock): State<Arc<Mock>>, Json(body): Json<Value>) -> Json<Value> {
    mock.requests.fetch_add(1, Ordering::SeqCst);
    let params = &body["params"];
    let result = match body["method"].as_str() {
        Some("apiinfo.version") => json!("8.0.0"),
        Some("user.checkAuthentication") => {
            json!({"userid":"5","username":"writer","roleid":"2","type":"2"})
        }
        Some("role.get") => json!([{
            "roleid":"2","type":"2","rules":{
                "api.access":"1","api.mode":"0","api":[],
                "actions":[{"name":"edit_dashboards","status":"1"}],
            },
        }]),
        Some("item.get") => {
            let rows: Vec<_> = [("200", "20"), ("201", "21")]
                .into_iter()
                .filter(|(item, host)| {
                    (params["itemids"].as_array().is_some_and(|ids| ids.contains(&json!(item)))
                        || params["hostids"].as_array().is_some_and(|ids| ids.contains(&json!(host))))
                        && params["filter"].get("key_").is_none_or(|key| key == "demo.memory")
                        && params["filter"].get("name").is_none_or(|name| name == "Memory")
                })
                .map(|(item, host)| json!({
                    "itemid":item,"hostid":host,"key_":"demo.memory","name":"Memory",
                    "value_type":"3","units":"B","status":"0","state":"0","flags":"0","templateid":"0",
                }))
                .collect();
            if params["countOutput"] == true {
                json!(rows.len().to_string())
            } else {
                json!(rows)
            }
        }
        Some("host.get") => Value::Array(params["hostids"]
            .as_array().into_iter().flatten()
            .map(|host| json!({"hostid":host,"host":format!("node-{host}"),"name":"Node","status":"0"}))
            .collect()),
        Some("dashboard.get") if params["editable"] == true => json!([{"dashboardid":"50"}]),
        Some("dashboard.get") => json!(mock.snapshot().into_iter().collect::<Vec<_>>()),
        Some("dashboard.create") => {
            assert_eq!(mock.creates.fetch_add(1, Ordering::SeqCst), 0);
            assert_eq!(params["private"], "1");
            *mock.dashboard.lock().unwrap_or_else(PoisonError::into_inner) = Some(stored(params));
            json!({"dashboardids":["50"]})
        }
        Some("dashboard.update") => {
            mock.updates.fetch_add(1, Ordering::SeqCst);
            let mut dashboard = mock.dashboard.lock().unwrap_or_else(PoisonError::into_inner);
            let widgets = dashboard
                .as_mut()
                .and_then(|dashboard| dashboard["pages"][0]["widgets"].as_array_mut())
                .unwrap_or_else(|| panic!("mock dashboard widgets"));
            let wire = params["pages"][0]["widgets"].as_array()
                .unwrap_or_else(|| panic!("mock update widgets"));
            assert_eq!(wire.len(), widgets.len());
            for change in wire {
                let widget = widgets.iter_mut().find(|widget| widget["widgetid"] == change["widgetid"])
                    .unwrap_or_else(|| panic!("mock update ID"));
                if widget["type"] == "svggraph" {
                    widget["name"] = change["name"].clone();
                } else {
                    assert!(change["name"].is_null());
                }
            }
            json!({"dashboardids":["50"]})
        }
        Some("hostgroup.get" | "templategroup.get" | "template.get" | "graph.get" | "user.get" | "usergroup.get") => json!([]),
        method => panic!("unexpected API method {method:?}"),
    };
    Json(json!({"jsonrpc":"2.0","id":body["id"],"result":result}))
}

fn edit_title(
    store: &OfflineDashboardStore,
    original: &OfflineDashboard,
    graph_title: &str,
) -> Result<OfflineDashboard, WorkcopyError> {
    let ProjectRoot::Dashboard(root) = &original.bundle.project.root else {
        return Err(unverified());
    };
    let [page] = root.pages.as_slice() else {
        return Err(unverified());
    };
    let [
        Widget::Graph { id, series, .. },
        Widget::ItemValue {
            id: card,
            title,
            metric,
            hosts,
            ..
        },
    ] = page.widgets.as_slice()
    else {
        return Err(unverified());
    };
    let choices = vec![
        WidgetChoice::Graph {
            widget_id: Some(id.clone()),
            layout: None,
            title: graph_title.into(),
            metrics: series
                .iter()
                .map(|row| SeriesChoice {
                    catalog_id: row.metric.catalog.clone(),
                    metric_id: row.metric.metric.clone(),
                    hosts: row.hosts.clone(),
                    color: row.color.clone(),
                })
                .collect(),
        },
        WidgetChoice::ItemValue {
            widget_id: Some(card.clone()),
            layout: None,
            title: title.clone(),
            metric: MetricChoice {
                catalog_id: metric.catalog.clone(),
                metric_id: metric.metric.clone(),
            },
            hosts: hosts.clone(),
            expansion: ItemExpansion::WidgetPerHost,
        },
    ];
    store.update_page(
        &original.local_id,
        &page.id,
        UpdatePage {
            expected_revision: original.revision,
            confirmed_widget_removals: vec![],
            page: CreatePage {
                display_period: None,
                name: page.name.clone(),
                evaluation_profile: None,
                catalogs: original.catalog_versions.clone(),
                roles: original.bundle.project.roles.clone(),
                widgets: choices,
            },
        },
    )?;
    store.get(&original.local_id)?.ok_or_else(unverified)
}

#[tokio::test]
async fn mixed_title_updates_survive_expired_create_and_previous_update()
-> Result<(), Box<dyn std::error::Error>> {
    let mock = Arc::new(Mock::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let root = tempfile::tempdir()?;
    let service = WorkcopyService::new(root.path().to_owned());
    let store = OfflineDashboardStore::new(root.path().to_owned());
    let journal = PublishJournal::new(root.path().to_owned());
    let session = LocalSession::new();
    let mut connections = ConnectionService::new(
        root.path().join("profiles"),
        Box::<MemoryCredentialStore>::default(),
    );
    let profile = connections.create_profile(&ProfileInput {
        name: "Synthetic".into(),
        address: format!("http://{}", listener.local_addr()?),
        auth: AuthInput::ApiToken { store_token: false },
        trust: TrustInput::System,
        confirm_plain_http_token_storage: false,
    })?;
    let app = Router::new()
        .route("/api_jsonrpc.php", post(rpc))
        .with_state(Arc::clone(&mock));
    let server = tokio::spawn(async move { axum::serve(listener, app).await });
    let connected = connections
        .connect(
            &profile.local_id,
            ConnectRequest {
                secret: Some(SecretString::from("test-token".to_owned())),
                accept_new_identity: false,
            },
        )
        .await?;
    assert!(connected.connected, "{:?}", connected.report);
    connections.enable_writes(&profile.local_id, true)?;
    let writer = connections.portable_writer().ok_or_else(unverified)?;
    let reader = writer.reader();

    let mut input = mixed_draft(&["slot-z", "slot-a"]);
    input["project"]["root"]["pages"][0]["widgets"][0]["series"][0]["metric"]["metric"] =
        json!("memory");
    let draft = store.save_imported(serde_json::from_value(input)?)?;
    for (widget_index, field_index) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
        let review = PortableLldReviewRequest {
            revision: draft.revision,
            page_index: 0,
            widget_index,
            field_index,
            hostid: (20 + field_index).to_string(),
        };
        let preview = service
            .review_portable_lld(reader, &draft.local_id, &review)
            .await?;
        service
            .confirm_portable_lld(
                reader,
                &draft.local_id,
                &PortableLldConfirmRequest {
                    review,
                    itemid: Some((200 + field_index).to_string()),
                    fingerprint: preview.fingerprint,
                },
            )
            .await?;
    }

    let plan = plan_portable_dashboard(
        &service,
        &journal,
        &session,
        &connections,
        &PortableCreateRequest {
            local_id: draft.local_id.clone(),
            connection_id: profile.local_id.clone(),
            revision: draft.revision,
            target_name: NAME.into(),
            create_another: false,
            session: session.current(),
        },
    )
    .await?;
    let deployment_id = plan.preview().plan_id;
    let confirmed = plan.confirm(&deployment_id)?;
    let stage = session
        .begin_write(session.current())
        .unwrap_or_else(|_| panic!("fresh local session ended"));
    fail::AT.set(Some(CrashPoint::FileRename));
    let report =
        publish_portable_dashboard_plan(&service, writer, &journal, confirmed, &stage).await;
    fail::AT.set(None);
    drop(stage);
    assert_eq!(
        report.journal_state,
        Some(JournalState::Verified),
        "{report:?}"
    );
    assert!(
        matches!(report.record_error, Some(ref error) if error.code() == "storage_write_failed")
    );
    assert!(load(&service.store)?.is_empty());
    let create = journal.entry(&deployment_id)?;
    let last = create.transitions.last().ok_or_else(unverified)?.at_ms;
    let cutoff = last + 90 * 24 * 60 * 60 * 1_000;
    assert!(journal.prune_expired_at(cutoff + 1)?.removed.is_empty());
    let service = WorkcopyService::new(root.path().to_owned());
    let recovery = reconcile_create(&journal, &service, reader, &deployment_id).await?;
    assert!(recovery.record_error.is_none());
    assert_eq!(mock.creates.load(Ordering::SeqCst), 1);
    let original = load(&service.store)?.pop().ok_or_else(unverified)?;
    let original_proof = original
        .mixed_title_baseline
        .as_ref()
        .ok_or_else(unverified)?;
    assert_eq!(original.state.deployment_id, deployment_id);
    assert_eq!(
        original.state.dashboard.pages[0].widgets[1]
            .slot_id
            .as_deref(),
        Some("slot-z")
    );
    let original_dashboard = mock.snapshot().ok_or_else(unverified)?;
    assert_eq!(original_dashboard["private"], "1");
    assert_eq!(original_dashboard["userid"], "5");
    assert_eq!(original_dashboard["users"], json!([]));
    assert_eq!(original_dashboard["userGroups"], json!([]));

    let edited = edit_title(&store, &draft, TITLE)?;
    let mut expected = serde_json::to_value(&draft.bundle)?;
    expected["project"]["root"]["pages"][0]["widgets"][0]["title"] = json!(TITLE);
    assert_eq!(serde_json::to_value(&edited.bundle)?, expected);
    let request = |revision| PortableUpdateRequest {
        local_id: draft.local_id.clone(),
        connection_id: profile.local_id.clone(),
        revision,
        session: session.current(),
        intent: PortableUpdateIntent::UpdateCreated {
            deployment_id: deployment_id.clone(),
        },
    };
    // A pre-upgrade link without the optional proof is readable and can still
    // plan its first title update from a verified Create. Verify that route
    // before removing the journal, then restore the newly minted link.
    let mut legacy = serde_json::to_value(&original)?;
    let proof = legacy
        .as_object_mut()
        .ok_or_else(unverified)?
        .remove("mixed_title_baseline")
        .ok_or_else(unverified)?;
    let storage_file = root.path().join("deployments").join(FILE);
    let persist = |stored: &Value| -> Result<(), Box<dyn std::error::Error>> {
        std::fs::write(&storage_file, serde_json::to_vec(&[stored])?)?;
        Ok(())
    };
    persist(&legacy)?;
    let legacy_plan = plan_portable_update(
        &service,
        &journal,
        &session,
        &connections,
        request(edited.revision),
    )
    .await?;
    assert_eq!(legacy_plan.action(), "update_created");
    drop(legacy_plan);

    assert!(journal.prune_expired_at(cutoff)?.removed.is_empty());
    assert_eq!(journal.entry(&deployment_id)?.sends, 1);
    let pruned = journal.prune_expired_at(cutoff + 1)?;
    assert_eq!(pruned.removed, [deployment_id.as_str()]);
    assert!(pruned.failed.is_empty());
    assert!(journal.entry(&deployment_id).is_err());

    let reopened_service = WorkcopyService::new(root.path().to_owned());
    let reopened_journal = PublishJournal::new(root.path().to_owned());
    let requests = mock.requests.load(Ordering::SeqCst);
    assert!(matches!(
        plan_portable_update(
            &reopened_service,
            &reopened_journal,
            &session,
            &connections,
            request(edited.revision)
        )
        .await,
        Err(CreatePlanError::Invalidated(
            PlanInvalidReason::TargetChanged
        ))
    ));
    assert_eq!(mock.requests.load(Ordering::SeqCst), requests);
    legacy["mixed_title_baseline"] = proof;
    for (field, corrupt_value) in [
        (
            "/state/dashboard/pages/0/widgets/1/slot_id",
            json!("slot-other"),
        ),
        ("/state/server_identity_fingerprint", json!("a".repeat(64))),
        ("/endpoint_fingerprint", json!("b".repeat(64))),
        (
            "/raw_snapshot/pages/0/widgets/0/name",
            json!("Different title"),
        ),
        (
            "/mixed_title_baseline/bundle/format",
            json!("zdashstitch.mixed-title-bundle/v2"),
        ),
    ] {
        let mut damaged = legacy.clone();
        *damaged.pointer_mut(field).ok_or_else(unverified)? = corrupt_value;
        persist(&damaged)?;
        assert!(load(&reopened_service.store).is_err(), "{field}");
    }
    persist(&legacy)?;

    let mut current = edited;
    for (title, send_count) in [(TITLE, 1), (NEXT_TITLE, 2)] {
        let plan = plan_portable_update(
            &reopened_service,
            &reopened_journal,
            &session,
            &connections,
            request(current.revision),
        )
        .await?;
        let plan_id = plan.id().to_owned();
        let stage = session
            .begin_write(session.current())
            .unwrap_or_else(|_| panic!("fresh local session ended"));
        let (report, projection_error) = plan
            .confirm(
                PortableUpdateConfirmation {
                    plan_id: &plan_id,
                    acknowledge_deletions: false,
                    acknowledge_repeat_append: false,
                },
                &reopened_service,
                writer,
                &reopened_journal,
                &stage,
            )
            .await?;
        drop(stage);
        assert!(report.deployment_state_may_advance);
        assert!(projection_error.is_none());
        assert_eq!(reopened_journal.entry(&plan_id)?.sends, 1);
        let persisted = load(&reopened_service.store)?
            .pop()
            .ok_or_else(unverified)?;
        let proof = persisted
            .mixed_title_baseline
            .as_ref()
            .ok_or_else(unverified)?;
        assert_eq!(persisted.state.source_revision, current.revision);
        assert_eq!(persisted.state.last_operation_id, plan_id);
        assert_eq!(
            persisted.state.dashboard.pages,
            original.state.dashboard.pages
        );
        assert_eq!(proof.bundle, original_proof.bundle);
        assert_ne!(proof, original_proof);
        let mut expected_remote = original_dashboard.clone();
        expected_remote["pages"][0]["widgets"][0]["name"] = json!(title);
        if send_count == 2 {
            expected_remote["pages"][0]["widgets"]
                .as_array_mut()
                .ok_or_else(unverified)?
                .reverse();
        }
        assert_eq!(mock.snapshot(), Some(expected_remote));
        assert_eq!(mock.updates.load(Ordering::SeqCst), send_count);
        let terminal = reopened_journal.entry(&plan_id)?;
        let expires = terminal.transitions.last().ok_or_else(unverified)?.at_ms
            + 90 * 24 * 60 * 60 * 1_000
            + 1;
        assert_eq!(
            reopened_journal.prune_expired_at(expires)?.removed,
            [plan_id.as_str()]
        );
        if send_count == 1 {
            current = edit_title(&store, &current, NEXT_TITLE)?;
            mock.dashboard
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_mut()
                .ok_or_else(unverified)?["pages"][0]["widgets"]
                .as_array_mut()
                .ok_or_else(unverified)?
                .reverse();
        }
    }
    assert_eq!(mock.creates.load(Ordering::SeqCst), 1);
    assert_eq!(store.get(&draft.local_id)?, Some(current.clone()));
    let binding = reopened_service
        .reopen_portable_lld(
            reader,
            &draft.local_id,
            &PortableLldReopenRequest {
                revision: current.revision,
                page_index: 0,
                widget_index: 1,
                field_index: 0,
            },
        )
        .await?;
    assert_eq!(binding.itemid.as_deref(), Some("200"));
    server.abort();
    Ok(())
}
