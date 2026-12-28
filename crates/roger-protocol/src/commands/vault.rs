use super::{json_body, Ack};
use crate::*;

api_commands! { VaultCommand, VaultReply;
    read Status {} Get "/api/vault/status" => VaultStatus, "load vault status";
    write SaveConfig { body: VaultConfigUpdateReq } Put "/api/vault/config", json_body(body) => VaultStatus, "save vault settings";
    write ClearConfig {} Delete "/api/vault/config" => VaultStatus, "clear vault settings";
    write Test {} Post "/api/vault/test" => VaultTestResponse, "test Bitwarden connection";
    read ListProjects {} Get "/api/vault/projects" => Vec<VaultProjectSummary>, "load Bitwarden projects";
    read ListSecrets {} Get "/api/vault/secrets" => Vec<VaultSecretMeta>, "load vault secrets";
    read ListCards {} Get "/api/vault/cards" => Vec<VaultCard>, "load vault cards";
    write SubmitCard { id: String, body: VaultSubmitCardReq } Post route!("/api/vault/cards/{}/submit", id), json_body(body) => VaultCard, "save secret to vault";
    write ApproveCard { id: String, body: VaultApproveCardReq } Post route!("/api/vault/cards/{}/approve", id), json_body(body) => VaultCard, "add secret to vault";
    write DismissCard { id: String } Post route!("/api/vault/cards/{}/dismiss", id) => Ack, "dismiss vault card";
}
