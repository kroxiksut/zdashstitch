// SPDX-License-Identifier: MIT OR Apache-2.0

use std::{collections::BTreeSet, env, fs};

use serde::Deserialize;
use zdashstitch_application::{
    JournalEntry, PlanInvalidReason,
    offline_dashboards::UpdateDashboard,
    portable_redaction::{self, RedactionChange, RedactionTarget},
    reusable_library::{ReusableDocument, ReusableLibrary},
    workcopy::{CopyBlueprintRequest, ImportRequest, ImportScope},
};
use zdashstitch_core::formats::{ZabbixWidgetField, read_typed_package_bytes};
use zdashstitch_zabbix::{HostDetails, ReadWriteGateway};

use super::*;

const SOURCE_CONNECTION: &str = "conn-0123456789abcdef0123456789abcdef";
const GRAPH_NAME: &str = "Portable dynamic Graph";
const LAYOUT: (u16, u16, u16, u16) = (1, 2, 24, 6);

#[derive(Deserialize)]
struct FixtureHost {
    #[serde(flatten)]
    host: HostDetails,
    itemid: String,
}

#[derive(Deserialize)]
struct Fixture {
    dashboardid: String,
    name: String,
    pageid: String,
    source_hosts: [FixtureHost; 2],
    targets: [FixtureHost; 2],
    outside: FixtureHost,
    item_pattern: String,
    target_dashboard: String,
}

impl Fixture {
    fn validate(&self) {
        assert!(self.name.starts_with("ZDashstitch"));
        assert!(self.target_dashboard.starts_with("ZDashstitch"));
        assert_ne!(self.name, self.target_dashboard);
        assert!(self.item_pattern.contains('*'));
        assert_eq!(
            self.source_hosts
                .iter()
                .chain(&self.targets)
                .chain(std::iter::once(&self.outside))
                .map(|row| row.host.hostid.as_str())
                .collect::<BTreeSet<_>>()
                .len(),
            5
        );
    }
}

pub(super) struct PortableMaskTransfer {
    bundle: TypedPortableBundle,
    fields: Vec<Value>,
    fixture: Fixture,
    source_identity: String,
}

#[tokio::test]
#[ignore = "requires dedicated private Zabbix 8.0.0 fixtures and at least two full 100-host batches via an authorized loopback tunnel"]
async fn portable_mask_transfer_rebinds_and_creates_with_verified_readback() {
    let required = |key| env::var(key).unwrap_or_else(|_| panic!("missing laboratory setting"));
    let fixture: Fixture = serde_json::from_slice(
        &fs::read(required("ZDASHSTITCH_LAB_MASK_TRANSFER_FIXTURE"))
            .unwrap_or_else(|_| panic!("transfer fixture file")),
    )
    .unwrap_or_else(|_| panic!("transfer fixture JSON"));
    fixture.validate();
    let upstream = Url::parse(&required("ZDASHSTITCH_LAB_API_URL"))
        .unwrap_or_else(|_| panic!("laboratory URL"));
    assert_eq!(upstream.host_str(), Some("127.0.0.1"));
    let auth = || Authentication::UsernamePassword {
        username: required("ZDASHSTITCH_LAB_USERNAME"),
        password: SecretString::from(required("ZDASHSTITCH_LAB_PASSWORD")),
    };
    let reader = ZabbixClient::new(
        ZabbixEndpoint::parse(upstream.as_str()).unwrap_or_else(|_| panic!("source endpoint")),
    )
    .unwrap_or_else(|_| panic!("source client"))
    .authenticate(auth())
    .await
    .unwrap_or_else(|_| panic!("source authentication"));
    assert_eq!(reader.capabilities().version.to_string(), "8.0.0");
    let before = reader
        .dashboard_snapshot(SOURCE_CONNECTION, &fixture.dashboardid)
        .await
        .unwrap_or_else(|_| panic!("source read"))
        .unwrap_or_else(|| panic!("source dashboard"));
    let source = before.raw_api_document();
    assert_eq!(source["name"], fixture.name);
    assert_eq!(source["private"], "1");
    assert_eq!(source["display_period"], "30");
    assert_eq!(source["auto_start"], "1");
    assert_eq!(source["pages"].as_array().map(Vec::len), Some(1));
    assert_eq!(source["pages"][0]["dashboard_pageid"], fixture.pageid);
    assert_eq!(source["pages"][0]["display_period"], "0");
    assert_eq!(source["pages"][0]["widgets"], json!([]));

    let bundle = copy_source_as_package(&reader, &fixture).await;
    let changes = fixture
        .targets
        .iter()
        .enumerate()
        .map(|(index, host)| RedactionChange {
            target: RedactionTarget::WidgetHostMask {
                page_index: 0,
                widget_index: 0,
                field_index: mask_field_index(&bundle, &format!("ds.0.hosts.{index}")),
            },
            replacement: host.host.name.clone(),
            apply_to_matching: false,
        })
        .collect::<Vec<_>>();
    let bundle = portable_redaction::preview(&bundle, &changes)
        .unwrap_or_else(|error| panic!("explicit target masks: {error}"))
        .bundle;
    let fields = wire_fields(&bundle);
    let scope = Scope::Fields {
        fields: fields.clone(),
        hosts: fixture
            .targets
            .iter()
            .map(|row| row.host.hostid.clone())
            .collect(),
    };
    let source_dashboardid = fixture.dashboardid.clone();
    let target_name = fixture.target_dashboard.clone();
    graph_pipeline(
        upstream,
        target_name,
        scope,
        auth(),
        Some(PortableMaskTransfer {
            bundle,
            fields,
            fixture,
            source_identity: reader.identity().fingerprint().to_owned(),
        }),
    )
    .await;

    let after = reader
        .dashboard_snapshot(SOURCE_CONNECTION, &source_dashboardid)
        .await
        .unwrap_or_else(|_| panic!("independent source read-back"))
        .unwrap_or_else(|| panic!("source still visible"));
    assert_eq!(after.raw_api_document(), source);
    reader
        .logout()
        .await
        .unwrap_or_else(|_| panic!("source session logout"));
}

async fn copy_source_as_package(
    reader: &ReadOnlyGateway,
    fixture: &Fixture,
) -> TypedPortableBundle {
    let root = tempfile::tempdir().unwrap_or_else(|_| panic!("source storage"));
    let service = WorkcopyService::new(root.path().into());
    let draft = service
        .import(
            reader,
            SOURCE_CONNECTION,
            &ImportRequest {
                dashboardid: fixture.dashboardid.clone(),
                scope: ImportScope::Dashboard,
                name: None,
            },
        )
        .await
        .unwrap_or_else(|_| panic!("source import"));
    let blueprint = ReusableDocument::parse_yaml(&serde_json::to_vec(&json!({
        "format": "zdashstitch.widget-blueprint/v1", "blueprint_id": "91c0d2e4-6a1b-4f3c-8e5d-7b9a0c1d2e3f",
        "name": GRAPH_NAME, "version": 1, "adapter": "8.0", "widget_type": "svggraph",
        "default_size": {"width": LAYOUT.2, "height": LAYOUT.3},
        "parameters": {"roles": [{"param": "first", "cardinality": "one"}, {"param": "second", "cardinality": "one"}], "metrics": [{"param": "metric"}]},
        "fields": [
            {"name": "ds.0.dataset_type", "field_type": 0, "value": {"kind": "integer", "value": 1}},
            {"name": "ds.0.hosts.0", "field_type": 1, "value": {"kind": "host", "role": "$first", "selection": "one"}},
            {"name": "ds.0.hosts.1", "field_type": 1, "value": {"kind": "host", "role": "$second", "selection": "one"}},
            {"name": "ds.0.items.0", "field_type": 1, "value": {"kind": "metric", "metric": "$metric", "role": "$first", "selection": "one"}},
            {"name": "ds.0.color", "field_type": 1, "value": {"kind": "string", "value": "A1B2C3"}}
        ]
    })).unwrap_or_else(|_| panic!("blueprint JSON")))
        .unwrap_or_else(|_| panic!("blueprint"));
    let asset = ReusableLibrary::new(root.path().into())
        .create(blueprint)
        .unwrap_or_else(|_| panic!("save blueprint"));
    let rev = service
        .workcopy_blueprint_state(&draft.local_id)
        .unwrap_or_else(|_| panic!("source state"))
        .revision;
    let [first, second] = &fixture.source_hosts;
    let request: CopyBlueprintRequest = serde_json::from_value(json!({
        "expected_revision": rev, "blueprint_id": asset.asset.id(), "blueprint_revision": asset.revision,
        "page_id": fixture.pageid, "x": LAYOUT.0, "y": LAYOUT.1,
        "roles": {"first": {"host": first.host.hostid, "slots": {}}, "second": {"host": second.host.hostid, "slots": {}}},
        "metrics": {"metric": null}, "acknowledge_outside": true,
        "patterns": {"ds.0.hosts.0": first.host.name, "ds.0.hosts.1": second.host.name, "ds.0.items.0": fixture.item_pattern}
    })).unwrap_or_else(|_| panic!("blueprint insertion request"));
    let preview = service
        .insert_workcopy_blueprint(&draft.local_id, &request, Some(reader), None, false)
        .await
        .unwrap_or_else(|error| panic!("source blueprint preview: {error}"));
    service
        .insert_workcopy_blueprint(
            &draft.local_id,
            &request,
            Some(reader),
            Some(&preview.fingerprint),
            false,
        )
        .await
        .unwrap_or_else(|error| panic!("source blueprint insertion: {error}"));

    let bundle = service
        .convert_dependency_free_dashboard(&draft.local_id)
        .unwrap_or_else(|error| panic!("convert source mask dynamically: {error}"));
    assert_eq!(bundle.project.roles.len(), 1);
    for (name, expected) in [
        ("ds.0.hosts.0", &first.host.name),
        ("ds.0.hosts.1", &second.host.name),
        ("ds.0.items.0", &fixture.item_pattern),
    ] {
        assert!(
            matches!(&graph_fields(&bundle)[mask_field_index(&bundle, name)].value,
            ZabbixWidgetFieldValue::DynamicPattern { value, role }
                if value == expected && bundle.project.roles.contains_key(role))
        );
    }
    let store = OfflineDashboardStore::new(root.path().into());
    let saved = store
        .save_imported(bundle.clone())
        .unwrap_or_else(|_| panic!("save source project"));
    let package = store
        .export_package(&saved.local_id)
        .unwrap_or_else(|_| panic!("export project"))
        .unwrap_or_else(|| panic!("project ZIP"));
    let reopened =
        read_typed_package_bytes(&package).unwrap_or_else(|_| panic!("open project ZIP"));
    assert_eq!(saved.bundle, reopened);
    let yaml = store
        .export_yaml(&saved.local_id)
        .unwrap_or_else(|_| panic!("export project YAML"))
        .unwrap_or_else(|| panic!("project YAML"));
    let yaml = String::from_utf8(yaml).unwrap_or_else(|_| panic!("project UTF-8"));
    assert!(!yaml.contains(&preview.fingerprint));
    assert!(!yaml.contains("hostid") && !yaml.contains("itemid"));
    reopened
}

impl PortableMaskTransfer {
    pub(super) async fn assert_changed_draft_refused(
        &self,
        service: &WorkcopyService,
        store: &OfflineDashboardStore,
        journal: &PublishJournal,
        session: &LocalSession,
        gateway: &ReadWriteGateway,
    ) {
        let reader = gateway.reader();
        let inventory = reader
            .clone_svggraph_host_matches("*")
            .await
            .unwrap_or_else(|_| panic!("complete laboratory fixture inventory"));
        assert!(!inventory.truncated);
        assert!(inventory.objects.len() >= 2 * zdashstitch_zabbix::MAX_HOST_SEARCH);
        let draft = self.bind(reader, service, store).await;
        let request = PortableCreateRequest {
            local_id: draft.local_id.clone(),
            connection_id: CONNECTION.into(),
            revision: draft.revision,
            target_name: format!("{} changed draft", self.fixture.target_dashboard),
            create_another: false,
            session: session.current(),
        };
        let plan =
            plan_portable_dashboard_with_gateway(service, journal, session, gateway, &request)
                .await
                .unwrap_or_else(|error| panic!("draft drift plan: {error}"));
        let plan_id = plan.preview().plan_id;
        let confirmed = plan
            .confirm(&plan_id)
            .unwrap_or_else(|_| panic!("confirm draft drift plan"));
        store
            .update(
                &draft.local_id,
                UpdateDashboard {
                    expected_revision: draft.revision,
                    name: "Changed local draft".into(),
                    page_order: dashboard(&draft.bundle)
                        .pages
                        .iter()
                        .map(|page| page.id.clone())
                        .collect(),
                    append_page_ids: Vec::new(),
                    rotation: None,
                },
            )
            .unwrap_or_else(|_| panic!("edit local draft after confirmation"));
        let stage = session
            .begin_write(confirmed.session())
            .unwrap_or_else(|_| panic!("draft drift write stage"));
        let report =
            publish_portable_dashboard_plan(service, gateway, journal, confirmed, &stage).await;
        assert_eq!(report.invalidated, Some(PlanInvalidReason::DraftChanged));
        assert!(!report.sent());
    }

    pub(super) async fn bind(
        &self,
        reader: &ReadOnlyGateway,
        service: &WorkcopyService,
        store: &OfflineDashboardStore,
    ) -> OfflineDashboard {
        assert!(reader.identity().fingerprint() != self.source_identity);
        let saved = store
            .save_imported(self.bundle.clone())
            .unwrap_or_else(|_| panic!("save target copy"));
        let draft = store
            .get(&saved.local_id)
            .unwrap_or_else(|_| panic!("reopen target storage"))
            .unwrap_or_else(|| panic!("reopened target copy"));
        assert_eq!(draft.bundle, saved.bundle);
        assert!(
            matches!(service.verify_portable_lld_for_plan(reader, &draft.local_id, draft.revision).await,
            Err(error) if error.code() == "portable_pattern_review_invalid")
        );
        let targets: Vec<_> = self
            .fixture
            .targets
            .iter()
            .enumerate()
            .map(|(index, row)| TargetSlot {
                slot_id: TargetSlotId(format!("target-{}", index + 1)),
                host: row.host.clone(),
            })
            .collect();
        for (field_index, field) in
            graph_fields(&draft.bundle)
                .iter()
                .enumerate()
                .filter(|(_, field)| {
                    matches!(field.value, ZabbixWidgetFieldValue::DynamicPattern { .. })
                })
        {
            let review = PortablePatternReviewRequest {
                revision: draft.revision,
                page_index: 0,
                widget_index: 0,
                field_index,
                targets: targets.clone(),
            };
            let preview = service
                .preview_saved_portable_pattern(reader, &draft.local_id, &review)
                .await
                .unwrap_or_else(|error| panic!("target match preview: {error}"));
            assert!(!preview.preview.truncated);
            let is_item_pattern = field.name == "ds.0.items.0";
            if is_item_pattern {
                let nodes = self
                    .fixture
                    .source_hosts
                    .iter()
                    .chain(&self.fixture.targets)
                    .chain(std::iter::once(&self.fixture.outside));
                assert_eq!(preview.visible_matches.len(), 5);
                assert_eq!(preview.preview.match_count, 2);
                assert!(
                    nodes
                        .into_iter()
                        .all(|node| preview.visible_matches.iter().any(|row| {
                            row.hostid == node.host.hostid
                                && row.itemid.as_deref() == Some(&node.itemid)
                                && row.selected
                                    == targets
                                        .iter()
                                        .any(|target| target.host.hostid == row.hostid)
                        }))
                );
            } else {
                let [row] = preview.visible_matches.as_slice() else {
                    panic!("single target host match")
                };
                assert!(row.selected && row.itemid.is_none());
                assert_eq!(preview.preview.match_count, 1);
                let index = usize::from(field.name == "ds.0.hosts.1");
                assert_eq!(row.hostid, targets[index].host.hostid);
            }
            let mut confirmation = PortablePatternConfirmRequest {
                review,
                fingerprint: preview.fingerprint,
                acknowledge_visible_outside: false,
            };
            if is_item_pattern {
                assert!(
                    matches!(service.confirm_saved_portable_pattern(reader, &draft.local_id, &confirmation).await,
                    Err(error) if error.code() == "clone_pattern_decision_required")
                );
                confirmation.acknowledge_visible_outside = true;
            }
            service
                .confirm_saved_portable_pattern(reader, &draft.local_id, &confirmation)
                .await
                .unwrap_or_else(|error| panic!("confirm target matches: {error}"));
        }
        draft
    }

    pub(super) async fn assert_readback(
        &self,
        reader: &ReadOnlyGateway,
        entry: &JournalEntry,
        name: &str,
    ) {
        let id = entry
            .created_dashboardid
            .as_deref()
            .unwrap_or_else(|| panic!("created dashboard ID"));
        assert_ne!(id, self.fixture.dashboardid);
        assert!(
            entry
                .transitions
                .iter()
                .any(|step| step.state == JournalState::Submitting)
        );
        let actual = reader
            .dashboard_snapshot(CONNECTION, id)
            .await
            .unwrap_or_else(|_| panic!("target dashboard read-back"))
            .unwrap_or_else(|| panic!("target dashboard"));
        assert_eq!(
            entry.observed_fingerprint.as_deref(),
            Some(actual.fingerprint())
        );
        let mut raw = actual.raw_api_document().clone();
        assert_eq!(raw["dashboardid"], id);
        assert_eq!(raw["name"], name);
        assert_eq!(raw["private"], "1");
        assert_eq!(raw["users"], json!([]));
        assert_eq!(raw["userGroups"], json!([]));
        assert_eq!(raw["userid"].as_str(), entry.owner_userid.as_deref());
        assert_eq!(raw["display_period"], "30");
        assert_eq!(raw["auto_start"], "1");
        let Some([page]) = raw["pages"].as_array_mut().map(Vec::as_mut_slice) else {
            panic!("single target page");
        };
        assert!(
            page["dashboard_pageid"]
                .as_str()
                .is_some_and(zdashstitch_zabbix::is_zabbix_id)
        );
        assert_ne!(page["dashboard_pageid"], self.fixture.pageid);
        assert_eq!(page["display_period"], "0");
        assert_eq!(page["name"], dashboard(&self.bundle).pages[0].name);
        let Some([widget]) = page["widgets"].as_array_mut().map(Vec::as_mut_slice) else {
            panic!("single target widget");
        };
        let widgetid = widget
            .as_object_mut()
            .and_then(|row| row.remove("widgetid"));
        assert!(
            widgetid
                .as_ref()
                .and_then(Value::as_str)
                .is_some_and(zdashstitch_zabbix::is_zabbix_id)
        );
        let normalize = |rows: &mut Vec<Value>| {
            rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()))
        };
        normalize(
            widget["fields"]
                .as_array_mut()
                .unwrap_or_else(|| panic!("widget fields")),
        );
        let mut fields = self.fields.clone();
        normalize(&mut fields);
        assert_eq!(
            *widget,
            json!({
                "type": "svggraph", "name": GRAPH_NAME, "view_mode": "0", "x": LAYOUT.0.to_string(),
                "y": LAYOUT.1.to_string(), "width": LAYOUT.2.to_string(), "height": LAYOUT.3.to_string(),
                "fields": fields
            })
        );
    }
}

fn dashboard(bundle: &TypedPortableBundle) -> &zdashstitch_core::formats::Dashboard {
    let ProjectRoot::Dashboard(dashboard) = &bundle.project.root else {
        panic!("dashboard project")
    };
    dashboard
}

fn graph_fields(bundle: &TypedPortableBundle) -> &[ZabbixWidgetField] {
    let Widget::Zabbix { fields, .. } = &dashboard(bundle).pages[0].widgets[0] else {
        panic!("portable Graph");
    };
    fields
}

fn mask_field_index(bundle: &TypedPortableBundle, name: &str) -> usize {
    graph_fields(bundle)
        .iter()
        .position(|field| field.name == name)
        .unwrap_or_else(|| panic!("expected Graph field"))
}

fn wire_fields(bundle: &TypedPortableBundle) -> Vec<Value> {
    graph_fields(bundle)
        .iter()
        .map(|field| {
            let value = match &field.value {
                ZabbixWidgetFieldValue::DynamicPattern { value, .. }
                | ZabbixWidgetFieldValue::String { value } => value.clone(),
                ZabbixWidgetFieldValue::Integer { value } => value.to_string(),
                _ => panic!("unexpected Graph field type"),
            };
            json!({"name": field.name, "type": field.field_type.to_string(), "value": value})
        })
        .collect()
}
