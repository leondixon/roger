//! Drives the stand-ins through the same client code the app uses.

use super::{router, LINEAR_API_KEY, SLACK_USER_TOKEN};
use crate::integrations::external::{ExternalIntegrations, LinearIssueScope, LinearUpdateReq};
use crate::models::AppSettings;

async fn connected() -> (ExternalIntegrations, AppSettings, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}/sandbox", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router::<()>()).await });
    let client =
        ExternalIntegrations::with_base_urls(format!("{base}/linear"), format!("{base}/slack"));
    let settings = AppSettings {
        linear_api_key: LINEAR_API_KEY.into(),
        slack_user_token: SLACK_USER_TOKEN.into(),
        ..Default::default()
    };
    (client, settings, base)
}

#[tokio::test]
async fn linear_lists_searches_opens_comments_and_updates() {
    let (linear, settings, base) = connected().await;
    let identifiers = |issues: Vec<crate::integrations::external::LinearIssue>| {
        issues.into_iter().map(|i| i.identifier).collect::<Vec<_>>()
    };
    let list = |query: Option<&'static str>, status: Option<&'static str>| {
        linear.list_linear_issues_with_viewer(query, status, &settings)
    };

    let (viewer, all) = list(None, None).await.unwrap();
    assert_eq!(viewer.unwrap().name, "Robin Reed");
    assert_eq!(all.len(), 5);
    assert_eq!(
        identifiers(list(Some("FRUIT-4"), None).await.unwrap().1),
        ["FRUIT-4"]
    );
    assert_eq!(
        identifiers(list(Some("4"), None).await.unwrap().1),
        ["FRUIT-4"]
    );
    assert_eq!(
        identifiers(list(Some("watermelon"), None).await.unwrap().1),
        ["FRUIT-3"]
    );
    assert_eq!(list(Some("FRUIT-"), None).await.unwrap().1.len(), 5);
    assert_eq!(
        identifiers(list(None, Some("todo")).await.unwrap().1),
        ["FRUIT-4"]
    );

    let open = |scope| linear.list_open_linear_issues(scope, &settings);
    assert_eq!(open(LinearIssueScope::All).await.unwrap().issues.len(), 5);
    let assigned = open(LinearIssueScope::Me).await.unwrap();
    assert_eq!(assigned.issues.len(), 3);
    assert_eq!(assigned.issues[0].team_key, "FRUIT");
    let named = linear
        .get_linear_issues_by_identifier(&["FRUIT-2".into(), "OTHER-3".into()], &settings)
        .await
        .unwrap();
    assert_eq!(identifiers(named), ["FRUIT-2"]);
    let workspace = linear.get_linear_workspace(&settings).await.unwrap();
    assert_eq!(
        (workspace.url_key.as_str(), workspace.team_keys),
        ("pixelfruit", vec!["FRUIT".to_string()])
    );

    linear
        .add_linear_comment("FRUIT-4", "On it", &settings)
        .await
        .unwrap();
    let update = LinearUpdateReq {
        priority: Some("low".into()),
        ..Default::default()
    };
    linear
        .update_linear_issue("FRUIT-4", update, &settings)
        .await
        .unwrap();
    let issue = linear.get_linear_issue("FRUIT-4", &settings).await.unwrap();
    assert_eq!(issue.priority, "Low");
    assert_eq!(issue.comments.last().unwrap().body, "On it");

    let other: serde_json::Value = reqwest::Client::new()
        .post(format!("{base}/linear"))
        .json(&serde_json::json!({ "query": "mutation DeleteIssue { issueDelete }" }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(other["errors"][0]["message"]
        .as_str()
        .unwrap()
        .contains("not available in the sandbox"));
}

#[tokio::test]
async fn slack_lists_reads_and_remembers_what_was_posted() {
    let (slack, settings, base) = connected().await;
    let status = slack.slack_status(&settings).await;
    assert_eq!(status.account.unwrap().team, "Pixel Fruit");

    let channels = slack.list_slack_channels(&settings).await.unwrap();
    let names: Vec<&str> = channels.iter().map(|c| c.name.as_str()).collect();
    assert!(
        names.contains(&"pixel-shop") && names.contains(&"Maya Frost"),
        "{names:?}"
    );

    let (channel, history) = slack
        .get_slack_history("pixel-shop", None, 20, &settings)
        .await
        .unwrap();
    assert_eq!(history.len(), 3);
    let parent = history
        .iter()
        .find(|m| m.reply_count == 2)
        .unwrap()
        .ts
        .clone();

    slack
        .send_slack_reply(&channel, "Shipping today", Some(&parent), &settings)
        .await
        .unwrap();
    let (_, thread) = slack
        .get_slack_history(&channel, Some(&parent), 20, &settings)
        .await
        .unwrap();
    assert_eq!(thread.len(), 4);
    assert_eq!(thread.last().unwrap().text, "Shipping today");
    assert_eq!(thread.last().unwrap().author, "Robin Reed");

    let refused: serde_json::Value = reqwest::Client::new()
        .post(format!("{base}/slack/files.upload"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        refused["error"],
        "files.upload is not available in the sandbox"
    );
}
