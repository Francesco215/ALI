//! Local version history: every save is a commit of the keymap file only.
//! Nothing here ever pushes.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use crate::Error;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub subject: String,
    /// Unix seconds.
    pub time: i64,
}

/// A commit and its parents after Git simplifies history for the selected file.
pub struct HistoryCommit {
    commit: Commit,
    parents: Vec<String>,
}

impl HistoryCommit {
    pub fn commit(&self) -> &Commit {
        &self.commit
    }

    pub fn parents(&self) -> &[String] {
        &self.parents
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct InterruptedOperation {
    operation: &'static str,
    files: Vec<String>,
}

impl InterruptedOperation {
    pub fn operation(&self) -> &'static str {
        self.operation
    }

    pub fn files(&self) -> &[String] {
        &self.files
    }
}

/// Finder's PATH may only contain Apple's Git launcher. Prefer an installed
/// Git on macOS so the app can work with an unconfigured full Xcode.
pub fn command() -> Command {
    #[cfg(target_os = "macos")]
    {
        use std::os::unix::fs::PermissionsExt as _;

        let path = std::env::var_os("PATH").unwrap_or_default();
        let installed = std::env::split_paths(&path).filter(|dir| dir.is_absolute())
            .map(|dir| dir.join("git"))
            .chain([
                "/opt/homebrew/bin/git".into(),
                "/usr/local/bin/git".into(),
                "/Library/Developer/CommandLineTools/usr/bin/git".into(),
            ])
            .find(|git| git != Path::new("/usr/bin/git") && git.metadata().is_ok_and(|info| {
                info.is_file() && info.permissions().mode() & 0o111 != 0
            }));
        if let Some(git) = installed {
            return Command::new(git);
        }
    }
    Command::new("git")
}

fn git(repo: &Path) -> Command {
    let mut cmd = command();
    cmd.arg("-C").arg(repo);
    // Never stop to ask for anything (an editor, a passphrase).
    cmd.env("GIT_TERMINAL_PROMPT", "0").env("GIT_EDITOR", "true");
    cmd
}

fn run(mut cmd: Command) -> Result<Output, Error> {
    let out = cmd.output().map_err(|e| Error::new(format!("cannot run git: {e}")))?;
    if out.status.success() {
        Ok(out)
    } else {
        Err(Error::new(String::from_utf8_lossy(&out.stderr).trim().to_string()))
    }
}

fn output(cmd: Command) -> Result<String, Error> {
    Ok(String::from_utf8_lossy(&run(cmd)?.stdout).trim_end().to_owned())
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

/// Find the work tree containing a file, including an unmerged or deleted file.
pub fn work_tree(file: &Path) -> Option<PathBuf> {
    let parent = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut cmd = git(parent);
    cmd.args(["rev-parse", "--show-toplevel"]);
    output(cmd).ok().map(PathBuf::from)
}

/// Report unmerged files and operations that still need to be finished in Git.
pub fn interrupted_operation(repo: &Path) -> Result<Option<InterruptedOperation>, Error> {
    let mut cmd = git(repo);
    cmd.args(["ls-files", "--unmerged", "--full-name", "-z"]);
    let entries = output(cmd)?;
    let mut files: Vec<_> = entries.split_terminator('\0')
        .filter_map(|entry| entry.split_once('\t').map(|(_, file)| file.to_owned()))
        .collect();
    files.dedup();
    let mut cmd = git(repo);
    cmd.args(["rev-parse", "--absolute-git-dir"]);
    let dir = PathBuf::from(output(cmd)?);
    let operation = if dir.join("rebase-merge").exists() || dir.join("rebase-apply").exists() {
        "rebase"
    } else if dir.join("MERGE_HEAD").exists() {
        "merge"
    } else if dir.join("CHERRY_PICK_HEAD").exists() {
        "cherry-pick"
    } else if dir.join("REVERT_HEAD").exists() {
        "revert"
    } else if !files.is_empty() {
        "resolve conflicts"
    } else {
        return Ok(None);
    };
    Ok(Some(InterruptedOperation { operation, files }))
}

pub fn remote_urls(repo: &Path) -> Vec<String> {
    let mut cmd = git(repo);
    cmd.args(["remote", "-v"]);
    output(cmd).unwrap_or_default().lines().filter_map(|line| {
        let (_, fetch) = line.split_once('\t')?;
        fetch.strip_suffix(" (fetch)").map(str::to_owned)
    }).collect()
}

/// Add a remote while preserving existing remote names and settings.
pub fn add_remote(repo: &Path, url: &str) -> Result<(), Error> {
    let mut list = git(repo);
    list.arg("remote");
    let names = output(list)?;
    let name = if names.lines().any(|name| name == "origin") { "github" } else { "origin" };
    let mut cmd = git(repo);
    cmd.args(["remote", "add", "--", name, url]);
    output(cmd).map(|_| ())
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

/// The current branch's keymap history, with Git's rewritten parent links.
pub fn history(repo: &Path, file: &Path, limit: usize) -> Result<Vec<HistoryCommit>, Error> {
    let mut cmd = git(repo);
    cmd.args([
        "log", &format!("-n{limit}"), "--topo-order", "--full-history", "--simplify-merges",
        "--format=%H%x1f%h%x1f%ct%x1f%P%x1f%s", "--",
    ]).arg(std::path::absolute(file).map_err(|e| Error::new(e.to_string()))?);
    Ok(output(cmd)?.lines().filter_map(|line| {
        let mut fields = line.splitn(5, '\x1f');
        let hash = fields.next()?.to_owned();
        let short = fields.next()?.to_owned();
        let time = fields.next()?.parse().ok()?;
        let parents = fields.next()?.split_whitespace().map(str::to_owned).collect();
        let subject = fields.next()?.to_owned();
        Some(HistoryCommit { commit: Commit { hash, short, subject, time }, parents })
    }).collect())
}

/// `file`'s content at `commit`.
pub fn show_file(repo: &Path, commit: &str, file: &Path) -> Result<String, Error> {
    let repo_abs = std::fs::canonicalize(repo).map_err(|e| Error::new(e.to_string()))?;
    let file_abs = std::fs::canonicalize(file).or_else(|_| {
        let parent = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        std::fs::canonicalize(parent).map(|dir| dir.join(file.file_name().unwrap_or_default()))
    }).map_err(|e| Error::new(e.to_string()))?;
    let rel = file_abs
        .strip_prefix(&repo_abs)
        .map_err(|_| Error::new(format!("{} is not inside {}", file.display(), repo.display())))?;
    let mut cmd = git(repo);
    cmd.arg("show").arg(format!("{commit}:{}", rel.display()));
    String::from_utf8(run(cmd)?.stdout).map_err(|e| Error::new(e.to_string()))
}

/// The changed lines of `file` in `commit`: ("-old", "+new") lines, no context.
pub fn diff_lines(repo: &Path, commit: &str, file: &Path) -> Result<Vec<String>, Error> {
    let mut cmd = git(repo);
    cmd.args(["show", "--format=", "--diff-merges=first-parent", "-U0", "--no-color", commit, "--"])
        .arg(std::path::absolute(file).map_err(|e| Error::new(e.to_string()))?);
    let text = output(cmd)?;
    Ok(text
        .lines()
        .skip_while(|line| !line.starts_with("@@ "))
        .filter(|line| line.starts_with('+') || line.starts_with('-'))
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
        std::fs::write(&keymap, "--a\n").unwrap();
        std::fs::write(&other, "x\n").unwrap();
        let c = commit_file(&dir, &keymap, "first").unwrap().unwrap();
        assert_eq!(c.subject, "first");
        // Unchanged: nothing to commit.
        assert_eq!(commit_file(&dir, &keymap, "again").unwrap(), None);
        // Something else staged stays staged and out of the commit.
        let mut add = git(&dir);
        add.args(["add", "other.txt"]);
        output(add).unwrap();
        std::fs::write(&keymap, "++b\n").unwrap();
        commit_file(&dir, &keymap, "second").unwrap().unwrap();
        let mut staged = git(&dir);
        staged.args(["diff", "--cached", "--name-only"]);
        assert_eq!(output(staged).unwrap(), "other.txt");
        let history = log(&dir, Some(&keymap), 10).unwrap();
        assert_eq!(history.iter().map(|c| c.subject.as_str()).collect::<Vec<_>>(), ["second", "first"]);
        assert_eq!(show_file(&dir, &history[1].hash, &keymap).unwrap(), "--a\n");
        assert_eq!(diff_lines(&dir, &history[0].hash, &keymap).unwrap(), ["---a", "+++b"]);
        assert!(is_repo(&dir));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn keymap_graph_retains_both_sides_of_a_merge() {
        let dir = repo("graph");
        let keymap = dir.join("k.keymap");
        let run = |args: &[&str]| output({
            let mut cmd = git(&dir);
            cmd.args(args);
            cmd
        }).unwrap();
        std::fs::write(&keymap, "one\n\ntwo\n\nthree\n").unwrap();
        let base = commit_file(&dir, &keymap, "base").unwrap().unwrap();
        run(&["switch", "-c", "thumbs"]);
        std::fs::write(&keymap, "one\n\ntwo\n\nside\n").unwrap();
        let side = commit_file(&dir, &keymap, "thumbs").unwrap().unwrap();
        run(&["switch", "-"]);
        run(&["commit", "--allow-empty", "-m", "unrelated"]);
        std::fs::write(&keymap, "main\n\ntwo\n\nthree\n").unwrap();
        let main = commit_file(&dir, &keymap, "main").unwrap().unwrap();
        run(&["merge", "--no-ff", "-m", "merge thumbs", "thumbs"]);
        let history = history(&dir, &keymap, 50).unwrap();
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].parents(), [main.hash.clone(), side.hash]);
        let main_row = history.iter().find(|row| row.commit().hash == main.hash).unwrap();
        assert_eq!(main_row.parents(), [base.hash]);
        assert_eq!(diff_lines(&dir, &history[0].commit().hash, &keymap).unwrap(), ["-three", "+side"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_conflicted_merge_is_reported_until_it_finishes() {
        let dir = repo("merge-conflict");
        let keymap = dir.join("k.keymap");
        let run = |args: &[&str]| git(&dir).args(args).output().unwrap().status.success();
        std::fs::write(&keymap, "base\n").unwrap();
        commit_file(&dir, &keymap, "base").unwrap();
        assert!(run(&["switch", "-c", "side"]));
        std::fs::write(&keymap, "side\n").unwrap();
        commit_file(&dir, &keymap, "side").unwrap();
        assert!(run(&["switch", "-"]));
        std::fs::write(&keymap, "main\n").unwrap();
        commit_file(&dir, &keymap, "main").unwrap();
        assert!(!run(&["merge", "side"]));
        let conflict = interrupted_operation(&dir).unwrap().unwrap();
        assert_eq!(conflict.operation(), "merge");
        assert_eq!(conflict.files(), ["k.keymap"]);
        assert_eq!(show_file(&dir, "HEAD", &keymap).unwrap(), "main\n");
        assert!(run(&["add", "k.keymap"]));
        assert!(interrupted_operation(&dir).unwrap().unwrap().files().is_empty());
        assert!(run(&["merge", "--abort"]));
        assert!(interrupted_operation(&dir).unwrap().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
