#![expect(clippy::unwrap_used, reason = "a failed setup step should fail the test")]

use roger_workspace::affected_tests::MERGE_GATE_PATH;
use roger_workspace::push_gate::{check, Update};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};
use uuid::Uuid;

const RULES: &str = "selector = \"cargo\"\n\n[[paths]]\nmatch = [\"docs/**\"]\ncrates = []\n";
const BROKEN: &str = "pub fn answer() -> u32 {\n    41\n}\n";
const FIXED: &str = "pub fn answer() -> u32 {\n    40 + 2\n}\n";

fn source_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn path_without_shims() -> std::ffi::OsString {
    let path = std::env::var_os("PATH").unwrap_or_default();
    let dirs = std::env::split_paths(&path).filter(|dir| !dir.ends_with("build-slots/bin"));
    std::env::join_paths(dirs).unwrap()
}

struct Clone {
    tmp: PathBuf,
    repo: PathBuf,
}

impl Drop for Clone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

impl Clone {
    fn new() -> Self {
        let tmp = std::env::temp_dir().join(format!("roger-pre-push-{}", Uuid::new_v4()));
        let clone = Self {
            repo: tmp.join("repo"),
            tmp,
        };
        std::fs::create_dir_all(&clone.repo).unwrap();
        clone.git(&["init", "-q", "-b", "main"]);
        clone.git(&["config", "user.email", "test@roger.local"]);
        clone.git(&["config", "user.name", "Roger Test"]);
        clone.git(&["init", "-q", "--bare", "-b", "main", "../remote.git"]);
        clone.git(&["remote", "add", "origin", "../remote.git"]);
        clone.write(
            "Cargo.toml",
            "[workspace]\nresolver = \"2\"\nmembers = [\"base\", \"user\", \"other\"]\n",
        );
        clone.krate("base", "", FIXED);
        clone.krate(
            "user",
            "base = { path = \"../base\" }",
            "#[test]\nfn agrees() {\n    assert_eq!(base::answer(), 42);\n}\n",
        );
        clone.krate("other", "", "#[test]\nfn already_wrong() {\n    panic!();\n}\n");
        clone.write(".gitignore", "target\n");
        clone.write(MERGE_GATE_PATH, RULES);
        for file in [".githooks/pre-push", "scripts/install-hooks.sh"] {
            let to = clone.repo.join(file);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(source_root().join(file), to).unwrap();
        }
        let lock = clone.run("cargo", &["generate-lockfile", "--offline"]);
        assert!(lock.status.success(), "{}", text(&lock));
        clone.commit("a gated workspace");
        clone.git(&["push", "-q", "-u", "origin", "main"]);
        let installed = clone.run("scripts/install-hooks.sh", &[]);
        assert!(installed.status.success(), "{}", text(&installed));
        clone
    }

    fn krate(&self, name: &str, dependencies: &str, source: &str) {
        self.write(
            &format!("{name}/Cargo.toml"),
            &format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{dependencies}\n"),
        );
        self.write(&format!("{name}/src/lib.rs"), source);
    }

    fn write(&self, name: &str, content: &str) {
        let path = self.repo.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    fn run_in(&self, dir: &Path, program: &str, args: &[&str]) -> Output {
        Command::new(program)
            .args(args)
            .current_dir(dir)
            .env("PATH", path_without_shims())
            .env("ROGER_GATE_BIN", env!("CARGO_BIN_EXE_roger-gate"))
            .output()
            .unwrap()
    }

    fn run(&self, program: &str, args: &[&str]) -> Output {
        self.run_in(&self.repo, program, args)
    }

    fn git(&self, args: &[&str]) -> String {
        let out = self.run("git", args);
        assert!(out.status.success(), "git {args:?}: {}", text(&out));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    fn push(&self) -> (bool, String) {
        let out = self.run("git", &["push", "origin", "main"]);
        (out.status.success(), text(&out))
    }

    fn remote_main(&self) -> String {
        self.git(&["--git-dir=../remote.git", "rev-parse", "main"])
    }

    fn head(&self) -> String {
        self.git(&["rev-parse", "HEAD"])
    }

    fn worktrees(&self) -> usize {
        self.git(&["worktree", "list"]).lines().count()
    }
}

fn text(out: &Output) -> String {
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn a_push_that_breaks_a_dependent_crate_lands_only_once_it_is_fixed() {
    let clone = Clone::new();
    let before = clone.remote_main();
    clone.write("base/src/lib.rs", BROKEN);
    clone.commit("break the answer");

    let (landed, output) = clone.push();
    assert!(!landed, "{output}");
    assert!(output.contains("user agrees"), "{output}");
    assert!(output.contains("Testing 2 crates"), "{output}");
    assert!(!output.contains("already_wrong"), "{output}");
    assert_eq!(clone.remote_main(), before);

    clone.write("base/src/lib.rs", FIXED);
    let (landed, output) = clone.push();
    assert!(!landed, "an uncommitted fix is not what gets pushed: {output}");
    assert_eq!(clone.remote_main(), before);
    assert_eq!(clone.worktrees(), 1);

    clone.write("base/src/lib.rs", "pub fn answer() -> u32 {\n    42\n}\n");
    clone.commit("fix the answer");
    let (landed, output) = clone.push();
    assert!(landed, "{output}");
    assert_eq!(clone.remote_main(), clone.head());
    let receipt = clone
        .repo
        .join(format!(".git/roger/gate/{}.json", clone.head()));
    let receipt: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(receipt).unwrap()).unwrap();
    assert_eq!(receipt["from"], before);
    assert_eq!(receipt["state"], "passed");
    assert_eq!(receipt["source"], "hook");
    assert_eq!(receipt["crates"], serde_json::json!(["base", "user"]));

    clone.git(&["--git-dir=../remote.git", "update-ref", "refs/heads/main", &before]);
    let (landed, output) = clone.push();
    assert!(landed, "{output}");
    assert!(!output.contains("Testing"), "a receipt saves a second run: {output}");
}

#[test]
fn documents_and_other_branches_push_without_tests() {
    let clone = Clone::new();
    clone.write("docs/guide.md", "words\n");
    clone.commit("write a guide");
    let (landed, output) = clone.push();
    assert!(landed, "{output}");
    assert!(!output.contains("Testing"), "{output}");
    assert_eq!(clone.remote_main(), clone.head());

    clone.git(&["checkout", "-q", "-b", "roger/broken"]);
    clone.write("base/src/lib.rs", BROKEN);
    clone.commit("unfinished work");
    let out = clone.run("git", &["push", "origin", "roger/broken"]);
    assert!(out.status.success(), "{}", text(&out));
    assert!(!text(&out).contains("[roger-gate]"), "{}", text(&out));
}

#[test]
fn a_forced_push_is_tested_too() {
    let clone = Clone::new();
    let before = clone.remote_main();
    clone.write("base/src/lib.rs", BROKEN);
    clone.git(&["add", "-A"]);
    clone.git(&["commit", "-q", "--amend", "-m", "rewrite main"]);
    clone.write("docs/note.md", "words\n");
    clone.commit("a second commit");
    let out = clone.run("git", &["push", "--force", "origin", "main"]);
    assert!(!out.status.success(), "{}", text(&out));
    assert_eq!(clone.remote_main(), before);
}

#[tokio::test]
async fn tests_that_run_too_long_are_stopped_and_block_the_push() {
    let clone = Clone::new();
    let remote = clone.remote_main();
    let pid = clone.tmp.join("pid");
    let slow = format!(
        "#[test]\nfn never_ends() {{\n    std::fs::write({pid:?}, std::process::id().to_string()).unwrap();\n    std::thread::sleep(std::time::Duration::from_secs(300));\n}}\n"
    );
    clone.write("other/src/lib.rs", &slow);
    clone.commit("a test that never ends");
    std::env::set_var("PATH", path_without_shims());
    let built = clone.run("cargo", &["nextest", "run", "--no-run", "-p", "other"]);
    assert!(built.status.success(), "{}", text(&built));

    let update = Update {
        local_sha: clone.head(),
        remote_sha: Some(remote),
    };
    let started = Instant::now();
    let error = check(&clone.repo, &update, Some(Duration::from_secs(6)))
        .await
        .unwrap_err();
    assert!(error.contains("did not finish within 6 seconds"), "{error}");
    assert!(error.contains("other"), "{error}");
    assert!(started.elapsed() < Duration::from_secs(60));
    let pid = std::fs::read_to_string(pid).unwrap();
    let alive = clone.run("kill", &["-0", &pid]);
    assert!(!alive.status.success(), "the test process is still running");
}

#[test]
fn installing_covers_other_worktrees_and_keeps_an_existing_hooks_path() {
    let clone = Clone::new();
    let before = clone.remote_main();
    let second = clone.tmp.join("second");
    clone.git(&["worktree", "add", "-q", "-b", "side", "../second"]);
    std::fs::write(second.join("base/src/lib.rs"), BROKEN).unwrap();
    let committed = clone.run_in(&second, "git", &["commit", "-qam", "break it elsewhere"]);
    assert!(committed.status.success(), "{}", text(&committed));
    let out = clone.run_in(&second, "git", &["push", "origin", "side:main"]);
    assert!(!out.status.success(), "{}", text(&out));
    assert_eq!(clone.remote_main(), before);

    clone.git(&["config", "core.hooksPath", "my-hooks"]);
    let refused = clone.run("scripts/install-hooks.sh", &[]);
    assert!(!refused.status.success());
    assert!(text(&refused).contains("my-hooks"), "{}", text(&refused));
    assert_eq!(clone.git(&["config", "core.hooksPath"]), "my-hooks");
}
