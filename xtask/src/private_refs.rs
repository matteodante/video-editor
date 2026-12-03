//! The repository is written as if it were public: no home folder with a user name, no dated DJI clip name, the
//! owner's first name only beside the surname or after "I'm" and never in an e-mail address, and none of the strings
//! that the main checkout's `AGENTS.local.md` lists (the names of the owner's machines, disks, devices and accounts,
//! and the machines' addresses). The same file is kept in the monorepo and in the public editor repository.

use std::path::{Path, PathBuf};
use std::process::Command;

const OWNER_FIRST_NAME_TEXT: &str = "matteo";
const OWNER_FIRST_NAME: u64 = fnv(OWNER_FIRST_NAME_TEXT.as_bytes());
/// The first name with an "s" stuck to it, as macOS names a machine ("<name>s-Mac-mini").
const OWNER_FIRST_NAME_S: u64 = fnv(b"matteos");
const OWNER_SURNAME: u64 = fnv(b"dante");
/// "I'm" and "I am": the owner introducing himself in a post he publishes.
const FIRST_PERSON: [u64; 3] = [fnv(b"i"), fnv(b"m"), fnv(b"am")];

/// User names that stand for anyone in an example path, and the users of CI runners and containers.
const PLACEHOLDER_USERS: &[&str] = &[
    "you",
    "user",
    "username",
    "yourname",
    "name",
    "me",
    "runner",
    "shared",
    "public",
    "default",
    "admin",
    "example",
    "someone",
    "foo",
    "bar",
    "test",
    "web_user",
    "alice",
    "bob",
    "ann",
    "jane",
    "john",
    "node",
    "linuxbrew",
    "runneradmin",
];

/// Folders left out when there is no git checkout to list the files (a release's source archive).
const NOT_WALKED: &[&str] = &[
    ".git",
    ".worktrees",
    "node_modules",
    "target",
    "vendor",
    "out",
    "dist",
];

const LOCAL_FILE: &str = "AGENTS.local.md";
const LOCAL_HEADING: &str = "## Strings the repository must not contain";

const HOME_FOLDER: &str = "a home folder with a user name";
const DATED_DJI_NAME: &str = "a dated DJI clip name";
const FIRST_NAME_ALONE: &str = "the owner's first name without the surname (write \"the owner\")";
const OWNER_ADDRESS: &str = "an e-mail address made of the owner's name";
const LOCAL_STRING: &str = "a string listed in AGENTS.local.md";

/// One problem per finding in the files git tracks or would add (every file outside a git checkout), except licence
/// texts, this file, `AGENTS.local.md` and the paths that start with one of `skip`; an entry that starts with `!`
/// keeps the paths under it checked.
pub fn problems(root: &Path, skip: &[&str]) -> Vec<String> {
    let files = match listed_files(root) {
        Ok(files) => files,
        Err(e) => {
            return vec![format!(
                "cannot list the files to check for private references: {e}"
            )];
        }
    };
    let needles = local_needles(root);
    let mut problems = Vec::new();
    for rel in files {
        if skipped(&rel, skip) {
            continue;
        }
        let Ok(bytes) = std::fs::read(root.join(&rel)) else {
            continue;
        };
        if bytes[..bytes.len().min(8000)].contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        for (at, what) in findings(&text, &needles) {
            let line = 1 + text.as_bytes()[..at]
                .iter()
                .filter(|&&b| b == b'\n')
                .count();
            problems.push(format!("{rel}:{line}: {what} (xtask/src/private_refs.rs)"));
        }
    }
    problems
}

/// The files git tracks or would add (not the ignored ones), as paths relative to `root` with `/`. Outside a git
/// checkout, every file under `root` except the folders in `NOT_WALKED`.
pub fn listed_files(root: &Path) -> Result<Vec<String>, String> {
    if !root.join(".git").exists() {
        return Ok(walked_files(root));
    }
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect())
}

fn walked_files(root: &Path) -> Vec<String> {
    let mut files = Vec::new();
    let mut folders = vec![PathBuf::new()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let rel = folder.join(&name);
            match entry.file_type() {
                Ok(kind) if kind.is_dir() && !NOT_WALKED.contains(&name.as_str()) => {
                    folders.push(rel);
                }
                Ok(kind) if kind.is_file() => {
                    files.push(rel.to_string_lossy().replace('\\', "/"));
                }
                _ => {}
            }
        }
    }
    files.sort();
    files
}

fn skipped(rel: &str, skip: &[&str]) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let listed = |kept: bool| {
        skip.iter()
            .any(|p| p.starts_with('!') == kept && rel.starts_with(p.trim_start_matches('!')))
    };
    rel == "xtask/src/private_refs.rs"
        || name == LOCAL_FILE
        || ["LICENSE", "COPYING", "NOTICE"]
            .iter()
            .any(|p| name.starts_with(p))
        || name == "THIRD_PARTY_NOTICES.md"
        || (listed(false) && !listed(true))
}

/// The strings listed in the main checkout's `AGENTS.local.md` (in `root` outside a git checkout), lowercase; none
/// where the file is absent (CI).
fn local_needles(root: &Path) -> Vec<String> {
    let main_checkout = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| {
            PathBuf::from(String::from_utf8_lossy(&out.stdout).trim())
                .parent()
                .map(Path::to_path_buf)
        })
        .unwrap_or_else(|| root.to_path_buf());
    std::fs::read_to_string(main_checkout.join(LOCAL_FILE))
        .map(|text| needles_of(&text))
        .unwrap_or_default()
}

fn needles_of(text: &str) -> Vec<String> {
    text.lines()
        .skip_while(|l| l.trim() != LOCAL_HEADING)
        .skip(1)
        .take_while(|l| !l.starts_with("## "))
        .filter_map(|l| {
            let inner = l.trim().strip_prefix("- `")?;
            let s = inner[..inner.rfind('`')?].to_ascii_lowercase();
            (!s.is_empty()).then_some(s)
        })
        .collect()
}

fn findings(text: &str, needles: &[String]) -> Vec<(usize, &'static str)> {
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    found.extend(
        home_folders(text, &lower)
            .into_iter()
            .map(|at| (at, HOME_FOLDER)),
    );
    found.extend(
        dated_dji_names(&lower)
            .into_iter()
            .map(|at| (at, DATED_DJI_NAME)),
    );
    found.extend(
        first_name_alone(lower.as_bytes())
            .into_iter()
            .map(|at| (at, FIRST_NAME_ALONE)),
    );
    found.extend(
        owner_addresses(&lower)
            .into_iter()
            .map(|at| (at, OWNER_ADDRESS)),
    );
    for n in needles {
        found.extend(
            lower
                .match_indices(n.as_str())
                .map(|(at, _)| (at, LOCAL_STRING)),
        );
    }
    found.sort_unstable();
    found
}

fn is_sep(b: u8) -> bool {
    b == b'/' || b == b'\\'
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'.' || b == b'_' || b == b'-'
}

/// Where a path can begin: the start of the text, a space, a quote, or punctuation that opens a value.
fn path_starts_after(b: &[u8], at: usize) -> bool {
    at == 0 || b" \t\r\n\"'`=(:,[<>|;@{*".contains(&b[at - 1])
}

/// A prefix that puts a home folder on a path it does not start: WSL's `/mnt/<drive>`, `\\wsl$\<distro>` and
/// `\\wsl.localhost\<distro>`, and the `file://localhost` and `vscode://file` links.
fn anchored_by_prefix(lower: &[u8], start: usize) -> bool {
    let mut s = start;
    while s > 0 && !b" \t\r\n\"'`=(,[<>|;".contains(&lower[s - 1]) {
        s -= 1;
    }
    let token = &lower[s..start];
    let bare = &token[token.iter().take_while(|&&c| is_sep(c)).count()..];
    let n = token.len();
    let mnt_drive = n >= 6
        && is_sep(token[n - 6])
        && &token[n - 5..n - 2] == b"mnt"
        && is_sep(token[n - 2])
        && token[n - 1].is_ascii_alphabetic();
    bare.starts_with(b"wsl$")
        || bare.starts_with(b"wsl.localhost")
        || token.ends_with(b"://localhost")
        || token.ends_with(b"://file")
        || mnt_drive
}

/// `/Users/<name>`, `C:\Users\<name>` (any slashes, escaped or not), `/c/Users/<name>` and `/home/<name>`, where
/// `<name>` is not a placeholder. Returns where each path starts.
fn home_folders(text: &str, lower: &str) -> Vec<usize> {
    let b = text.as_bytes();
    let mut found = Vec::new();
    let hits = lower.match_indices("users").map(|(at, _)| (at, 5, true));
    let hits = hits.chain(text.match_indices("home").map(|(at, _)| (at, 4, false)));
    for (at, len, windows_or_mac) in hits {
        if at == 0 || !is_sep(b[at - 1]) {
            continue;
        }
        let mut start = at;
        while start > 0 && is_sep(b[start - 1]) {
            start -= 1;
        }
        let drive = start >= 2
            && b[start - 1] == b':'
            && b[start - 2].is_ascii_alphabetic()
            && (start == 2 || !b[start - 3].is_ascii_alphanumeric());
        let msys_drive = start >= 2
            && b[start - 1].is_ascii_alphabetic()
            && is_sep(b[start - 2])
            && path_starts_after(b, start - 2);
        let anchored = if windows_or_mac {
            drive || msys_drive || path_starts_after(b, start)
        } else {
            path_starts_after(b, start)
        } || anchored_by_prefix(lower.as_bytes(), start);
        let mut end = at + len;
        if !anchored || end >= b.len() || !is_sep(b[end]) {
            continue;
        }
        while end < b.len() && is_sep(b[end]) {
            end += 1;
        }
        let name_start = end;
        while end < b.len() && is_name(b[end]) {
            end += 1;
        }
        let name = &lower[name_start..end];
        if !name.is_empty()
            && !name.bytes().all(|c| c == b'.')
            && !PLACEHOLDER_USERS.contains(&name)
        {
            found.push(if drive || msys_drive {
                start - 2
            } else {
                start
            });
        }
    }
    found
}

/// DJI's own clip names carry the recording time (`DJI_` and 14 digits); `DJI_0001.MP4` is fine.
fn dated_dji_names(lower: &str) -> Vec<usize> {
    let b = lower.as_bytes();
    lower
        .match_indices("dji_")
        .map(|(at, _)| at)
        .filter(|&at| {
            b[at + 4..]
                .iter()
                .take_while(|c| c.is_ascii_digit())
                .count()
                >= 14
        })
        .collect()
}

/// The owner's first name where the next word is not the surname and the word before is not "I'm" or "I am", and the
/// first name with an "s" stuck to it.
fn first_name_alone(lower: &[u8]) -> Vec<usize> {
    let mut found = Vec::new();
    let mut first_name_at = None;
    let mut previous = [0u64; 2];
    let mut i = 0;
    while i < lower.len() {
        if !lower[i].is_ascii_alphanumeric() {
            i += 1;
            continue;
        }
        let start = i;
        while i < lower.len() && lower[i].is_ascii_alphanumeric() {
            i += 1;
        }
        let h = fnv(&lower[start..i]);
        if let Some(at) = first_name_at.take()
            && h != OWNER_SURNAME
        {
            found.push(at);
        }
        let introduced = previous[1] == FIRST_PERSON[0] && FIRST_PERSON[1..].contains(&previous[0]);
        if h == OWNER_FIRST_NAME && !introduced {
            first_name_at = Some(start);
        } else if h == OWNER_FIRST_NAME_S {
            found.push(start);
        }
        previous = [h, previous[0]];
    }
    if let Some(at) = first_name_at {
        found.push(at);
    }
    found
}

/// E-mail addresses whose part before the `@` holds the owner's first name. Returns where each address starts.
fn owner_addresses(lower: &str) -> Vec<usize> {
    let b = lower.as_bytes();
    lower
        .match_indices('@')
        .filter_map(|(at, _)| {
            let mut start = at;
            while start > 0 && (is_name(b[start - 1]) || b[start - 1] == b'+') {
                start -= 1;
            }
            let has_domain = b.get(at + 1).is_some_and(u8::is_ascii_alphanumeric);
            (has_domain && lower[start..at].contains(OWNER_FIRST_NAME_TEXT)).then_some(start)
        })
        .collect()
}

const fn fnv(word: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325_u64;
    let mut i = 0;
    while i < word.len() {
        h = (h ^ word[i] as u64).wrapping_mul(0x0100_0000_01b3);
        i += 1;
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str, needles: &[&str]) -> Vec<&'static str> {
        let needles: Vec<String> = needles.iter().map(|n| n.to_ascii_lowercase()).collect();
        findings(text, &needles)
            .into_iter()
            .map(|(_, k)| k)
            .collect()
    }

    #[test]
    fn home_folders_with_a_real_user_name_are_found() {
        for text in [
            "open /Users/carol/clip.mp4",
            r"dir C:\Users\carol\Media",
            r#"const p = "C:\\Users\\carol\\Media""#,
            "C:/Users/carol/x",
            "cd /c/Users/carol/x",
            "`/home/carol/.cache/ffmpeg`",
            "file:///Users/carol/x",
            "ls /mnt/c/Users/carol/x",
            r"\\wsl$\Ubuntu\home\carol\x",
            r#""\\\\wsl.localhost\\Ubuntu\\home\\carol""#,
            "curl -F file=@/Users/carol/x.mp4",
            "file://localhost/Users/carol/x",
            "vscode://file/Users/carol/x",
            "{/Users/carol/x}",
        ] {
            assert_eq!(kinds(text, &[]), [HOME_FOLDER], "{text}");
        }
    }

    #[test]
    fn placeholders_urls_and_route_folders_are_not_home_folders() {
        for text in [
            "/Users/you/clip.mp4",
            r"C:\Users\<you>\Media",
            "/home/runner/work",
            "https://api.github.com/users/carol",
            "src/app/[locale]/home/page.tsx",
            "/Users/test/long/source.mp4 /home/web_user /Users/ann/Flights",
            "p.startsWith('/Volumes/') || p.startsWith('/Users/')",
            "%USERPROFILE%\\Media",
            "/Users/.../x",
            "WORKDIR /home/node/app",
            "/home/linuxbrew/.linuxbrew/bin",
            r"C:\Users\runneradmin\x",
        ] {
            assert!(kinds(text, &[]).is_empty(), "{text}");
        }
    }

    #[test]
    fn dated_clip_names_are_found() {
        assert_eq!(
            kinds("DJI_20250101120000_0001_D.MP4", &[]),
            [DATED_DJI_NAME]
        );
        assert!(kinds("DJI_0001.MP4", &[]).is_empty());
    }

    #[test]
    fn the_first_name_alone_is_found_and_the_full_name_is_not() {
        assert_eq!(kinds("ask Matteo first", &[]), [FIRST_NAME_ALONE]);
        assert_eq!(kinds("Matteo's OK", &[]), [FIRST_NAME_ALONE]);
        assert_eq!(kinds("the end: Matteo", &[]), [FIRST_NAME_ALONE]);
        assert_eq!(kinds("I asked Matteo", &[]), [FIRST_NAME_ALONE]);
        assert_eq!(kinds("ssh Matteos-Mac-mini.local", &[]), [FIRST_NAME_ALONE]);
        assert!(
            kinds(
                "Copyright Matteo Dante; org matteo-dante; repo matteodante/video-editor",
                &[]
            )
            .is_empty()
        );
        assert!(kinds("Hi HN, I'm Matteo. I am Matteo, I fly", &[]).is_empty());
    }

    #[test]
    fn addresses_made_of_the_owner_s_name_are_found() {
        assert_eq!(
            kinds("write to matteo.dante@example.com", &[]),
            [OWNER_ADDRESS]
        );
        assert!(
            kinds(
                "git@github.com:matteodante/video-editor.git, @matteodante, jane@example.com",
                &[]
            )
            .is_empty()
        );
    }

    #[test]
    fn the_local_file_lists_its_strings_under_one_heading() {
        let file = "# Notes\n- `not this`\n## Strings the repository must not contain\n- `Private-Disk`\n- `a b`  \nprose\n## Next\n- `nor this`\n";
        assert_eq!(needles_of(file), ["private-disk", "a b"]);
        assert_eq!(
            kinds("/Volumes/PRIVATE-DISK/x", &["private-disk"]),
            [LOCAL_STRING]
        );
        assert_eq!(kinds("ssh a@192.0.2.7 ls", &["192.0.2.7"]), [LOCAL_STRING]);
    }

    #[test]
    fn licence_texts_this_file_the_local_file_and_listed_folders_are_skipped() {
        let skip = ["gyroflow/", "!gyroflow/wasm/"];
        assert!(skipped("LICENSE", &[]));
        assert!(skipped("video-editor/NOTICE", &[]));
        assert!(skipped("THIRD_PARTY_NOTICES.md", &[]));
        assert!(skipped("xtask/src/private_refs.rs", &[]));
        assert!(skipped("AGENTS.local.md", &[]));
        assert!(skipped("gyroflow/src/a.rs", &skip));
        assert!(!skipped("gyroflow/wasm/README.md", &skip));
        assert!(!skipped("docs/OPEN_ITEMS.md", &skip));
    }

    #[test]
    fn outside_a_git_checkout_every_file_but_the_build_folders_is_listed() {
        let root = std::env::temp_dir().join(format!("private-refs-walk-{}", std::process::id()));
        for rel in ["a.txt", "sub/b.txt", "node_modules/x/c.txt", "target/d.txt"] {
            let path = root.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        let listed = listed_files(&root);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(listed.unwrap(), ["a.txt", "sub/b.txt"]);
    }
}
