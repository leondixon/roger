use super::*;
use crate::sync::catalog::CATALOG;
use crate::sync::link::LONG_POLL;

struct Joined {
    token: String,
    machine: String,
}

fn schema(hub: &Mac) -> String {
    hub.state
        .db
        .with_conn(|conn| CATALOG.fingerprint(conn).map_err(|e| e.to_string()))
        .unwrap()
}

async fn code(hub: &Mac) -> String {
    let (status, body) = hub
        .call(Method::POST, "/api/hub/devices/pairings", Value::Null)
        .await;
    assert_eq!(status, 200, "{body}");
    body["code"].as_str().unwrap().to_string()
}

async fn join_with(hub: &Mac, code: &str, machine: &str) -> (u16, Value) {
    let response = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/m/join", hub.port))
        .json(&json!({ "code": code, "device_name": "Leon's MacBook", "machine_id": machine }))
        .send()
        .await
        .unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or_default())
}

async fn join(hub: &Mac, machine: &str) -> Joined {
    let (status, body) = join_with(hub, &code(hub).await, machine).await;
    assert_eq!(status, 200, "{body}");
    Joined {
        token: body["token"].as_str().unwrap().to_string(),
        machine: machine.to_string(),
    }
}

async fn as_member(
    hub: &Mac,
    token: &str,
    method: Method,
    path: &str,
    body: Value,
) -> (u16, Value) {
    let mut request = reqwest::Client::new()
        .request(method, format!("http://127.0.0.1:{}{path}", hub.port))
        .bearer_auth(token);
    if !body.is_null() {
        request = request.json(&body);
    }
    let response = request.send().await.unwrap();
    let status = response.status().as_u16();
    (status, response.json().await.unwrap_or_default())
}

async fn pull_as(hub: &Mac, token: &str, machine: &str) -> u16 {
    let ask = json!({ "machine": machine, "name": "book", "schema": schema(hub), "since": 0 });
    as_member(hub, token, Method::POST, "/api/sync/pull", ask).await.0
}

#[tokio::test]
async fn a_mac_joins_with_a_code_and_the_code_works_once() {
    let hub = Mac::start("mini", true).await;
    let code = code(&hub).await;

    let (status, body) = join_with(&hub, &code, "book-machine").await;

    assert_eq!(status, 200, "{body}");
    assert!(body["token"].as_str().unwrap().starts_with("rgd_"));
    let (_, devices) = hub.call(Method::GET, "/api/hub/devices", Value::Null).await;
    let device = &devices["devices"][0];
    assert_eq!(device["scope"], "member");
    assert_eq!(device["machine_id"], "book-machine");
    assert_eq!(device["name"], "Leon's MacBook");
    let (again, _) = join_with(&hub, &code, "book-machine").await;
    assert_eq!(again, 400);
}

#[tokio::test]
async fn a_hub_needs_a_real_machine_and_only_a_hub_takes_joins() {
    let hub = Mac::start("mini", true).await;
    let own = hub.state.sync.machine().to_string();
    for machine in ["", "  ", own.as_str()] {
        let (status, _) = join_with(&hub, &code(&hub).await, machine).await;
        assert_eq!(status, 400, "machine {machine:?}");
    }
    let laptop = Mac::start("book", false).await;
    let (status, _) = join_with(&laptop, "ABCD-2345", "x").await;
    assert_eq!(status, 409);
}

#[tokio::test]
async fn a_member_works_like_the_hub_token_for_its_own_machine_only() {
    let hub = Mac::start("mini", true).await;
    let member = join(&hub, "book-machine").await;

    let (status, info) = as_member(&hub, &member.token, Method::GET, "/api/hub", Value::Null).await;
    assert_eq!(status, 200, "{info}");
    assert_eq!(pull_as(&hub, &member.token, &member.machine).await, 200);
    assert_eq!(pull_as(&hub, &member.token, "another-machine").await, 403);
    assert_eq!(pull_as(&hub, HUB_TOKEN, "another-machine").await, 200);
}

#[tokio::test]
async fn a_member_cannot_move_the_hub_or_change_its_own_connection() {
    let hub = Mac::start("mini", true).await;
    let member = join(&hub, "book-machine").await;
    let body = json!({ "address": "http://127.0.0.1:1", "token": "x" });

    let put = as_member(&hub, &member.token, Method::PUT, "/api/sync/hub", body).await;
    let delete = as_member(&hub, &member.token, Method::DELETE, "/api/sync/hub", Value::Null).await;
    let join = as_member(&hub, &member.token, Method::POST, "/api/sync/hub/join", json!({})).await;
    let transfer = as_member(&hub, &member.token, Method::GET, "/api/hub/transfer", Value::Null).await;

    assert_eq!([put.0, delete.0, join.0, transfer.0], [403; 4]);
}

#[tokio::test]
async fn a_phone_cannot_see_or_change_the_hub_devices() {
    let hub = Mac::start("mini", true).await;
    let (_, body) = hub.call(Method::POST, "/api/hub/devices/pairings", Value::Null).await;
    let client = reqwest::Client::new();
    let paired = client
        .post(format!("http://127.0.0.1:{}/m/pair", hub.port))
        .json(&json!({ "code": body["code"], "device_name": "Phone" }))
        .send()
        .await
        .unwrap();
    let cookie = paired.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    let origin = format!("http://127.0.0.1:{}", hub.port);

    let url = |path: &str| format!("http://127.0.0.1:{}{path}", hub.port);
    let list = client.get(url("/api/hub/devices")).header("cookie", &cookie).send().await.unwrap();
    let make = client
        .post(url("/api/hub/devices/pairings"))
        .header("cookie", &cookie)
        .header("origin", &origin)
        .send()
        .await
        .unwrap();
    let revoke = client
        .delete(url("/api/hub/devices/dev_x"))
        .header("cookie", &cookie)
        .header("origin", &origin)
        .send()
        .await
        .unwrap();

    assert_eq!(
        [list.status().as_u16(), make.status().as_u16(), revoke.status().as_u16()],
        [403; 3]
    );
}

#[tokio::test]
async fn revoking_a_member_ends_its_access() {
    let hub = Mac::start("mini", true).await;
    let member = join(&hub, "book-machine").await;
    let (_, devices) = hub.call(Method::GET, "/api/hub/devices", Value::Null).await;
    let id = devices["devices"][0]["id"].as_str().unwrap().to_string();

    let (gone, _) = hub.call(Method::DELETE, &format!("/api/hub/devices/{id}"), Value::Null).await;
    let (missing, _) = hub.call(Method::DELETE, &format!("/api/hub/devices/{id}"), Value::Null).await;
    let (after, _) = as_member(&hub, &member.token, Method::GET, "/api/hub", Value::Null).await;

    assert_eq!([gone, missing, after], [204, 404, 401]);
}

#[tokio::test]
async fn joining_again_replaces_the_machine_credential() {
    let hub = Mac::start("mini", true).await;
    let first = join(&hub, "book-machine").await;
    let other = join(&hub, "air-machine").await;
    let second = join(&hub, "book-machine").await;

    let old = as_member(&hub, &first.token, Method::GET, "/api/hub", Value::Null).await.0;
    let new = as_member(&hub, &second.token, Method::GET, "/api/hub", Value::Null).await.0;
    let kept = as_member(&hub, &other.token, Method::GET, "/api/hub", Value::Null).await.0;

    assert_eq!([old, new, kept], [401, 200, 200]);
}

#[tokio::test]
async fn a_phone_token_is_not_a_bearer() {
    let hub = Mac::start("mini", true).await;
    let (_, body) = hub.call(Method::POST, "/api/hub/devices/pairings", Value::Null).await;
    let paired = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/m/pair", hub.port))
        .json(&json!({ "code": body["code"], "device_name": "Phone" }))
        .send()
        .await
        .unwrap();
    let cookie = paired.headers()["set-cookie"].to_str().unwrap().to_string();
    let token = cookie.split(';').next().unwrap().split_once('=').unwrap().1.to_string();

    let (status, _) = as_member(&hub, &token, Method::GET, "/api/hub", Value::Null).await;

    assert_eq!(status, 401);
}

#[tokio::test]
async fn a_mac_joins_a_hub_with_a_code_and_syncs_with_its_own_credential() {
    let (hub, book) = pair().await;
    let address = format!("http://127.0.0.1:{}", hub.port);

    let (status, body) = book
        .call(
            Method::POST,
            "/api/sync/hub/join",
            json!({ "address": address, "code": code(&hub).await }),
        )
        .await;

    assert_eq!(status, 200, "{body}");
    assert!(body["token"].as_str().unwrap().starts_with("rgd_"));
    book.in_step().await;
    let (_, devices) = book.call(Method::GET, "/api/hub/devices", Value::Null).await;
    assert_eq!(devices["devices"][0]["scope"], "member");
    assert_eq!(devices["devices"][0]["machine_id"], book.state.sync.machine());
    let id = devices["devices"][0]["id"].as_str().unwrap().to_string();
    let (_, made) = book.call(Method::POST, "/api/hub/devices/pairings", Value::Null).await;
    assert!(made["code"].is_string(), "{made}");

    let (revoked, _) = book.call(Method::DELETE, &format!("/api/hub/devices/{id}"), Value::Null).await;
    assert_eq!(revoked, 204);
    let deadline = tokio::time::Instant::now() + LONG_POLL + Duration::from_secs(20);
    while status_of(&book).await != SyncState::Refused {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the hub never refused the revoked credential"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn status_of(mac: &Mac) -> SyncState {
    status(&mac.state).unwrap().state
}

#[tokio::test]
async fn a_mac_that_is_not_connected_cannot_manage_hub_devices() {
    let alone = Mac::start("book", false).await;

    let (status, body) = alone.call(Method::GET, "/api/hub/devices", Value::Null).await;

    assert_eq!(status, 409, "{body}");
}

#[tokio::test]
async fn a_connected_mac_sees_and_steers_the_hub_update_but_an_agent_cannot() {
    let hub = Mac::start("mini", true).await;
    let book = Mac::start("book", false).await;
    book.connect(&hub).await;
    book.in_step().await;

    let (status, body) = book.call(Method::GET, "/api/hub/update", Value::Null).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["hub_name"], "mini");
    assert_eq!(body["follow_main"], true);

    let off = json!({ "follow_main": false });
    let (status, body) = book.call(Method::PUT, "/api/hub/update", off.clone()).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["follow_main"], false);
    let (_, on_hub) = hub.call(Method::GET, "/api/hub/update", Value::Null).await;
    assert_eq!(on_hub["follow_main"], false);
    let check = json!({ "action": "check" });
    let (status, _) = book.call(Method::POST, "/api/hub/update", check.clone()).await;
    assert_eq!(status, 200);

    let agent = hub
        .state
        .session_tokens
        .mint("chat-1", "claude", &hub.dir.to_string_lossy())
        .token;
    assert_eq!(as_member(&hub, &agent, Method::PUT, "/api/hub/update", off).await.0, 403);
    assert_eq!(as_member(&hub, &agent, Method::POST, "/api/hub/update", check).await.0, 403);
}
