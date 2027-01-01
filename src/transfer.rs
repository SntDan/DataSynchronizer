use super::*;
use Status::*;
use paths::{Root, identity, link, metadata, resolved};
use rayon::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    time::UNIX_EPOCH,
};
const RESUME: u64 = 64 * 1024 * 1024;
fn check_file(p: &Path, stamp: Option<Stamp>) -> Result<()> {
    let m = metadata(p)?;
    ensure!(
        m.as_ref().is_none_or(|m| m.is_file() && !link(m))
            && m.as_ref().map(Stamp::of).transpose()? == stamp,
        "File changed since scan: {}",
        p.display()
    );
    Ok(())
}
fn signature(f: &File) -> Result<Value> {
    let m = f.metadata()?;
    let (dev, ino, _) = identity(f)?;
    let ns = m.modified()?.duration_since(UNIX_EPOCH).map_or_else(
        |e| -(e.duration().as_nanos() as i64),
        |d| d.as_nanos() as i64,
    );
    Ok(json!([m.len(), ns, dev, ino]))
}
fn writable(path: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let mut perm = fs::symlink_metadata(path)?.permissions();
        if perm.readonly() {
            #[allow(
                clippy::permissions_set_readonly_false,
                reason = "Only clears the Windows FILE_ATTRIBUTE_READONLY flag. Unix uses owner-write below."
            )]
            perm.set_readonly(false);
            fs::set_permissions(path, perm)?;
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perm = fs::symlink_metadata(path)?.permissions();
        if perm.readonly() {
            fs::set_permissions(path, fs::Permissions::from_mode(perm.mode() | 0o200))?;
        }
    }
    Ok(())
}
fn private_file(p: &Path) -> Result<()> {
    if let Some(m) = metadata(p)? {
        ensure!(
            m.is_file() && !link(&m) && identity(&File::open(p)?)?.2 == 1,
            "Unsafe staging file: {}",
            p.display()
        );
    }
    Ok(())
}
struct Stage {
    path: PathBuf,
    temp: Option<tempfile::TempPath>,
    checkpoint: Option<(File, PathBuf, Value)>,
}
impl Stage {
    fn create(src: &Path, dst: &Path, state: Option<Value>) -> Result<Self> {
        let parent = dst.parent().unwrap();
        let Some(state) = state else {
            let temp = tempfile::Builder::new()
                .prefix(".ds-sync-")
                .suffix(".tmp")
                .tempfile_in(parent)?
                .into_temp_path();
            return Ok(Self {
                path: temp.to_path_buf(),
                temp: Some(temp),
                checkpoint: None,
            });
        };
        let dir = parent.join(".ds-sync");
        fs::create_dir_all(&dir)?;
        ensure!(
            !link(&fs::symlink_metadata(&dir)?)
                && resolved(&dir)? == resolved(parent)?.join(".ds-sync"),
            "Invalid resume directory"
        );
        let id = format!(
            "{:x}",
            Sha256::digest(format!("{}\0{}", canonical_key(src), canonical_key(dst)))
        );
        let name = |ext: &str| dir.join(format!("{id}.{ext}"));
        let (path, info, lock) = (name("part"), name("json"), name("lock"));
        private_file(&lock)?;
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(3);
        }
        let owner = options.open(lock)?;
        owner
            .try_lock()
            .map_err(|_| anyhow::anyhow!("Copy already in progress"))?;
        private_file(&path)?;
        private_file(&info)?;
        let saved = fs::read(&info)
            .ok()
            .and_then(|v| serde_json::from_slice::<Value>(&v).ok())
            .unwrap_or(Value::Null);
        let valid = ["version", "source", "target"]
            .iter()
            .all(|k| saved[*k] == state[*k])
            && saved["offset"]
                .as_u64()
                .is_some_and(|n| n <= state["source"][0].as_u64().unwrap());
        if metadata(&path)?.is_some() {
            writable(&path)?;
            if !valid {
                fs::remove_file(&path)?;
            }
        }
        if metadata(&path)?.is_none() {
            File::create_new(&path)?;
        }
        atomic(&info, &serde_json::to_vec(&state)?)?;
        Ok(Self {
            path,
            temp: None,
            checkpoint: Some((owner, info, state)),
        })
    }
    fn finish(self, ok: bool) -> Result<()> {
        if !ok && metadata(&self.path)?.is_some() {
            private_file(&self.path)?;
            writable(&self.path)?;
        }
        if let Some((lock, info, mut state)) = self.checkpoint {
            if ok {
                fs::remove_file(&info)?;
            } else {
                state["offset"] = json!(fs::metadata(&self.path)?.len());
                atomic(&info, &serde_json::to_vec(&state)?)?;
            }
            drop(lock);
            #[cfg(windows)]
            {
                let _ = fs::remove_file(info.with_extension("lock"));
                let _ = fs::remove_dir(info.parent().unwrap());
            }
        }
        drop(self.temp);
        Ok(())
    }
}
fn prefix(src: &mut File, dst: &mut File, size: u64, progress: &Progress) -> Result<u64> {
    let limit = size.min(dst.metadata()?.len());
    if limit == 0 {
        return Ok(0);
    }
    let mut a = vec![0; 1024 * 1024];
    let mut b = a.clone();
    let mut pos = 0;
    while pos < limit {
        progress.check()?;
        let n = (limit - pos).min(a.len() as u64) as usize;
        src.read_exact(&mut a[..n])?;
        dst.read_exact(&mut b[..n])?;
        if a[..n] != b[..n] {
            pos += a[..n].iter().zip(&b).take_while(|(x, y)| x == y).count() as u64;
            break;
        }
        pos += n as u64;
    }
    Ok(pos)
}
fn buffered(
    src: &mut File,
    dst: &mut File,
    offset: u64,
    size: u64,
    progress: &Progress,
) -> Result<()> {
    dst.set_len(offset)?;
    dst.seek(SeekFrom::Start(offset))?;
    src.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0; size.clamp(1, 4 * 1024 * 1024) as usize];
    loop {
        progress.check()?;
        let n = src.read(&mut buf)?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n])?;
        progress.bytes.fetch_add(n as u64, Relaxed);
    }
    let m = src.metadata()?;
    dst.set_modified(m.modified()?)?;
    dst.set_permissions(m.permissions())?;
    Ok(())
}
fn commit(stage: &Path, dst: &Path, d: &Diff, target: &Value, progress: &Progress) -> Result<()> {
    let validate = || -> Result<()> {
        progress.check()?;
        check_file(dst, d.target)?;
        if d.target.is_some() {
            ensure!(
                signature(&File::open(dst)?)? == *target,
                "Destination replaced"
            );
        }
        Ok(())
    };
    validate()?;
    let read_only = metadata(dst)?
        .filter(|m| m.permissions().readonly())
        .map(|m| m.permissions());
    if read_only.is_some() {
        writable(dst)?;
    }
    let result = validate().and_then(|_| Ok(fs::rename(stage, dst)?));
    if result.is_err()
        && let Some(perm) = read_only
        && let Ok(f) = File::open(dst)
    {
        let (dev, ino, _) = identity(&f)?;
        if target[2] == dev && target[3] == ino {
            fs::set_permissions(dst, perm)?;
        }
    }
    result
}
fn copy(root: &Root, d: &Diff, progress: &Progress) -> Result<()> {
    let from = root.src(&d.rel);
    let to = root.dest(&d.rel);
    let expected = if root.pair.file() {
        root.real_target.clone()
    } else {
        root.real_target.join(canonical_key(&d.rel))
    };
    ensure!(resolved(&to)? == expected, "Target path redirected");
    let real_src = if root.directory {
        root.real_source.join(canonical_key(&d.rel))
    } else {
        root.real_source.clone()
    };
    ensure!(resolved(&from)? == real_src, "Source path redirected");
    check_file(&from, d.source)?;
    check_file(&to, d.target)?;
    let mut src = File::open(&from)?;
    let initial = signature(&src)?;
    let target = if d.target.is_some() {
        signature(&File::open(&to)?)?
    } else {
        Value::Null
    };
    fs::create_dir_all(to.parent().unwrap())?;
    ensure!(resolved(&to)? == expected, "Target path redirected");
    #[cfg(windows)]
    let plain = windows::plain(&from);
    #[cfg(not(windows))]
    let plain = true;
    let state = (plain && d.size >= RESUME)
        .then(|| json!({"version":1,"source":initial,"target":target,"offset":0}));
    let stage = Stage::create(&from, &to, state)?;
    let result = (|| -> Result<()> {
        let mut opts = OpenOptions::new();
        opts.read(true).write(true);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.share_mode(3);
        }
        let mut dst = opts.open(&stage.path)?;
        let id = identity(&dst)?;
        ensure!(id.2 == 1, "Invalid staging link count");
        let offset = prefix(&mut src, &mut dst, d.size, progress)?;
        #[cfg(windows)]
        let native = offset == 0
            && (!plain || d.size >= 1024 * 1024)
            && windows::native(&from, &stage.path, &dst, progress, plain)?;
        #[cfg(not(windows))]
        let native = false;
        if !native {
            buffered(&mut src, &mut dst, offset, d.size, progress)?;
        }
        dst.sync_all()?;
        ensure!(
            dst.metadata()?.len() == d.size && signature(&src)? == initial,
            "Source changed or copy incomplete"
        );
        drop(dst);
        private_file(&stage.path)?;
        ensure!(
            identity(&File::open(&stage.path)?)? == id,
            "Staged file replaced"
        );
        ensure!(
            resolved(&to)? == expected && signature(&File::open(&from)?)? == initial,
            "Path changed during copy"
        );
        commit(&stage.path, &to, d, &target, progress)
    })();
    stage.finish(result.is_ok())?;
    result
}
// False means that a protected descendant appeared after the scan.
// Preserve the directory and its snapshot in that case.
fn remove(root: &Root, d: &Diff, progress: &Progress, rules: &rules::Rules) -> Result<bool> {
    progress.check()?;
    ensure!(
        fs::symlink_metadata(&root.source)?.is_dir(),
        "Source directory disappeared"
    );
    let path = root.dest(&d.rel);
    ensure!(
        root.directory && resolved(&path)? == root.real_target.join(canonical_key(&d.rel)),
        "Target redirected"
    );
    ensure!(
        metadata(&root.src(&d.rel))?.is_none(),
        "Source appeared since scan"
    );
    let Some(m) = metadata(&path)? else {
        return Ok(true);
    };
    ensure!(!link(&m), "Target is a link");
    if d.status == ExtraDir {
        ensure!(m.is_dir(), "Target type changed");
        if let Err(e) = fs::remove_dir(&path) {
            if e.kind() != std::io::ErrorKind::DirectoryNotEmpty {
                return Err(e.into());
            }
            let matcher = rules.matcher(&root.pair)?;
            for item in fs::read_dir(&path)? {
                progress.check()?;
                let item = item?;
                let meta = item.metadata()?;
                if !link(&meta)
                    && !meta.permissions().readonly()
                    && matcher(&d.rel.join(item.file_name()), meta.is_dir())
                        == rules::Match::Visible
                {
                    return Err(e.into());
                }
            }
            return Ok(false);
        }
    } else {
        ensure!(!m.permissions().readonly(), "Protected target");
        check_file(&path, d.target)?;
        fs::remove_file(path)?;
    }
    Ok(true)
}
pub fn sync(dir: &Path, cfg: &Config, plan: &Plan, progress: &Progress) -> Result<()> {
    let mut db = snapshot::open(dir)?;
    progress.check()?;
    let rules = rules::Rules::load(dir)?;
    let mut current = plan.clone();
    current.apply_rules(&rules, progress)?;
    for root in &current.roots {
        root.verify()?;
    }
    let mut jobs: Vec<_> = current
        .items
        .iter()
        .filter(|d| d.status.actionable(cfg.mirror_mode))
        .collect();
    progress.total.store(jobs.len(), Relaxed);
    let split = jobs
        .iter()
        .filter(|d| matches!(d.status, New | Modified))
        .count();
    jobs.sort_by_key(|d| {
        (
            matches!(d.status, Extra | ExtraDir),
            std::cmp::Reverse(d.rel.components().count()),
        )
    });
    let run = |d: &&Diff| {
        let root = &current.roots[d.group];
        progress.check()?;
        let thread = std::thread::current().id();
        progress
            .active
            .lock()
            .unwrap()
            .insert(thread, d.rel.clone());
        let result = if matches!(d.status, New | Modified) {
            copy(root, d, progress).map(|_| true)
        } else {
            remove(root, d, progress, &rules)
        };
        progress.active.lock().unwrap().remove(&thread);
        progress.done.fetch_add(1, Relaxed);
        result.with_context(|| d.path.display().to_string())
    };
    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(cfg.copy_workers.clamp(1, split.max(1)))
        .build()?;
    let mut results = pool.install(|| jobs[..split].par_iter().map(run).collect::<Vec<_>>());
    // Never delete after a failed copy. Remove only confirmed entries, deepest first.
    if results.iter().all(Result::is_ok) && split < jobs.len() {
        for root in &current.roots {
            root.verify()?;
        }
        let mut preserved = std::collections::HashSet::new();
        for d in &jobs[split..] {
            if progress.cancel.load(Relaxed) {
                break;
            }
            let result = if d.status == ExtraDir && preserved.contains(&d.path) {
                progress.done.fetch_add(1, Relaxed);
                Ok(false)
            } else {
                run(d)
            };
            if matches!(result, Ok(false))
                && let Some(parent) = d.path.parent()
            {
                preserved.insert(parent.to_owned());
            }
            results.push(result);
        }
    }
    let tx = db.transaction()?;
    let mut errors = vec![];
    for (d, r) in jobs.iter().zip(results) {
        match r {
            Ok(false) => {}
            Ok(true) => snapshot::record(&tx, &current.roots[d.group], d)?,
            Err(e) => errors.push(format!("{e:#}")),
        }
    }
    tx.commit()?;
    progress.failed.store(errors.len(), Relaxed);
    progress.check()?;
    ensure!(
        errors.is_empty(),
        "{}",
        cfg.lang()
            .format("sync_failed_msg", &[&errors.len(), &errors.join("\n")])
    );
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resume_checks_corruption_and_ownership() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("source");
        let dst = dir.path().join("target");
        fs::write(&src, b"123456789")?;
        let state =
            json!({"version":1,"source":signature(&File::open(&src)?)?,"target":null,"offset":0});
        let stage = Stage::create(&src, &dst, Some(state.clone()))?;
        assert!(Stage::create(&src, &dst, Some(state.clone())).is_err());
        fs::write(&stage.path, b"123400000")?;
        stage.finish(false)?;
        let stage = Stage::create(&src, &dst, Some(state.clone()))?;
        let mut a = File::open(&src)?;
        let mut b = File::options().read(true).write(true).open(&stage.path)?;
        let p = Progress::default();
        let offset = prefix(&mut a, &mut b, 9, &p)?;
        assert_eq!(offset, 4);
        buffered(&mut a, &mut b, offset, 9, &p)?;
        drop(b);
        assert_eq!(p.bytes.load(Relaxed), 5);
        assert_eq!(fs::read(&stage.path)?, b"123456789");
        stage.finish(false)?;
        let mut other = state;
        other["target"] = json!([1, 2, 3, 4]);
        let stage = Stage::create(&src, &dst, Some(other))?;
        assert_eq!(fs::metadata(&stage.path)?.len(), 0);
        Ok(())
    }
    #[test]
    fn hard_linked_stage_is_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("data");
        fs::write(&path, "keep")?;
        let link = dir.path().join("alias");
        fs::hard_link(&path, &link)?;
        assert!(private_file(&link).is_err());
        Ok(())
    }
}
