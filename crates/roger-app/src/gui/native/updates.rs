use roger_core::{AppUpdateState, AppUpdateStatus, NativeAction};
use roger_shell::dialogs::MessageBox;
use roger_shell::updater::{Updater, CHECK_INTERVAL, FIRST_CHECK_DELAY};
use tokio::runtime::Runtime;

pub fn schedule_checks(runtime: &Runtime, updater: &Updater) {
    if !updater.status().enabled {
        return;
    }
    let updater = updater.clone();
    runtime.spawn(async move {
        tokio::time::sleep(FIRST_CHECK_DELAY).await;
        loop {
            updater.check().await;
            tokio::time::sleep(CHECK_INTERVAL).await;
        }
    });
}

pub fn check(
    runtime: &Runtime,
    updater: &Updater,
    on_done: impl FnOnce(AppUpdateStatus) + Send + 'static,
) {
    let updater = updater.clone();
    runtime.spawn(async move { on_done(updater.check().await) });
}

pub fn download(runtime: &Runtime, updater: &Updater) {
    let updater = updater.clone();
    runtime.spawn(async move { updater.download().await });
}

pub struct UpdateDialog {
    pub message: MessageBox,
    pub on_confirm: Option<NativeAction>,
}

pub fn dialog(status: &AppUpdateStatus) -> Option<UpdateDialog> {
    let latest = status.latest_version.as_deref().unwrap_or_default();
    let current = &status.current_version;
    let dialog = |title: String, detail: String, confirm: Option<(&str, NativeAction)>| {
        let (buttons, on_confirm) = match confirm {
            Some((label, action)) => (vec![label.to_string(), "Later".to_string()], Some(action)),
            None => (vec!["OK".to_string()], None),
        };
        UpdateDialog {
            message: MessageBox {
                is_error: status.state == AppUpdateState::Error,
                title,
                detail,
                buttons,
            },
            on_confirm,
        }
    };
    Some(match status.state {
        AppUpdateState::Error => dialog(
            "Couldn't check for updates".to_string(),
            status.error.clone().unwrap_or_default(),
            None,
        ),
        AppUpdateState::UpToDate => dialog(
            "You're up to date".to_string(),
            format!("Roger {current} is the latest version."),
            None,
        ),
        AppUpdateState::Available => dialog(
            format!("Roger {latest} is available"),
            format!(
                "You have {current}. Download it now? You'll be asked to restart when it's ready."
            ),
            Some(("Download", NativeAction::DownloadUpdate)),
        ),
        AppUpdateState::Ready => dialog(
            format!("Roger {latest} is ready to install"),
            String::new(),
            Some(("Restart to Update", NativeAction::InstallUpdate)),
        ),
        AppUpdateState::Idle | AppUpdateState::Checking | AppUpdateState::Downloading => {
            return None;
        }
    })
}
