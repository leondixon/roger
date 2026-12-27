use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct HubInfo {
    pub hub: bool,
    pub name: String,
    pub machine_id: String,
    pub version: String,
    pub commit: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hub_info_with_and_without_commit() {
        let with_commit: HubInfo = serde_json::from_str(
            r#"{"hub":true,"name":"Mac Mini","machine_id":"m-1","version":"0.1.0","commit":"abc1234"}"#,
        )
        .unwrap();
        assert!(with_commit.hub);
        assert_eq!(with_commit.name, "Mac Mini");
        assert_eq!(with_commit.machine_id, "m-1");
        assert_eq!(with_commit.version, "0.1.0");
        assert_eq!(with_commit.commit.as_deref(), Some("abc1234"));

        let without_commit: HubInfo = serde_json::from_str(
            r#"{"hub":false,"name":"Laptop","machine_id":"m-2","version":"0.1.0","commit":null}"#,
        )
        .unwrap();
        assert!(!without_commit.hub);
        assert_eq!(without_commit.commit, None);
    }
}
