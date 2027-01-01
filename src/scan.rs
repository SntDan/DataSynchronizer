use super::*;
use paths::{Root, link, metadata};
use rules::{Match, Rules};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::Read,
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use xxhash_rust::xxh64::Xxh64;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    New,
    Modified,
    Extra,
    ExtraDir,
    Ignored,
    IgnoredDir,
    PreservedDir,
    ReadOnly,
}
use Status::*;
impl Status {
    pub fn label(self) -> &'static str {
        match self {
            New => "NEW",
            Modified => "MODIFIED",
            Extra => "EXTRA",
            ExtraDir => "EXTRA_DIR",
            Ignored => "IGNORED",
            IgnoredDir => "IGNORED_DIR",
            PreservedDir => "PRESERVED_DIR",
            ReadOnly => "READ_ONLY",
        }
    }
    pub fn folder(self) -> bool {
        matches!(self, ExtraDir | IgnoredDir | PreservedDir)
    }
    pub fn actionable(self, mirror: bool) -> bool {
        matches!(self, New | Modified) || mirror && matches!(self, Extra | ExtraDir)
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct Stamp {
    pub size: u64,
    pub modified: SystemTime,
}
impl Stamp {
    pub fn of(m: &fs::Metadata) -> Result<Self> {
        Ok(Self {
            size: m.len(),
            modified: m.modified()?,
        })
    }
    pub fn time(self) -> f64 {
        self.modified
            .duration_since(UNIX_EPOCH)
            .map_or_else(|e| -e.duration().as_secs_f64(), |d| d.as_secs_f64())
    }
}
#[derive(Clone, Debug)]
pub struct Diff {
    pub group: usize,
    pub rel: PathBuf,
    pub status: Status,
    // Keep the original pagination group when a context-menu rule changes the label.
    pub extra_group: bool,
    pub size: u64,
    pub path: PathBuf,
    pub(crate) source: Option<Stamp>,
    pub(crate) target: Option<Stamp>,
}
#[derive(Default, Clone)]
pub struct Plan {
    pub roots: Vec<Root>,
    pub items: Vec<Diff>,
}
impl Plan {
    pub fn ignore_folder(&mut self, group: usize, rel: PathBuf) {
        if !self.items.iter().any(|d| d.group == group && d.rel == rel) {
            self.items.push(Diff {
                group,
                path: self.roots[group].src(&rel),
                rel,
                status: IgnoredDir,
                extra_group: false,
                size: 0,
                source: None,
                target: None,
            });
        }
    }
    /// Changes in destination ownership must be visible before confirmation.
    /// After confirmation the transfer checks these exact stamps again.
    pub fn prepare_confirmation(&mut self, dir: &Path, progress: &Progress) -> Result<()> {
        self.prepare(dir, progress)?;
        for d in &mut self.items {
            progress.check()?;
            if !matches!(d.status, New | Modified) {
                continue;
            }
            let path = self.roots[d.group].dest(&d.rel);
            let current = metadata(&path)?;
            ensure!(
                current.as_ref().is_none_or(|m| m.is_file() && !link(m)),
                "Target type changed: {}",
                path.display()
            );
            d.target = current.as_ref().map(Stamp::of).transpose()?;
            d.status = if d.target.is_some() { Modified } else { New };
        }
        Ok(())
    }
    pub fn prepare(&mut self, dir: &Path, progress: &Progress) -> Result<()> {
        self.apply_rules(&Rules::load(dir)?, progress)
    }
    pub(crate) fn apply_rules(&mut self, rules: &Rules, progress: &Progress) -> Result<()> {
        let matchers = self
            .roots
            .iter()
            .map(|r| rules.matcher(&r.pair))
            .collect::<Result<Vec<_>>>()?;
        let mut protected = HashSet::new();
        let mut keep = Vec::with_capacity(self.items.len());
        for mut d in self.items.drain(..) {
            progress.check()?;
            let m = matchers[d.group](&d.rel, d.status.folder());
            if m != Match::Visible {
                d.status = if d.status.folder() {
                    IgnoredDir
                } else {
                    Ignored
                };
            }
            if !d.status.actionable(true) {
                protect(&mut protected, d.group, &d.rel);
            }
            if m != Match::Hidden {
                keep.push(d)
            }
        }
        self.items = keep;
        self.mark_protected(&protected);
        Ok(())
    }
    fn mark_protected(&mut self, set: &HashSet<(usize, String)>) {
        for d in &mut self.items {
            if d.status == ExtraDir && set.contains(&(d.group, key(&d.rel))) {
                d.status = PreservedDir;
            }
        }
    }
}
fn protect(set: &mut HashSet<(usize, String)>, group: usize, rel: &Path) {
    for p in rel.ancestors().skip(1) {
        if !set.insert((group, key(p))) {
            break;
        }
    }
}
fn hash(
    f: &mut fs::File,
    path: &Path,
    stamp: Stamp,
    progress: &Progress,
    buf: &mut [u8],
) -> Result<u64> {
    ensure!(
        Stamp::of(&f.metadata()?)? == stamp,
        "Changed before verification: {}",
        path.display()
    );
    let mut h = Xxh64::new(0);
    loop {
        progress.check()?;
        let n = f.read(buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.digest())
}
fn contents_differ(
    source: (&Path, Stamp),
    target: (&Path, Stamp),
    progress: &Progress,
    buf: &mut [u8],
) -> Result<bool> {
    let (a, sa) = source;
    let (b, sb) = target;
    let mut left = fs::File::open(a).with_context(|| a.display().to_string())?;
    let mut right = fs::File::open(b).with_context(|| b.display().to_string())?;
    let different =
        hash(&mut left, a, sa, progress, buf)? != hash(&mut right, b, sb, progress, buf)?;
    for (p, f, expected) in [(a, left, sa), (b, right, sb)] {
        let current = fs::symlink_metadata(p)?;
        ensure!(
            !link(&current)
                && Stamp::of(&current)? == expected
                && Stamp::of(&f.metadata()?)? == expected
                && paths::identity(&f)? == paths::identity(&fs::File::open(p)?)?,
            "Changed during verification: {}",
            p.display()
        );
    }
    Ok(different)
}
#[derive(Default)]
struct Entry {
    rel: PathBuf,
    source: Option<fs::Metadata>,
    target: Option<fs::Metadata>,
}
fn entries(
    root: &Root,
    rel: &Path,
    src: bool,
    dst: bool,
    progress: &Progress,
) -> Result<Vec<Entry>> {
    if !root.directory {
        let name = PathBuf::from(root.source.file_name().unwrap());
        return Ok(vec![Entry {
            source: Some(fs::symlink_metadata(&root.source)?),
            target: metadata(&root.dest(&name))?,
            rel: name,
        }]);
    }
    let mut map = BTreeMap::<String, Entry>::new();
    for (source, base, exists) in [(true, &root.source, src), (false, &root.target, dst)] {
        if !exists {
            continue;
        }
        let path = base.join(rel);
        ensure!(
            !link(&fs::symlink_metadata(&path)?),
            "Directory changed: {}",
            path.display()
        );
        for item in fs::read_dir(&path).with_context(|| path.display().to_string())? {
            progress.check()?;
            let item = item?;
            let name = item.file_name();
            ensure!(
                name.to_str().is_some(),
                "Unsupported filename under {}",
                path.display()
            );
            let e = map.entry(key(Path::new(&name))).or_insert_with(|| Entry {
                rel: rel.join(name),
                ..Default::default()
            });
            let slot = if source { &mut e.source } else { &mut e.target };
            ensure!(
                slot.replace(item.metadata()?).is_none(),
                "Ambiguous path: {}",
                item.path().display()
            );
        }
    }
    Ok(map.into_values().collect())
}
pub fn scan(dir: &Path, cfg: &Config, progress: &Progress) -> Result<Plan> {
    let lang = cfg.lang();
    let roots = paths::probe(cfg.clone(), progress)?;
    let rules = Rules::load(dir)?;
    let db = snapshot::open(dir)?;
    let mut items = vec![];
    let mut protected = HashSet::new();
    let mut buf = vec![0; 4 * 1024 * 1024];
    for (group, root) in roots.iter().enumerate() {
        let n = group + 1;
        let total = roots.len();
        *progress.status.lock().unwrap() = lang.format("scanning", &[&n, &total]);
        let matcher = rules.matcher(&root.pair)?;
        let snapshots = if cfg.verify_contents {
            HashMap::new()
        } else {
            snapshot::load(&db, root)?
        };
        let mut stack = vec![(PathBuf::new(), true, metadata(&root.target)?.is_some())];
        let mut checked = 0usize;
        let mut last = Instant::now();
        while let Some((folder, src, dst)) = stack.pop() {
            for Entry {
                rel,
                source,
                target,
            } in entries(root, &folder, src, dst, progress)?
            {
                progress.check()?;
                let (s, t) = (source.as_ref(), target.as_ref());
                let m = s.or(t).unwrap();
                let directory = m.is_dir();
                let rule = matcher(&rel, directory);
                if rule == Match::Hidden {
                    protect(&mut protected, group, &rel);
                    continue;
                }
                let ignored = rule == Match::Ignored || s.is_some_and(link) || t.is_some_and(link);
                let from = root.src(&rel);
                let to = root.dest(&rel);
                let a = s.map(Stamp::of).transpose()?;
                let b = t.map(Stamp::of).transpose()?;
                if !directory || ignored {
                    checked += usize::from(s.is_some()) + usize::from(t.is_some() && !ignored);
                }
                if last.elapsed().as_millis() >= 100 {
                    *progress.status.lock().unwrap() =
                        lang.format("scan_prog", &[&n, &total, &checked]);
                    last = Instant::now();
                }
                let status = if ignored {
                    protect(&mut protected, group, &rel);
                    if directory { IgnoredDir } else { Ignored }
                } else {
                    ensure!(
                        s.into_iter().chain(t).all(|m| if directory {
                            m.is_dir()
                        } else {
                            m.is_file()
                        }),
                        "Incompatible path types: {}",
                        to.display()
                    );
                    if directory {
                        stack.push((rel.clone(), s.is_some(), t.is_some()));
                        if s.is_some() {
                            continue;
                        }
                        ExtraDir
                    } else if let Some(source_stamp) = a {
                        if let Some(target_stamp) = b {
                            let changed = if source_stamp.size != target_stamp.size {
                                true
                            } else if cfg.verify_contents {
                                if last.elapsed().as_millis() >= 90
                                    || source_stamp.size >= 1024 * 1024
                                {
                                    *progress.status.lock().unwrap() =
                                        lang.format("hash_check", &[&n, &total, &rel.display()]);
                                }
                                contents_differ(
                                    (&from, source_stamp),
                                    (&to, target_stamp),
                                    progress,
                                    &mut buf,
                                )?
                            } else {
                                snapshots
                                    .get(&key(&rel))
                                    .map_or(target_stamp.modified < source_stamp.modified, |x| {
                                        *x != (source_stamp.size, source_stamp.time())
                                    })
                            };
                            if !changed {
                                continue;
                            }
                            Modified
                        } else {
                            New
                        }
                    } else if m.permissions().readonly() {
                        protect(&mut protected, group, &rel);
                        ReadOnly
                    } else {
                        Extra
                    }
                };
                items.push(Diff {
                    group,
                    rel,
                    status,
                    extra_group: matches!(status, Extra | ExtraDir),
                    size: if directory { 0 } else { m.len() },
                    path: if s.is_some() { from } else { to },
                    source: a,
                    target: b,
                });
            }
        }
        root.verify()?;
        *progress.status.lock().unwrap() = lang.format("scan_prog", &[&n, &total, &checked]);
    }
    progress.check()?;
    let mut plan = Plan { roots, items };
    plan.mark_protected(&protected);
    Ok(plan)
}
