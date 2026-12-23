//! The demo repository: a few commits on `main`, pushed to a local bare `origin`.

use chrono::{Duration, Utc};
use std::path::{Path, PathBuf};
use tokio::process::Command;

macro_rules! shop {
    ($path:literal) => {
        ($path, include_str!(concat!("../shop/", $path)))
    };
}

macro_rules! change {
    ($branch:literal, $path:literal) => {
        (
            $path,
            include_str!(concat!("../shop/changes/", $branch, "/", $path)),
        )
    };
}

pub type Files = &'static [(&'static str, &'static str)];

pub const DISCOUNT_CODES: Files = &[
    change!("discount-codes", "src/cart.js"),
    change!("discount-codes", "tests/cart.test.js"),
];
pub const SEASONAL_BANNER: Files = &[
    change!("seasonal-banner", "index.html"),
    change!("seasonal-banner", "styles.css"),
];
pub const NEW_WATERMELON: Files = &[
    change!("new-watermelon", "data/fruits.json"),
    change!("new-watermelon", "src/sprites.js"),
];

/// Message, hours ago, files.
const HISTORY: [(&str, i64, Files); 4] = [
    (
        "chore: start the pixel fruit shop",
        120,
        &[shop!("README.md"), shop!("package.json")],
    ),
    (
        "feat: add the fruit catalogue and its sprites",
        96,
        &[shop!("data/fruits.json"), shop!("src/sprites.js")],
    ),
    (
        "feat: add the basket rules",
        72,
        &[shop!("src/cart.js"), shop!("tests/cart.test.js")],
    ),
    (
        "feat: add the shop page",
        60,
        &[
            shop!("index.html"),
            shop!("styles.css"),
            shop!("src/app.js"),
        ],
    ),
];

pub async fn git(dir: &Path, args: &[&str]) -> Result<(), String> {
    run(Command::new("git").current_dir(dir).args(args)).await
}

async fn run(command: &mut Command) -> Result<(), String> {
    let output = command
        .output()
        .await
        .map_err(|e| format!("could not run git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "{:?} failed: {}",
            command.as_std(),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(())
}

pub fn write_files(dir: &Path, files: Files) -> Result<(), String> {
    for (path, content) in files {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create {}: {e}", parent.display()))?;
        }
        std::fs::write(&target, content).map_err(|e| format!("write {}: {e}", target.display()))?;
    }
    Ok(())
}

pub async fn commit(dir: &Path, message: &str, hours_ago: i64) -> Result<(), String> {
    let date = (Utc::now() - Duration::hours(hours_ago)).to_rfc3339();
    git(dir, &["add", "-A"]).await?;
    run(Command::new("git")
        .current_dir(dir)
        .args(["commit", "-q", "-m", message])
        .env("GIT_AUTHOR_DATE", &date)
        .env("GIT_COMMITTER_DATE", &date))
    .await
}

/// Returns the checkout at `<repos>/pixel-fruit-shop`.
pub async fn create(repos: &Path) -> Result<PathBuf, String> {
    let repo = repos.join("pixel-fruit-shop");
    let origin = repos.join("origin/pixel-fruit-shop.git");
    for dir in [&repo, &origin] {
        std::fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    }
    git(&origin, &["init", "-q", "--bare", "-b", "main"]).await?;
    git(&repo, &["init", "-q", "-b", "main"]).await?;
    for (key, value) in [
        ("user.name", "Robin Reed"),
        ("user.email", "robin@pixelfruit.example"),
        ("commit.gpgsign", "false"),
    ] {
        git(&repo, &["config", key, value]).await?;
    }
    for (message, hours_ago, files) in HISTORY {
        write_files(&repo, files)?;
        commit(&repo, message, hours_ago).await?;
    }
    let origin_url = origin.to_string_lossy();
    git(&repo, &["remote", "add", "origin", &origin_url]).await?;
    git(&repo, &["push", "-q", "-u", "origin", "main"]).await?;
    Ok(repo)
}
