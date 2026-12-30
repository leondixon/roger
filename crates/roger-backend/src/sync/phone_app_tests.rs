use super::*;
use crate::hub::cli::{load_config, HubConfigFile};
use crate::hub::phone_app::{HubSite, PhoneAppService};
use std::sync::Mutex;

type Published = Arc<Mutex<Vec<u16>>>;

const URL: &str = "https://mini.tail1.ts.net:8443";

async fn hub_that_publishes(answer: Result<String, String>) -> (Mac, Published, PathBuf) {
    let mut hub = Mac::start("mini", true).await;
    let config_path = hub.dir.join("config.json");
    let config = HubConfigFile {
        name: "mini".to_string(),
        bind_ip: "127.0.0.1".to_string(),
        port: hub.port,
        data_dir: hub.dir.clone(),
        token_path: hub.dir.join("token"),
        public_url: None,
    };
    std::fs::write(&config_path, serde_json::to_vec(&config).unwrap()).unwrap();
    let published = Published::default();
    let seen = published.clone();
    let site = HubSite {
        config_path: config_path.clone(),
        bind_ip: "127.0.0.1".parse().unwrap(),
        port: hub.port,
    };
    hub.state.phone_app = Arc::new(PhoneAppService::with_publish(
        Some(site),
        Arc::new(move |_, _, https_port| {
            seen.lock().unwrap().push(https_port);
            answer.clone()
        }),
    ));
    hub.go_offline().await;
    hub.go_online().await;
    (hub, published, config_path)
}

async fn laptop_with_client(hub: &Mac) -> Mac {
    let mut laptop = Mac::start("laptop", false).await;
    let web = laptop.dir.join("built-web");
    std::fs::create_dir_all(web.join("icons")).unwrap();
    std::fs::write(web.join("index.html"), "<html>roger phone</html>").unwrap();
    std::fs::write(web.join("icons/icon.svg"), "<svg/>").unwrap();
    std::fs::write(web.join("roger_web_bg.wasm"), vec![0_u8; 8 * 1024 * 1024]).unwrap();
    laptop.state.web_dir = Some(web);
    laptop.go_offline().await;
    laptop.go_online().await;
    laptop.connect(hub).await;
    laptop.in_step().await;
    laptop
}

async fn page(hub: &Mac, path: &str) -> (u16, String) {
    let got = reqwest::get(format!("http://127.0.0.1:{}{path}", hub.port)).await.unwrap();
    (got.status().as_u16(), got.text().await.unwrap())
}

#[tokio::test]
async fn a_laptop_brings_the_phone_app_to_the_hub_and_a_phone_pairs_with_the_code() {
    let (hub, published, config_path) = hub_that_publishes(Ok(URL.to_string())).await;
    let laptop = laptop_with_client(&hub).await;
    assert_eq!(page(&hub, "/m/").await.0, 404);

    let (status, app) = laptop.call(Method::POST, "/api/hub/phone-app", Value::Null).await;

    assert_eq!(status, 200, "{app}");
    assert_eq!(app["hub_name"], "mini");
    assert_eq!(app["url"], format!("{URL}/m/"));
    assert_eq!(page(&hub, "/m/").await, (200, "<html>roger phone</html>".to_string()));
    assert_eq!(page(&hub, "/m/icons/icon.svg").await.1, "<svg/>");
    assert_eq!(load_config(&config_path).unwrap().public_url.as_deref(), Some(URL));
    let paired = reqwest::Client::new()
        .post(format!("http://127.0.0.1:{}/m/pair", hub.port))
        .json(&json!({ "code": app["code"], "device_name": "Phone" }))
        .send()
        .await
        .unwrap();
    assert_eq!(paired.status().as_u16(), 200);

    let (again, second) = laptop.call(Method::POST, "/api/hub/phone-app", Value::Null).await;
    assert_eq!(again, 200, "{second}");
    assert_ne!(second["code"], app["code"]);
    assert_eq!(*published.lock().unwrap(), [8443, 8443]);
}

#[tokio::test]
async fn what_stops_the_hub_from_publishing_reaches_the_laptop() {
    let (hub, _, config_path) =
        hub_that_publishes(Err("Serve is not enabled on your tailnet.".to_string())).await;
    let laptop = laptop_with_client(&hub).await;

    let (status, body) = laptop.call(Method::POST, "/api/hub/phone-app", Value::Null).await;

    assert_eq!(status, 409);
    let error = body["error"].as_str().unwrap();
    assert!(error.contains("Serve is not enabled on your tailnet."), "{error}");
    assert_eq!(load_config(&config_path).unwrap().public_url, None);
}

#[tokio::test]
async fn the_phone_app_needs_a_hub() {
    let alone = Mac::start("laptop", false).await;

    let (status, body) = alone.call(Method::POST, "/api/hub/phone-app", Value::Null).await;

    assert_eq!(status, 409);
    assert!(body["error"].as_str().unwrap().contains("needs a hub"), "{body}");
}

#[tokio::test]
async fn files_may_not_be_written_outside_the_phone_app_folder() {
    let (hub, published, _) = hub_that_publishes(Ok(URL.to_string())).await;
    let schema = hub
        .state
        .db
        .with_conn(|conn| {
            super::super::catalog::CATALOG
                .fingerprint(conn)
                .map_err(|e| e.to_string())
        })
        .unwrap();
    let ask = json!({
        "machine": "someone",
        "name": "laptop",
        "schema": schema,
        "files": { "index.html": "", "../escaped.txt": "" },
    });

    let (status, body) = hub.call(Method::POST, "/api/sync/phone-app", ask).await;

    assert_eq!(status, 409, "{body}");
    assert!(body["error"].as_str().unwrap().contains("unsafe name"), "{body}");
    assert!(!hub.dir.join("escaped.txt").exists());
    assert!(published.lock().unwrap().is_empty());
}
