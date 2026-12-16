// SPDX-License-Identifier: MIT OR Apache-2.0

use std::sync::OnceLock;

use ring::{hmac, rand::SystemRandom};
use serde_json::{Value, json};

use super::{FixedGlobalViewItem, ITEM_FIELDS, ReadMethod, ReadOnlyGateway, number, positive_id};

const PREPROCESSING: &[&str] = &["type", "params", "error_handler", "error_handler_params"];
const LAB_CONTRACT_VERIFIED: bool = true;
const HTTP_SETTINGS: &[&str] = &[
    "url",
    "query_fields",
    "headers",
    "http_proxy",
    "request_method",
    "retrieve_mode",
    "output_format",
    "follow_redirects",
    "allow_traps",
    "authtype",
    "verify_peer",
    "verify_host",
    "status_codes",
    "post_type",
    "posts",
    "ssl_cert_file",
    "ssl_key_file",
];
const INHERITED_FIELDS: &[&str] = &[
    "key_",
    "type",
    "value_type",
    "units",
    "delay",
    "status",
    "history",
    "trends",
    "timeout",
    "preprocessing",
];

#[derive(PartialEq, Eq)]
pub(super) struct Evidence([u8; 32]);

/// Scope: one passive agent item and one HTTP → JSONPath dependent item from
/// two directly linked templates. The card and Top hosts scope is separate.
pub(super) async fn verify<'a>(
    reader: &ReadOnlyGateway,
    graph: impl Iterator<Item = (&'a Value, &'a FixedGlobalViewItem)>,
) -> crate::Result<Option<Evidence>> {
    if !LAB_CONTRACT_VERIFIED {
        return Ok(None);
    }
    let rows = graph.collect::<Vec<_>>();
    let agent = rows.iter().find(|(row, _)| number(&row["type"]) == Some(0));
    let dependent = rows
        .iter()
        .find(|(row, _)| number(&row["type"]) == Some(18));
    let (Some((agent, agent_binding)), Some((dependent, dependent_binding))) = (agent, dependent)
    else {
        return Ok(None);
    };
    if rows.len() != 2 {
        return Ok(None);
    }
    let Some((agent_template, _)) = &agent_binding.template_identity else {
        return Ok(None);
    };
    let Some((dependent_template, _)) = &dependent_binding.template_identity else {
        return Ok(None);
    };
    if agent_template.eq_ignore_ascii_case(dependent_template) {
        return Ok(None);
    }
    let Some((agent, agent_parent, agent_owner)) =
        read_inherited(reader, agent, agent_binding).await?
    else {
        return Ok(None);
    };
    let Some((dependent, dependent_parent, dependent_owner)) =
        read_inherited(reader, dependent, dependent_binding).await?
    else {
        return Ok(None);
    };
    if agent_owner == dependent_owner
        || !valid_agent(&agent, &agent_parent)
        || !valid_dependent(&dependent, &dependent_parent)
    {
        return Ok(None);
    }
    let Some(agent_host) = read_link(reader, &agent, &agent_owner, true).await? else {
        return Ok(None);
    };
    let Some(dependent_host) = read_link(reader, &dependent, &dependent_owner, false).await? else {
        return Ok(None);
    };
    let Some(root_id) = positive_id(&dependent["master_itemid"]) else {
        return Ok(None);
    };
    let Some(parent_root_id) = positive_id(&dependent_parent["master_itemid"]) else {
        return Ok(None);
    };
    let Some(root) = read_item(reader, root_id, true).await? else {
        return Ok(None);
    };
    let Some(parent_root) = read_item(reader, parent_root_id, true).await? else {
        return Ok(None);
    };
    if !valid_http_master(&root, &parent_root, &dependent, &dependent_owner) {
        return Ok(None);
    }
    Ok(commitment(&[
        agent,
        agent_parent,
        agent_host,
        dependent,
        dependent_parent,
        dependent_host,
        root,
        parent_root,
    ]))
}

async fn read_inherited(
    reader: &ReadOnlyGateway,
    summary: &Value,
    binding: &FixedGlobalViewItem,
) -> crate::Result<Option<(Value, Value, String)>> {
    let Some((template_uuid, item_uuid)) = &binding.template_identity else {
        return Ok(None);
    };
    let (Some(id), Some(parent_id)) = (
        positive_id(&summary["itemid"]),
        positive_id(&summary["templateid"]),
    ) else {
        return Ok(None);
    };
    let Some(item) = read_item(reader, id, false).await? else {
        return Ok(None);
    };
    let Some(parent) = read_item(reader, parent_id, false).await? else {
        return Ok(None);
    };
    let Some(owner) = positive_id(&parent["hostid"]) else {
        return Ok(None);
    };
    if !same_item_summary(summary, &item)
        || !matches!(number(&item["value_type"]), Some(0 | 3))
        || !inherited_pair(&item, &parent)
        || !uuid_matches(&parent["uuid"], item_uuid)
    {
        return Ok(None);
    }
    let templates = reader
        .bounded_inventory_rows(
            ReadMethod::TemplateGet,
            json!({"templateids": [owner], "output": ["templateid", "uuid"], "limit": 2}),
            1,
            true,
        )
        .await?;
    if !matches!(templates.as_slice(), [t] if t["templateid"] == owner && uuid_matches(&t["uuid"], template_uuid))
    {
        return Ok(None);
    }
    let owner = owner.to_owned();
    Ok(Some((item, parent, owner)))
}

async fn read_item(reader: &ReadOnlyGateway, id: &str, http: bool) -> crate::Result<Option<Value>> {
    let mut output = ITEM_FIELDS.to_vec();
    output.extend(["uuid", "master_itemid", "history", "trends", "timeout"]);
    if http {
        output.extend(HTTP_SETTINGS);
    }
    let rows = reader
        .bounded_inventory_rows(
            ReadMethod::ItemGet,
            json!({"itemids": [id], "webitems": true, "output": output,
                "selectPreprocessing": PREPROCESSING, "limit": 2}),
            1,
            true,
        )
        .await?;
    let Ok([row]) = <[Value; 1]>::try_from(rows) else {
        return Ok(None);
    };
    let complete = row.as_object().is_some_and(|fields| {
        output.iter().all(|field| fields.contains_key(*field))
            && fields.len() == output.len() + 1
            && row["preprocessing"].is_array()
    });
    Ok((complete && row["itemid"] == id).then_some(row))
}

async fn read_link(
    reader: &ReadOnlyGateway,
    item: &Value,
    owner: &str,
    agent: bool,
) -> crate::Result<Option<Value>> {
    let Some(hostid) = positive_id(&item["hostid"]) else {
        return Ok(None);
    };
    let mut query = json!({"hostids": [hostid], "output": ["hostid", "status", "maintenance_status",
            "monitored_by", "proxyid", "proxy_groupid", "assigned_proxyid", "tls_connect"],
        "selectParentTemplates": ["templateid"], "limit": 2});
    if agent {
        query["selectInterfaces"] = json!(["interfaceid", "type", "useip", "ip", "dns", "port"]);
    }
    let mut result = reader
        .bounded_inventory_rows(ReadMethod::HostGet, query, 1, true)
        .await?;
    let [host] = result.as_mut_slice() else {
        return Ok(None);
    };
    let Some(templates) = host["parentTemplates"].as_array() else {
        return Ok(None);
    };
    if host["hostid"] != hostid
        || number(&host["status"]) != Some(0)
        || number(&host["maintenance_status"]) != Some(0)
        || [
            "monitored_by",
            "proxyid",
            "proxy_groupid",
            "assigned_proxyid",
        ]
        .iter()
        .any(|field| number(&host[*field]) != Some(0))
        || agent && number(&host["tls_connect"]) != Some(1)
        || templates
            .iter()
            .filter(|template| template["templateid"] == owner)
            .count()
            != 1
    {
        return Ok(None);
    }
    host["parentTemplates"] = json!([{"templateid": owner}]);
    if agent {
        let Some(interfaces) = host["interfaces"].as_array() else {
            return Ok(None);
        };
        let mut selected = interfaces
            .iter()
            .filter(|row| row["interfaceid"] == item["interfaceid"]);
        let Some(interface) = selected.next() else {
            return Ok(None);
        };
        if selected.next().is_some() || !valid_agent_interface(interface) {
            return Ok(None);
        }
        host["interfaces"] = json!([interface]);
    }
    Ok(result.pop())
}

fn valid_agent_interface(row: &Value) -> bool {
    let address = match number(&row["useip"]) {
        Some(1) => row["ip"].as_str(),
        Some(0) => row["dns"].as_str(),
        _ => return false,
    };
    number(&row["type"]) == Some(1)
        && row["port"]
            .as_str()
            .and_then(|port| port.parse::<u16>().ok())
            .is_some_and(|port| port > 0)
        && address.is_some_and(|address| !address.is_empty() && static_text(address))
}

fn uuid_matches(value: &Value, expected: &str) -> bool {
    value.as_str().is_some_and(|uuid| {
        uuid.len() == 32
            && uuid.bytes().all(|byte| byte.is_ascii_hexdigit())
            && uuid.eq_ignore_ascii_case(expected)
    })
}

fn has_uuid(value: &Value) -> bool {
    value.as_str().is_some_and(|id| uuid_matches(value, id))
}

fn same_item_summary(summary: &Value, item: &Value) -> bool {
    ITEM_FIELDS
        .iter()
        .all(|field| summary[*field] == item[*field])
        && summary["preprocessing"]
            .as_array()
            .zip(item["preprocessing"].as_array())
            .is_some_and(|(summary, detail)| {
                summary.len() == detail.len()
                    && summary
                        .iter()
                        .zip(detail)
                        .all(|(summary, detail)| summary["type"] == detail["type"])
            })
}

fn inherited_pair(item: &Value, parent: &Value) -> bool {
    item["itemid"] != parent["itemid"]
        && item["hostid"] != parent["hostid"]
        && item["templateid"] == parent["itemid"]
        && item["uuid"] == ""
        && parent["templateid"] == "0"
        && has_uuid(&parent["uuid"])
        && [item, parent].into_iter().all(|row| {
            positive_id(&row["hostid"]).is_some()
                && row["key_"]
                    .as_str()
                    .is_some_and(|key| !key.is_empty() && static_text(key))
                && row["units"].as_str().is_some_and(static_text)
                && row["history"].as_str().is_some_and(static_text)
                && row["trends"].as_str().is_some_and(static_text)
                && number(&row["flags"]) == Some(0)
                && number(&row["status"]) == Some(0)
                && number(&row["state"]) == Some(0)
                && row["valuemapid"] == "0"
        })
        && INHERITED_FIELDS
            .iter()
            .all(|field| item[*field] == parent[*field])
}

fn valid_agent(item: &Value, parent: &Value) -> bool {
    number(&item["type"]) == Some(0)
        && item["master_itemid"] == "0"
        && parent["master_itemid"] == "0"
        && positive_id(&item["interfaceid"]).is_some()
        && parent["interfaceid"] == "0"
        && static_delay(&item["delay"])
        && valid_timeout(&item["timeout"])
        && item["preprocessing"].as_array().is_some_and(Vec::is_empty)
}

fn valid_dependent(item: &Value, parent: &Value) -> bool {
    number(&item["type"]) == Some(18)
        && item["delay"] == "0"
        && item["interfaceid"] == "0"
        && parent["interfaceid"] == "0"
        && single_json_path(item)
}

fn valid_http_master(root: &Value, parent: &Value, leaf: &Value, owner: &str) -> bool {
    inherited_pair(root, parent)
        && root["hostid"] == leaf["hostid"]
        && parent["hostid"] == owner
        && root["itemid"] != leaf["itemid"]
        && number(&root["type"]) == Some(19)
        && number(&root["value_type"]) == Some(4)
        && root["units"] == ""
        && root["master_itemid"] == "0"
        && parent["master_itemid"] == "0"
        && root["interfaceid"] == "0"
        && parent["interfaceid"] == "0"
        && static_delay(&root["delay"])
        && single_json_path(root)
        && HTTP_SETTINGS
            .iter()
            .all(|field| root[*field] == parent[*field])
        && [
            "request_method",
            "retrieve_mode",
            "output_format",
            "allow_traps",
            "authtype",
            "post_type",
        ]
        .iter()
        .all(|field| number(&root[*field]) == Some(0))
        && number(&root["follow_redirects"]) == Some(0)
        && ["verify_peer", "verify_host"]
            .iter()
            .all(|field| matches!(number(&root[*field]), Some(0 | 1)))
        && root["url"].as_str().is_some_and(static_http_url)
        && ["http_proxy", "posts", "ssl_cert_file", "ssl_key_file"]
            .iter()
            .all(|field| root[*field] == "")
        && root["status_codes"] == "200"
        // An empty wire timeout selects the server or proxy default. The
        // proof binds this choice; it does not read global collection settings.
        && valid_timeout(&root["timeout"])
        && ["headers", "query_fields"]
            .iter()
            .all(|field| root[*field].as_array().is_some_and(Vec::is_empty))
}

fn single_json_path(item: &Value) -> bool {
    matches!(item["preprocessing"].as_array().map(Vec::as_slice), Some([step])
        if number(&step["type"]) == Some(12)
            && number(&step["error_handler"]) == Some(0)
            && step["error_handler_params"] == ""
            && step["params"].as_str().is_some_and(|path| path.starts_with("$.") && static_text(path)))
}

fn static_delay(value: &Value) -> bool {
    value.as_str().is_some_and(|delay| {
        delay
            .strip_suffix(['s', 'm', 'h'])
            .unwrap_or(delay)
            .parse::<u32>()
            .is_ok_and(|seconds| seconds > 0)
    })
}

fn static_text(value: &str) -> bool {
    value.len() <= 2048
        && !value
            .chars()
            .any(|c| c.is_control() || matches!(c, '{' | '}'))
}

fn valid_timeout(value: &Value) -> bool {
    let Some(value) = value.as_str() else {
        return false;
    };
    if value.is_empty() {
        return true;
    }
    let (digits, scale) = if let Some(minutes) = value.strip_suffix('m') {
        (minutes, 60_u32)
    } else {
        (value.strip_suffix('s').unwrap_or(value), 1)
    };
    digits.bytes().all(|byte| byte.is_ascii_digit())
        && digits
            .parse::<u32>()
            .ok()
            .and_then(|duration| duration.checked_mul(scale))
            .is_some_and(|seconds| (1..=600).contains(&seconds))
}

fn static_http_url(value: &str) -> bool {
    static_text(value)
        && reqwest::Url::parse(value).is_ok_and(|url| {
            url.scheme() == "http"
                && url.host().is_some()
                && url.username().is_empty()
                && url.password().is_none()
                && url.query().is_none()
                && url.fragment().is_none()
        })
}

fn commitment(rows: &[Value]) -> Option<Evidence> {
    static KEY: OnceLock<Option<hmac::Key>> = OnceLock::new();
    let key = KEY
        .get_or_init(|| hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new()).ok())
        .as_ref()?;
    let encoded = serde_json::to_vec(rows).ok()?;
    let fingerprint = hmac::sign(key, &encoded);
    Some(Evidence(fingerprint.as_ref().try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collector_timeout_is_default_or_a_static_duration_from_one_to_600_seconds() {
        for value in ["", "1", "3s", "600s", "10m"] {
            assert!(valid_timeout(&json!(value)), "{value}");
        }
        for value in [
            "0",
            "0s",
            "601s",
            "11m",
            "1h",
            "+1",
            "{$TIMEOUT}",
            "4294967295m",
        ] {
            assert!(!valid_timeout(&json!(value)), "{value}");
        }
        assert!(!valid_timeout(&Value::Null));
    }
}
