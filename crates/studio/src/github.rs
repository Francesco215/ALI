//! Getting a zmk-config from GitHub (or another git host): a plain clone onto
//! this computer. Git runs without prompts, using the existing Git credentials
//! or the GitHub CLI sign-in for a GitHub repository.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// What was typed, as the address to clone and a folder name for it.
/// Takes `me/zmk-config`, `github.com/me/zmk-config`, a web address (also one
/// of a page inside the repository) or a `git@` address.
pub fn address(typed: &str) -> Result<(String, String), String> {
    let typed = typed.trim().trim_end_matches('/');
    let wrong = || "That isn't a repository address. It looks like github.com/you/zmk-config".to_string();
    // Only what can be part of an owner or repository name.
    let name = |s: &str| {
        !s.is_empty()
            && !s.starts_with(['-', '.'])
            && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    let folder = |repo: &str| repo.strip_suffix(".git").unwrap_or(repo).to_string();

    if let Some(rest) = typed.strip_prefix("git@") {
        let (host, path) = rest.split_once(':').ok_or_else(wrong)?;
        let (owner, repo) = path.split_once('/').ok_or_else(wrong)?;
        let repo = folder(repo);
        if !name(host) || !name(owner) || !name(&repo) {
            return Err(wrong());
        }
        return Ok((format!("git@{host}:{owner}/{repo}.git"), repo));
    }
    let rest = typed.strip_prefix("https://").or_else(|| typed.strip_prefix("http://")).unwrap_or(typed);
    let rest = rest.split(['?', '#']).next().unwrap_or_default();
    let mut parts: Vec<&str> = rest.split('/').collect();
    // Without a host: `me/zmk-config`, on GitHub.
    if parts.len() == 2 && !parts[0].contains('.') {
        parts.insert(0, "github.com");
    }
    let [host, owner, repo, ..] = parts.as_slice() else { return Err(wrong()) };
    let repo = folder(repo);
    if !host.contains('.') || !name(host) || !name(owner) || !name(&repo) {
        return Err(wrong());
    }
    Ok((format!("https://{host}/{owner}/{repo}.git"), repo))
}

/// "github.com/me/zmk-config" for any way of writing a repository's address,
/// to tell whether two are the same.
fn identity(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    let rest = ["https://", "http://", "ssh://"].iter().find_map(|p| url.strip_prefix(p)).unwrap_or(url);
    // `git@host:owner/repo` and `user:password@host/...` both lose who.
    let rest = match rest.split_once('@') {
        Some((who, after)) if !who.contains('/') => after,
        _ => rest,
    };
    let rest = rest.replacen(':', "/", 1);
    rest.strip_suffix(".git").unwrap_or(&rest).to_lowercase()
}

/// A safe browser URL and display name for a GitHub remote, without credentials.
pub fn repository(url: &str) -> Option<(String, String)> {
    let remote = identity(url);
    let name = remote.strip_prefix("github.com/")?;
    let (owner, repo) = name.split_once('/')?;
    if repo.contains('/') {
        return None;
    }
    let (https, _) = address(&format!("https://github.com/{owner}/{repo}")).ok()?;
    Some((https.strip_suffix(".git")?.to_owned(), name.to_owned()))
}

/// The folder under `home` (`repo`, `repo-2`, …) that is already a clone of
/// `url`.
pub fn existing_clone(home: &Path, repo: &str, url: &str) -> Option<PathBuf> {
    let wanted = identity(url);
    std::iter::once(repo.to_string())
        .chain((2..10).map(|n| format!("{repo}-{n}")))
        .map(|name| home.join(name))
        .filter(|folder| folder.join(".git").exists())
        .find(|folder| {
            let output = zmk_firmware::git::command().arg("-C").arg(folder).args(["remote", "get-url", "origin"]).output();
            output.is_ok_and(|o| o.status.success() && identity(&String::from_utf8_lossy(&o.stdout)) == wanted)
        })
}

/// A folder under `home` for a clone of `repo` that is not there yet.
pub fn free_folder(home: &Path, repo: &str) -> PathBuf {
    let mut folder = home.join(repo);
    let mut n = 2;
    while folder.exists() {
        folder = home.join(format!("{repo}-{n}"));
        n += 1;
    }
    folder
}

/// Clone `url` into `into`, which must not exist. Blocks: run it off the UI thread.
pub fn clone(url: &str, into: &Path) -> Result<(), String> {
    let output = clone_command(url, into, false).output()
        .map_err(|e| format!("Could not run git: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    if let Some((https, _)) = repository(url) {
        // Use the CLI's existing sign-in only for github.com. Git passes
        // credentials directly to its helper and keeps the remote URL clean.
        if clone_command(&format!("{https}.git"), into, true).output().is_ok_and(|o| o.status.success()) {
            return Ok(());
        }
    }
    let error = String::from_utf8_lossy(&output.stderr);
    if error.contains("Authentication failed") || ["terminal prompts disabled", "could not read Username", "Permission denied", "not found"]
        .iter().any(|s| error.contains(s))
    {
        Err("Couldn't open that repository. Check the address and whether your GitHub CLI account has access.".into())
    } else {
        Err(format!("Couldn't get it: {}", error.lines().last().unwrap_or("git failed").trim()))
    }
}

fn clone_command(url: &str, into: &Path, github_login: bool) -> Command {
    let mut command = zmk_firmware::git::command();
    if github_login {
        command.args([
            "-c", "credential.https://github.com.helper=",
            "-c", "credential.https://github.com.helper=!gh auth git-credential",
        ]).env("GH_PROMPT_DISABLED", "1");
        if cfg!(target_os = "macos") {
            let mut path = std::env::var_os("PATH").unwrap_or_else(OsString::new);
            path.push(":/opt/homebrew/bin:/usr/local/bin");
            command.env("PATH", path);
        }
    }
    command
        .args(["clone", "--quiet", "--", url])
        .arg(into)
        // No password prompts: fail instead of waiting for input nobody sees.
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_ASKPASS", "")
        .env("SSH_ASKPASS", "")
        .env("GIT_SSH_COMMAND", "ssh -oBatchMode=yes")
        .stdin(Stdio::null());
    command
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_as_people_type_them() {
        let https = ("https://github.com/me/zmk-config.git".to_string(), "zmk-config".to_string());
        for typed in [
            "me/zmk-config",
            "github.com/me/zmk-config",
            "https://github.com/me/zmk-config",
            "https://github.com/me/zmk-config.git",
            " https://github.com/me/zmk-config/ ",
            "https://github.com/me/zmk-config/blob/main/config/corne.keymap",
        ] {
            assert_eq!(address(typed), Ok(https.clone()), "{typed}");
        }
        assert_eq!(
            address("git@github.com:me/zmk-config.git"),
            Ok(("git@github.com:me/zmk-config.git".into(), "zmk-config".into()))
        );
    }

    #[test]
    fn anything_else_is_refused() {
        for typed in [
            "",
            "zmk-config",
            "--upload-pack=touch x",
            "-u/x",
            "me/../..",
            "https://github.com/me/.git",
            "file:///etc",
            "ext::sh -c touch% x",
            "https://github.com/me/zmk config",
            "git@-oProxyCommand=x:me/repo",
        ] {
            assert!(address(typed).is_err(), "{typed}");
        }
    }

    #[test]
    fn only_a_clone_of_the_same_repository_is_reused() {
        for same in [
            "https://github.com/me/zmk-config.git",
            "git@github.com:Me/zmk-config.git",
            "ssh://git@github.com/me/zmk-config",
            "https://github.com/me/zmk-config/",
        ] {
            assert_eq!(identity(same), "github.com/me/zmk-config", "{same}");
        }
        let home = std::env::temp_dir().join(format!("studio-existing-{}", std::process::id()));
        for (folder, origin) in [
            ("zmk-config", "git@github.com:me/zmk-config.git"),
            ("zmk-config-2", "https://github.com/friend/zmk-config"),
        ] {
            let dir = home.join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            for args in [vec!["init", "-q"], vec!["remote", "add", "origin", origin]] {
                assert!(Command::new("git").arg("-C").arg(&dir).args(&args).status().unwrap().success());
            }
        }
        let found = |url: &str| existing_clone(&home, "zmk-config", url);
        assert_eq!(found("https://github.com/me/zmk-config.git"), Some(home.join("zmk-config")));
        assert_eq!(found("https://github.com/friend/zmk-config.git"), Some(home.join("zmk-config-2")));
        assert_eq!(found("https://github.com/someone/zmk-config.git"), None);
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn a_clone_goes_into_a_new_folder() {
        let root = std::env::temp_dir().join(format!("studio-clone-{}", std::process::id()));
        let origin = root.join("origin");
        std::fs::create_dir_all(origin.join("config")).unwrap();
        std::fs::write(origin.join("config/west.yml"), "").unwrap();
        let git = |args: &[&str]| {
            let ok = Command::new("git").arg("-C").arg(&origin).args(args).output().unwrap().status.success();
            assert!(ok, "git {args:?}");
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["-c", "user.name=t", "-c", "user.email=t@example.invalid", "commit", "-qm", "one"]);
        std::fs::create_dir_all(root.join("home/origin")).unwrap();
        let into = free_folder(&root.join("home"), "origin");
        assert!(into.ends_with("home/origin-2"));
        clone(origin.to_str().unwrap(), &into).unwrap();
        assert!(into.join("config/west.yml").is_file());
        assert!(clone(root.join("missing").to_str().unwrap(), &root.join("home/x")).is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
