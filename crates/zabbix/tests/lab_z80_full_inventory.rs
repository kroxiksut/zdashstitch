// SPDX-License-Identifier: MIT OR Apache-2.0
#![allow(clippy::expect_used)]

use secrecy::SecretString;
use std::env;
use zdashstitch_zabbix::{Authentication, SvgGraphItemTagFilter, ZabbixClient, ZabbixEndpoint};

#[tokio::test]
#[ignore = "requires the authorized Zabbix 8.0.0 laboratory"]
async fn full_inventory_is_read_and_counted_on_zabbix_8() {
    let required = |key| env::var(key).expect("laboratory setting");
    assert_eq!(
        required("ZDASHSTITCH_LAB_ACK"),
        "read-only-authorized-8.0.0"
    );
    let endpoint = ZabbixEndpoint::parse(&required("ZDASHSTITCH_LAB_API_URL")).expect("endpoint");
    let client = ZabbixClient::new(endpoint)
        .expect("client")
        .authenticate(Authentication::UsernamePassword {
            username: required("ZDASHSTITCH_LAB_USERNAME"),
            password: SecretString::from(required("ZDASHSTITCH_LAB_PASSWORD")),
        })
        .await
        .expect("authenticate");
    assert_eq!(client.capabilities().version.to_string(), "8.0.0");
    let hosts = client
        .clone_svggraph_host_matches("*")
        .await
        .expect("hosts and count");
    assert!(!hosts.truncated);
    let ids = hosts
        .objects
        .iter()
        .map(|host| host.hostid.clone())
        .collect::<Vec<_>>();
    assert!(!ids.is_empty());
    let items = client
        .clone_svggraph_item_matches(&ids, "*", &SvgGraphItemTagFilter::default())
        .await
        .expect("items and count");
    assert!(!items.truncated);
    println!(
        "complete inventory: {} hosts, {} numeric items",
        ids.len(),
        items.objects.len()
    );
    client.logout().await.expect("logout");
}
