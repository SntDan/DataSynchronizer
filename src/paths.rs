use super::*;
use std::{
    env, io,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
#[cfg(windows)]
pub(crate) use windows::identity;
#[cfg(unix)]
pub(crate) fn identity(f: &fs::File) -> Result<(u64, u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = f.metadata()?;
    Ok((m.dev(), m.ino(), m.nlink()))
}
pub fn link(m: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        m.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        m.is_symlink()
    }
}
pub fn metadata(p: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(p) {
        Ok(m) => Ok(Some(m)),
        Err(e)
            if e.kind() == io::ErrorKind::NotFound
                && (!cfg!(windows) || matches!(e.raw_os_error(), Some(2 | 3))) =>
        {
            Ok(None)
        }
        Err(e) => Err(e).with_context(|| p.display().to_string()),
    }
}
fn expand(s: &str) -> Result<PathBuf> {
    let mut path = s.trim().to_owned();
    if (path == "~" || path.starts_with("~/") || path.starts_with("~\\"))
        && let Some(home) = env::home_dir()
    {
        path.replace_range(..1, &home.to_string_lossy());
    }
    // Parse each variable once, so e.g. $USER never consumes part of $USERPROFILE.
    let mut rest = path.as_str();
    let mut expanded = String::new();
    while let Some(i) = rest.find(['$', '%']) {
        expanded.push_str(&rest[..i]);
        rest = &rest[i..];
        let (start, delimiter) = if rest.starts_with('%') {
            (1, Some('%'))
        } else if rest.starts_with("${") {
            (2, Some('}'))
        } else {
            (1, None)
        };
        let name = &rest[start..];
        let len = if let Some(c) = delimiter {
            let Some(end) = name.find(c) else {
                expanded.push_str(&rest[..1]);
                rest = name;
                continue;
            };
            end
        } else {
            name.bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                .count()
        };
        let end = start + len + usize::from(delimiter.is_some());
        if let Ok(value) = env::var(&name[..len]) {
            expanded.push_str(&value)
        } else {
            expanded.push_str(&rest[..end])
        }
        rest = &rest[end..];
    }
    expanded.push_str(rest);
    let p = std::path::absolute(expanded)?;
    let mut clean = PathBuf::new();
    for c in p.components() {
        if c == std::path::Component::ParentDir {
            clean.pop();
        } else {
            clean.push(c)
        }
    }
    Ok(clean)
}
// Resolve the existing prefix without creating a missing destination.
pub fn resolved(p: &Path) -> Result<PathBuf> {
    for parent in p.ancestors() {
        if let Some(m) = metadata(parent)? {
            ensure!(!link(&m), "Link or junction: {}", parent.display());
            ensure!(
                parent == p || m.is_dir(),
                "Not a directory: {}",
                parent.display()
            );
            let mut real = fs::canonicalize(parent)?;
            if parent != p {
                real.push(p.strip_prefix(parent)?);
            }
            return Ok(PathBuf::from(canonical_key(&real)));
        }
    }
    anyhow::bail!("Unreachable path: {}", p.display())
}
pub fn readable(p: &Path) -> Result<()> {
    fs::read_dir(p)
        .with_context(|| p.display().to_string())?
        .next()
        .transpose()?;
    Ok(())
}
#[derive(Clone, Debug)]
pub struct Root {
    pub pair: Pair,
    pub source: PathBuf,
    pub target: PathBuf,
    pub directory: bool,
    pub guard: PathBuf,
    pub real_source: PathBuf,
    pub real_target: PathBuf,
}
impl Root {
    pub fn dest(&self, rel: &Path) -> PathBuf {
        if self.pair.file() {
            self.target.clone()
        } else {
            self.target.join(rel)
        }
    }
    pub fn src(&self, rel: &Path) -> PathBuf {
        if self.directory {
            self.source.join(rel)
        } else {
            self.source.clone()
        }
    }
    pub fn verify(&self) -> Result<()> {
        let source = fs::symlink_metadata(&self.source)?;
        ensure!(
            !link(&source) && source.is_dir() == self.directory,
            "Source changed since scan"
        );
        if self.directory {
            readable(&self.source)?;
        }
        ensure!(
            resolved(&self.source)? == self.real_source
                && resolved(&self.target)? == self.real_target,
            "Path changed since scan"
        );
        readable(&self.guard)
    }
}
fn overlap(a: &Path, b: &Path) -> bool {
    a.starts_with(b) || b.starts_with(a)
}
fn validate(cfg: Config) -> Result<Vec<Root>> {
    let lang = cfg.lang();
    let mut roots = vec![];
    let mut owned: Vec<(PathBuf, PathBuf)> = vec![];
    ensure!(
        !cfg.directory_pairs.is_empty(),
        "{}",
        lang.get("warn_empty")
    );
    for (i, p) in cfg.directory_pairs.into_iter().enumerate() {
        let n = i + 1;
        ensure!(
            !p.source.trim().is_empty() && !p.target.trim().is_empty(),
            "{}",
            lang.get("warn_empty")
        );
        let source = expand(&p.source)?;
        let target = expand(&p.target)?;
        let m = fs::symlink_metadata(&source)
            .with_context(|| lang.format("warn_source", &[&source.display()]))?;
        let directory = m.is_dir();
        ensure!(
            !link(&m) && (directory || m.is_file()),
            "Invalid source: {}",
            source.display()
        );
        if directory {
            readable(&source)?
        } else {
            fs::File::open(&source)?;
        }
        let dst = metadata(&target)?;
        ensure!(
            dst.as_ref().is_none_or(|m| m.is_file() || m.is_dir()),
            "Invalid target: {}",
            target.display()
        );
        let file = dst.as_ref().map_or(p.file(), |m| m.is_file());
        ensure!(
            !(directory && file),
            "{}",
            lang.format("warn_dir_to_file", &[&n])
        );
        let real_source = resolved(&source)?;
        let real_target = resolved(&target)?;
        let mut guard = target.as_path();
        while !metadata(guard)?.is_some_and(|m| m.is_dir()) {
            guard = guard.parent().context("Missing drive or share")?
        }
        readable(guard)?;
        let dest = if directory || file {
            real_target.clone()
        } else {
            real_target.join(canonical_key(Path::new(source.file_name().unwrap())))
        };
        ensure!(
            !overlap(&real_source, &dest),
            "{}",
            lang.format(
                if real_source != dest {
                    "warn_overlap"
                } else if directory {
                    "warn_same"
                } else {
                    "warn_same_file"
                },
                &[&n]
            )
        );
        for (j, (s, d)) in owned.iter().enumerate() {
            ensure!(
                !overlap(&dest, d) && !overlap(&dest, s) && !overlap(&real_source, d),
                "{}",
                lang.format("warn_pair_overlap", &[&(j + 1), &n])
            );
        }
        owned.push((real_source.clone(), dest));
        let pair = Pair {
            source: source.display().to_string(),
            target: target.display().to_string(),
            target_type: if file { "file" } else { "directory" }.into(),
        };
        roots.push(Root {
            pair,
            source,
            guard: guard.to_owned(),
            target,
            directory,
            real_source,
            real_target,
        });
    }
    Ok(roots)
}
pub fn probe(cfg: Config, progress: &Progress) -> Result<Vec<Root>> {
    static PENDING: AtomicUsize = AtomicUsize::new(0);
    ensure!(
        PENDING
            .try_update(Relaxed, Relaxed, |n| (n < 2).then_some(n + 1))
            .is_ok(),
        "Previous path checks still pending"
    );
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let result = validate(cfg);
        PENDING.fetch_sub(1, Relaxed);
        let _ = tx.send(result);
    });
    let start = Instant::now();
    loop {
        progress.check()?;
        if let Ok(r) = rx.recv_timeout(Duration::from_millis(50)) {
            return r;
        }
        ensure!(
            start.elapsed() < Duration::from_secs(5),
            "Path access check timed out after 5s"
        );
    }
}
