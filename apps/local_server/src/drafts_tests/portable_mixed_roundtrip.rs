// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use std::collections::BTreeMap;

use zdashstitch_core::formats::{build_typed_package_bytes, package_entry_hashes, to_yaml_string};

use super::*;

const SLOTS: [&str; 3] = ["node-z", "node-a", "node-m"];
const HOST_IDS: [&str; 3] = ["710000000001", "710000000002", "710000000003"];
const ITEM_IDS: [&str; 3] = ["720000000001", "720000000002", "720000000003"];
const SERVER: &str = "https://portable-fixture.invalid/zabbix";
const SYNTHETIC_TOKEN: &str = "synthetic-only-portable-credential-canary";

#[tokio::test]
async fn mixed_projects_v2_and_v3_round_trip_locally_without_saved_server_state() {
    let mut app = offline_app().await;
    let imported = inspect_template_file(
        "mixed-fixture.json",
        br#"{"zabbix_export":{"version":"8.0","templates":[{"template":"Synthetic metrics","items":[{"name":"Shared metric","key":"synthetic.shared","value_type":"UNSIGNED"}]}]}}"#,
    )
    .expect("catalog file type")
    .expect("synthetic catalog");
    let catalog = imported[0].catalog.catalog_id.clone();
    let metric = imported[0].catalog.metrics[0].id.clone();
    CatalogLibrary::new(app.storage.path().to_path_buf())
        .save(imported)
        .expect("local catalog");

    for (count, legacy) in [(2, true), (3, true), (2, false), (3, false)] {
        let (status, connection) = app
            .call(
                "POST",
                "/api/connections",
                Some(json!({
                "name":format!("Synthetic connection {count} {legacy}"),"address":SERVER,
                        "auth":{"method":"api_token","store_token":false},"trust":{"kind":"system"},
                        "secret":SYNTHETIC_TOKEN
                    })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(connection["secret_in_memory"], true);
        let connectionid = connection["local_id"]
            .as_str()
            .expect("synthetic connection ID");

        let design = page_design(&catalog, &metric, &SLOTS[..count], "Shared graph", 16);
        let page = call(
            &app,
            "POST",
            "/api/library/offline-pages",
            Some(design),
            StatusCode::CREATED,
        )
        .await;
        let pageid = page["local_id"].as_str().expect("local page ID");
        let name = format!("Mixed synthetic {count}");
        let rotation = json!({"auto_start":false,"display_period":60});
        let source = if legacy {
            import_legacy_source(&app, &page, &name).await
        } else {
            call(
                &app,
                "POST",
                "/api/library/offline-dashboards",
                Some(json!({"name":name,"page_ids":[pageid],"rotation":rotation})),
                StatusCode::CREATED,
            )
            .await
        };
        let source_id = source["local_id"].as_str().expect("source draft");
        let source_path = format!("/api/library/offline-dashboards/{source_id}");
        let expected: TypedPortableBundle =
            serde_json::from_value(source["bundle"].clone()).expect("typed local bundle");
        let (binding_path, binding_bytes) = seed_bindings(&app, &source, &expected, count);

        let export = call(
            &app,
            "POST",
            &format!("{source_path}/export"),
            Some(json!({
                "expected_revision":source["revision"]
            })),
            StatusCode::CREATED,
        )
        .await;
        let download = format!(
            "/api/downloads/{}",
            export["id"].as_str().expect("download ID")
        );
        let response = app
            .router
            .clone()
            .oneshot(app.request("GET", &download, None))
            .await
            .expect("package download");
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response
            .into_body()
            .collect()
            .await
            .expect("ZIP bytes")
            .to_bytes();
        assert_eq!(export["sha256"], format!("{:x}", Sha256::digest(&bytes)));
        assert_eq!(
            read_typed_package_bytes(&bytes).expect("typed project package"),
            expected
        );
        assert_portable_archive(&bytes, &expected, source_id, connectionid);

        let restored_id = upload_and_import(&app, bytes, &export).await;
        assert_ne!(restored_id, source_id);
        let restored_path = format!("/api/library/offline-dashboards/{restored_id}");
        app.reopen().await;
        let restored = call(&app, "GET", &restored_path, None, StatusCode::OK).await;
        assert_eq!(restored["revision"], 1);
        let mut copy = source["bundle"].clone();
        copy["project"]["project_id"] = json!(restored_id);
        copy["project"]["root"]["id"] = json!(restored_id);
        assert_eq!(restored["bundle"], copy);
        if legacy {
            assert_eq!(copy["project"]["format"], "zdashstitch.project/v2");
            assert!(copy["project"]["root"].get("rotation").is_none());
        } else {
            assert_eq!(copy["project"]["format"], "zdashstitch.project/v3");
            assert_eq!(copy["project"]["root"]["rotation"], rotation);
        }
        assert_eq!(
            copy["project"]["roles"]["targets"]["slots"],
            json!(&SLOTS[..count])
        );
        let widgets = &copy["project"]["root"]["pages"][0]["widgets"];
        assert_eq!(
            widgets[0]["layout"],
            json!({"mode":"fixed","x":0,"y":0,"w":30,"h":6})
        );
        assert_eq!(widgets[1]["layout"], json!({"mode":"auto","w":16,"h":6}));
        assert_eq!(widgets[1]["expansion"], "widget_per_host");
        assert_eq!(
            widgets[1]["hosts"],
            json!({"role":"targets","selection":"all"})
        );
        for (index, slot) in SLOTS[..2].iter().enumerate() {
            assert_eq!(
                widgets[0]["series"][index]["hosts"],
                json!({"role":"targets","selection":"slot","slot_id":slot})
            );
            assert_eq!(widgets[0]["series"][index]["metric"], widgets[1]["metric"]);
        }
        assert_eq!(
            copy["catalogs"][&catalog]["metrics"][0]["selector"],
            json!({"kind":"key","value":"synthetic.shared"})
        );

        let restored_page_id = copy["project"]["root"]["pages"][0]["id"]
            .as_str()
            .expect("restored page ID");
        let page_path = format!("{restored_path}/pages/{restored_page_id}");
        let before_edit = call(&app, "GET", &page_path, None, StatusCode::OK).await;
        let composition = &before_edit["composition"];
        assert_eq!(composition["instance_count"], count + 1);
        assert_eq!(composition["source_count"], count + 2);
        assert_eq!(composition["instances"][0]["slot_id"], Value::Null);
        let sources = composition["instances"][0]["sources"]
            .as_array()
            .expect("Graph sources");
        assert_eq!(
            sources
                .iter()
                .map(|row| row["slot_id"].as_str().expect("source slot"))
                .collect::<Vec<_>>(),
            SLOTS[..2]
        );
        let cards = &composition["instances"]
            .as_array()
            .expect("logical instances")[1..];
        assert_eq!(
            cards
                .iter()
                .map(|row| row["slot_id"].as_str().expect("card slot"))
                .collect::<Vec<_>>(),
            SLOTS[..count]
        );
        for instance in cards {
            assert_eq!(
                instance["sources"],
                json!([{
                    "catalog_id":catalog, "metric_id":metric, "role":"targets","slot_id":instance["slot_id"]
                }])
            );
        }

        let lease = call(
            &app,
            "POST",
            &format!("{page_path}/edit-session"),
            Some(json!({"take_over":false})),
            StatusCode::OK,
        )
        .await;
        let lease = lease["token"].as_str().expect("local editor lease");
        let mut edit = page_design(&catalog, &metric, &SLOTS[..count], "Copy graph", 12);
        edit["catalogs"] = restored["catalog_versions"].clone();
        for index in 0..2 {
            edit["widgets"][index]["widget_id"] = widgets[index]["id"].clone();
        }
        let (status, edited) = app
            .editor_call(
                &page_path,
                lease,
                json!({
                    "expected_revision":restored["revision"],"page":edit
                }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{edited}");
        assert_eq!(edited["revision"], 2);
        let (status, _) = app
            .editor_call(
                &format!("{page_path}/edit-session/release"),
                lease,
                json!({}),
            )
            .await;
        assert_eq!(status, StatusCode::OK);
        copy["project"]["root"]["pages"][0]["widgets"][0]["title"] = json!("Copy graph");
        copy["project"]["root"]["pages"][0]["widgets"][1]["layout"]["w"] = json!(12);
        let changed = call(&app, "GET", &restored_path, None, StatusCode::OK).await;
        assert_eq!(changed["bundle"], copy);
        assert_eq!(
            call(&app, "GET", &source_path, None, StatusCode::OK).await,
            source
        );
        let links = call(
            &app,
            "GET",
            &format!("/api/drafts/{restored_id}/deployments"),
            None,
            StatusCode::OK,
        )
        .await;
        assert_eq!(links["deployments"], json!([]));
        assert_eq!(links["recovery"], json!([]));
        assert_eq!(
            std::fs::read(binding_path).expect("local bindings"),
            binding_bytes
        );
    }
}

async fn import_legacy_source(app: &App, page: &Value, name: &str) -> Value {
    let mut legacy = page["bundle"].clone();
    let root_page = legacy["project"]["root"].clone();
    let project = &mut legacy["project"];
    project["format"] = json!("zdashstitch.project/v2");
    project["kind"] = json!("dashboard");
    project["project_id"] = json!("portable-mixed-v2");
    project["root"] = json!({
        "id":"portable-mixed-v2","kind":"global","name":name,"pages":[root_page]
    });
    let bundle: TypedPortableBundle = serde_json::from_value(legacy).expect("legacy typed fixture");
    let raw = build_typed_package_bytes(&bundle).expect("legacy ZIP");
    let package = json!({
        "sha256":format!("{:x}", Sha256::digest(&raw)),
        "entry_hashes":package_entry_hashes(&raw).expect("legacy ZIP member hashes")
    });
    let id = upload_and_import(app, raw.into(), &package).await;
    call(
        app,
        "GET",
        &format!("/api/library/offline-dashboards/{id}"),
        None,
        StatusCode::OK,
    )
    .await
}

async fn offline_app() -> App {
    let config = tempfile::tempdir().expect("temporary connection configuration");
    let storage = tempfile::tempdir().expect("temporary draft storage");
    let mut app = App {
        router: Router::new(),
        cookie: String::new(),
        csrf: String::new(),
        address: SERVER.to_owned(),
        script: Arc::new(StdMutex::new(Script::default())),
        connections: ConnectionsHandle::new(ConnectionService::new(
            config.path().join("config"),
            Box::new(MemoryCredentialStore::default()),
        )),
        storage,
        _config: config,
    };
    app.reopen().await;
    app
}

async fn call(
    app: &App,
    method: &str,
    path: &str,
    body: Option<Value>,
    status: StatusCode,
) -> Value {
    let (observed, reply) = app.call(method, path, body).await;
    assert_eq!(observed, status, "{path}: {reply}");
    reply
}

fn page_design(catalog: &str, metric: &str, slots: &[&str], title: &str, card_width: u32) -> Value {
    let series: Vec<_> = slots[..2]
        .iter()
        .map(|slot| {
            json!({"catalog_id":catalog,"metric_id":metric,
            "hosts":{"role":"targets","selection":"slot","slot_id":slot}})
        })
        .collect();
    json!({
        "name":"Metrics","evaluation_profile":"8.0","catalogs":[{"catalog_id":catalog,"version":1}],
        "roles":{"targets":{"cardinality":"many","slots":slots}},
        "widgets":[
            {"kind":"graph","title":title,"metrics":series,
             "layout":{"mode":"fixed","x":0,"y":0,"w":30,"h":6}},
            {"kind":"item_value","title":"Shared cards","expansion":"widget_per_host",
             "metric":{"catalog_id":catalog,"metric_id":metric},"hosts":{"role":"targets","selection":"all"},
             "layout":{"mode":"auto","w":card_width,"h":6}}
        ]
    })
}

fn seed_bindings(
    app: &App,
    source: &Value,
    bundle: &TypedPortableBundle,
    count: usize,
) -> (std::path::PathBuf, Vec<u8>) {
    let dir = app.storage.path().join("bindings");
    std::fs::create_dir_all(&dir).expect("local binding store");
    let path = dir.join("portable-lld-v1.json");
    let fingerprint = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(bundle).expect("bundle bytes"))
    );
    let rows: Vec<_> = [(0, 2), (1, count)].into_iter().flat_map(|(widget, size)| {
        (0..size).map({
            let fingerprint = &fingerprint;
            move |index| json!({
                "local_id":source["local_id"],"server":"c".repeat(64),"revision":source["revision"],
                "draft_fingerprint":fingerprint,"page_index":0,"widget_index":widget,"field_index":index,
                "hostid":HOST_IDS[index],"itemid":ITEM_IDS[index],"review_fingerprint":"e".repeat(64)
            })
        })
    }).collect();
    let raw = serde_json::to_vec(&json!({"format":"portable-lld-bindings/v1","bindings":rows}))
        .expect("fixture binding bytes");
    std::fs::write(&path, &raw).expect("write fixture bindings");
    (path, raw)
}

fn assert_portable_archive(
    raw: &[u8],
    expected: &TypedPortableBundle,
    source_id: &str,
    connectionid: &str,
) {
    let mut canonical = BTreeMap::new();
    canonical.insert(
        "project.yaml",
        to_yaml_string(&expected.project).expect("manifest YAML"),
    );
    for reference in &expected.project.catalogs {
        canonical.insert(
            &reference.file,
            to_yaml_string(&expected.catalogs[&reference.id]).expect("catalog YAML"),
        );
    }
    let hashes = canonical
        .iter()
        .map(|(&name, text)| {
            (
                name.to_owned(),
                format!("{:x}", Sha256::digest(text.as_bytes())),
            )
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(
        package_entry_hashes(raw).expect("ZIP member hashes"),
        hashes
    );
    // The local draft key is also its portable logical project identity.
    assert_eq!(expected.project.project_id, source_id);
    for marker in HOST_IDS.into_iter().chain(ITEM_IDS).chain([
        SERVER,
        SYNTHETIC_TOKEN,
        connectionid,
        "portable-lld-bindings/v1",
        "hostid:",
        "itemid:",
        "dashboardid:",
        "widgetid:",
        "connection_id:",
        "review_fingerprint:",
    ]) {
        assert!(canonical.values().all(|yaml| !yaml.contains(marker)));
        assert!(
            !raw.windows(marker.len())
                .any(|window| window == marker.as_bytes())
        );
    }
}

async fn upload_and_import(app: &App, bytes: axum::body::Bytes, export: &Value) -> String {
    let upload = call(
        app,
        "POST",
        "/api/upload-sets",
        Some(json!({})),
        StatusCode::CREATED,
    )
    .await;
    let id = upload["id"].as_str().expect("upload ID");
    let file = "mixed.zip";
    let path = format!("/api/uploads/{id}/files/{file}");
    let mut request = app.request("POST", &path, None);
    request.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    *request.body_mut() = Body::from(bytes);
    assert_eq!(app.send(request).await.0, StatusCode::CREATED);
    let root = format!("/api/library/package-import/{id}");
    let inspected = call(
        app,
        "POST",
        &format!("{root}/inspect"),
        Some(json!({})),
        StatusCode::OK,
    )
    .await;
    assert_eq!(inspected[0]["sha256"], export["sha256"]);
    assert_eq!(inspected[0]["entry_hashes"], export["entry_hashes"]);
    assert_eq!(inspected[0]["outcome"]["status"], "ready");
    // Both typed formats use the same import discriminator.
    assert_eq!(inspected[0]["outcome"]["version"], "v2");
    assert_eq!(inspected[0]["outcome"]["kind"], "dashboard");
    assert_eq!(inspected[0]["outcome"]["widgets"], 2);
    let imported = call(
        app,
        "POST",
        &format!("{root}/run"),
        Some(json!({
            "selections":[{"file":file,"dashboard_id":null,"page_id":null}]
        })),
        StatusCode::OK,
    )
    .await;
    assert_eq!(imported[0]["outcome"]["status"], "saved");
    imported[0]["outcome"]["local_id"]
        .as_str()
        .expect("imported draft ID")
        .to_owned()
}
