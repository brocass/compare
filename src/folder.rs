use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering as AtomicOrdering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

pub const DEFAULT_TOLERANCE_SECS: u64 = 2;
const MAX_DEPTH: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Status {
    Same,
    LeftNewer,
    RightNewer,
    Different,
    LeftOrphan,
    RightOrphan,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Same => "Same",
            Status::LeftNewer => "Left newer",
            Status::RightNewer => "Right newer",
            Status::Different => "Different",
            Status::LeftOrphan => "Left only",
            Status::RightOrphan => "Right only",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum View {
    All,
    Differences,
    DifferencesNoOrphans,
    Same,
    Orphans,
    LeftNewer,
    RightNewer,
    LeftOrphans,
    RightOrphans,
}

#[allow(dead_code)]
impl View {
    pub const ALL: [View; 9] = [
        View::All,
        View::Differences,
        View::DifferencesNoOrphans,
        View::Same,
        View::Orphans,
        View::LeftNewer,
        View::RightNewer,
        View::LeftOrphans,
        View::RightOrphans,
    ];

    pub fn label(self) -> &'static str {
        match self {
            View::All => "Show All",
            View::Differences => "Show Differences",
            View::DifferencesNoOrphans => "Show Differences but No Orphans",
            View::Same => "Show Same",
            View::Orphans => "Show Orphans",
            View::LeftNewer => "Show Left Newer",
            View::RightNewer => "Show Right Newer",
            View::LeftOrphans => "Show Left Orphans",
            View::RightOrphans => "Show Right Orphans",
        }
    }

    fn matches(self, s: Status) -> bool {
        let orphan = matches!(s, Status::LeftOrphan | Status::RightOrphan);
        match self {
            View::All => true,
            View::Differences => s != Status::Same,
            View::DifferencesNoOrphans => s != Status::Same && !orphan,
            View::Same => s == Status::Same,
            View::Orphans => orphan,
            View::LeftNewer => s == Status::LeftNewer,
            View::RightNewer => s == Status::RightNewer,
            View::LeftOrphans => s == Status::LeftOrphan,
            View::RightOrphans => s == Status::RightOrphan,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Side {
    pub is_dir: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub rel: String,
}

/// Per-file content comparison state (only used when "Compare contents" is on).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Content {
    /// Quick tests differ; contents will not be read.
    NotNeeded,
    /// Queued for the background readers.
    Checking,
    /// Background readers finished.
    Equal,
    Differs,
}

#[derive(Clone, Debug)]
pub struct Node {
    pub rel: String,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub left: Option<Side>,
    pub right: Option<Side>,
    pub status: Status,
    pub child_diff: bool,
    pub visible: bool,
    /// False while a background scan has not resolved this row yet.
    /// The UI draws unresolved rows grey and folders hollow, like Beyond Compare.
    pub scanned: bool,
    /// Content-check state for file pairs when "Compare contents" is enabled.
    pub content: Content,
    /// Folder icon tints, mirroring Beyond Compare's two-tone folder colors.
    pub left_tint: Option<Status>,
    pub right_tint: Option<Status>,
}

impl Node {
    fn blank(rel: String, name: String, depth: usize, is_dir: bool) -> Self {
        Node {
            rel,
            name,
            depth,
            is_dir,
            left: None,
            right: None,
            status: Status::Same,
            child_diff: false,
            visible: false,
            scanned: false,
            content: Content::NotNeeded,
            left_tint: None,
            right_tint: None,
        }
    }
}

fn parent_rel(rel: &str) -> &str {
    rel.rsplit_once('/').map(|(p, _)| p).unwrap_or("")
}

#[derive(Clone, Debug)]
enum ScanEntry {
    Item {
        /// Alignment key (possibly case/stem folded), not the real path.
        key: String,
        rel: String,
        name: String,
        depth: usize,
        is_dir: bool,
        size: u64,
        modified: Option<SystemTime>,
    },
    DirDone {
        rel: String,
        /// The alignment key of the directory, so folded nodes find their
        /// listing-completed mark too.
        key: String,
    },
}

enum ScanMsg {
    Batch { side: bool, entries: Vec<ScanEntry> },
    SideDone { side: bool },
    /// A lazily spawned subtree scan batch finished.
    LazyDone,
    Replace { map: BTreeMap<String, Node> },
}

/// Walk one side incrementally. The UI drains these batches every frame, so
/// rows appear as grey outlines and turn their final color as each folder is read.
fn scan_side(
    root: PathBuf,
    masks: Masks,
    opts: CompareOpts,
    max_depth: usize,
    left: bool,
    tx: Sender<ScanMsg>,
    cancel: Arc<AtomicBool>,
) {
    scan_tree(&root, "", &masks, &opts, max_depth, left, &tx, &cancel);
    let _ = tx.send(ScanMsg::SideDone { side: left });
}

/// Walk one directory subtree, starting at `start_rel` ("" = the root).
fn scan_tree(
    root: &Path,
    start_rel: &str,
    masks: &Masks,
    opts: &CompareOpts,
    max_depth: usize,
    left: bool,
    tx: &Sender<ScanMsg>,
    cancel: &Arc<AtomicBool>,
) {
    let mut stack = vec![start_rel.to_string()];
    // Keys are unique per side; if folding collides two entries, keep the exact rel.
    let mut used: HashSet<String> = HashSet::new();
    // Directories whose key collided with an earlier entry keep their whole
    // subtree on exact keys, so their children stay under *them* instead of
    // merging into the case-variant sibling.
    let mut fallback_rels: HashSet<String> = HashSet::new();
    let mut batch: Vec<ScanEntry> = Vec::with_capacity(1024);
    while let Some(rel) = stack.pop() {
        if cancel.load(AtomicOrdering::Relaxed) {
            break;
        }
        let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(&rel) };
        let dir_key = if fallback_rels.contains(&rel) {
            rel.clone()
        } else {
            align_key(&rel, true, opts)
        };
        let Ok(read) = fs::read_dir(&dir) else {
            batch.push(ScanEntry::DirDone { rel: rel.clone(), key: dir_key });
            if batch.len() >= 1024 && tx.send(ScanMsg::Batch { side: left, entries: std::mem::take(&mut batch) }).is_err() {
                return;
            }
            continue;
        };
        let mut children = Vec::new();
        // Read the whole directory, then process entries in name order so the
        // scan and the progressive view are deterministic (like Beyond Compare).
        let mut entries: Vec<(String, std::fs::DirEntry)> = Vec::new();
        for e in read.flatten() {
            entries.push((e.file_name().to_string_lossy().to_string(), e));
        }
        entries.sort_by(|a, b| {
            a.0.to_lowercase()
                .cmp(&b.0.to_lowercase())
                .then_with(|| a.0.cmp(&b.0))
        });
        for (name, e) in entries {
            if cancel.load(AtomicOrdering::Relaxed) {
                break;
            }
            // dirent file type is free; only stat when size/mtime are needed or
            // a symlink must be followed.
            let ft = match e.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            let is_dir = if ft.is_symlink() {
                match fs::metadata(e.path()) {
                    Ok(m) => m.is_dir(),
                    Err(_) => continue,
                }
            } else {
                ft.is_dir()
            };
            if is_dir {
                if !masks.dir_ok(&name) {
                    continue;
                }
            } else if !masks.file_ok(&name) {
                continue;
            }
            let (size, modified) = if is_dir {
                (0, None)
            } else if ft.is_symlink() {
                match fs::metadata(e.path()) {
                    Ok(m) => (m.len(), m.modified().ok()),
                    Err(_) => continue,
                }
            } else {
                match e.metadata() {
                    Ok(m) => (m.len(), m.modified().ok()),
                    Err(_) => continue,
                }
            };
            let child = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
            let depth = child.matches('/').count();
            let in_fallback = fallback_rels.contains(&rel);
            let key = if in_fallback {
                // Inside a collided directory: exact keys keep this subtree
                // separate from the case-variant sibling.
                let k = child.clone();
                used.insert(k.clone());
                if is_dir {
                    fallback_rels.insert(k.clone());
                }
                k
            } else {
                let folded = align_key(&child, is_dir, opts);
                if used.insert(folded.clone()) {
                    folded
                } else {
                    // Collision with an earlier entry on this side: fall back to
                    // the exact path; directories keep their subtree separate.
                    let k = child.clone();
                    used.insert(k.clone());
                    if is_dir {
                        fallback_rels.insert(k.clone());
                    }
                    k
                }
            };
            batch.push(ScanEntry::Item {
                key,
                rel: child.clone(),
                name,
                depth,
                is_dir,
                size,
                modified,
            });
            if is_dir && depth < max_depth {
                children.push(child);
            }
            if batch.len() >= 1024 && tx.send(ScanMsg::Batch { side: left, entries: std::mem::take(&mut batch) }).is_err() {
                return;
            }
        }
        batch.push(ScanEntry::DirDone { rel: rel.clone(), key: dir_key });
        if batch.len() >= 1024 && tx.send(ScanMsg::Batch { side: left, entries: std::mem::take(&mut batch) }).is_err() {
            return;
        }
        // Subtrees are visited depth-first in sorted order: push reversed so
        // the pop order matches the display order.
        children.reverse();
        stack.extend(children);
    }
    if !batch.is_empty() {
        let _ = tx.send(ScanMsg::Batch { side: left, entries: batch });
    }
}

/// Scan several directory subtrees sequentially (lazy-mode expansions).
/// Sends exactly one `LazyDone` message when every job has finished.
fn scan_subtrees(
    jobs: Vec<(PathBuf, String, bool)>,
    masks: Masks,
    opts: CompareOpts,
    tx: Sender<ScanMsg>,
    cancel: Arc<AtomicBool>,
) {
    for (root, rel, left) in jobs {
        if cancel.load(AtomicOrdering::Relaxed) {
            break;
        }
        scan_tree(&root, &rel, &masks, &opts, MAX_DEPTH, left, &tx, &cancel);
    }
    let _ = tx.send(ScanMsg::LazyDone);
}

/// Flat view needs both sides before names can be aligned, so it is computed in
/// one background batch instead of streamed.
fn scan_flat_job(
    lroot: PathBuf,
    rroot: PathBuf,
    masks: Masks,
    opts: CompareOpts,
    tx: Sender<ScanMsg>,
    cancel: Arc<AtomicBool>,
) {
    let mut map = BTreeMap::new();
    scan_flat(&lroot, "", &masks, &opts, &mut map, true);
    if cancel.load(AtomicOrdering::Relaxed) {
        return;
    }
    scan_flat(&rroot, "", &masks, &opts, &mut map, false);
    if cancel.load(AtomicOrdering::Relaxed) {
        return;
    }
    compare_all(&mut map, &lroot, &rroot, &opts);
    for n in map.values_mut() {
        n.scanned = true;
        let (lt, rt) = tint_from_status(n.status);
        n.left_tint = lt;
        n.right_tint = rt;
    }
    let _ = tx.send(ScanMsg::Replace { map });
}

/// Which colors a Beyond Compare folder icon should show for a given status.
fn tint_from_status(status: Status) -> (Option<Status>, Option<Status>) {
    match status {
        Status::Same => (None, None),
        Status::LeftNewer => (Some(Status::LeftNewer), Some(Status::LeftNewer)),
        Status::RightNewer => (Some(Status::RightNewer), Some(Status::RightNewer)),
        Status::Different => (Some(Status::Different), Some(Status::Different)),
        Status::LeftOrphan => (Some(Status::LeftOrphan), None),
        Status::RightOrphan => (None, Some(Status::RightOrphan)),
    }
}

#[derive(Clone, Copy)]
pub struct CompareOpts {
    pub size: bool,
    pub time: bool,
    pub contents: bool,
    pub override_quick: bool,
    pub tolerance_secs: u64,
    /// true = filenames must match case exactly (Beyond Compare: "Compare filename case").
    pub filename_case: bool,
    /// true = align files with the same stem but a different extension.
    pub align_ext: bool,
    /// Folder handling: scan the whole tree in the background (false = lazily on expand).
    pub background_scan: bool,
    /// Folder handling: also scan top-level folders that exist on only one side.
    pub scan_orphan_top: bool,
    /// Folder handling: expand subfolders when a session loads.
    pub expand_on_load: bool,
    /// Folder handling: expand only subfolders with differences.
    pub expand_only_diff: bool,
}

impl Default for CompareOpts {
    fn default() -> Self {
        CompareOpts {
            size: true,
            time: true,
            contents: false,
            override_quick: true,
            tolerance_secs: DEFAULT_TOLERANCE_SECS,
            filename_case: false,
            align_ext: false,
            background_scan: true,
            scan_orphan_top: false,
            expand_on_load: false,
            expand_only_diff: false,
        }
    }
}

/// Map key used to align an entry with its counterpart on the other side.
/// Case folding and stem folding (different extensions) are applied here.
fn align_key(rel: &str, is_dir: bool, opts: &CompareOpts) -> String {
    let folded = if opts.filename_case { rel.to_string() } else { rel.to_lowercase() };
    if is_dir || !opts.align_ext {
        return folded;
    }
    let (parent, file) = match folded.rsplit_once('/') {
        Some((p, f)) => (p, f),
        None => ("", folded.as_str()),
    };
    // Fold to the stem, but only when there is a real "name.ext" split
    // (".gitignore" and "file" keep their whole name).
    let stem = match file.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() && !ext.is_empty() => stem,
        _ => file,
    };
    if parent.is_empty() {
        stem.to_string()
    } else {
        format!("{parent}/{stem}")
    }
}

#[derive(Default, Clone)]
pub struct Masks {
    include: Vec<String>,
    exclude: Vec<String>,
    dir_exclude: Vec<String>,
}

pub fn parse_masks(text: &str) -> Masks {
    let mut m = Masks::default();
    for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (neg, body) = match part.strip_prefix('-') {
            Some(b) => (true, b),
            None => (false, part),
        };
        if let Some(folder) = body.strip_suffix('\\').or_else(|| body.strip_suffix('/')) {
            if neg {
                m.dir_exclude.push(folder.to_string());
            }
            continue;
        }
        if neg {
            m.exclude.push(body.to_string());
        } else {
            m.include.push(body.to_string());
        }
    }
    m
}

impl Masks {
    fn file_ok(&self, name: &str) -> bool {
        if !self.include.is_empty() && !self.include.iter().any(|p| mask_match(p, name)) {
            return false;
        }
        !self.exclude.iter().any(|p| mask_match(p, name))
    }

    fn dir_ok(&self, name: &str) -> bool {
        !self.dir_exclude.iter().any(|p| mask_match(p, name))
    }
}

fn mask_match(pat: &str, name: &str) -> bool {
    if pat == "*.*" || pat == "*" {
        return true;
    }
    let p: Vec<char> = pat.to_lowercase().chars().collect();
    let no_dot = p.last() == Some(&'.');
    let mut n = name.to_lowercase();
    if no_dot && !n.contains('.') {
        n.push('.');
    }
    let s: Vec<char> = n.chars().collect();
    wild(&p, &s, no_dot)
}

fn wild(p: &[char], s: &[char], no_dot: bool) -> bool {
    match p.first() {
        None => s.is_empty(),
        Some('*') => {
            let mut i = 0;
            loop {
                if wild(&p[1..], &s[i..], no_dot) {
                    return true;
                }
                if i >= s.len() || (no_dot && s[i] == '.') {
                    return false;
                }
                i += 1;
            }
        }
        Some('?') => {
            !s.is_empty() && !(no_dot && s[0] == '.') && wild(&p[1..], &s[1..], no_dot)
        }
        Some('[') => {
            let neg = p.get(1) == Some(&'!');
            let start = if neg { 2 } else { 1 };
            let close = p.iter().enumerate().skip(start + 1).find(|(_, &c)| c == ']').map(|(i, _)| i);
            match close {
                Some(close) => {
                    !s.is_empty()
                        && in_set(&p[start..close], s[0]) != neg
                        && wild(&p[close + 1..], &s[1..], no_dot)
                }
                None => !s.is_empty() && s[0] == '[' && wild(&p[1..], &s[1..], no_dot),
            }
        }
        Some(&c) => !s.is_empty() && s[0] == c && wild(&p[1..], &s[1..], no_dot),
    }
}

fn in_set(set: &[char], c: char) -> bool {
    let mut i = 0;
    while i < set.len() {
        if i + 2 < set.len() && set[i + 1] == '-' {
            if set[i] <= c && c <= set[i + 2] {
                return true;
            }
            i += 3;
        } else {
            if set[i] == c {
                return true;
            }
            i += 1;
        }
    }
    false
}

pub fn clean_path(text: &str) -> PathBuf {
    let mut t = text.trim();
    if t.len() >= 2 && (t.starts_with('"') && t.ends_with('"') || t.starts_with('\'') && t.ends_with('\'')) {
        t = &t[1..t.len() - 1];
    }
    let t = t.strip_prefix("file://").unwrap_or(t).trim();
    if let Some(rest) = t.strip_prefix("~/").or_else(|| if t == "~" { Some("") } else { None }) {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home).join(rest);
        }
    }
    PathBuf::from(t)
}

/// Resolve a path whose case does not match the filesystem by walking its
/// components and matching each level case-insensitively (like Beyond Compare).
pub fn resolve_path_ci(path: &Path) -> Option<PathBuf> {
    if fs::metadata(path).is_ok() {
        return Some(path.to_path_buf());
    }
    let mut resolved = PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::Prefix(_) | std::path::Component::RootDir => {
                resolved.push(comp.as_os_str());
                continue;
            }
            std::path::Component::CurDir => continue,
            std::path::Component::ParentDir | std::path::Component::Normal(_) => {}
        }
        let name = comp.as_os_str().to_string_lossy().to_string();
        if name == ".." {
            resolved.push("..");
            continue;
        }
        let candidate = resolved.join(&name);
        if fs::metadata(&candidate).is_ok() {
            resolved = candidate;
            continue;
        }
        // Case-insensitive match within this directory level.
        let matched = fs::read_dir(&resolved).ok()?.find(|entry| {
            entry
                .as_ref()
                .ok()
                .map(|e| e.file_name().to_string_lossy().to_lowercase() == name.to_lowercase())
                .unwrap_or(false)
        })?;
        resolved = resolved.join(matched.as_ref().unwrap().file_name());
    }
    Some(resolved)
}

fn scan_flat(
    root: &Path,
    rel: &str,
    masks: &Masks,
    opts: &CompareOpts,
    map: &mut BTreeMap<String, Node>,
    left: bool,
) {
    let dir = if rel.is_empty() { root.to_path_buf() } else { root.join(rel) };
    let Ok(read) = fs::read_dir(&dir) else {
        return;
    };
    for e in read.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let Ok(meta) = fs::metadata(e.path()).or_else(|_| e.metadata()) else {
            continue;
        };
        let child = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        if meta.is_dir() {
            if masks.dir_ok(&name) && child.matches('/').count() < MAX_DEPTH {
                scan_flat(root, &child, masks, opts, map, left);
            }
            continue;
        }
        if !masks.file_ok(&name) {
            continue;
        }
        let side = Side {
            is_dir: false,
            size: meta.len(),
            modified: meta.modified().ok(),
            rel: child.clone(),
        };
        let key = align_key(&name, false, opts);
        let taken = match map.get(&key) {
            Some(n) => (left && n.left.is_some()) || (!left && n.right.is_some()),
            None => false,
        };
        let key = if taken { child.clone() } else { key };
        let node = map.entry(key.clone()).or_insert_with(|| Node::blank(key.clone(), name.clone(), 0, false));
        if left {
            node.left = Some(side);
        } else {
            node.right = Some(side);
        }
    }
}

fn fill(r: &mut impl Read, buf: &mut [u8]) -> io::Result<usize> {
    let mut n = 0;
    while n < buf.len() {
        let k = r.read(&mut buf[n..])?;
        if k == 0 {
            break;
        }
        n += k;
    }
    Ok(n)
}

fn files_equal(a: &Path, b: &Path) -> bool {
    let (Ok(fa), Ok(fb)) = (File::open(a), File::open(b)) else {
        return false;
    };
    let (mut fa, mut fb) = (fa, fb);
    let mut ba = vec![0u8; 65536];
    let mut bb = vec![0u8; 65536];
    loop {
        let na = match fill(&mut fa, &mut ba) {
            Ok(n) => n,
            Err(_) => return false,
        };
        let nb = match fill(&mut fb, &mut bb) {
            Ok(n) => n,
            Err(_) => return false,
        };
        if na != nb || ba[..na] != bb[..nb] {
            return false;
        }
        if na == 0 {
            return true;
        }
    }
}

/// Quick comparison (size + timestamps) without reading file contents.
/// Returns Some(status) when the quick tests differ, None when they match.
fn quick_status(l: &Side, r: &Side, o: &CompareOpts) -> Option<Status> {
    let size_diff = o.size && l.size != r.size;
    let newer = if o.time {
        match (l.modified, r.modified) {
            (Some(a), Some(b)) => {
                let tol = Duration::from_secs(o.tolerance_secs);
                if a > b + tol {
                    Some(true)
                } else if b > a + tol {
                    Some(false)
                } else {
                    None
                }
            }
            _ => None,
        }
    } else {
        None
    };
    if size_diff || newer.is_some() {
        Some(match newer {
            Some(true) => Status::LeftNewer,
            Some(false) => Status::RightNewer,
            None => Status::Different,
        })
    } else {
        None
    }
}

fn file_status(l: &Side, r: &Side, lp: &Path, rp: &Path, o: &CompareOpts) -> Status {
    match quick_status(l, r, o) {
        Some(st) => st,
        None => {
            if o.contents {
                if l.size == r.size && files_equal(lp, rp) {
                    Status::Same
                } else {
                    Status::Different
                }
            } else {
                Status::Same
            }
        }
    }
}

/// Background reader: compares queued file pairs without blocking the UI.
/// Several workers share one job queue.
fn content_worker(
    rx: Arc<Mutex<Receiver<(String, PathBuf, PathBuf)>>>,
    tx: Sender<(String, bool)>,
    cancel: Arc<AtomicBool>,
) {
    loop {
        let job = rx.lock().ok().and_then(|q| q.recv().ok());
        let Some((key, lp, rp)) = job else { break };
        if cancel.load(AtomicOrdering::Relaxed) {
            break;
        }
        let equal = lp == rp || files_equal(&lp, &rp);
        if tx.send((key, equal)).is_err() {
            break;
        }
    }
}

fn compare_all(map: &mut BTreeMap<String, Node>, lroot: &Path, rroot: &Path, o: &CompareOpts) {
    let keys: Vec<String> = map.keys().cloned().collect();
    for k in &keys {
        let n = map.get_mut(k).unwrap();
        n.child_diff = false;
        n.visible = false;
        n.status = match (&n.left, &n.right) {
            (Some(_), None) => Status::LeftOrphan,
            (None, Some(_)) => Status::RightOrphan,
            (Some(l), Some(r)) if l.is_dir && r.is_dir => Status::Same,
            (Some(l), Some(_)) if l.is_dir != n.right.as_ref().unwrap().is_dir => Status::Different,
            (Some(l), Some(r)) => {
                file_status(l, r, &lroot.join(&l.rel), &rroot.join(&r.rel), o)
            }
            (None, None) => Status::Same,
        };
    }

    let diff_rels: Vec<String> = map
        .values()
        .filter(|n| n.status != Status::Same)
        .map(|n| n.rel.clone())
        .collect();
    for rel in &diff_rels {
        let mut r = rel.as_str();
        while let Some((p, _)) = r.rsplit_once('/') {
            if let Some(pn) = map.get_mut(p) {
                pn.child_diff = true;
            }
            r = p;
        }
    }

    for k in &keys {
        let n = map.get_mut(k).unwrap();
        if n.is_dir {
            n.status = match (&n.left, &n.right) {
                (Some(_), None) => Status::LeftOrphan,
                (None, Some(_)) => Status::RightOrphan,
                _ => {
                    if n.child_diff {
                        Status::Different
                    } else {
                        Status::Same
                    }
                }
            };
        }
    }
}

fn apply_view(map: &mut BTreeMap<String, Node>, view: View, always_folders: bool) {
    let matching: Vec<String> = map
        .values()
        .filter(|n| view.matches(n.status) && (!n.is_dir || n.status != Status::Same))
        .map(|n| n.rel.clone())
        .collect();
    let all = view == View::All;
    for n in map.values_mut() {
        n.visible = all || (always_folders && n.is_dir);
    }
    for rel in &matching {
        if let Some(n) = map.get_mut(rel) {
            n.visible = true;
        }
        let mut r = rel.as_str();
        while let Some((p, _)) = r.rsplit_once('/') {
            if let Some(pn) = map.get_mut(p) {
                pn.visible = true;
            }
            r = p;
        }
    }
}

fn key_cmp(a: &Node, b: &Node, col: usize) -> Ordering {
    match col {
        0 => a.left.as_ref().map(|s| s.size).cmp(&b.left.as_ref().map(|s| s.size)),
        1 => a
            .left
            .as_ref()
            .and_then(|s| s.modified)
            .cmp(&b.left.as_ref().and_then(|s| s.modified)),
        3 => (a.status as u8).cmp(&(b.status as u8)),
        4 => a.right.as_ref().map(|s| s.size).cmp(&b.right.as_ref().map(|s| s.size)),
        5 => a
            .right
            .as_ref()
            .and_then(|s| s.modified)
            .cmp(&b.right.as_ref().and_then(|s| s.modified)),
        6 => match (&a.right, &b.right) {
            (Some(x), Some(y)) => x.rel.to_lowercase().cmp(&y.rel.to_lowercase()),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => Ordering::Equal,
        },
        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
    }
}

fn tree_order(
    map: &BTreeMap<String, Node>,
    col: usize,
    asc: bool,
    flat: bool,
    collapsed: &HashSet<String>,
) -> Vec<Node> {
    let mut kids: BTreeMap<String, Vec<&Node>> = BTreeMap::new();
    for n in map.values() {
        let parent = if flat { "" } else { n.rel.rsplit_once('/').map(|(p, _)| p).unwrap_or("") };
        kids.entry(parent.to_string()).or_default().push(n);
    }
    for v in kids.values_mut() {
        v.sort_by(|a, b| {
            b.is_dir.cmp(&a.is_dir).then_with(|| {
                let o = key_cmp(a, b, col);
                let o = if asc { o } else { o.reverse() };
                o.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            })
        });
    }
    let mut out = Vec::new();
    fn walk(parent: &str, kids: &BTreeMap<String, Vec<&Node>>, collapsed: &HashSet<String>, out: &mut Vec<Node>) {
        if let Some(list) = kids.get(parent) {
            for n in list {
                out.push((*n).clone());
                if n.is_dir && !collapsed.contains(&n.rel) {
                    walk(&n.rel, kids, collapsed, out);
                }
            }
        }
    }
    walk("", &kids, collapsed, &mut out);
    out
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(dead_code)]
pub enum Preset {
    UpdateLeft,
    UpdateRight,
    UpdateBoth,
    MirrorLeft,
    MirrorRight,
}

#[allow(dead_code)]
impl Preset {
    pub const ALL: [Preset; 5] = [
        Preset::UpdateLeft,
        Preset::UpdateRight,
        Preset::UpdateBoth,
        Preset::MirrorLeft,
        Preset::MirrorRight,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Preset::UpdateLeft => "Update Left",
            Preset::UpdateRight => "Update Right",
            Preset::UpdateBoth => "Update Both",
            Preset::MirrorLeft => "Mirror to Left",
            Preset::MirrorRight => "Mirror to Right",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpKind {
    Copy { to_left: bool },
    Delete { left: bool },
}

#[derive(Clone, Debug)]
pub struct Op {
    pub src: String,
    pub dst: String,
    pub is_dir: bool,
    pub kind: OpKind,
    pub included: bool,
}

impl Op {
    pub fn describe(&self) -> String {
        let what = if self.is_dir { "folder" } else { "file" };
        match self.kind {
            OpKind::Copy { to_left } => format!(
                "Copy {what} to {}: {}",
                if to_left { "left" } else { "right" },
                self.dst
            ),
            OpKind::Delete { left } => format!(
                "Delete {what} on {}: {}",
                if left { "left" } else { "right" },
                self.src
            ),
        }
    }
}

fn copy_rels(n: &Node, to_left: bool) -> (String, String) {
    let (from, to) = if to_left { (&n.right, &n.left) } else { (&n.left, &n.right) };
    let src = from.as_ref().map(|s| s.rel.clone()).unwrap_or_else(|| n.rel.clone());
    let dst = to.as_ref().map(|s| s.rel.clone()).unwrap_or_else(|| src.clone());
    (src, dst)
}

fn delete_rel(n: &Node, left: bool) -> String {
    let side = if left { &n.left } else { &n.right };
    side.as_ref().map(|s| s.rel.clone()).unwrap_or_else(|| n.rel.clone())
}

fn under(rel: &str, parents: &[String]) -> bool {
    parents.iter().any(|p| rel.len() > p.len() && rel.starts_with(p.as_str()) && rel.as_bytes()[p.len()] == b'/')
}

pub fn plan_sync(nodes: &[Node], p: Preset) -> Vec<Op> {
    let mut ops = Vec::new();
    let mut done_dirs: Vec<String> = Vec::new();
    for n in nodes {
        if under(&n.rel, &done_dirs) {
            continue;
        }
        let copy = |to_left: bool| {
            let (src, dst) = copy_rels(n, to_left);
            Op { src, dst, is_dir: n.is_dir, kind: OpKind::Copy { to_left }, included: true }
        };
        let del = |left: bool| {
            let src = delete_rel(n, left);
            Op { dst: src.clone(), src, is_dir: n.is_dir, kind: OpKind::Delete { left }, included: true }
        };
        let mut add: Vec<Op> = Vec::new();
        use Status::*;
        match p {
            Preset::UpdateLeft => {
                if matches!(n.status, RightNewer | RightOrphan) {
                    add.push(copy(true));
                }
            }
            Preset::UpdateRight => {
                if matches!(n.status, LeftNewer | LeftOrphan) {
                    add.push(copy(false));
                }
            }
            Preset::UpdateBoth => {
                if matches!(n.status, LeftNewer | LeftOrphan) {
                    add.push(copy(false));
                } else if matches!(n.status, RightNewer | RightOrphan) {
                    add.push(copy(true));
                }
            }
            Preset::MirrorLeft => match n.status {
                LeftOrphan => add.push(del(true)),
                RightOrphan => add.push(copy(true)),
                Different | LeftNewer | RightNewer if !n.is_dir => add.push(copy(true)),
                _ => {}
            },
            Preset::MirrorRight => match n.status {
                RightOrphan => add.push(del(false)),
                LeftOrphan => add.push(copy(false)),
                Different | LeftNewer | RightNewer if !n.is_dir => add.push(copy(false)),
                _ => {}
            },
        }
        if n.is_dir && !add.is_empty() {
            done_dirs.push(n.rel.clone());
        }
        ops.extend(add);
    }
    ops
}

/// Expand a selected folder into operations for the rows matching the active
/// view filter, so "Differences" view + Copy only touches the differences.
///
/// Folders that exist on both sides are only descended into (never copied as a
/// whole), so the op list shows exactly the differing files. A folder missing
/// entirely on the destination side is one big difference and is emitted as a
/// single recursive copy op. Works regardless of whether the folder is
/// collapsed in the view.
fn expand_selected(nodes: &[&Node], rel: &str, kind: OpKind, out: &mut Vec<Op>, emitted: &mut HashSet<String>) {
    let mut dirs = vec![rel.to_string()];
    let mut i = 0;
    while i < dirs.len() {
        let parent = dirs[i].clone();
        i += 1;
        let child_prefix = format!("{parent}/");
        for n in nodes {
            let child_rel = n.rel.as_str();
            if !child_rel.starts_with(&child_prefix)
                || child_rel[child_prefix.len()..].contains('/')
            {
                continue;
            }
            if n.is_dir {
                // A folder that is entirely missing on the other side is one
                // big difference for this operation: copy it wholesale, or
                // delete it wholesale (recursively).
                let whole_op = match kind {
                    OpKind::Copy { to_left } => {
                        if to_left {
                            n.left.is_none()
                        } else {
                            n.right.is_none()
                        }
                    }
                    OpKind::Delete { left } => {
                        if left {
                            n.right.is_none()
                        } else {
                            n.left.is_none()
                        }
                    }
                };
                if whole_op {
                    emit_op(n, kind, out, emitted);
                } else {
                    // Exists on both sides: descend, only the differing files
                    // inside get their own ops.
                    dirs.push(n.rel.clone());
                }
            } else if n.visible {
                emit_op(n, kind, out, emitted);
            }
        }
    }
}

/// Emit the operation for one node, deduplicated by its source path.
fn emit_op(n: &Node, kind: OpKind, out: &mut Vec<Op>, emitted: &mut HashSet<String>) {
    let ok = match kind {
        OpKind::Copy { to_left } => {
            if to_left {
                n.right.is_some()
            } else {
                n.left.is_some()
            }
        }
        OpKind::Delete { left } => {
            if left {
                n.left.is_some()
            } else {
                n.right.is_some()
            }
        }
    };
    if !ok {
        return;
    }
    let (src, dst) = match kind {
        OpKind::Copy { to_left } => copy_rels(n, to_left),
        OpKind::Delete { left } => {
            let s = delete_rel(n, left);
            (s.clone(), s)
        }
    };
    if !emitted.insert(format!("{kind:?}:{src}")) {
        return;
    }
    out.push(Op { src, dst, is_dir: n.is_dir, kind, included: true });
}

pub fn plan_selected(nodes: &[&Node], selected: &HashSet<String>, kind: OpKind) -> Vec<Op> {
    let mut ops = Vec::new();
    let mut done_dirs: Vec<String> = Vec::new();
    let mut emitted: HashSet<String> = HashSet::new();
    for n in nodes {
        if !selected.contains(&n.rel) || under(&n.rel, &done_dirs) {
            continue;
        }
        if n.is_dir {
            // A folder that is entirely missing on the other side is one big
            // difference: a single op (recursive copy or delete) covers
            // everything in it.
            let whole_op = match kind {
                OpKind::Copy { to_left } => {
                    if to_left {
                        n.left.is_none()
                    } else {
                        n.right.is_none()
                    }
                }
                OpKind::Delete { left } => {
                    if left {
                        n.right.is_none()
                    } else {
                        n.left.is_none()
                    }
                }
            };
            if whole_op {
                emit_op(n, kind, &mut ops, &mut emitted);
                done_dirs.push(n.rel.clone());
                continue;
            }
            // Differences-aware expansion: only the rows the view currently
            // shows (in Differences view: only what actually differs).
            expand_selected(nodes, &n.rel, kind, &mut ops, &mut emitted);
            done_dirs.push(n.rel.clone());
            continue;
        }
        emit_op(n, kind, &mut ops, &mut emitted);
    }
    ops
}

fn copy_path(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::metadata(src)?;
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for e in fs::read_dir(src)?.flatten() {
            copy_path(&e.path(), &dst.join(e.file_name()))?;
        }
    } else {
        if let Some(p) = dst.parent() {
            fs::create_dir_all(p)?;
        }
        fs::copy(src, dst)?;
        if let Ok(t) = meta.modified() {
            if let Ok(f) = fs::OpenOptions::new().write(true).open(dst) {
                let _ = f.set_modified(t);
            }
        }
    }
    Ok(())
}

pub fn apply_ops(ops: &[Op], lroot: &Path, rroot: &Path) -> (usize, Vec<String>) {
    let mut done = 0;
    let mut errors = Vec::new();
    for op in ops.iter().filter(|o| o.included) {
        let res = match op.kind {
            OpKind::Copy { to_left } => {
                let (from, to) = if to_left { (rroot, lroot) } else { (lroot, rroot) };
                copy_path(&from.join(&op.src), &to.join(&op.dst))
            }
            OpKind::Delete { left } => {
                let target: PathBuf = if left { lroot.join(&op.src) } else { rroot.join(&op.src) };
                if op.is_dir {
                    fs::remove_dir_all(&target)
                } else {
                    fs::remove_file(&target)
                }
            }
        };
        match res {
            Ok(()) => done += 1,
            Err(e) => errors.push(format!("{}: {}", op.dst, e)),
        }
    }
    (done, errors)
}

pub struct FolderSession {
    pub left: String,
    pub right: String,
    pub masks_text: String,
    pub opts: CompareOpts,
    pub view: View,
    pub sort_col: usize,
    pub sort_asc: bool,
    pub preset: Preset,
    pub selected: HashSet<String>,
    pub ops: Vec<Op>,
    pub ops_title: String,
    pub show_ops: bool,
    pub message: String,
    pub log: Vec<String>,
    pub flat: bool,
    pub always_folders: bool,
    pub collapsed: HashSet<String>,
    /// Free-form session description shown in Session Settings → Specs.
    pub description: String,
    /// Locked sessions refuse sync/copy/delete operations and path edits.
    pub locked: bool,
    /// Last clicked row (anchor for Shift+click range selection).
    pub last_clicked: Option<String>,
    /// Type-ahead jump string (folder view keyboard navigation).
    pub typeahead: String,
    /// When the last type-ahead character was typed (1 s resets it).
    pub typeahead_at: Option<Instant>,
    map: BTreeMap<String, Node>,
    pub order: Vec<Node>,
    pub compared: bool,
    pub notice: String,

    scan_rxs: Vec<Receiver<ScanMsg>>,
    scan_cancel: Option<Arc<AtomicBool>>,
    /// Rel paths whose directory listing has completed, per side (left = true).
    dir_done: HashSet<(bool, String)>,
    pub scanning: bool,
    pub scan_entries: [usize; 2],
    pub scan_side_done: [bool; 2],
    /// Lazy mode: only the top level is scanned up front; folders are read on expand.
    lazy: bool,
    /// Lazy mode: the initial top-level pass has completed.
    top_done: bool,
    /// Lazy mode: number of on-demand subtree scans still running.
    lazy_pending: usize,
    /// Full-mode scan completed (so completion is not re-run for content results).
    full_done: bool,
    /// Background content readers ("Compare contents"): request and result queues.
    content_tx: Option<Sender<(String, PathBuf, PathBuf)>>,
    content_rx: Option<Receiver<(String, bool)>>,
    /// Running sync/copy/delete operations (executed off the UI thread).
    ops_running: Option<Receiver<(usize, Vec<String>, Vec<Op>)>>,
    /// Throttles the per-frame view rebuild during a scan.
    last_ui_refresh: Option<Instant>,
    /// Cached summary numbers so the status bar is not O(n) every frame.
    pub side_totals_cache: [(usize, u64); 2],
    pub counts_cache: [usize; 6],
}

impl FolderSession {
    pub fn new(left: String, right: String) -> Self {
        FolderSession {
            left,
            right,
            masks_text: "*.*".to_string(),
            opts: CompareOpts::default(),
            view: View::All,
            sort_col: 2,
            sort_asc: true,
            preset: Preset::UpdateRight,
            selected: HashSet::new(),
            ops: Vec::new(),
            ops_title: String::new(),
            show_ops: false,
            message: String::new(),
            log: Vec::new(),
            flat: false,
            always_folders: false,
            collapsed: HashSet::new(),
            description: String::new(),
            locked: false,
            last_clicked: None,
            typeahead: String::new(),
            typeahead_at: None,
            map: BTreeMap::new(),
            order: Vec::new(),
            compared: false,
            notice: String::new(),
            scan_rxs: Vec::new(),
            scan_cancel: None,
            dir_done: HashSet::new(),
            scanning: false,
            scan_entries: [0, 0],
            scan_side_done: [false, false],
            lazy: false,
            top_done: false,
            lazy_pending: 0,
            full_done: false,
            content_tx: None,
            content_rx: None,
            ops_running: None,
            last_ui_refresh: None,
            side_totals_cache: [(0, 0), (0, 0)],
            counts_cache: [0; 6],
        }
    }

    pub fn say(&mut self, text: impl Into<String>) {
        let t = text.into();
        self.log.push(t.clone());
        self.message = t;
    }

    fn cancel_scan(&mut self) {
        if let Some(flag) = &self.scan_cancel {
            flag.store(true, AtomicOrdering::Relaxed);
        }
        self.scan_rxs.clear();
        self.scan_cancel = None;
        self.scanning = false;
        // Stop the background content readers too.
        self.content_tx = None;
        self.content_rx = None;
    }

    /// Stop the running background scan, keeping what has arrived so far.
    pub fn stop(&mut self) {
        if self.scanning {
            self.cancel_scan();
            self.lazy_pending = 0;
            self.say("Scan stopped. Press Refresh to rescan.");
        }
    }

    /// Empty this session: paths, results and description are reset.
    pub fn clear(&mut self) {
        self.cancel_scan();
        self.map.clear();
        self.order.clear();
        self.selected.clear();
        self.compared = false;
        self.scanning = false;
        self.notice.clear();
        self.left.clear();
        self.right.clear();
        self.description.clear();
        self.locked = false;
        self.say("Session cleared.");
    }

    /// Lazy mode: apply the "Expand subfolders when loading session" options.
    fn apply_expand_on_load(&mut self) {
        if self.opts.expand_on_load {
            if self.opts.expand_only_diff {
                let collapsed: HashSet<String> = self
                    .dir_rels()
                    .into_iter()
                    .filter(|r| !self.map.get(r).map_or(false, |n| n.child_diff))
                    .collect();
                self.collapsed = collapsed;
            } else {
                self.collapsed.clear();
            }
        } else {
            self.collapsed = self.dir_rels().into_iter().collect();
        }
    }

    /// Spawn a background sequential scan over the given subtree jobs.
    fn spawn_subtree_scan(&mut self, jobs: Vec<(PathBuf, String, bool)>) {
        if jobs.is_empty() {
            return;
        }
        // A previous Stop poisons the shared flag; start a fresh one for the new scans.
        let poisoned = self.scan_cancel.as_ref().map_or(false, |f| f.load(AtomicOrdering::Relaxed));
        if poisoned || self.scan_cancel.is_none() {
            self.scan_cancel = Some(Arc::new(AtomicBool::new(false)));
        }
        let cancel = self.scan_cancel.as_ref().unwrap().clone();
        let masks = parse_masks(&self.masks_text);
        let opts = self.opts;
        let (tx, rx) = mpsc::channel();
        self.scan_rxs.push(rx);
        self.lazy_pending += 1;
        self.scanning = true;
        self.last_ui_refresh = None;
        thread::spawn(move || scan_subtrees(jobs, masks, opts, tx, cancel));
    }

    /// Lazy mode: scan top-level folders that exist on only one side.
    fn scan_top_orphans(&mut self) {
        let lroot = clean_path(&self.left);
        let rroot = clean_path(&self.right);
        let mut jobs = Vec::new();
        for n in self.map.values() {
            if !n.is_dir || !parent_rel(&n.rel).is_empty() {
                continue;
            }
            if n.left.is_none() {
                if let Some(rs) = &n.right {
                    jobs.push((rroot.clone(), rs.rel.clone(), false));
                }
            } else if n.right.is_none() {
                if let Some(ls) = &n.left {
                    jobs.push((lroot.clone(), ls.rel.clone(), true));
                }
            }
        }
        self.spawn_subtree_scan(jobs);
    }

    /// Lazy mode: scan directory subtrees on demand (user expanded them).
    pub fn ensure_scanned(&mut self, rels: &[String]) {
        if !self.lazy || rels.is_empty() {
            return;
        }
        let lroot = clean_path(&self.left);
        let rroot = clean_path(&self.right);
        let mut jobs = Vec::new();
        for rel in rels {
            if rel.is_empty() {
                continue;
            }
            // `rel` is the node's alignment key; scan the real per-side path.
            if let Some(node) = self.map.get(rel) {
                if let Some(ls) = &node.left {
                    if !self.dir_done.contains(&(true, ls.rel.clone())) {
                        jobs.push((lroot.clone(), ls.rel.clone(), true));
                    }
                }
                if let Some(rs) = &node.right {
                    if !self.dir_done.contains(&(false, rs.rel.clone())) {
                        jobs.push((rroot.clone(), rs.rel.clone(), false));
                    }
                }
            }
        }
        self.spawn_subtree_scan(jobs);
    }

    /// Start a background scan. Rows stream into the view as they are found.
    pub fn start_compare(&mut self) {
        self.cancel_scan();
        self.map.clear();
        self.order.clear();
        self.dir_done.clear();
        self.scan_entries = [0, 0];
        self.scan_side_done = [false, false];
        self.selected.clear();
        self.compared = true;
        self.scanning = true;
        self.last_ui_refresh = None;

        let masks = parse_masks(&self.masks_text);
        let left_empty = self.left.trim().is_empty();
        let right_empty = self.right.trim().is_empty();
        // Paths are matched case-insensitively: /mnt/pool/Music/music finds
        // /mnt/pool/Music/Music, and the corrected path is written back.
        if !left_empty {
            if let Some(p) = resolve_path_ci(&clean_path(&self.left)) {
                let fixed = p.to_string_lossy().to_string();
                if fixed != self.left.trim() {
                    self.say(format!("Path corrected: {} -> {}", self.left.trim(), fixed));
                    self.left = fixed;
                }
            }
        }
        if !right_empty {
            if let Some(p) = resolve_path_ci(&clean_path(&self.right)) {
                let fixed = p.to_string_lossy().to_string();
                if fixed != self.right.trim() {
                    self.say(format!("Path corrected: {} -> {}", self.right.trim(), fixed));
                    self.right = fixed;
                }
            }
        }
        let lroot = clean_path(&self.left);
        let rroot = clean_path(&self.right);
        let mut problems = Vec::new();
        for (side, root, empty) in [("Left", &lroot, left_empty), ("Right", &rroot, right_empty)] {
            if empty {
                continue;
            }
            if let Err(e) = fs::read_dir(root) {
                problems.push(format!("{side} folder can't be read ({}): {e}", root.display()));
            }
        }
        self.notice = problems.join("   ");

        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        self.scan_rxs = vec![rx];
        self.scan_cancel = Some(cancel.clone());
        self.lazy = false;
        self.top_done = false;
        self.lazy_pending = 0;
        self.full_done = false;
        // Drop any previous content readers, then start fresh ones if needed.
        self.content_tx = None;
        self.content_rx = None;
        if self.opts.contents && !self.flat {
            let (job_tx, job_rx) = mpsc::channel();
            let (res_tx, res_rx) = mpsc::channel();
            let queue = Arc::new(Mutex::new(job_rx));
            for _ in 0..2 {
                let rx2 = Arc::clone(&queue);
                let tx2 = res_tx.clone();
                let c2 = cancel.clone();
                thread::spawn(move || content_worker(rx2, tx2, c2));
            }
            drop(res_tx);
            self.content_tx = Some(job_tx);
            self.content_rx = Some(res_rx);
        }

        if self.flat {
            let tx_flat = tx.clone();
            let cancel_flat = cancel.clone();
            let opts = self.opts;
            thread::spawn(move || scan_flat_job(lroot, rroot, masks, opts, tx_flat, cancel_flat));
        } else {
            let lazy = !self.opts.background_scan;
            self.lazy = lazy;
            self.top_done = false;
            self.lazy_pending = 0;
            for (root, side, empty) in [(lroot, true, left_empty), (rroot, false, right_empty)] {
                if empty {
                    // An unset side is simply skipped; scanning the entered side still works.
                    self.scan_side_done[if side { 0 } else { 1 }] = true;
                    continue;
                }
                let tx_side = tx.clone();
                let cancel_side = cancel.clone();
                let masks_side = masks.clone();
                let opts = self.opts;
                thread::spawn(move || {
                    scan_side(
                        root,
                        masks_side,
                        opts,
                        if lazy { 0 } else { MAX_DEPTH },
                        side,
                        tx_side,
                        cancel_side,
                    )
                });
            }
        }
        drop(tx);
    }

    /// Drain whatever the scanners have produced since the last frame.
    pub fn poll_scan(&mut self) {
        let mut messages = Vec::new();
        self.scan_rxs.retain(|rx| {
            for msg in rx.try_iter() {
                messages.push(msg);
                if messages.len() >= 512 {
                    break;
                }
            }
            // Drop the receiver once its channel is closed and fully drained.
            !matches!(rx.try_recv(), Err(mpsc::TryRecvError::Disconnected))
        });
        let mut changed = false;
        let mut flat_done = false;
        let mut subtree_done = false;
        for msg in messages {
            match msg {
                ScanMsg::Batch { side, entries } => {
                    let idx = if side { 0 } else { 1 };
                    for entry in entries {
                        match entry {
                            ScanEntry::Item { key, rel, name, depth, is_dir, size, modified } => {
                                let node = self.map.entry(key.clone()).or_insert_with(|| Node::blank(key.clone(), name, depth, is_dir));
                                let side_data = Side { is_dir, size, modified, rel: rel.clone() };
                                if side {
                                    node.left = Some(side_data);
                                } else {
                                    node.right = Some(side_data);
                                }
                                // When sessions load collapsed, folders that
                                // stream in mid-scan start collapsed too.
                                if is_dir && !self.opts.expand_on_load {
                                    self.collapsed.insert(key.clone());
                                }
                                self.scan_entries[idx] += 1;
                            }
                            ScanEntry::DirDone { rel, key } => {
                                // Index under both the real path (lazy
                                // expansion checks) and the alignment key
                                // (folded nodes).
                                self.dir_done.insert((side, rel));
                                self.dir_done.insert((side, key));
                            }
                        }
                    }
                    changed = true;
                }
                ScanMsg::SideDone { side } => {
                    let idx = if side { 0 } else { 1 };
                    self.scan_side_done[idx] = true;
                    changed = true;
                }
                ScanMsg::LazyDone => {
                    if self.lazy_pending > 0 {
                        self.lazy_pending -= 1;
                    }
                    if self.lazy_pending == 0 {
                        self.scanning = false;
                        subtree_done = true;
                    }
                    changed = true;
                }
                ScanMsg::Replace { map } => {
                    self.map = map;
                    self.scan_side_done = [true, true];
                    self.scanning = false;
                    changed = true;
                    flat_done = true;
                }
            }
        }

        let mut content_results = 0usize;
        if let Some(rx) = &self.content_rx {
            for (key, equal) in rx.try_iter() {
                if let Some(node) = self.map.get_mut(&key) {
                    node.content = if equal { Content::Equal } else { Content::Differs };
                    content_results += 1;
                }
                if content_results >= 4000 {
                    break;
                }
            }
        }
        if content_results > 0 {
            changed = true;
        }

        let top_complete = self.lazy
            && !self.top_done
            && self.scan_side_done[0]
            && self.scan_side_done[1];
        let full_finished = !self.lazy
            && !self.full_done
            && self.scan_side_done[0]
            && self.scan_side_done[1];
        if self.scanning
            || subtree_done
            || top_complete
            || full_finished
            || content_results > 0
        {
            // Rebuilding the whole view every frame makes huge folders crawl;
            // Beyond Compare also repaints progressively, just throttled.
            let due = self
                .last_ui_refresh
                .map_or(true, |t| t.elapsed() >= Duration::from_millis(100));
            if changed
                && (due || subtree_done || top_complete || full_finished || content_results > 0)
            {
                self.last_ui_refresh = Some(Instant::now());
                self.finalize_pass();
                if top_complete {
                    self.top_done = true;
                    self.apply_expand_on_load();
                    if self.opts.scan_orphan_top {
                        self.scan_top_orphans();
                    }
                    if self.lazy_pending == 0 {
                        self.scanning = false;
                    }
                } else if full_finished {
                    for node in self.map.values_mut() {
                        if node.scanned {
                            continue;
                        }
                        node.scanned = true;
                        if !node.is_dir {
                            node.status = match (&node.left, &node.right) {
                                (Some(_), Some(_)) => continue,
                                (Some(_), None) => Status::LeftOrphan,
                                (None, Some(_)) => Status::RightOrphan,
                                (None, None) => Status::Same,
                            };
                        }
                    }
                    self.finalize_pass();
                    self.apply_expand_on_load();
                    self.full_done = true;
                    self.scanning = false;
                    self.scan_rxs.clear();
                    self.scan_cancel = None;
                }
                self.refresh();
            }
        }
        if flat_done {
            self.refresh();
        }
    }

    /// Resolve file statuses and folder icon tints from what has been scanned so far.
    fn finalize_pass(&mut self) {
        let lroot = clean_path(&self.left);
        let rroot = clean_path(&self.right);
        let opts = self.opts;
        let done = &self.dir_done;
        let mut content_jobs: Vec<(String, PathBuf, PathBuf)> = Vec::new();

        for node in self.map.values_mut() {
            if node.is_dir {
                continue;
            }
            let parent = parent_rel(&node.rel);
            match (&node.left, &node.right) {
                (Some(_), None) if done.contains(&(false, parent.to_string())) => {
                    node.status = Status::LeftOrphan;
                    node.scanned = true;
                    node.content = Content::NotNeeded;
                }
                (None, Some(_)) if done.contains(&(true, parent.to_string())) => {
                    node.status = Status::RightOrphan;
                    node.scanned = true;
                    node.content = Content::NotNeeded;
                }
                (Some(l), Some(r)) => {
                    // File pairs are always re-evaluated (cheap size/time
                    // checks), so results of copies and content reads apply
                    // even to rows that were already resolved once.
                    let quick = quick_status(l, r, &opts);
                    // Contents are read when quick tests match, or when the
                    // "Override quick test results" option allows them to win.
                    let want_content = opts.contents && (quick.is_none() || opts.override_quick);
                    if want_content {
                        if node.content == Content::NotNeeded {
                            content_jobs.push((
                                node.rel.clone(),
                                lroot.join(&l.rel),
                                rroot.join(&r.rel),
                            ));
                            node.content = Content::Checking;
                        }
                        node.status = match node.content {
                            Content::Equal => Status::Same,
                            Content::Differs => quick.unwrap_or(Status::Different),
                            // Still reading: keep the quick verdict as a placeholder.
                            _ => quick.unwrap_or(Status::Same),
                        };
                        node.scanned = true;
                    } else if let Some(st) = quick {
                        node.status = st;
                        node.content = Content::NotNeeded;
                        node.scanned = true;
                    } else {
                        node.status = Status::Same;
                        node.content = Content::NotNeeded;
                        node.scanned = true;
                    }
                }
                _ => {}
            }
        }
        // Hand the queued pairs to the background readers.
        if let Some(tx) = &self.content_tx {
            for job in content_jobs {
                if tx.send(job).is_err() {
                    break;
                }
            }
        } else if !content_jobs.is_empty() {
            // No readers running (e.g. contents was switched on mid-session):
            // keep the rows marked so they resolve once a new scan starts.
        }

        let mut kids: BTreeMap<String, Vec<Status>> = BTreeMap::new();
        for node in self.map.values() {
            kids.entry(parent_rel(&node.rel).to_string()).or_default().push(node.status);
        }

        // Directories deepest-first: children are folded into their parents'
        // status, so a parent must be computed after its children (one pass
        // converges; key order would leave stale parents on the last pass).
        let mut dir_keys: Vec<String> = self
            .map
            .keys()
            .filter(|k| self.map.get(k.as_str()).map_or(false, |n| n.is_dir))
            .cloned()
            .collect();
        dir_keys.sort_by_key(|k| std::cmp::Reverse(k.matches('/').count()));

        for key in dir_keys {
            let Some(node) = self.map.get_mut(&key) else { continue; };
            let mut left_only = node.right.is_none();
            let mut right_only = node.left.is_none();
            let mut left_newer = false;
            let mut right_newer = false;
            let mut different = false;
            if let Some(statuses) = kids.get(node.rel.as_str()) {
                for &status in statuses {
                    match status {
                        Status::Same => {}
                        Status::LeftNewer => left_newer = true,
                        Status::RightNewer => right_newer = true,
                        Status::Different => different = true,
                        Status::LeftOrphan => left_only = true,
                        Status::RightOrphan => right_only = true,
                    }
                }
            }
            let new_status = if left_only && right_only {
                Status::Different
            } else if left_only {
                Status::LeftOrphan
            } else if right_only {
                Status::RightOrphan
            } else if different || left_newer || right_newer {
                Status::Different
            } else {
                Status::Same
            };

            let mut lt = None;
            let mut rt = None;
            if left_only {
                lt = Some(Status::LeftOrphan);
            }
            if right_only {
                rt = Some(Status::RightOrphan);
            }
            if left_newer {
                lt = Some(Status::LeftNewer);
                rt = Some(Status::LeftNewer);
            }
            if right_newer {
                lt = Some(Status::RightNewer);
                rt = Some(Status::RightNewer);
            }
            if different {
                let (a, b) = tint_from_status(Status::Different);
                lt = a;
                rt = b;
            }
            node.left_tint = lt;
            node.right_tint = rt;
            // Keep the snapshot in sync: this folder's own entry, and its
            // parent's entry (the parent is processed later in this pass
            // because of the deepest-first order).
            let old_status = node.status;
            node.status = new_status;
            if let Some(v) = kids.get_mut(node.rel.as_str()) {
                if let Some(slot) = v.iter_mut().position(|s| *s == old_status) {
                    v[slot] = new_status;
                }
            }
            let parent = parent_rel(node.rel.as_str());
            if let Some(v) = kids.get_mut(parent) {
                if let Some(slot) = v.iter_mut().position(|s| *s == old_status) {
                    v[slot] = new_status;
                }
            }
            // A folder icon fills in once every side that has the folder has
            // finished listing it (lazy mode keeps unlisted folders hollow).
            node.scanned = node.left.as_ref().map_or(true, |_| done.contains(&(true, node.rel.clone())))
                && node.right.as_ref().map_or(true, |_| done.contains(&(false, node.rel.clone())))
                || (self.scan_side_done[0] && self.scan_side_done[1] && !self.lazy);
            node.child_diff = left_newer || right_newer || different || left_only || right_only;
        }
    }

    /// Blocking variant used by tests, the sample loader and post-sync refresh.
    pub fn compare(&mut self) {
        self.start_compare();
        while self.scanning {
            self.poll_scan();
            if self.scanning {
                thread::sleep(Duration::from_millis(1));
            }
        }
    }

    pub fn refresh(&mut self) {
        apply_view(&mut self.map, self.view, self.always_folders);
        self.order = tree_order(&self.map, self.sort_col, self.sort_asc, self.flat, &self.collapsed);
        self.side_totals_cache = [(0usize, 0u64); 2];
        self.counts_cache = [0usize; 6];
        for n in self.map.values() {
            if n.is_dir {
                continue;
            }
            if let Some(s) = &n.left {
                self.side_totals_cache[0].0 += 1;
                self.side_totals_cache[0].1 += s.size;
            }
            if let Some(s) = &n.right {
                self.side_totals_cache[1].0 += 1;
                self.side_totals_cache[1].1 += s.size;
            }
            if n.scanned {
                let i = match n.status {
                    Status::Same => 0,
                    Status::LeftNewer => 1,
                    Status::RightNewer => 2,
                    Status::Different => 3,
                    Status::LeftOrphan => 4,
                    Status::RightOrphan => 5,
                };
                self.counts_cache[i] += 1;
            }
        }
    }

    /// Update the map incrementally after sync operations ran, instead of
    /// restarting the whole scan: stat the changed nodes in place, drop the
    /// deleted sides, and stream only the copied subtrees in the background.
    pub fn refresh_after_ops(&mut self, ops: &[Op]) {
        if !self.compared {
            self.start_compare();
            return;
        }
        let lroot = self.lroot();
        let rroot = self.rroot();
        let opts = self.opts;
        let mut subtree_jobs: Vec<(PathBuf, String, bool)> = Vec::new();
        let mut updates: Vec<(String, bool, Side)> = Vec::new();
        let mut removals: Vec<(String, bool)> = Vec::new();

        for op in ops.iter().filter(|o| o.included) {
            match &op.kind {
                OpKind::Copy { to_left } => {
                    let dst_left = *to_left;
                    let root = if dst_left { lroot.clone() } else { rroot.clone() };
                    let full = root.join(&op.dst);
                    let Ok(meta) = fs::metadata(&full) else { continue };
                    let is_dir = meta.is_dir();
                    let key = align_key(&op.dst, is_dir, &opts);
                    updates.push((
                        key,
                        dst_left,
                        Side {
                            is_dir,
                            size: if is_dir { 0 } else { meta.len() },
                            modified: meta.modified().ok(),
                            rel: op.dst.clone(),
                        },
                    ));
                    if is_dir {
                        subtree_jobs.push((root, op.dst.clone(), dst_left));
                    }
                }
                OpKind::Delete { left } => {
                    removals.push((op.src.clone(), *left));
                }
            }
        }

        // Apply deletions: clear the affected side; if nothing remains, remove
        // the node together with its descendants and their listing marks.
        for (real_rel, left) in removals {
            let key = self.map.values().find_map(|n| {
                let matches = if left {
                    n.left.as_ref().map_or(false, |s| s.rel == real_rel)
                } else {
                    n.right.as_ref().map_or(false, |s| s.rel == real_rel)
                };
                matches.then(|| n.rel.clone())
            });
            let Some(key) = key else { continue };
            let prefix = format!("{key}/");
            let keys: Vec<String> = self
                .map
                .keys()
                .filter(|k| *k == key.as_str() || k.starts_with(&prefix))
                .cloned()
                .collect();
            for k in &keys {
                if let Some(node) = self.map.get_mut(k) {
                    if left {
                        node.left = None;
                    } else {
                        node.right = None;
                    }
                    node.content = Content::NotNeeded;
                }
            }
            for k in keys {
                let gone = self.map.get(&k).map_or(false, |n| n.left.is_none() && n.right.is_none());
                if gone {
                    self.map.remove(&k);
                    self.dir_done.remove(&(true, k.clone()));
                    self.dir_done.remove(&(false, k.clone()));
                    self.collapsed.remove(&k);
                }
            }
        }

        // Apply copies: fresh metadata for the destination side; the pair is
        // re-evaluated (and re-checked for contents if enabled).
        for (key, is_left, side) in updates {
            let name = side
                .rel
                .rsplit('/')
                .next()
                .unwrap_or(&side.rel)
                .to_string();
            let depth = side.rel.matches('/').count();
            let is_dir = side.is_dir;
            let node = self
                .map
                .entry(key.clone())
                .or_insert_with(|| Node::blank(key.clone(), name, depth, is_dir));
            if is_left {
                node.left = Some(side);
            } else {
                node.right = Some(side);
            }
            node.content = Content::NotNeeded;
            node.scanned = true;
        }

        if subtree_jobs.is_empty() {
            // Pure file operations: resolve immediately, no background scan.
            self.finalize_pass();
            self.refresh();
        } else {
            self.spawn_subtree_scan(subtree_jobs);
        }
    }

    pub fn dir_rels(&self) -> Vec<String> {
        self.map.values().filter(|n| n.is_dir).map(|n| n.rel.clone()).collect()
    }

    #[allow(dead_code)]
    pub fn side_totals(&self) -> [(usize, u64); 2] {
        let mut t = [(0usize, 0u64); 2];
        for n in self.map.values().filter(|n| !n.is_dir) {
            if let Some(s) = &n.left {
                t[0].0 += 1;
                t[0].1 += s.size;
            }
            if let Some(s) = &n.right {
                t[1].0 += 1;
                t[1].1 += s.size;
            }
        }
        t
    }

    #[allow(dead_code)]
    pub fn counts(&self) -> [usize; 6] {
        let mut c = [0usize; 6];
        for n in self.map.values() {
            if n.is_dir || !n.scanned {
                continue;
            }
            let i = match n.status {
                Status::Same => 0,
                Status::LeftNewer => 1,
                Status::RightNewer => 2,
                Status::Different => 3,
                Status::LeftOrphan => 4,
                Status::RightOrphan => 5,
            };
            c[i] += 1;
        }
        c
    }

    pub fn lroot(&self) -> PathBuf {
        PathBuf::from(self.left.trim())
    }

    pub fn rroot(&self) -> PathBuf {
        PathBuf::from(self.right.trim())
    }

    pub fn planned_sync(&mut self) {
        self.ops = plan_sync(&self.order, self.preset);
        self.ops_title = format!("Sync preview: {}", self.preset.label());
        self.show_ops = true;
    }

    pub fn planned_selection(&mut self, kind: OpKind) {
        // Use the full map, not the display order, so collapsed folders still
        // expand to their visible differences.
        let nodes: Vec<&Node> = self.map.values().collect();
        self.ops = plan_selected(&nodes, &self.selected, kind);
        self.ops_title = match kind {
            OpKind::Copy { to_left: true } => "Copy selected to left".to_string(),
            OpKind::Copy { to_left: false } => "Copy selected to right".to_string(),
            OpKind::Delete { left: true } => "Delete selected on left".to_string(),
            OpKind::Delete { left: false } => "Delete selected on right".to_string(),
        };
        self.show_ops = true;
    }

    pub fn run_ops(&mut self) {
        let ops: Vec<Op> = std::mem::take(&mut self.ops);
        let lroot = self.lroot();
        let rroot = self.rroot();
        let (tx, rx) = mpsc::channel();
        self.ops_running = Some(rx);
        self.say(format!("Running {} operation(s)…", ops.len()));
        self.show_ops = false;
        // The copies/deletes can take a while on slow filesystems: run them
        // off the UI thread and pick the result up via poll_ops.
        thread::spawn(move || {
            let (done, errors) = apply_ops(&ops, &lroot, &rroot);
            let _ = tx.send((done, errors, ops));
        });
    }

    /// True while sync operations are still executing in the background.
    pub fn ops_running(&self) -> bool {
        self.ops_running.is_some()
    }

    /// Poll a finished background operation run and apply the incremental
    /// refresh. Returns true when a run just completed.
    pub fn poll_ops(&mut self) -> bool {
        let Some(rx) = &self.ops_running else { return false; };
        let Some((done, errors, ops)) = rx.try_recv().ok() else { return false; };
        self.ops_running = None;
        let text = if errors.is_empty() {
            format!("Done: {done} operation(s) completed.")
        } else {
            format!("{done} operation(s) completed. {} failed: {}", errors.len(), errors.join("; "))
        };
        self.say(text);
        self.refresh_after_ops(&ops);
        true
    }
}

static SAMPLE_SEQ: AtomicUsize = AtomicUsize::new(0);

pub fn make_sample() -> io::Result<(String, String)> {
    // Unique per call so parallel tests do not delete each other's folders;
    // still cleaned first, because a previous run may have left state behind
    // (e.g. files copied by an earlier test into the same numbered dir).
    let n = SAMPLE_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let base = std::env::temp_dir().join(format!("compare-sample-{n}"));
    let _ = fs::remove_dir_all(&base);
    let l = base.join("left");
    let r = base.join("right");
    fs::create_dir_all(l.join("docs"))?;
    fs::create_dir_all(r.join("docs"))?;
    fs::write(l.join("notes.txt"), "Shopping\nMilk\nBread\nEggs\nTea\n")?;
    fs::write(r.join("notes.txt"), "Shopping list\nMilk\nBread\nEggs\nCoffee\nJam\n")?;
    fs::write(l.join("same.txt"), "This file is identical on both sides.\n")?;
    fs::write(r.join("same.txt"), "This file is identical on both sides.\n")?;
    fs::write(l.join("only-left.txt"), "Only on the left.\n")?;
    fs::write(r.join("only-right.txt"), "Only on the right.\n")?;
    fs::write(l.join("docs").join("readme.md"), "# Readme\n\nVersion 1\n")?;
    fs::write(r.join("docs").join("readme.md"), "# Readme\n\nVersion 2 with more notes\n")?;
    fs::write(l.join("data.bin"), [0u8, 1, 2, 3, 255, 16, 32, 64])?;
    fs::write(r.join("data.bin"), [0u8, 1, 9, 3, 255, 16, 33, 64, 128])?;
    let old = SystemTime::now() - Duration::from_secs(86_400 * 2);
    for f in [
        l.join("notes.txt"),
        l.join("docs").join("readme.md"),
        l.join("data.bin"),
        l.join("same.txt"),
        r.join("same.txt"),
    ] {
        fs::OpenOptions::new().write(true).open(&f)?.set_modified(old)?;
    }
    Ok((l.to_string_lossy().to_string(), r.to_string_lossy().to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_view_aligns_by_name_and_tree_keeps_paths() {
        let (l, r) = make_sample().unwrap();
        let mut s = FolderSession::new(l, r);
        s.opts.expand_on_load = true;
        s.compare();
        let readme = s.order.iter().find(|n| n.rel == "docs/readme.md").unwrap();
        assert_eq!(readme.status, Status::RightNewer);
        assert!(readme.scanned);
        let docs = s.order.iter().find(|n| n.rel == "docs").unwrap();
        assert_eq!(docs.status, Status::Different);
        assert_eq!(docs.left_tint, Some(Status::RightNewer));
        assert_eq!(docs.right_tint, Some(Status::RightNewer));
        let left_only = s.order.iter().find(|n| n.rel == "only-left.txt").unwrap();
        assert_eq!(left_only.status, Status::LeftOrphan);
        let tree_keys: Vec<String> = s.order.iter().map(|n| n.rel.clone()).collect();
        assert!(tree_keys.contains(&"docs/readme.md".to_string()));
        assert!(s.order.iter().any(|n| n.is_dir && n.rel == "docs"));

        s.flat = true;
        s.compare();
        let readme = s.order.iter().find(|n| n.name == "readme.md").unwrap();
        assert_eq!(readme.left.as_ref().unwrap().rel, "docs/readme.md");
        assert_eq!(readme.right.as_ref().unwrap().rel, "docs/readme.md");
        assert_eq!(readme.status, Status::RightNewer);
        assert!(s.order.iter().all(|n| !n.is_dir && n.depth == 0));

        s.flat = false;
        s.compare();
        s.collapsed.insert("docs".to_string());
        s.refresh();
        assert!(!s.order.iter().any(|n| n.rel == "docs/readme.md"));
        s.collapsed.clear();
        s.always_folders = true;
        s.view = View::Same;
        s.refresh();
        assert!(s.order.iter().any(|n| n.is_dir && n.visible));
    }

    #[test]
    fn right_only_folders_are_listed() {
        let base = std::env::temp_dir().join("compare-right-folders");
        let _ = fs::remove_dir_all(&base);
        let l = base.join("left");
        let r = base.join("right");
        fs::create_dir_all(&l).unwrap();
        fs::create_dir_all(r.join("Album").join("Disc 1")).unwrap();
        fs::create_dir_all(r.join("Shared").join("Sub")).unwrap();
        fs::create_dir_all(l.join("Shared")).unwrap();
        fs::write(r.join("Album").join("Disc 1").join("track.mp3"), b"abc").unwrap();
        fs::write(r.join("Shared").join("Sub").join("b.txt"), b"x").unwrap();
        let mut s = FolderSession::new(l.to_string_lossy().to_string(), r.to_string_lossy().to_string());
        // This test checks exact-case rel keys, so match case strictly.
        s.opts.filename_case = true;
        s.opts.expand_on_load = true;
        s.compare();
        let rows: Vec<(String, bool)> = s.order.iter().map(|n| (n.rel.clone(), n.visible)).collect();
        assert!(rows.iter().any(|(rel, v)| rel == "Album" && *v), "{rows:?}");
        assert!(rows.iter().any(|(rel, v)| rel == "Shared/Sub" && *v), "{rows:?}");
        assert!(s.order.iter().filter(|n| n.visible && n.right.is_some()).count() >= 4);
        let album = s.order.iter().find(|n| n.rel == "Album").unwrap();
        assert_eq!(album.status, Status::RightOrphan);
        assert_eq!(album.right_tint, Some(Status::RightOrphan));
        assert!(album.scanned);
        let shared = s.order.iter().find(|n| n.rel == "Shared").unwrap();
        assert_eq!(shared.status, Status::RightOrphan);
    }

    #[test]
    fn one_side_can_be_scanned_alone() {
        let (l, _) = make_sample().unwrap();
        let mut s = FolderSession::new(l.clone(), String::new());
        s.compare();
        assert!(s.notice.is_empty(), "empty side must not be reported as unreadable: {}", s.notice);
        assert!(s.order.iter().any(|n| n.rel == "notes.txt" && n.left.is_some()));
        assert!(s.order.iter().all(|n| n.right.is_none()));
    }

    #[test]
    fn case_and_extension_alignment() {
        let base = std::env::temp_dir().join(format!("compare-align-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let l = base.join("left");
        let r = base.join("right");
        fs::create_dir_all(&l).unwrap();
        fs::create_dir_all(&r).unwrap();
        fs::create_dir_all(l.join("Docs")).unwrap();
        fs::create_dir_all(r.join("docs")).unwrap();
        fs::write(l.join("Docs").join("ReadMe.MD"), b"left").unwrap();
        fs::write(r.join("docs").join("readme.md"), b"right").unwrap();
        fs::write(l.join("Notes.rtf"), b"left notes").unwrap();
        fs::write(r.join("notes.txt"), b"right notes").unwrap();

        // Default: ignore case, do not align extensions.
        let mut s = FolderSession::new(
            l.to_string_lossy().to_string(),
            r.to_string_lossy().to_string(),
        );
        s.opts.expand_on_load = true;
        s.compare();
        let readme = s.order.iter().find(|n| n.left.is_some() && n.right.is_some() && !n.is_dir).unwrap();
        assert_eq!(readme.left.as_ref().unwrap().rel, "Docs/ReadMe.MD");
        assert_eq!(readme.right.as_ref().unwrap().rel, "docs/readme.md");
        assert!(s.order.iter().any(|n| n.rel == "notes.rtf" && n.left.is_some() && n.right.is_none()));

        // With extension alignment on, Notes.rtf aligns with notes.txt.
        s.opts.align_ext = true;
        s.compare();
        let notes = s.order.iter().find(|n| n.left.is_some() && n.right.is_some() && !n.is_dir && n.rel.contains("notes")).unwrap();
        assert_eq!(notes.left.as_ref().unwrap().rel, "Notes.rtf");
        assert_eq!(notes.right.as_ref().unwrap().rel, "notes.txt");

        // Case-sensitive mode keeps "Docs" and "docs" apart.
        s.opts.filename_case = true;
        s.opts.align_ext = false;
        s.compare();
        assert!(s.order.iter().any(|n| n.rel == "Docs" && n.left.is_some() && n.right.is_none()));
        assert!(s.order.iter().any(|n| n.rel == "docs" && n.right.is_some() && n.left.is_none()));
    }

    #[test]
    fn right_name_column_is_sortable() {
        let mut a = Node::blank("a".into(), "a".into(), 0, false);
        a.right = Some(Side { is_dir: false, size: 10, modified: None, rel: "zeta.txt".into() });
        let mut b = Node::blank("b".into(), "b".into(), 0, false);
        b.right = Some(Side { is_dir: false, size: 10, modified: None, rel: "alpha.txt".into() });
        assert_eq!(key_cmp(&a, &b, 6), Ordering::Greater);
        assert_eq!(key_cmp(&a, &b, 0), Ordering::Equal);
    }

    #[test]
    fn lazy_scan_loads_top_level_then_on_expand() {
        let (l, r) = make_sample().unwrap();
        let mut s = FolderSession::new(l, r);
        s.opts.background_scan = false;
        s.compare(); // returns once the top-level pass is done

        // Top level is visible, subfolder contents are not loaded yet.
        assert!(s.order.iter().any(|n| n.rel == "docs" && n.is_dir));
        assert!(!s.dir_done.contains(&(true, "docs".to_string())));
        assert!(!s.scanning);

        // Expanding the folder triggers an on-demand scan of its subtree.
        s.ensure_scanned(&["docs".to_string()]);
        s.collapsed.clear(); // as if the user expanded it
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while s.scanning && std::time::Instant::now() < deadline {
            s.poll_scan();
            thread::sleep(Duration::from_millis(2));
        }
        assert!(!s.scanning, "lazy subtree scan did not finish");
        let readme = s.order.iter().find(|n| n.rel == "docs/readme.md").unwrap();
        assert!(readme.left.is_some() && readme.right.is_some());
        assert_eq!(readme.status, Status::RightNewer);
    }

    #[test]
    fn default_view_is_collapsed() {
        let (l, r) = make_sample().unwrap();
        let mut s = FolderSession::new(l, r);
        s.compare();
        assert!(
            !s.order.iter().any(|n| n.rel == "docs/readme.md"),
            "subfolder rows must be hidden until the folder is expanded"
        );
        assert!(s.order.iter().any(|n| n.rel == "docs" && n.is_dir));
    }

    #[test]
    fn contents_comparison_never_blocks_the_ui_thread() {
        // Build 120 file pairs of 64 KiB each so a synchronous content check
        // would take far longer than one frame.
        let base = std::env::temp_dir().join(format!("compare-contents-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let l = base.join("left");
        let r = base.join("right");
        fs::create_dir_all(&l).unwrap();
        fs::create_dir_all(&r).unwrap();
        let blob = vec![0xABu8; 64 * 1024];
        for i in 0..120 {
            fs::write(l.join(format!("f{i:03}.bin")), &blob).unwrap();
            fs::write(r.join(format!("f{i:03}.bin")), &blob).unwrap();
        }
        let mut s = FolderSession::new(
            l.to_string_lossy().to_string(),
            r.to_string_lossy().to_string(),
        );
        s.opts.contents = true;
        s.start_compare();
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut max_poll = Duration::ZERO;
        let mut resolved = 0usize;
        while Instant::now() < deadline {
            let t0 = Instant::now();
            s.poll_scan();
            let dt = t0.elapsed();
            if dt > max_poll {
                max_poll = dt;
            }
            resolved = s.map.values().filter(|n| n.content == Content::Equal).count();
            if !s.scanning && resolved >= 120 {
                break;
            }
            thread::sleep(Duration::from_millis(8));
        }
        assert!(
            max_poll < Duration::from_millis(300),
            "a single poll took {max_poll:?}; content reads are blocking the UI thread"
        );
        assert_eq!(resolved, 120, "all content checks should resolve");
        assert!(
            s.map.values().all(|n| n.is_dir || n.status == Status::Same),
            "identical pairs must end up Same"
        );
    }

    #[test]
    fn paths_resolve_case_insensitively() {
        let base = std::env::temp_dir().join(format!("compare-casepath-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("RealName").join("SubDir")).unwrap();
        fs::write(base.join("RealName").join("SubDir").join("f.txt"), b"x").unwrap();
        // Wrong case on two levels.
        let mut s = FolderSession::new(
            base.join("realname").join("subdir").to_string_lossy().to_string(),
            String::new(),
        );
        s.opts.expand_on_load = true;
        s.compare();
        assert!(s.notice.is_empty(), "wrong-case path must still resolve: {}", s.notice);
        assert!(
            s.left.contains("RealName"),
            "session path should be corrected to the real case, got: {}",
            s.left
        );
        assert!(s.order.iter().any(|n| n.rel == "f.txt" && n.left.is_some()));

        // Exact paths are untouched.
        assert_eq!(
            resolve_path_ci(Path::new("/etc/hosts")),
            Some(PathBuf::from("/etc/hosts"))
        );
        assert_eq!(resolve_path_ci(Path::new("/no/such/dir/anywhere")), None);
    }


    #[test]
    fn same_side_case_variants_keep_their_own_children() {
        // One side contains two folders differing only by case; their contents
        // must stay under the folder they actually live in.
        let base = std::env::temp_dir().join(format!("compare-casevar-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let l = base.join("left");
        let r = base.join("right");
        fs::create_dir_all(l.join("Dmx Krew").join("No Way [2026]")).unwrap();
        fs::create_dir_all(l.join("DMX Krew")).unwrap();
        fs::create_dir_all(r.join("DMX Krew")).unwrap();
        fs::write(l.join("Dmx Krew").join("No Way [2026]").join("track.mp3"), b"a").unwrap();
        fs::write(l.join("DMX Krew").join("artist.nfo"), b"b").unwrap();
        fs::write(r.join("DMX Krew").join("artist.nfo"), b"b").unwrap();

        let mut s = FolderSession::new(
            l.to_string_lossy().to_string(),
            r.to_string_lossy().to_string(),
        );
        s.opts.expand_on_load = true;
        s.compare();

        // The case-variant pair merges; alphabetically "DMX Krew" sorts first
        // and takes the merged key, so "Dmx Krew" becomes the fallback row.
        let folded = s.order.iter().find(|n| n.rel == "dmx krew").unwrap();
        assert!(folded.left.is_some() && folded.right.is_some());
        // ...and the second same-side folder keeps its own row WITH its child.
        let fallback = s.order.iter().find(|n| n.rel == "Dmx Krew").unwrap();
        assert!(fallback.left.is_some() && fallback.right.is_none());
        let child = s
            .order
            .iter()
            .find(|n| n.rel == "Dmx Krew/No Way [2026]")
            .expect("the duplicate folder's child must stay under it");
        assert!(child.left.is_some() && child.right.is_none());
        // The other side's copy aligns with the merged folder instead.
        let merged_child = s.order.iter().find(|n| n.rel == "dmx krew/artist.nfo").unwrap();
        assert!(merged_child.left.is_some() && merged_child.right.is_some());
    }

    #[test]
    fn refresh_after_ops_is_incremental() {
        let (l, r) = make_sample().unwrap();
        let mut s = FolderSession::new(l.clone(), r.clone());
        s.opts.expand_on_load = true;
        s.compare();
        let pre_entries = s.scan_entries[0];
        assert!(pre_entries > 0);

        // Copy a left-only file to the right side.
        let ops = vec![Op {
            src: "only-left.txt".into(),
            dst: "only-left.txt".into(),
            is_dir: false,
            kind: OpKind::Copy { to_left: false },
            included: true,
        }];
        let (_, errors) = apply_ops(&ops, &Path::new(&l), &Path::new(&r));
        assert!(errors.is_empty());
        s.refresh_after_ops(&ops);

        // No full rescan happened (entry counters untouched), and the pair
        // now exists on both sides.
        assert_eq!(s.scan_entries[0], pre_entries);
        let node = s.order.iter().find(|n| n.rel == "only-left.txt").unwrap();
        assert!(node.left.is_some() && node.right.is_some());
        assert!(node.scanned);

        // Deleting it on the right drops the side without a rescan.
        let ops = vec![Op {
            src: "only-left.txt".into(),
            dst: "only-left.txt".into(),
            is_dir: false,
            kind: OpKind::Delete { left: false },
            included: true,
        }];
        let (_, errors) = apply_ops(&ops, &Path::new(&l), &Path::new(&r));
        assert!(errors.is_empty());
        s.refresh_after_ops(&ops);
        assert_eq!(s.scan_entries[0], pre_entries);
        assert!(s.map["only-left.txt"].right.is_none());
        assert!(s.map["only-left.txt"].left.is_some());
    }

    #[test]
    fn copy_selected_folder_in_differences_view_copies_only_differences() {
        let base = std::env::temp_dir().join(format!("compare-diffcopy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let l = base.join("left");
        let r = base.join("right");
        // Wild Nothing: identical files + one differing file.
        fs::create_dir_all(l.join("Wild Nothing")).unwrap();
        fs::create_dir_all(r.join("Wild Nothing")).unwrap();
        fs::write(l.join("Wild Nothing").join("same.txt"), b"same").unwrap();
        fs::write(r.join("Wild Nothing").join("same.txt"), b"same").unwrap();
        fs::write(l.join("Wild Nothing").join("diff.txt"), b"left version").unwrap();
        fs::write(r.join("Wild Nothing").join("diff.txt"), b"right version").unwrap();
        // A whole left-only album folder (orphan on the right).
        fs::create_dir_all(l.join("Wild Nothing").join("Indigo [2018]")).unwrap();
        fs::write(
            l.join("Wild Nothing").join("Indigo [2018]").join("track.flac"),
            b"album",
        )
        .unwrap();

        let mut s = FolderSession::new(
            l.to_string_lossy().to_string(),
            r.to_string_lossy().to_string(),
        );
        s.opts.expand_on_load = true;
        s.compare();
        s.view = View::Differences;
        s.refresh();
        s.selected
            .insert(s.order.iter().find(|n| n.name == "Wild Nothing").unwrap().rel.clone());

        let plan = |s: &FolderSession| {
            let nodes: Vec<&Node> = s.map.values().collect();
            plan_selected(&nodes, &s.selected, OpKind::Copy { to_left: false })
        };

        let ops = plan(&s);
        let rels: Vec<&str> = ops.iter().map(|o| o.dst.as_str()).collect();

        // The differing file and the orphan album folder are copied...
        assert!(rels.contains(&"Wild Nothing/diff.txt"), "{rels:?}");
        assert!(rels.contains(&"Wild Nothing/Indigo [2018]"), "{rels:?}");
        // ...but the identical file is not.
        assert!(!rels.contains(&"Wild Nothing/same.txt"), "{rels:?}");
        // And no whole-folder copy op that would drag identical files along.
        assert!(!rels.contains(&"Wild Nothing"), "{rels:?}");

        // Same result when the folder is COLLAPSED (children not in the
        // display order): expansion works from the full map.
        s.collapsed.insert(s.order.iter().find(|n| n.name == "Wild Nothing").unwrap().rel.clone());
        s.refresh();
        let ops = plan(&s);
        assert_eq!(ops.len(), 2, "collapsed folder must still expand: {ops:?}");

        // Selecting the folder AND its differing child must not duplicate ops.
        s.collapsed.clear();
        s.refresh();
        s.selected.insert("wild nothing/diff.txt".into());
        let ops = plan(&s);
        assert_eq!(ops.len(), 2, "no duplicate ops for nested selections: {ops:?}");
    }

    #[test]
    fn copied_rows_resolve_with_contents_enabled() {
        let (l, r) = make_sample().unwrap();
        let mut s = FolderSession::new(l.clone(), r.clone());
        s.opts.contents = true;
        s.opts.expand_on_load = true;
        s.compare();

        // Copy the left-only file to the right (like "Copy to right").
        let ops = vec![Op {
            src: "only-left.txt".into(),
            dst: "only-left.txt".into(),
            is_dir: false,
            kind: OpKind::Copy { to_left: false },
            included: true,
        }];
        let (_, errors) = apply_ops(&ops, &Path::new(&l), &Path::new(&r));
        assert!(errors.is_empty(), "{errors:?}");
        s.refresh_after_ops(&ops);

        // Content check must resolve in the background and the row must end
        // up Same and hidden from the Differences view.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            s.poll_scan();
            if s.map.get("only-left.txt").unwrap().content == Content::Equal {
                break;
            }
            assert!(Instant::now() < deadline, "content check never resolved");
            thread::sleep(Duration::from_millis(5));
        }
        s.view = View::Differences;
        s.refresh();
        let node = s.map.get("only-left.txt").unwrap();
        assert_eq!(node.status, Status::Same);
        assert!(!node.visible, "copied pair must leave the Differences view");
    }

    #[test]
    fn copy_folders_to_right_then_refresh() {
        let base = std::env::temp_dir().join(format!("compare-dirsync-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let l = base.join("left");
        let r = base.join("right");
        // Left: two artist folders with albums and loose files.
        fs::create_dir_all(l.join("MOY").join("Dynamics Of Acid [2026]")).unwrap();
        fs::write(l.join("MOY").join("artist.nfo"), b"moy").unwrap();
        fs::write(l.join("MOY").join("Dynamics Of Acid [2026]").join("01.flac"), b"1").unwrap();
        fs::create_dir_all(l.join("TROPICS").join("Nocturnal Souls [2018]")).unwrap();
        fs::create_dir_all(l.join("TROPICS").join("Nothing Strange [2023]")).unwrap();
        fs::create_dir_all(l.join("TROPICS").join("Rapture [2015]")).unwrap();
        fs::write(l.join("TROPICS").join("Nocturnal Souls [2018]").join("a.mp3"), b"a").unwrap();
        fs::write(l.join("TROPICS").join("Nothing Strange [2023]").join("b.mp3"), b"b").unwrap();
        fs::write(l.join("TROPICS").join("Rapture [2015]").join("c.mp3"), b"c").unwrap();

        let mut s = FolderSession::new(
            l.to_string_lossy().to_string(),
            r.to_string_lossy().to_string(),
        );
        s.opts.expand_on_load = true;
        s.compare();

        // Select both artist folders and copy to right.
        s.selected.insert(s.map.keys().find(|k| *k == "moy").unwrap().clone());
        s.selected.insert(s.map.keys().find(|k| *k == "tropics").unwrap().clone());
        let ops = plan_selected(
            &s.map.values().collect::<Vec<_>>(),
            &s.selected,
            OpKind::Copy { to_left: false },
        );

        let (_, errors) = apply_ops(&ops, &Path::new(&l), &Path::new(&r));
        assert!(errors.is_empty(), "{errors:?}");
        s.refresh_after_ops(&ops);

        // Wait for the background subtree scans to finish.
        let deadline = Instant::now() + Duration::from_secs(20);
        while s.scanning && Instant::now() < deadline {
            s.poll_scan();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!s.scanning, "subtree scan never finished");
        s.finalize_pass();

        let moy = s.map.get("moy").unwrap();
        assert!(moy.left.is_some() && moy.right.is_some(), "MOY must gain a right side");
        let tropics = s.map.get("tropics").unwrap();
        assert!(tropics.left.is_some() && tropics.right.is_some(), "TROPICS must gain a right side");
        assert_eq!(moy.status, Status::Same, "MOY children all copied");
        assert_eq!(tropics.status, Status::Same, "TROPICS children all copied");

        // Every child pair must now match, and nothing new may appear on the
        // right that is not on the left.
        for n in s.map.values() {
            if n.is_dir || !n.visible {
                continue;
            }
            assert!(
                !(n.left.is_some() ^ n.right.is_some()),
                "orphan child after folder copy: {} (l={:?} r={:?})",
                n.rel,
                n.left.as_ref().map(|x| &x.rel),
                n.right.as_ref().map(|x| &x.rel),
            );
        }
        assert!(
            !std::path::Path::new(&r).join("Tropics").exists()
                && !std::path::Path::new(&r).join("MOY").join("Tropics").exists(),
            "no stray mixed-case folder may be created"
        );

        // A stray right-only folder with empty album dirs (like the Tidarr
        // case) must be deletable via Delete on right.
        fs::create_dir_all(r.join("Tropics").join("Nocturnal Souls [2018]")).unwrap();
        s.start_compare();
        let deadline = Instant::now() + Duration::from_secs(20);
        while s.scanning && Instant::now() < deadline {
            s.poll_scan();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(s.map.contains_key("Tropics"), "stray folder node must exist");
        s.selected.insert("Tropics".to_string());
        let ops = plan_selected(
            &s.map.values().collect::<Vec<_>>(),
            &s.selected,
            OpKind::Delete { left: false },
        );
        assert!(!ops.is_empty(), "the stray folder must be deletable");
        let (_, errors) = apply_ops(&ops, &Path::new(&l), &Path::new(&r));
        assert!(errors.is_empty(), "{errors:?}");
        s.refresh_after_ops(&ops);
        assert!(
            !std::path::Path::new(&r).join("Tropics").exists(),
            "the stray folder must be gone from disk"
        );
    }

    #[test]
    fn pasted_paths_are_cleaned() {
        assert_eq!(clean_path("\"/mnt/ext2/Music\""), PathBuf::from("/mnt/ext2/Music"));
        assert_eq!(clean_path("file:///mnt/ext2/Music"), PathBuf::from("/mnt/ext2/Music"));
    }
}
