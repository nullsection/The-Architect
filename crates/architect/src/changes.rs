//! What changed in the code: reads `git diff`, and makes sense of the text.

use std::io::Read;
use std::path::Path;
use std::process::Stdio;

use crate::registry::{find_program, hidden};

/// Shown in full up to here.
const MAX_BYTES: usize = 4 << 20;
const MAX_NEW_FILE: u64 = 256 << 10;
const MAX_NEW_FILES: usize = 300;
/// What git compares with before the first commit.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// Everything in the folder's repository that is not committed, new files
/// included. Runs git, so call it off the UI thread.
pub fn read(folder: &Path) -> Result<String, String> {
    let top = git(folder, &["rev-parse", "--show-toplevel"]).map_err(|e| {
        match e.contains("not a git repository") {
            true => "This folder is not in a git repository, so changes cannot be shown".into(),
            false => e,
        }
    })?;
    let top = Path::new(top.trim_end());
    let since = match git(top, &["rev-parse", "--verify", "--quiet", "HEAD"]) {
        Ok(_) => "HEAD",
        Err(_) => EMPTY_TREE,
    };
    // Not through a viewer the user may have set up for the terminal.
    let mut text = git(
        top,
        &[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-color",
            since,
            "--",
        ],
    )?;
    let new = git(top, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    let new: Vec<&str> = new.split('\0').filter(|n| !n.is_empty()).collect();
    for name in new.iter().take(MAX_NEW_FILES) {
        text += &new_file(top, name);
    }
    if new.len() > MAX_NEW_FILES {
        let more = new.len() - MAX_NEW_FILES;
        text += &format!("diff --git a/… b/{more} more new files\n");
    }
    if text.len() > MAX_BYTES {
        let end = text.floor_char_boundary(MAX_BYTES);
        text.truncate(text[..end].rfind('\n').map_or(end, |n| n + 1));
        text += "diff --git a/… b/The rest is too long to show\n";
    }
    Ok(text)
}

fn git(folder: &Path, arguments: &[&str]) -> Result<String, String> {
    let git = find_program("git.exe", None).ok_or("git was not found")?;
    let mut child = hidden(&git)
        .arg("-C")
        .arg(folder)
        .args(["-c", "core.quotepath=false", "-c", "core.fsmonitor=false"])
        .args(arguments)
        // Or it could be in the way of the agent's own git commands.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("git: {e}"))?;
    let (Some(out), Some(mut errors)) = (child.stdout.take(), child.stderr.take()) else {
        return Err("git did not start".into());
    };
    // At the same time, or git could wait for one while this waits for the other.
    let problem = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = errors.read_to_end(&mut text);
        text
    });
    let mut text = Vec::new();
    let read = out.take(MAX_BYTES as u64 + 1).read_to_end(&mut text);
    let is_cut = text.len() > MAX_BYTES;
    if is_cut || read.is_err() {
        let _ = child.kill(); // the rest is not shown
    }
    let done = child.wait().map_err(|e| format!("git: {e}"))?;
    if done.success() || is_cut {
        Ok(String::from_utf8_lossy(&text).into_owned())
    } else {
        let problem = problem.join().unwrap_or_default();
        let problem = String::from_utf8_lossy(&problem);
        Err(problem.lines().next().unwrap_or("git failed").to_owned())
    }
}

/// A file git does not know yet, as git would show it once added.
fn new_file(top: &Path, name: &str) -> String {
    let head = format!("diff --git a/{name} b/{name}\nnew file mode 100644\n");
    let path = top.join(name);
    let small = path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= MAX_NEW_FILE);
    let mut bytes = Vec::new();
    let read =
        small && std::fs::File::open(&path).is_ok_and(|mut f| f.read_to_end(&mut bytes).is_ok());
    if !read || bytes.contains(&0) {
        return format!("{head}Binary files /dev/null and b/{name} differ\n");
    }
    let text = String::from_utf8_lossy(&bytes);
    let count = text.lines().count();
    let lines: String = text.lines().map(|l| format!("+{l}\n")).collect();
    format!("{head}--- /dev/null\n+++ b/{name}\n@@ -0,0 +1,{count} @@\n{lines}")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    File,
    /// The start of a part, with where it is.
    Part,
    Same,
    Added,
    Removed,
}
#[derive(Debug, PartialEq)]
pub struct Row {
    pub kind: Kind,
    pub text: String,
    /// The line's number before and after the change.
    pub old: Option<usize>,
    pub new: Option<usize>,
    /// Which of the files it belongs to.
    pub file: usize,
}
#[derive(Debug, Default, PartialEq)]
pub struct File {
    pub name: String,
    pub added: usize,
    pub removed: usize,
    /// Where it starts in the rows.
    pub row: usize,
}
#[derive(Debug, Default)]
pub struct Diff {
    pub rows: Vec<Row>,
    pub files: Vec<File>,
    /// The most characters in a line, and the highest line number.
    pub widest: usize,
    pub highest: usize,
}

impl Diff {
    /// Reads a unified diff, as made by git and most other tools.
    pub fn parse(text: &str) -> Self {
        let mut diff = Self::default();
        let (mut old, mut new) = (0, 0);
        // How many lines this part still has. What looks like a heading
        // within it is code.
        let (mut old_left, mut new_left) = (0, 0);
        // The file's heading was just read, and may get a better name.
        let mut heading = false;
        for line in text.lines() {
            // Every line of code has a mark, so without one the part was cut off.
            let is_code = line.is_empty() || line.starts_with(['+', '-', ' ', '\\']);
            if !is_code {
                (old_left, new_left) = (0, 0);
            }
            if old_left > 0 || new_left > 0 {
                let (kind, text) = match line.as_bytes().first() {
                    Some(b'+') => (Kind::Added, &line[1..]),
                    Some(b'-') => (Kind::Removed, &line[1..]),
                    Some(b' ') => (Kind::Same, &line[1..]),
                    Some(b'\\') => continue, // no newline at the end
                    // Some tools drop the mark of an empty line.
                    _ => (Kind::Same, line),
                };
                let (is_old, is_new) = (kind != Kind::Added, kind != Kind::Removed);
                let numbers = (is_old.then_some(old), is_new.then_some(new));
                old += usize::from(is_old);
                new += usize::from(is_new);
                old_left = usize::saturating_sub(old_left, is_old.into());
                new_left = usize::saturating_sub(new_left, is_new.into());
                if let Some(file) = diff.files.last_mut() {
                    file.added += usize::from(!is_old);
                    file.removed += usize::from(!is_new);
                }
                diff.push(kind, text, numbers);
            } else if let Some((from, to)) = part(line) {
                if diff.files.is_empty() {
                    diff.start("");
                }
                ((old, old_left), (new, new_left)) = (from, to);
                diff.push(Kind::Part, line, (None, None));
                heading = false;
            } else if let Some(names) = line.strip_prefix("diff --git ") {
                diff.start(names.rsplit_once(" b/").map_or(names, |(_, name)| name));
                heading = true;
            } else if let Some(name) = line.strip_prefix("--- ") {
                if !heading {
                    diff.start(clean(name));
                    heading = true;
                }
            } else if let Some(name) = line.strip_prefix("+++ ") {
                // A deleted file keeps its old name.
                if clean(name) != "/dev/null" {
                    diff.rename(clean(name));
                }
            } else {
                let state = [
                    ("new file", "new"),
                    ("deleted file", "deleted"),
                    ("rename from ", "renamed"),
                    ("Binary files ", "not text"),
                ];
                if let Some((_, state)) = state.iter().find(|(start, _)| line.starts_with(start)) {
                    if let Some(row) = diff.files.last().map(|f| f.row) {
                        let text = &mut diff.rows[row].text;
                        *text += if text.is_empty() { "" } else { ", " };
                        *text += state;
                    }
                }
            }
        }
        diff
    }

    fn start(&mut self, name: &str) {
        self.files.push(File {
            name: name.into(),
            row: self.rows.len(),
            ..Default::default()
        });
        self.push(Kind::File, "", (None, None));
    }
    fn rename(&mut self, name: &str) {
        if let Some(file) = self.files.last_mut() {
            file.name = name.into();
        }
    }
    fn push(&mut self, kind: Kind, text: &str, (old, new): (Option<usize>, Option<usize>)) {
        // A tab takes the room of four.
        let width = text.chars().count() + 3 * text.matches('\t').count();
        self.widest = self.widest.max(width);
        self.highest = self.highest.max(old.max(new).unwrap_or(0));
        self.rows.push(Row {
            kind,
            text: text.into(),
            old,
            new,
            file: self.files.len().saturating_sub(1),
        });
    }
}

/// Without the "a/" or "b/" git adds, or the time other tools do.
fn clean(name: &str) -> &str {
    let name = name.split('\t').next().unwrap_or_default();
    let own = name.strip_prefix("a/").or(name.strip_prefix("b/"));
    own.unwrap_or(name)
}

/// The first line and the number of lines, before and after, from a line such
/// as `@@ -10,4 +12,6 @@ fn main`.
fn part(line: &str) -> Option<((usize, usize), (usize, usize))> {
    let (old, new) = line.strip_prefix("@@ -")?.split_once(" +")?;
    let range = |text: &str| {
        let (start, count) = text.split_once(',').unwrap_or((text, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    Some((range(old)?, range(new.split_once(" @@")?.0)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_diff() {
        let text = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ b/src/a.rs\n\
            @@ -10,3 +10,4 @@ fn main() {\n same\n--- old\n+++ new\n+more\n same\n\\ No newline at end of file\n\
            diff --git a/x.png b/x.png\nnew file mode 100644\nBinary files /dev/null and b/x.png differ\n\
            diff --git a/gone b/gone\ndeleted file mode 100644\n--- a/gone\n+++ /dev/null\n@@ -1 +0,0 @@\n-bye\n";
        let diff = Diff::parse(text);
        let files: Vec<_> = diff
            .files
            .iter()
            .map(|f| (&*f.name, f.added, f.removed, &*diff.rows[f.row].text))
            .collect();
        assert_eq!(
            files,
            [
                ("src/a.rs", 2, 1, ""),
                ("x.png", 0, 0, "new, not text"),
                ("gone", 0, 1, "deleted")
            ]
        );
        // Code that looks like a heading is still code.
        let removed = &diff.rows[3];
        assert_eq!(
            (removed.kind, &*removed.text, removed.old),
            (Kind::Removed, "-- old", Some(11))
        );
        let last = &diff.rows[6];
        assert_eq!(
            (last.kind, last.old, last.new),
            (Kind::Same, Some(12), Some(13))
        );
    }

    #[test]
    fn a_huge_diff_is_cut() {
        let folder = std::env::temp_dir().join(format!("architect-huge-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        git(&folder, &["init", "-q"]).unwrap();
        std::fs::write(folder.join("big.txt"), "some text\n".repeat(MAX_BYTES / 8)).unwrap();
        git(&folder, &["add", "."]).unwrap();
        let text = read(&folder).unwrap();
        assert!(text.len() < MAX_BYTES + 100);
        let diff = Diff::parse(&text);
        assert_eq!(diff.files.len(), 2);
        assert!(diff.files[1].name.contains("too long"));
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn reads_what_other_tools_write() {
        let diff = Diff::parse("--- old.txt\t2026\n+++ new.txt\t2026\n@@ -1 +1 @@\n-a\n+b\n--- c\n+++ c\n@@ -1 +1 @@\n-a\n+b");
        let names: Vec<_> = diff.files.iter().map(|f| &*f.name).collect();
        assert_eq!(names, ["new.txt", "c"]);
        assert!(Diff::parse("hello").rows.is_empty());
    }

    #[test]
    fn finds_changes_in_a_repository() {
        let folder = std::env::temp_dir().join(format!("architect-changes-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        let inner = std::fs::canonicalize(folder.join("sub")).unwrap();
        let inner = Path::new(inner.to_str().unwrap().trim_start_matches(r"\\?\"));
        assert!(read(inner).unwrap_err().contains("not in a git repository"));
        git(&folder, &["init", "-q"]).unwrap();
        std::fs::write(folder.join("a.txt"), "one\ntwo\n").unwrap();
        let found = Diff::parse(&read(inner).unwrap());
        assert_eq!((&*found.files[0].name, found.files[0].added), ("a.txt", 2));
        git(&folder, &["add", "."]).unwrap();
        let identity = ["-c", "user.name=t", "-c", "user.email=t@example.com"];
        git(&folder, &[&identity[..], &["commit", "-qm", "x"]].concat()).unwrap();
        assert_eq!(read(inner).unwrap(), "");
        std::fs::write(folder.join("a.txt"), "one\n2\n").unwrap();
        std::fs::write(folder.join("sub/ünew.txt"), "x").unwrap();
        let found = Diff::parse(&read(inner).unwrap());
        let files: Vec<_> = found
            .files
            .iter()
            .map(|f| (&*f.name, f.added, f.removed))
            .collect();
        assert_eq!(files, [("a.txt", 1, 1), ("sub/ünew.txt", 1, 0)]);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
