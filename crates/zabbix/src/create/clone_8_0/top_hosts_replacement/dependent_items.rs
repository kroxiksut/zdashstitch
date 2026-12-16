// SPDX-License-Identifier: MIT OR Apache-2.0

use std::{
    collections::BTreeSet,
    fmt::Write,
    net::{IpAddr, Ipv4Addr},
    sync::OnceLock,
};

use ring::{hmac, rand::SystemRandom};
use serde_json::{Value, json};

use super::{COLUMN_FIELDS, ReadMethod, ReadOnlyGateway, number};

pub(super) const DEPENDENT: u32 = 18;
// One numeric leaf and optionally one JSON/text dependency above it.
const MAX_HOPS: usize = 2;
const EXTRA_FIELDS: &[&str] = &["master_itemid", "trapper_hosts"];
const PREPROCESSING_FIELDS: &[&str] = &["type", "params", "error_handler", "error_handler_params"];
const SAME_CONFIGURATION: &[&str] = &[
    "name",
    "name_resolved",
    "key_",
    "type",
    "value_type",
    "units",
    "templateid",
    "interfaceid",
    "delay",
    "history",
    "trends",
    "trapper_hosts",
    "preprocessing",
];

pub(super) fn is_dependent(item: &Value) -> bool {
    number(&item["type"]) == Some(DEPENDENT)
}

#[derive(Clone, Copy)]
pub(super) enum VerifiedChainShape {
    ScaledBytes,
    NestedQueries,
}

pub(super) struct VerifiedChain {
    root_fingerprint: String,
    pub(super) fingerprint: String,
}

impl VerifiedChain {
    pub(super) fn has_same_root_evidence(&self, other: &Self) -> bool {
        self.root_fingerprint == other.root_fingerprint
    }
}

/// Read the exact column chains with the account that will publish. The
/// root fingerprint binds identities and configuration across both reads.
pub(super) async fn verify(
    reader: &ReadOnlyGateway,
    columns: [&Value; 2],
    shape: VerifiedChainShape,
) -> Option<VerifiedChain> {
    let rows = read_chain(reader, columns).await?;
    if !matches_shape(&rows, shape) {
        return None;
    }
    Some(VerifiedChain {
        root_fingerprint: commitment(std::slice::from_ref(rows.last()?))?,
        fingerprint: commitment(&rows)?,
    })
}

fn matches_shape(rows: &[[Value; 2]], shape: VerifiedChainShape) -> bool {
    let unsigned_bytes = |item: &Value| {
        number(&item["type"]) == Some(DEPENDENT)
            && number(&item["value_type"]) == Some(3)
            && item["units"] == "B"
    };
    let same_step = |step: &Value, kind, expected| step_param(step, kind) == Some(expected);
    if rows.iter().flatten().any(|item| item["templateid"] != "0")
        || !rows.last().is_some_and(|root| {
            root.iter().all(|item| {
                number(&item["type"]) == Some(2)
                    && number(&item["value_type"]) == Some(6)
                    && item["trapper_hosts"]
                        .as_str()
                        .and_then(|host| host.parse::<Ipv4Addr>().ok())
                        == Some(Ipv4Addr::LOCALHOST)
            })
        })
    {
        return false;
    }
    match (shape, rows) {
        (VerifiedChainShape::ScaledBytes, [leaf, _]) => leaf.iter().all(|item| {
            unsigned_bytes(item)
                && matches!(item["preprocessing"].as_array().map(Vec::as_slice),
                    Some([path, scale]) if same_step(path, 12, "$.bytes") && same_step(scale, 1, "1024"))
        }),
        (VerifiedChainShape::NestedQueries, [leaf, intermediate, _]) => {
            leaf.iter().all(|item| unsigned_bytes(item)
                && matches!(item["preprocessing"].as_array().map(Vec::as_slice),
                    Some([path]) if same_step(path, 12, "$.queries")))
                && intermediate.iter().all(|item| number(&item["type"]) == Some(DEPENDENT)
                    && number(&item["value_type"]) == Some(6)
                    && matches!(item["preprocessing"].as_array().map(Vec::as_slice),
                        Some([path]) if same_step(path, 12, "$.component")))
        }
        _ => false,
    }
}

async fn read_chain(reader: &ReadOnlyGateway, columns: [&Value; 2]) -> Option<Vec<[Value; 2]>> {
    let hosts = [
        columns[0]["hostid"].as_str()?,
        columns[1]["hostid"].as_str()?,
    ];
    if hosts[0] == hosts[1] || !hosts.into_iter().all(positive_id) {
        return None;
    }
    let mut ids = [
        columns[0]["itemid"].as_str()?.to_owned(),
        columns[1]["itemid"].as_str()?.to_owned(),
    ];
    let fields: Vec<&str> = COLUMN_FIELDS.iter().chain(EXTRA_FIELDS).copied().collect();
    let mut seen = BTreeSet::new();
    let mut chain = Vec::new();

    for level in 0..=MAX_HOPS {
        if !ids
            .iter()
            .all(|id| positive_id(id) && seen.insert(id.clone()))
        {
            return None;
        }
        let rows = reader
            .bounded_inventory_rows(
                ReadMethod::ItemGet,
                json!({
                    "itemids": ids, "hostids": hosts, "webitems": true, "monitored": true,
                    "output": fields, "selectPreprocessing": PREPROCESSING_FIELDS, "limit": 3,
                }),
                2,
                true,
            )
            .await
            .ok()?;
        let pair: [Value; 2] = rows.try_into().ok()?;
        let pair = match pair {
            [a, b] if a["itemid"] == ids[0] => [a, b],
            [a, b] => [b, a],
        };
        if !pair
            .iter()
            .enumerate()
            .all(|(index, item)| item["itemid"] == ids[index] && item["hostid"] == hosts[index])
            || level == 0
                && !columns
                    .into_iter()
                    .zip(&pair)
                    .all(|(column, item)| same_column(column, item))
        {
            return None;
        }
        let [source, target] = &pair;
        if !matching_layer(source, target, level) {
            return None;
        }
        if is_dependent(source) {
            ids = [
                source["master_itemid"].as_str()?.to_owned(),
                target["master_itemid"].as_str()?.to_owned(),
            ];
            chain.push(pair);
        } else {
            chain.push(pair);
            return Some(chain);
        }
    }
    None
}

fn same_column(column: &Value, full: &Value) -> bool {
    let (Some(types), Some(steps)) = (
        column["preprocessing"].as_array(),
        full["preprocessing"].as_array(),
    ) else {
        return false;
    };
    COLUMN_FIELDS
        .iter()
        .all(|field| column[field] == full[field])
        && types.len() == steps.len()
        && types
            .iter()
            .zip(steps)
            .all(|(left, right)| left["type"] == right["type"])
}

fn matching_layer(left: &Value, right: &Value, level: usize) -> bool {
    [left, right]
        .into_iter()
        .all(|item| supported_layer(item, level))
        && SAME_CONFIGURATION
            .iter()
            .all(|field| left[field] == right[field])
}

fn supported_layer(item: &Value, level: usize) -> bool {
    if item.as_object().is_none_or(|fields| {
        fields.len() != COLUMN_FIELDS.len() + EXTRA_FIELDS.len() + 1
            || !COLUMN_FIELDS
                .iter()
                .chain(EXTRA_FIELDS)
                .all(|&field| fields.contains_key(field))
    }) || !["flags", "status", "state"]
        .into_iter()
        .all(|field| number(&item[field]) == Some(0))
        || item["valuemapid"] != "0"
        || item["interfaceid"] != "0"
        || item["name"] != item["name_resolved"]
        || !["name", "units"]
            .into_iter()
            .all(|field| item[field].as_str().is_some_and(static_text))
        || !["delay", "history", "trends"]
            .into_iter()
            .all(|field| item[field].as_str().is_some_and(static_duration))
        || !item["key_"].as_str().is_some_and(static_key)
        || !item["templateid"]
            .as_str()
            .is_some_and(|id| id == "0" || positive_id(id))
    {
        return false;
    }

    let Some(steps) = item["preprocessing"].as_array() else {
        return false;
    };
    let value_type = number(&item["value_type"]);
    match (number(&item["type"]), level) {
        (Some(DEPENDENT), 0) => {
            matches!(value_type, Some(0 | 3))
                && dependent_fields(item)
                && match steps.as_slice() {
                    [path] => json_path_step(path),
                    [path, multiplier] => json_path_step(path) && multiplier_step(multiplier),
                    _ => false,
                }
        }
        (Some(DEPENDENT), 1) => {
            matches!(value_type, Some(4 | 6))
                && item["units"] == ""
                && dependent_fields(item)
                && matches!(steps.as_slice(), [path] if json_path_step(path))
        }
        (Some(2), 1..=MAX_HOPS) => {
            matches!(value_type, Some(4 | 6))
                && item["units"] == ""
                && item["master_itemid"] == "0"
                && item["delay"] == "0"
                && item["trapper_hosts"]
                    .as_str()
                    .is_some_and(static_trapper_hosts)
                && steps.is_empty()
        }
        _ => false,
    }
}

fn dependent_fields(item: &Value) -> bool {
    item["delay"] == "0"
        && item["trapper_hosts"] == ""
        && item["master_itemid"].as_str().is_some_and(positive_id)
}

fn positive_id(value: &str) -> bool {
    !value.starts_with('0')
        && value.bytes().all(|byte| byte.is_ascii_digit())
        && value.parse::<u64>().is_ok()
}

fn static_text(value: &str) -> bool {
    value.len() <= 255
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, '{' | '}'))
}

fn static_duration(value: &str) -> bool {
    let digits = value.trim_end_matches(['s', 'm', 'h', 'd', 'w', 'M', 'y']);
    !digits.is_empty()
        && value.len() - digits.len() <= 1
        && digits.parse::<u32>().is_ok()
        && digits.bytes().all(|c| c.is_ascii_digit())
}

fn static_key(key: &str) -> bool {
    fn component(text: &str) -> bool {
        !text.is_empty()
            && text
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
    }
    key.len() <= 255
        && match key.split_once('[') {
            None => component(key),
            Some((name, params)) => {
                component(name)
                    && params
                        .strip_suffix(']')
                        .is_some_and(|p| p.split(',').all(component))
            }
        }
}

fn static_trapper_hosts(hosts: &str) -> bool {
    hosts.len() <= 255
        && hosts
            .split(',')
            .all(|address| address.parse::<IpAddr>().is_ok())
}

fn step_param(step: &Value, kind: u32) -> Option<&str> {
    let fields = step.as_object()?;
    if fields.len() != PREPROCESSING_FIELDS.len()
        || number(&step["type"]) != Some(kind)
        || number(&step["error_handler"]) != Some(0)
        || step["error_handler_params"] != ""
    {
        return None;
    }
    step["params"].as_str()
}

fn json_path_step(step: &Value) -> bool {
    step_param(step, 12).is_some_and(|value| {
        value.len() <= 255
            && value.strip_prefix("$.").is_some_and(|path| {
                path.split('.').all(|component| {
                    !component.is_empty()
                        && component
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                })
            })
    })
}

fn multiplier_step(step: &Value) -> bool {
    step_param(step, 1).is_some_and(|value| {
        value.len() <= 24
            && value.bytes().all(|c| c.is_ascii_digit() || c == b'.')
            && value
                .parse::<f64>()
                .is_ok_and(|number| number.is_finite() && number > 0.0)
    })
}

fn commitment(chain: &[[Value; 2]]) -> Option<String> {
    static KEY: OnceLock<Option<hmac::Key>> = OnceLock::new();
    let key = KEY
        .get_or_init(|| hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new()).ok())
        .as_ref()?;
    commitment_with_key(chain, key)
}

fn commitment_with_key(chain: &[[Value; 2]], key: &hmac::Key) -> Option<String> {
    let encoded = serde_json::to_vec(chain).ok()?;
    let mut hex = String::with_capacity(64);
    for byte in hmac::sign(key, &encoded).as_ref() {
        write!(&mut hex, "{byte:02x}").ok()?;
    }
    Some(hex)
}

#[cfg(test)]
mod tests {
    use std::{
        collections::BTreeMap,
        sync::{Arc, Mutex},
    };

    use axum::{Json, Router, extract::State, routing::post};
    use secrecy::SecretString;

    use super::*;
    use crate::{Authentication, ZabbixClient, ZabbixEndpoint};

    fn step(kind: u32, params: &str) -> Value {
        json!({"type":kind.to_string(), "params":params, "error_handler":"0", "error_handler_params":""})
    }

    fn leaf() -> Value {
        json!({
            "itemid":"100", "hostid":"30", "name":"DB bytes", "name_resolved":"DB bytes",
            "key_":"test.db.bytes", "type":"18", "units":"B", "value_type":"3", "status":"0",
            "state":"0", "flags":"0", "templateid":"12", "interfaceid":"0", "delay":"0",
            "history":"31d", "trends":"365d", "valuemapid":"0", "master_itemid":"101",
            "trapper_hosts":"", "preprocessing":[step(12, "$.db.size"), step(1, "1024")],
        })
    }

    #[test]
    fn leaf_requires_ordered_static_preprocessing_and_exact_effective_metadata() {
        let source = leaf();
        let mut target = source.clone();
        target["itemid"] = json!("200");
        target["hostid"] = json!("40");
        target["master_itemid"] = json!("201");
        assert!(matching_layer(&source, &target, 0));
        for (field, invalid) in [
            (
                "preprocessing",
                json!([step(1, "1024"), step(12, "$.db.size")]),
            ),
            (
                "preprocessing",
                json!([step(12, "$.db.size"), step(1, "2048")]),
            ),
            ("preprocessing", json!([step(12, "$.db.size")])),
            (
                "preprocessing",
                json!([step(12, "$.db.size"), step(21, "return value;")]),
            ),
            ("preprocessing", json!([])),
            ("preprocessing", Value::Null),
            ("name_resolved", json!("Other")),
            ("key_", json!("test.db.other")),
            ("units", json!("MB")),
            ("value_type", json!("0")),
            ("history", json!("30d")),
            ("trends", json!("366d")),
            ("state", json!("1")),
            ("status", json!("1")),
            ("flags", json!("4")),
            ("templateid", json!("19")),
            ("valuemapid", json!("123")),
            ("master_itemid", json!("0")),
            ("interfaceid", json!("11")),
        ] {
            let mut changed = target.clone();
            changed[field] = invalid;
            assert!(!matching_layer(&source, &changed, 0), "{field}");
        }

        for field in PREPROCESSING_FIELDS {
            let mut missing = target.clone();
            missing["preprocessing"][0]
                .as_object_mut()
                .unwrap_or_else(|| panic!("preprocessing step"))
                .remove(*field);
            assert!(!supported_layer(&missing, 0), "{field}");
        }
        let mut custom_on_fail = target;
        custom_on_fail["preprocessing"][0]["error_handler"] = json!("2");
        custom_on_fail["preprocessing"][0]["error_handler_params"] = json!("0");
        assert!(!supported_layer(&custom_on_fail, 0));
    }

    #[test]
    fn intermediate_and_trapper_root_require_complete_static_configuration() {
        let mut intermediate = leaf();
        intermediate["units"] = json!("");
        intermediate["value_type"] = json!("6");
        intermediate["preprocessing"] = json!([step(12, "$.db")]);
        assert!(supported_layer(&intermediate, 1));
        assert!(!supported_layer(&intermediate, 2));
        let mut root = intermediate;
        root["type"] = json!("2");
        root["trapper_hosts"] = json!("127.0.0.1,::1");
        root["preprocessing"] = json!([]);
        root["master_itemid"] = json!("0");
        assert!(supported_layer(&root, 1));
        assert!(supported_layer(&root, 2));
        assert!(!supported_layer(&root, 0));
        for (field, invalid) in [
            ("type", json!("11")),
            ("type", json!("19")),
            ("trapper_hosts", json!("")),
            ("trapper_hosts", json!("{$TRAPPER.ALLOWED_HOSTS}")),
            ("preprocessing", json!([step(12, "$.db")])),
            ("master_itemid", json!("51")),
            ("value_type", json!("3")),
            ("history", json!("{$HISTORY}")),
            ("delay", json!("0;30s/1-5,09:00-17:00")),
        ] {
            let mut changed = root.clone();
            changed[field] = invalid;
            assert!(!supported_layer(&changed, 2), "{field}");
        }
    }

    #[test]
    fn parameters_reject_macros_filters_scripts_and_non_decimal_multipliers() {
        assert!(json_path_step(&step(12, "$.db.query_count")));
        assert!(multiplier_step(&step(1, "0.001")));
        assert!(static_key("test.db.query[database_0,query-count]"));
        for params in [
            "$.db..size",
            "$.db[*]",
            "$.db[?(@.name)]",
            "$.db.{$NAME}",
            "$.db\n.size",
        ] {
            assert!(!json_path_step(&step(12, params)));
        }
        for params in ["0", "NaN", "inf", "1e9", "2..0", "{$FACTOR}", "\n1", "10k"] {
            assert!(!multiplier_step(&step(1, params)));
        }
        for key in [
            "db[\"database\"]",
            "db[{$URI}]",
            "db[a,,b]",
            "db[host:123]",
            "db[a][b]",
        ] {
            assert!(!static_key(key));
        }
    }

    #[test]
    fn detailed_column_read_and_fingerprint_detect_truncation_and_identity_changes() {
        let mut source = leaf();
        let target = source.clone();
        let mut column = source.clone();
        column["preprocessing"] = json!([{"type":"12"}, {"type":"1"}]);
        assert!(same_column(&column, &source));
        let original = commitment(&[[source.clone(), target.clone()]])
            .unwrap_or_else(|| panic!("process entropy"));
        assert_eq!(original.len(), 64);
        assert!(original.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(
            commitment(&[[source.clone(), target.clone()]]).as_deref(),
            Some(original.as_str())
        );
        source["preprocessing"] = json!([step(12, "$.db.size")]);
        assert!(!same_column(&column, &source));
        assert_ne!(
            commitment(&[[source.clone(), target.clone()]]).as_deref(),
            Some(original.as_str())
        );
        source = target.clone();
        source["master_itemid"] = json!("104");
        assert_ne!(
            commitment(&[[source, target.clone()]]).as_deref(),
            Some(original.as_str())
        );
        let next_process_key = hmac::Key::new(hmac::HMAC_SHA256, &[1; 32]);
        let old_process_key = hmac::Key::new(hmac::HMAC_SHA256, &[2; 32]);
        let unchanged = [[target.clone(), target]];
        assert_ne!(
            commitment_with_key(&unchanged, &old_process_key),
            commitment_with_key(&unchanged, &next_process_key)
        );
    }

    struct MockInventory {
        items: BTreeMap<&'static str, Value>,
        omit_from_rows: Option<&'static str>,
        duplicate_column: bool,
        root_reads_with_drift: Option<usize>,
    }

    async fn inspected_fingerprint(
        reader: &ReadOnlyGateway,
        columns: [&Value; 2],
    ) -> Option<String> {
        commitment(&read_chain(reader, columns).await?)
    }

    fn mock_inventory() -> (MockInventory, [Value; 2]) {
        let mut items = BTreeMap::new();
        let columns = [("30", ["100", "101", "102"]), ("40", ["200", "201", "202"])].map(
            |(host, [leaf_id, middle_id, root_id])| {
                let mut leaf = leaf();
                leaf["itemid"] = json!(leaf_id);
                leaf["hostid"] = json!(host);
                leaf["master_itemid"] = json!(middle_id);
                items.insert(leaf_id, leaf.clone());

                let mut intermediate = leaf.clone();
                intermediate["itemid"] = json!(middle_id);
                intermediate["key_"] = json!("test.intermediate");
                intermediate["name"] = json!("Nested object");
                intermediate["name_resolved"] = intermediate["name"].clone();
                intermediate["value_type"] = json!("6");
                intermediate["units"] = json!("");
                intermediate["master_itemid"] = json!(root_id);
                intermediate["preprocessing"] = json!([step(12, "$.db")]);
                items.insert(middle_id, intermediate.clone());

                let mut root = intermediate;
                root["itemid"] = json!(root_id);
                root["key_"] = json!("test.master");
                root["name"] = json!("Trapper root");
                root["name_resolved"] = root["name"].clone();
                root["type"] = json!("2");
                root["master_itemid"] = json!("0");
                root["trapper_hosts"] = json!("127.0.0.1");
                root["preprocessing"] = json!([]);
                items.insert(root_id, root);

                let mut column = leaf;
                column["preprocessing"] = json!([{"type":"12"}, {"type":"1"}]);
                column
            },
        );
        (
            MockInventory {
                items,
                omit_from_rows: None,
                duplicate_column: false,
                root_reads_with_drift: None,
            },
            columns,
        )
    }

    async fn inventory_rpc(
        State(mock): State<Arc<Mutex<MockInventory>>>,
        Json(body): Json<Value>,
    ) -> Json<Value> {
        let params = &body["params"];
        let result = match body["method"]
            .as_str()
            .unwrap_or_else(|| panic!("RPC method"))
        {
            "apiinfo.version" => json!("8.0.0"),
            "user.checkAuthentication" => json!({"userid":"10","username":"fixture"}),
            "host.get" => json!([
                {"hostid":"30","status":"0","maintenance_status":"0"},
                {"hostid":"40","status":"0","maintenance_status":"0"}
            ]),
            "item.get" if params.get("filter").is_some() => {
                let mock = mock.lock().unwrap_or_else(|_| panic!("inventory"));
                let name = &params["filter"]["name_resolved"];
                let mut rows: Vec<_> = mock
                    .items
                    .values()
                    .filter(|item| item["name_resolved"] == *name)
                    .cloned()
                    .collect();
                if params["countOutput"] == true {
                    json!(rows.len().to_string())
                } else {
                    for row in &mut rows {
                        let types: Vec<_> = row["preprocessing"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .map(|step| json!({"type":step["type"]}))
                            .collect();
                        row.as_object_mut()
                            .unwrap_or_else(|| panic!("column row"))
                            .retain(|key, _| COLUMN_FIELDS.contains(&key.as_str()));
                        row["preprocessing"] = json!(types);
                    }
                    if mock.duplicate_column {
                        let mut duplicate = rows[1].clone();
                        duplicate["itemid"] = json!("204");
                        rows.push(duplicate);
                    }
                    json!(rows)
                }
            }
            "item.get" => {
                let mut mock = mock.lock().unwrap_or_else(|_| panic!("inventory"));
                assert_eq!(params["hostids"], json!(["30", "40"]));
                assert_eq!(params["monitored"], true);
                assert_eq!(params["webitems"], true);
                let ids = params["itemids"]
                    .as_array()
                    .unwrap_or_else(|| panic!("exact IDs"));
                let drift = if ids.as_slice() == [json!("102"), json!("202")]
                    && params["countOutput"] != true
                    && let Some(reads) = &mut mock.root_reads_with_drift
                {
                    *reads += 1;
                    *reads == 2
                } else {
                    false
                };
                let rows = ids.iter().rev().filter_map(|id| {
                    let id = id.as_str().unwrap_or_else(|| panic!("item ID"));
                    mock.items.get(id).map(|row| (id, row))
                });
                if params["countOutput"] == true {
                    assert!(params.get("selectPreprocessing").is_none());
                    assert!(params.get("limit").is_none());
                    json!(rows.count().to_string())
                } else {
                    assert_eq!(params["selectPreprocessing"], json!(PREPROCESSING_FIELDS));
                    assert_eq!(params["limit"], 3);
                    Value::Array(
                        rows.filter(|(id, _)| mock.omit_from_rows != Some(*id))
                            .map(|(_, row)| {
                                let mut row = row.clone();
                                if drift {
                                    row["history"] = json!("30d");
                                }
                                row
                            })
                            .collect(),
                    )
                }
            }
            _ => panic!("unexpected RPC call"),
        };
        Json(json!({"jsonrpc":"2.0", "id":body["id"], "result":result}))
    }

    async fn mocked_reader(
        mock: Arc<Mutex<MockInventory>>,
    ) -> (ReadOnlyGateway, tokio::task::JoinHandle<()>) {
        let app = Router::new()
            .route("/api_jsonrpc.php", post(inventory_rpc))
            .with_state(mock);
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap_or_else(|_| panic!("loopback bind"));
        let endpoint = ZabbixEndpoint::parse(&format!(
            "http://{}",
            listener.local_addr().unwrap_or_else(|_| panic!("address"))
        ))
        .unwrap_or_else(|_| panic!("endpoint"));
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .await
                .unwrap_or_else(|_| panic!("mock API"));
        });
        let reader = ZabbixClient::new(endpoint)
            .unwrap_or_else(|_| panic!("mock client"))
            .authenticate(Authentication::ApiToken(SecretString::from(
                "fixture-only".to_owned(),
            )))
            .await
            .unwrap_or_else(|_| panic!("mock auth"));
        (reader, task)
    }

    #[tokio::test]
    async fn follows_both_master_chains_and_refuses_incomplete_cyclic_or_drifting_inventory() {
        let (inventory, columns) = mock_inventory();
        let mock = Arc::new(Mutex::new(inventory));
        let (reader, task) = mocked_reader(Arc::clone(&mock)).await;
        let columns = [&columns[0], &columns[1]];

        let previous = inspected_fingerprint(&reader, columns)
            .await
            .unwrap_or_else(|| panic!("complete chains"));
        let widget = super::super::FixedTopHosts {
            widget_index: 0,
            hostid: "30".to_owned(),
            columns: vec!["DB bytes".to_owned()],
        };
        use super::super::TopHostsEvidence;
        let evidence = widget.replacement_evidence(&reader, "40").await;
        assert_eq!(evidence.ok(), Some(TopHostsEvidence::Unsupported));
        mock.lock()
            .unwrap_or_else(|_| panic!("inventory"))
            .duplicate_column = true;
        assert_eq!(
            widget.replacement_evidence(&reader, "40").await.ok(),
            Some(TopHostsEvidence::Unverified)
        );
        mock.lock()
            .unwrap_or_else(|_| panic!("inventory"))
            .duplicate_column = false;
        assert_eq!(
            inspected_fingerprint(&reader, columns).await.as_deref(),
            Some(previous.as_str())
        );
        // A coordinated configuration change can remain compatible between
        // hosts, but it must invalidate the previously reviewed evidence.
        for (ids, field, replacement) in [
            (
                ["101", "201"],
                "preprocessing",
                json!([step(12, "$.new_db")]),
            ),
            (["102", "202"], "trapper_hosts", json!("127.0.0.2")),
        ] {
            let old = {
                let mut inventory = mock.lock().unwrap_or_else(|_| panic!("inventory"));
                ids.map(|id| {
                    std::mem::replace(
                        &mut inventory.items.get_mut(id).unwrap_or_else(|| panic!("row"))[field],
                        replacement.clone(),
                    )
                })
            };
            let changed = inspected_fingerprint(&reader, columns)
                .await
                .unwrap_or_else(|| panic!("matching changed configuration"));
            assert_ne!(previous, changed);
            assert!(!changed.contains("new_db"));
            assert!(!changed.contains("127.0.0.2"));
            let mut inventory = mock.lock().unwrap_or_else(|_| panic!("inventory"));
            for (id, value) in ids.into_iter().zip(old) {
                inventory.items.get_mut(id).unwrap_or_else(|| panic!("row"))[field] = value;
            }
        }
        assert_eq!(
            inspected_fingerprint(&reader, columns).await.as_deref(),
            Some(previous.as_str())
        );
        for id in ["201", "202"] {
            mock.lock()
                .unwrap_or_else(|_| panic!("inventory"))
                .omit_from_rows = Some(id);
            assert!(inspected_fingerprint(&reader, columns).await.is_none());
        }
        mock.lock()
            .unwrap_or_else(|_| panic!("inventory"))
            .omit_from_rows = None;
        let hidden = mock
            .lock()
            .unwrap_or_else(|_| panic!("inventory"))
            .items
            .remove("202")
            .unwrap_or_else(|| panic!("root"));
        assert!(inspected_fingerprint(&reader, columns).await.is_none());
        mock.lock()
            .unwrap_or_else(|_| panic!("inventory"))
            .items
            .insert("202", hidden);

        for (id, field, invalid) in [
            ("201", "master_itemid", json!("200")),
            ("201", "master_itemid", json!("102")),
            ("201", "master_itemid", json!("000202")),
            ("202", "hostid", json!("30")),
            ("202", "status", json!("1")),
            ("202", "preprocessing", json!([step(12, "$.db")])),
            ("201", "preprocessing", json!([step(12, "$.other")])),
            ("200", "preprocessing", json!([step(12, "$.db.size")])),
        ] {
            let old = std::mem::replace(
                &mut mock
                    .lock()
                    .unwrap_or_else(|_| panic!("inventory"))
                    .items
                    .get_mut(id)
                    .unwrap_or_else(|| panic!("row"))[field],
                invalid,
            );
            assert!(
                inspected_fingerprint(&reader, columns).await.is_none(),
                "item {id} field {field}"
            );
            mock.lock()
                .unwrap_or_else(|_| panic!("inventory"))
                .items
                .get_mut(id)
                .unwrap_or_else(|| panic!("row"))[field] = old;
        }
        // Equivalent configuration at another item ID changes the evidence.
        {
            let mut mock = mock.lock().unwrap_or_else(|_| panic!("inventory"));
            let mut root = mock.items["202"].clone();
            root["itemid"] = json!("203");
            mock.items.insert("203", root);
            mock.items
                .get_mut("201")
                .unwrap_or_else(|| panic!("new intermediate"))["master_itemid"] = json!("203");
        }
        let current = inspected_fingerprint(&reader, columns)
            .await
            .unwrap_or_else(|| panic!("equivalent configuration with a different root ID"));
        assert_ne!(previous, current);
        task.abort();
    }

    fn proven_inventory() -> MockInventory {
        let mut items = BTreeMap::new();
        for (host, ids) in [
            (
                "30",
                ["91", "100", "103", "104", "105", "102", "101", "106"],
            ),
            (
                "40",
                ["191", "200", "203", "204", "205", "202", "201", "206"],
            ),
        ] {
            let [card, direct, nested, fourth, fifth, root, middle, alternate] = ids;
            for (id, name, key, kind, value_type, master, preprocessing) in [
                (card, "Metric 1", "test.top[0]", 2, 3, "0", json!([])),
                (
                    direct,
                    "Metric 2",
                    "test.top[1]",
                    18,
                    3,
                    root,
                    json!([step(12, "$.bytes"), step(1, "1024")]),
                ),
                (
                    nested,
                    "Metric 3",
                    "test.top[2]",
                    18,
                    3,
                    middle,
                    json!([step(12, "$.queries")]),
                ),
                (fourth, "Metric 4", "test.top[3]", 2, 3, "0", json!([])),
                (fifth, "Metric 5", "test.top[4]", 2, 3, "0", json!([])),
                (root, "Payload", "test.payload", 2, 6, "0", json!([])),
                (
                    middle,
                    "Nested object",
                    "test.nested",
                    18,
                    6,
                    root,
                    json!([step(12, "$.component")]),
                ),
                (
                    alternate,
                    "Alternate payload",
                    "test.alternate",
                    2,
                    6,
                    "0",
                    json!([]),
                ),
            ] {
                let mut item = leaf();
                for (field, value) in [
                    ("itemid", json!(id)),
                    ("hostid", json!(host)),
                    ("name", json!(name)),
                    ("name_resolved", json!(name)),
                    ("key_", json!(key)),
                    ("type", json!(kind.to_string())),
                    ("value_type", json!(value_type.to_string())),
                    ("master_itemid", json!(master)),
                    ("preprocessing", preprocessing),
                    ("templateid", json!("0")),
                    ("units", json!(if value_type == 3 { "B" } else { "" })),
                    (
                        "trapper_hosts",
                        json!(if kind == 2 && value_type == 6 {
                            Ipv4Addr::LOCALHOST.to_string()
                        } else {
                            String::new()
                        }),
                    ),
                ] {
                    item[field] = value;
                }
                items.insert(id, item);
            }
        }
        MockInventory {
            items,
            omit_from_rows: None,
            duplicate_column: false,
            root_reads_with_drift: None,
        }
    }

    #[tokio::test]
    async fn dependent_columns_require_one_consistent_observation_of_the_shared_roots() {
        use super::super::{FixedTopHosts, TopHostsEvidence};

        let mock = Arc::new(Mutex::new(proven_inventory()));
        let (reader, task) = mocked_reader(Arc::clone(&mock)).await;
        let widget = FixedTopHosts {
            widget_index: 0,
            hostid: "30".to_owned(),
            columns: (1..=5).map(|index| format!("Metric {index}")).collect(),
        };

        let preview = widget
            .replacement_evidence(&reader, "40")
            .await
            .unwrap_or_else(|_| panic!("matching columns"));
        assert!(matches!(preview, TopHostsEvidence::Verified(_)));
        assert_eq!(
            widget
                .replacement_evidence_for_copy(&reader, "40", Some(["91", "191"]))
                .await
                .ok(),
            Some(preview)
        );
        for pair in [None, Some(["104", "191"]), Some(["91", "204"])] {
            assert_eq!(
                widget
                    .replacement_evidence_for_copy(&reader, "40", pair)
                    .await
                    .ok(),
                Some(TopHostsEvidence::Unverified)
            );
        }
        mock.lock()
            .unwrap_or_else(|_| panic!("inventory"))
            .root_reads_with_drift = Some(0);
        assert_eq!(
            widget
                .replacement_evidence_for_copy(&reader, "40", Some(["91", "191"]))
                .await
                .ok(),
            Some(TopHostsEvidence::Unverified)
        );
        let reads = mock
            .lock()
            .unwrap_or_else(|_| panic!("inventory"))
            .root_reads_with_drift
            .take();
        assert_eq!(reads, Some(2));

        for (ids, field, invalid) in [
            (["100", "200"], "value_type", json!("0")),
            (["101", "201"], "value_type", json!("4")),
            (["102", "202"], "value_type", json!("4")),
            (
                ["100", "200"],
                "preprocessing",
                json!([step(12, "$.bytes"), step(1, "2048")]),
            ),
            (
                ["103", "203"],
                "preprocessing",
                json!([step(12, "$.other")]),
            ),
        ] {
            let old = {
                let mut mock = mock.lock().unwrap_or_else(|_| panic!("inventory"));
                ids.map(|id| {
                    std::mem::replace(
                        &mut mock.items.get_mut(id).unwrap_or_else(|| panic!("item"))[field],
                        invalid.clone(),
                    )
                })
            };
            assert_eq!(
                widget.replacement_evidence(&reader, "40").await.ok(),
                Some(TopHostsEvidence::Unverified),
                "{field}"
            );
            let mut mock = mock.lock().unwrap_or_else(|_| panic!("inventory"));
            for (id, value) in ids.into_iter().zip(old) {
                mock.items.get_mut(id).unwrap_or_else(|| panic!("item"))[field] = value;
            }
        }

        {
            let mut mock = mock.lock().unwrap_or_else(|_| panic!("inventory"));
            mock.items
                .get_mut("101")
                .unwrap_or_else(|| panic!("middle"))["master_itemid"] = json!("106");
            mock.items
                .get_mut("201")
                .unwrap_or_else(|| panic!("middle"))["master_itemid"] = json!("206");
        }
        assert_eq!(
            widget.replacement_evidence(&reader, "40").await.ok(),
            Some(TopHostsEvidence::Unverified)
        );
        task.abort();
    }

    #[tokio::test]
    async fn refuses_one_dependent_column_or_a_dependent_column_in_another_slot() {
        use super::super::{FixedTopHosts, TopHostsEvidence};

        let mock = Arc::new(Mutex::new(proven_inventory()));
        let (reader, task) = mocked_reader(Arc::clone(&mock)).await;
        let widget = FixedTopHosts {
            widget_index: 0,
            hostid: "30".to_owned(),
            columns: (1..=5).map(|index| format!("Metric {index}")).collect(),
        };
        let mut moved = widget.clone();
        moved.columns.swap(2, 3);
        assert_eq!(
            moved.replacement_evidence(&reader, "40").await.ok(),
            Some(TopHostsEvidence::Unsupported)
        );

        for ids in [["100", "200"], ["103", "203"]] {
            let mut inventory = proven_inventory();
            for id in ids {
                let column = inventory
                    .items
                    .get_mut(id)
                    .unwrap_or_else(|| panic!("fixture column {id}"));
                column["type"] = json!("2");
                column["master_itemid"] = json!("0");
                column["preprocessing"] = json!([]);
            }
            *mock.lock().unwrap_or_else(|_| panic!("inventory")) = inventory;
            assert_eq!(
                widget
                    .replacement_evidence_for_copy(&reader, "40", Some(["91", "191"]))
                    .await
                    .ok(),
                Some(TopHostsEvidence::Unsupported)
            );
        }
        task.abort();
    }
}
