use super::{validate_vault_key, VaultBroker, VaultError};
use roger_db::Database;
use roger_backend_models::models::Project;
use roger_protocol::{
    ProjectSecret, ProjectSecretSource, ProjectSecrets, PutProjectSecretReq, VaultState,
};
use std::collections::BTreeSet;

struct Listing {
    vault: VaultState,
    names: Option<BTreeSet<String>>,
    error: Option<String>,
}

impl VaultBroker {
    pub async fn project_secrets(&self, project: &Project) -> ProjectSecrets {
        let Listing {
            vault,
            names,
            error,
        } = self
            .list_names(non_blank(project.vault_project_id.as_deref()))
            .await;
        let secrets = project
            .vault_secret_keys
            .iter()
            .map(|key| ProjectSecret {
                key: key.clone(),
                source: match &names {
                    Some(names) if names.contains(key) => ProjectSecretSource::Bitwarden,
                    _ if self.has_local_copy(key) => ProjectSecretSource::ThisMachine,
                    Some(_) => ProjectSecretSource::Missing,
                    None => ProjectSecretSource::Unknown,
                },
            })
            .collect();
        let available = match names {
            Some(names) if vault == VaultState::Ready => names
                .into_iter()
                .filter(|name| validate_vault_key(name).as_ref() == Ok(name))
                .filter(|name| !project.vault_secret_keys.contains(name))
                .collect(),
            _ => Vec::new(),
        };
        ProjectSecrets {
            project_id: project.id.clone(),
            vault,
            secrets,
            available,
            error,
        }
    }

    async fn list_names(&self, linked: Option<&str>) -> Listing {
        let unlisted = |vault, error| Listing {
            vault,
            names: None,
            error,
        };
        let token = match self.access_token() {
            Ok(Some(token)) => token,
            Ok(None) => return unlisted(VaultState::NotConnected, None),
            Err(err) => return unlisted(VaultState::Unreachable, Some(err)),
        };
        let Some(target) = self.resolve_project_id(linked) else {
            return unlisted(VaultState::NotLinked, None);
        };
        match self.bws.list_secrets(&token, Some(&target)).await {
            Ok(records) => Listing {
                vault: if linked.is_some() {
                    VaultState::Ready
                } else {
                    VaultState::NotLinked
                },
                names: Some(records.into_iter().map(|record| record.key).collect()),
                error: None,
            },
            Err(err) => unlisted(VaultState::Unreachable, Some(err)),
        }
    }

    pub async fn put_project_secret(
        &self,
        db: &Database,
        project: &Project,
        raw_key: &str,
        req: PutProjectSecretReq,
    ) -> Result<ProjectSecret, VaultError> {
        let key = validate_vault_key(raw_key).map_err(VaultError::Invalid)?;
        self.connected_token()?;
        let linked = non_blank(project.vault_project_id.as_deref());
        let target = non_blank(req.bitwarden_project_id.as_deref())
            .or(linked)
            .ok_or(VaultError::NoProject)?;
        let value = req.value.as_deref().map(str::trim);
        let source = match value {
            None => self.confirm_stored(&key, Some(target)).await?,
            Some(value) => {
                self.save_to_bitwarden(&key, value, Some(target), None, req.replace)
                    .await?;
                ProjectSecretSource::Bitwarden
            }
        };
        let new_link = (linked != Some(target)).then_some(target);
        let added = db
            .add_project_vault_key(&project.id, &key, new_link)
            .map_err(VaultError::Storage)?;
        if !added {
            return Err(VaultError::Storage(
                "The project was removed before the key could be added to it.".to_string(),
            ));
        }
        if value.is_some() {
            self.forget_local_copy(db, &key, Some(&project.id));
        }
        Ok(ProjectSecret { key, source })
    }
}

fn non_blank(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}
