//! Local version history: every save is a commit of the keymap file only.
//! Nothing here ever pushes.

use std::path::Path;
use std::process::Command;

use crate::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub subject: String,
    /// Unix seconds.
    pub time: i64,
}

fn git(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo);
    // Never stop to ask for anything (an editor, a passphrase).
    cmd.env("GIT_TERMINAL_PROMPT", "0").env("GIT_EDITOR", "true");
    cmd
}

fn output(mut cmd: Command) -> Result<String, Error> {
    let out = cmd.output().map_err(|e| Error::new(format!("cannot run git: {e}")))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim_end().to_string())
    } else {
        Err(Error::new(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}

/// Whether `repo` is the top of a git work tree.
pub fn is_repo(repo: &Path) -> bool {
    let mut cmd = git(repo);
    cmd.args(["rev-parse", "--show-toplevel"]);
    match (output(cmd), std::fs::canonicalize(repo)) {
        (Ok(top), Ok(repo)) => std::fs::canonicalize(top).is_ok_and(|top| top == repo),
        _ => false,
    }
}

/// Commit `file` (and nothing else, whatever else is staged) with `message`.
/// Returns the new commit, or None when the file has no changes to commit.
pub fn commit_file(repo: &Path, file: &Path, message: &str) -> Result<Option<Commit>, Error> {
    let mut add = git(repo);
    add.arg("add").arg("--").arg(file);
    output(add)?;
    let mut diff = git(repo);
    diff.args(["diff", "--cached", "--quiet", "--"]).arg(file);
    if diff.status().map_err(|e| Error::new(format!("cannot run git: {e}")))?.success() {
        return Ok(None);
    }
    let mut commit = git(repo);
    // `--only` (implied by naming a path) leaves anything else staged alone.
    commit.args(["commit", "--quiet", "--no-verify", "-m", message, "--only", "--"]).arg(file);
    output(commit)?;
    Ok(log(repo, Some(file), 1)?.into_iter().next())
}

/// The latest `limit` commits (touching `file`, if given), newest first.
pub fn log(repo: &Path, file: Option<&Path>, limit: usize) -> Result<Vec<Commit>, Error> {
    let mut cmd = git(repo);
    cmd.args(["log", &format!("-n{limit}"), "--format=%H%x1f%h%x1f%ct%x1f%s"]);
    if let Some(file) = file {
        cmd.arg("--").arg(file);
    }
    let text = output(cmd)?;
    Ok(text
        .lines()
        .filter_map(|line| {
            let mut f = line.split('\x1f');
            Some(Commit {
                hash: f.next()?.to_string(),
                short: f.next()?.to_string(),
                time: f.next()?.parse().ok()?,
                subject: f.next().unwrap_or_default().to_string(),
            })
        })
        .collect())
}

/// `file`'s content at `commit`.
pub fn show_file(repo: &Path, commit: &str, file: &Path) -> Result<String, Error> {
    let repo_abs = std::fs::canonicalize(repo).map_err(|e| Error::new(e.to_string()))?;
    let file_abs = std::fs::canonicalize(file).map_err(|e| Error::new(e.to_string()))?;
    let rel = file_abs
        .strip_prefix(&repo_abs)
        .map_err(|_| Error::new(format!("{} is not inside {}", file.display(), repo.display())))?;
    let mut cmd = git(repo);
    cmd.arg("show").arg(format!("{commit}:{}", rel.display()));
    output(cmd).map(|mut s| {
        s.push('\n');
        s
    })
}

/// The changed lines of `file` in `commit`: ("-old", "+new") lines, no context.
pub fn diff_lines(repo: &Path, commit: &str, file: &Path) -> Result<Vec<String>, Error> {
    let mut cmd = git(repo);
    cmd.args(["show", "--format=", "-U0", "--no-color", commit, "--"]).arg(file);
    let text = output(cmd)?;
    Ok(text
        .lines()
        .filter(|l| (l.starts_with('+') || l.starts_with('-')) && !l.starts_with("+++") && !l.starts_with("---"))
        .map(str::to_string)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("zmk-fw-git-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| assert!(git(&dir).args(args).status().unwrap().success());
        run(&["init", "-q"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
        dir
    }

    #[test]
    fn commits_only_the_file() {
        let dir = repo("only");
        let keymap = dir.join("k.keymap");
        let other = dir.join("other.txt");
        std::fs::write(&keymap, "a\n").unwrap();
        std::fs::write(&other, "x\n").unwrap();
        let c = commit_file(&dir, &keymap, "first").unwrap().unwrap();
        assert_eq!(c.subject, "first");
        // Unchanged: nothing to commit.
        assert_eq!(commit_file(&dir, &keymap, "again").unwrap(), None);
        // Something else staged stays staged and out of the commit.
        let mut add = git(&dir);
        add.args(["add", "other.txt"]);
        output(add).unwrap();
        std::fs::write(&keymap, "b\n").unwrap();
        commit_file(&dir, &keymap, "second").unwrap().unwrap();
        let mut staged = git(&dir);
        staged.args(["diff", "--cached", "--name-only"]);
        assert_eq!(output(staged).unwrap(), "other.txt");
        let history = log(&dir, Some(&keymap), 10).unwrap();
        assert_eq!(history.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["second", "first"]);
        assert_eq!(show_file(&dir, &history[1].hash, &keymap).unwrap(), "a\n");
        assert_eq!(diff_lines(&dir, &history[0].hash, &keymap).unwrap(), ["-a", "+b"]);
        assert!(is_repo(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
