//! Receipts of the engine checks (clippy and the tests of every crate), so one tree is not tested twice.
//!
//! The key is a hash of everything those checks read: the tracked files under the given paths, the toolchain, the
//! vendored libraries and the bundled fonts. A version bump, a document or a site page does not change it. Receipts
//! stand in the repository's common git folder, so every worktree of a checkout shares them; they never travel to
//! another machine, because the GPU and its driver are part of what was tested.

use super::vendor_first;
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Bump when the engine checks themselves change in a way the inputs do not show.
const FORMAT: &str = "engine-1";

pub struct EngineReceipt {
    key: String,
    file: PathBuf,
}

impl EngineReceipt {
    /// None when the tree cannot vouch for itself: no git, or an input that is modified or untracked.
    pub fn of(root: &Path, inputs: &[&str], desktop: &str) -> Option<Self> {
        let mut status = vec!["status", "--porcelain", "--untracked-files=all", "--"];
        status.extend(inputs);
        if !git(root, &status)?.trim().is_empty() {
            return None;
        }
        let mut listing = vec!["ls-files", "-s", "--"];
        listing.extend(inputs);
        let rustc = Command::new("rustc")
            .arg("-vV")
            .current_dir(root)
            .output()
            .ok()
            .filter(|out| out.status.success())?;
        let mut text = format!(
            "{FORMAT}\n{}{}",
            String::from_utf8_lossy(&rustc.stdout),
            git(root, &listing)?
        );
        text.push_str(&fonts(&root.join(desktop))?);
        for stamp in vendor_stamps(root) {
            text.push_str(&stamp);
        }
        let key = hash(root, &text)?;
        let common = PathBuf::from(git(root, &["rev-parse", "--git-common-dir"])?.trim());
        let file = root
            .join(common)
            .join("verify-receipts")
            .join(format!("{key}.json"));
        Some(Self { key, file })
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    /// What the earlier run recorded, when these exact inputs passed on this machine.
    pub fn passed(&self) -> Option<String> {
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&self.file).ok()?).ok()?;
        (saved["key"].as_str() == Some(self.key.as_str()))
            .then(|| saved["commit"].as_str().map(str::to_owned))
            .flatten()
    }

    pub fn record(&self, root: &Path) -> std::io::Result<()> {
        if let Some(dir) = self.file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let commit = git(root, &["rev-parse", "HEAD"]).unwrap_or_default();
        let part = self
            .file
            .with_extension(format!("{}.part", std::process::id()));
        std::fs::write(
            &part,
            format!("{}\n", json!({ "key": self.key, "commit": commit.trim() })),
        )?;
        std::fs::rename(part, &self.file)
    }
}

fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn hash(root: &Path, text: &str) -> Option<String> {
    let mut child = Command::new("git")
        .args(["hash-object", "--stdin"])
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .ok()?;
    child.stdin.take()?.write_all(text.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The text tests draw with the fonts `npm ci` installs; the rest of the lockfile does not reach the engine.
fn fonts(desktop: &Path) -> Option<String> {
    let lock: Value =
        serde_json::from_str(&std::fs::read_to_string(desktop.join("package-lock.json")).ok()?)
            .ok()?;
    let mut lines: Vec<String> = lock["packages"]
        .as_object()?
        .iter()
        .filter(|(name, _)| name.contains("node_modules/@fontsource"))
        .map(|(name, package)| format!("{name} {}\n", package["integrity"]))
        .collect();
    lines.sort();
    Some(lines.concat())
}

fn vendor_stamps(root: &Path) -> Vec<String> {
    let platforms: &[&str] = if cfg!(windows) {
        &[
            "ffmpeg/windows-x86_64",
            "ocio/windows-x64",
            "onnxruntime/windows-x64",
            "dxc/windows-x86_64",
        ]
    } else {
        &[
            "ffmpeg/macos-arm64",
            "ocio/macos-arm64",
            "onnxruntime/macos-arm64",
        ]
    };
    platforms
        .iter()
        .map(|rel| {
            let stamp = vendor_first(root, &format!("vendor/{rel}/stamp.txt"))
                .and_then(|file| std::fs::read_to_string(file).ok());
            format!("{rel} {stamp:?}\n")
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Repo(PathBuf);

    impl Drop for Repo {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Repo {
        fn new(name: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("xtask-receipt-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(dir.join("crates")).unwrap();
            let repo = Self(dir);
            repo.write("crates/lib.rs", "one");
            repo.write("README.md", "one");
            repo.write("package-lock.json", r#"{"version":"1.0.0","packages":{}}"#);
            assert!(git(&repo.0, &["init", "-q"]).is_some());
            repo.commit();
            repo
        }

        fn write(&self, rel: &str, text: &str) {
            std::fs::write(self.0.join(rel), text).unwrap();
        }

        fn commit(&self) {
            assert!(git(&self.0, &["add", "."]).is_some());
            let id = ["-c", "user.name=t", "-c", "user.email=t@localhost"];
            let commit = ["-c", "commit.gpgsign=false", "commit", "-qm", "t"];
            assert!(git(&self.0, &[&id[..], &commit[..]].concat()).is_some());
        }

        fn receipt(&self) -> Option<EngineReceipt> {
            EngineReceipt::of(&self.0, &["crates"], ".")
        }
    }

    #[test]
    fn a_receipt_outlives_a_version_bump_and_not_an_engine_change() {
        let repo = Repo::new("key");
        let first = repo.receipt().unwrap();
        assert_eq!(first.passed(), None);
        first.record(&repo.0).unwrap();
        assert!(repo.receipt().unwrap().passed().is_some());

        repo.write("README.md", "two");
        repo.write("package-lock.json", r#"{"version":"1.0.1","packages":{}}"#);
        repo.commit();
        assert!(repo.receipt().unwrap().passed().is_some());

        repo.write("crates/lib.rs", "two");
        repo.commit();
        assert_eq!(repo.receipt().unwrap().passed(), None);
    }

    #[test]
    fn a_tree_with_uncommitted_inputs_has_no_receipt() {
        let repo = Repo::new("dirty");
        repo.write("crates/new.rs", "new");
        assert!(repo.receipt().is_none());
        std::fs::remove_file(repo.0.join("crates/new.rs")).unwrap();
        repo.write("README.md", "changed");
        assert!(repo.receipt().is_some());
    }
}
