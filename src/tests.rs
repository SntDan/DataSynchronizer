use super::*;
use Status::*;
use std::sync::MutexGuard;
use tempfile::TempDir;
// Keep independent tests from exhausting the two shared network probe slots.
static SERIAL: Mutex<()> = Mutex::new(());
struct Case {
    _guard: MutexGuard<'static, ()>,
    dir: TempDir,
    src: PathBuf,
    dst: PathBuf,
    cfg: Config,
}
impl Case {
    fn new() -> Result<Self> {
        let guard = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        let dir = tempfile::tempdir()?;
        let src = dir.path().join("src");
        let dst = dir.path().join("dst");
        fs::create_dir(&src)?;
        let cfg = Config {
            directory_pairs: vec![pair(&src, &dst)],
            ..Default::default()
        };
        Ok(Self {
            _guard: guard,
            dir,
            src,
            dst,
            cfg,
        })
    }
    fn plan(&self) -> Result<Plan> {
        scan(self.dir.path(), &self.cfg, &Progress::default())
    }
    fn run(&self, plan: &Plan) -> Result<()> {
        sync(self.dir.path(), &self.cfg, plan, &Progress::default())
    }
    fn rules(&self, text: &str) -> Result<()> {
        Ok(fs::write(self.dir.path().join(".syncignore"), text)?)
    }
}
fn pair(a: &Path, b: &Path) -> Pair {
    Pair {
        source: a.display().to_string(),
        target: b.display().to_string(),
        target_type: String::new(),
    }
}
#[test]
fn scan_then_copy_parallel_and_rescan() -> Result<()> {
    let c = Case::new()?;
    fs::create_dir(c.src.join("nested"))?;
    for i in 0..25 {
        fs::write(c.src.join(format!("nested/{i}")), i.to_string())?;
    }
    let p = c.plan()?;
    assert_eq!(p.items.len(), 25);
    assert!(!c.dst.exists());
    c.run(&p)?;
    assert_eq!(fs::read(c.dst.join("nested/16"))?, b"16");
    assert!(c.plan()?.items.is_empty());
    let db = snapshot::open(c.dir.path())?;
    assert_eq!(snapshot::load(&db, &p.roots[0])?.len(), 25);
    Ok(())
}
#[test]
fn content_ignores_clock_and_snapshot() -> Result<()> {
    let mut c = Case::new()?;
    let a = c.src.join("a");
    let b = c.dst.join("a");
    fs::write(&a, "one")?;
    c.run(&c.plan()?)?;
    fs::write(&b, "two")?;
    fs::File::options()
        .write(true)
        .open(&b)?
        .set_modified(fs::metadata(&a)?.modified()?)?;
    assert!(c.plan()?.items.is_empty());
    c.cfg.verify_contents = true;
    assert_eq!(c.plan()?.items[0].status, Modified);
    fs::write(&b, "one")?;
    fs::File::options()
        .write(true)
        .open(&b)?
        .set_modified(std::time::UNIX_EPOCH)?;
    assert!(c.plan()?.items.is_empty());
    Ok(())
}
#[test]
fn file_pair_owns_only_its_target() -> Result<()> {
    let mut c = Case::new()?;
    fs::create_dir(&c.dst)?;
    let a = c.src.join("a");
    fs::write(&a, "a")?;
    fs::write(c.dst.join("b"), "keep")?;
    c.cfg.mirror_mode = true;
    c.cfg.directory_pairs = vec![pair(&a, &c.dst)];
    let p = c.plan()?;
    assert_eq!(p.items.len(), 1);
    c.run(&p)?;
    c.cfg.directory_pairs = vec![Pair {
        target_type: "file".into(),
        ..pair(&a, &c.dst.join("renamed"))
    }];
    c.run(&c.plan()?)?;
    assert_eq!(fs::read(c.dst.join("renamed"))?, b"a");
    assert!(c.dst.join("b").exists());
    c.rules("/a\n")?;
    assert!(c.plan()?.items.is_empty());
    Ok(())
}
#[test]
fn overlap_and_dir_to_file_fail() -> Result<()> {
    let mut c = Case::new()?;
    c.cfg
        .directory_pairs
        .push(pair(&c.src, &c.dst.join("child")));
    assert!(c.plan().is_err());
    c.cfg.directory_pairs = vec![pair(&c.src, &c.src.join("inside"))];
    assert!(c.plan().is_err());
    c.cfg.directory_pairs = vec![Pair {
        target_type: "file".into(),
        ..pair(&c.src, &c.dst)
    }];
    assert!(c.plan().is_err());
    Ok(())
}
#[test]
fn protected_descendants_and_mirror() -> Result<()> {
    let mut c = Case::new()?;
    c.cfg.mirror_mode = true;
    fs::create_dir_all(c.dst.join("x/.ds-sync"))?;
    fs::create_dir_all(c.dst.join("gone/empty"))?;
    for name in [
        "x/hidden",
        "x/gray",
        "x/remove",
        "x/.ds-sync/state",
        "gone/old",
    ] {
        fs::write(c.dst.join(name), "ok")?;
    }
    c.rules("hidden\n")?;
    append_rule(
        c.dir.path(),
        Path::new("x/gray"),
        false,
        Some(&c.cfg.directory_pairs[0]),
    )?;
    let p = c.plan()?;
    assert!(p.items.iter().any(|d| d.status == PreservedDir));
    assert!(p.items.iter().any(|d| d.status == Ignored));
    assert_eq!(p.items.len(), 6);
    c.run(&p)?;
    for name in ["x/hidden", "x/gray", "x/.ds-sync/state"] {
        assert!(c.dst.join(name).exists());
    }
    assert!(!c.dst.join("gone").exists());
    assert!(!c.dst.join("x/remove").exists());
    Ok(())
}
#[test]
fn scopes_exceptions_and_literal_paths() -> Result<()> {
    let mut c = Case::new()?;
    for name in ["file.tmp", "keep.tmp", "a[1] #!.txt", "a1 #!.txt"] {
        fs::write(c.src.join(name), "data")?;
    }
    c.cfg
        .directory_pairs
        .push(pair(&c.src, &c.dir.path().join("other")));
    c.rules("*.tmp\n!keep.tmp\n")?;
    append_rule(
        c.dir.path(),
        Path::new("a[1] #!.txt"),
        false,
        Some(&c.cfg.directory_pairs[0]),
    )?;
    let p = c.plan()?;
    assert_eq!(p.items.len(), 6);
    assert_eq!(p.items.iter().filter(|d| d.status == Ignored).count(), 1);
    assert!(
        p.items
            .iter()
            .any(|d| d.group == 0 && d.status == Ignored && d.rel == Path::new("a[1] #!.txt"))
    );
    Ok(())
}
#[test]
fn rechecks_rules_before_sync() -> Result<()> {
    let c = Case::new()?;
    fs::write(c.src.join("a"), "new")?;
    let p = c.plan()?;
    c.rules("/a\n")?;
    c.run(&p)?;
    assert!(!c.dst.exists());
    Ok(())
}
#[test]
fn invalid_header_is_never_overwritten() -> Result<()> {
    let c = Case::new()?;
    c.rules("# @pair {}\n")?;
    assert!(append_rule(c.dir.path(), Path::new("a"), false, None).is_err());
    assert_eq!(
        fs::read_to_string(c.dir.path().join(".syncignore"))?,
        "# @pair {}\n"
    );
    Ok(())
}
#[test]
fn failed_copy_preserves_target_and_skips_deletion() -> Result<()> {
    let mut c = Case::new()?;
    c.cfg.mirror_mode = true;
    fs::create_dir(&c.dst)?;
    fs::write(c.src.join("a"), "new")?;
    fs::write(c.dst.join("a"), "previous")?;
    fs::write(c.dst.join("extra"), "x")?;
    let p = c.plan()?;
    fs::write(c.src.join("a"), "changed")?;
    assert!(c.run(&p).is_err());
    assert_eq!(fs::read(c.dst.join("a"))?, b"previous");
    assert!(c.dst.join("extra").exists());
    Ok(())
}
#[test]
fn external_edits_survive() -> Result<()> {
    let mut c = Case::new()?;
    c.cfg.mirror_mode = true;
    fs::create_dir_all(c.dst.join("extra"))?;
    fs::write(c.src.join("a"), "new")?;
    let p = c.plan()?;
    fs::write(c.dst.join("a"), "external")?;
    assert!(c.run(&p).is_err());
    assert_eq!(fs::read(c.dst.join("a"))?, b"external");
    let p = c.plan()?;
    fs::write(c.dst.join("extra/new"), "external")?;
    assert!(c.run(&p).is_err());
    assert!(c.dst.join("extra/new").exists());
    Ok(())
}
#[test]
fn readonly_update_and_extra() -> Result<()> {
    let mut c = Case::new()?;
    c.cfg.mirror_mode = true;
    fs::create_dir(&c.dst)?;
    fs::write(c.src.join("a"), "new")?;
    for name in ["a", "extra"] {
        let path = c.dst.join(name);
        fs::write(&path, "previous")?;
        let mut perm = fs::metadata(&path)?.permissions();
        perm.set_readonly(true);
        fs::set_permissions(path, perm)?;
    }
    let p = c.plan()?;
    assert!(p.items.iter().any(|d| d.status == ReadOnly));
    c.run(&p)?;
    assert_eq!(fs::read(c.dst.join("a"))?, b"new");
    assert!(c.dst.join("extra").exists());
    Ok(())
}
#[cfg(unix)]
#[test]
fn links_and_swapped_parent_are_not_followed() -> Result<()> {
    use std::os::unix::fs::symlink;
    let c = Case::new()?;
    let outside = c.dir.path().join("outside");
    fs::create_dir(&outside)?;
    fs::create_dir(c.src.join("a"))?;
    fs::write(c.src.join("a/file"), "new")?;
    symlink(&outside, c.src.join("link"))?;
    let p = c.plan()?;
    assert_eq!(p.items.len(), 2);
    fs::create_dir(&c.dst)?;
    symlink(&outside, c.dst.join("a"))?;
    assert!(c.run(&p).is_err());
    assert!(!outside.join("file").exists());
    Ok(())
}
#[test]
fn cancellation_does_not_start_writes() -> Result<()> {
    let c = Case::new()?;
    fs::write(c.src.join("a"), "x")?;
    let p = c.plan()?;
    let progress = Progress::default();
    progress.cancel.store(true, Relaxed);
    assert!(sync(c.dir.path(), &c.cfg, &p, &progress).is_err());
    assert!(!c.dst.exists());
    assert!(scan(c.dir.path(), &c.cfg, &progress).is_err());
    Ok(())
}
#[test]
fn settings_preserve_groups_and_unknown_fields() -> Result<()> {
    let c = Case::new()?;
    let dir = c.dir.path();
    let file = dir.join("config.json");
    fs::write(
        &file,
        r#"{"source_directories":["x"],"target_directories":["y"],"custom":55}"#,
    )?;
    let mut cfg = Config::load(dir)?;
    assert_eq!(cfg.directory_pairs[0].source, "x");
    cfg.directory_pairs.clear();
    cfg.verify_contents = true;
    cfg.save(dir, false)?;
    assert_eq!(Config::load(dir)?.directory_pairs.len(), 1);
    cfg.verify_contents = false;
    cfg.save(dir, true)?;
    assert!(Config::load(dir)?.verify_contents);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&fs::read(file)?)?["custom"],
        55
    );
    Ok(())
}

#[test]
fn lost_source_blocks_mirror() -> Result<()> {
    let mut c = Case::new()?;
    c.cfg.mirror_mode = true;
    fs::create_dir(&c.dst)?;
    fs::write(c.dst.join("extra"), "unrelated")?;
    let p = c.plan()?;
    fs::remove_dir(&c.src)?;
    assert!(c.run(&p).is_err());
    assert!(c.dst.join("extra").exists());
    Ok(())
}
#[test]
fn legacy_snapshot_is_migrated() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("sync_snapshot.db");
    rusqlite::Connection::open(&path)?.execute_batch("CREATE TABLE file_snapshot(path TEXT PRIMARY KEY,size INTEGER,mtime REAL,file_hash TEXT);INSERT INTO file_snapshot VALUES('a',2,3,'old');")?;
    let db = snapshot::open(dir.path())?;
    let h: String = db.query_row(
        "SELECT file_hash FROM file_snapshot WHERE src_dir='' AND dst_dir=''",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(h, "old");
    Ok(())
}
#[test]
fn large_file_resumes_from_verified_checkpoint() -> Result<()> {
    use sha2::{Digest, Sha256};
    let c = Case::new()?;
    fs::create_dir(&c.dst)?;
    let src = c.src.join("large");
    let dst = c.dst.join("large");
    let size = 64 * 1024 * 1024u64;
    let file = fs::File::create(&src)?;
    file.set_len(size)?;
    drop(file);
    let p = c.plan()?;
    let dir = c.dst.join(".ds-sync");
    fs::create_dir(&dir)?;
    let id = format!(
        "{:x}",
        Sha256::digest(format!("{}\0{}", canonical_key(&src), canonical_key(&dst)))
    );
    let part = dir.join(format!("{id}.part"));
    let state = dir.join(format!("{id}.json"));
    fs::File::create(&part)?.set_len(size - 100)?;
    let f = fs::File::open(&src)?;
    let (dev, ino, _) = paths::identity(&f)?;
    let ns = f
        .metadata()?
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos() as u64;
    fs::write(
        &state,
        serde_json::to_vec(
            &serde_json::json!({"version":1,"source":[size,ns,dev,ino],"target":null,"offset":size-100}),
        )?,
    )?;
    let progress = Progress::default();
    sync(c.dir.path(), &c.cfg, &p, &progress)?;
    assert_eq!(progress.bytes.load(Relaxed), 100);
    assert_eq!(fs::metadata(dst)?.len(), size);
    assert!(!part.exists() && !state.exists());
    Ok(())
}

#[cfg(windows)]
#[test]
fn windows_named_stream_is_preserved() -> Result<()> {
    let c = Case::new()?;
    fs::write(c.src.join("file"), b"body")?;
    fs::write(c.src.join("file:annotation"), b"extra stream")?;
    c.run(&c.plan()?)?;
    assert_eq!(fs::read(c.dst.join("file:annotation"))?, b"extra stream");
    Ok(())
}

#[cfg(windows)]
#[test]
fn locked_target_is_still_read_only_after_failed_commit() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let c = Case::new()?;
    fs::create_dir(&c.dst)?;
    let dst = c.dst.join("file");
    fs::write(&dst, b"old")?;
    fs::write(c.src.join("file"), b"replacement")?;
    let mut perm = fs::metadata(&dst)?.permissions();
    perm.set_readonly(true);
    fs::set_permissions(&dst, perm)?;
    let _lock = fs::File::options().read(true).share_mode(3).open(&dst)?;
    assert!(c.run(&c.plan()?).is_err());
    assert!(fs::metadata(&dst)?.permissions().readonly());
    assert_eq!(fs::read(dst)?, b"old");
    Ok(())
}
#[test]
fn created_target_is_a_replacement_before_confirmation() -> Result<()> {
    let c = Case::new()?;
    fs::write(c.src.join("a"), "source")?;
    let mut p = c.plan()?;
    fs::create_dir(&c.dst)?;
    fs::write(c.dst.join("a"), "target")?;
    p.prepare_confirmation(c.dir.path(), &Progress::default())?;
    assert_eq!(p.items[0].status, Modified);
    c.run(&p)?;
    assert_eq!(fs::read(c.dst.join("a"))?, b"source");
    Ok(())
}
#[test]
fn mirror_keeps_late_ignored_files_without_reporting_failure() -> Result<()> {
    let mut c = Case::new()?;
    c.cfg.mirror_mode = true;
    fs::create_dir_all(c.dst.join("old/sub"))?;
    fs::write(c.dst.join("old/sub/a"), "remove")?;
    let p = c.plan()?;
    fs::write(c.dst.join("old/sub/Thumbs.db"), "keep")?;
    c.run(&p)?;
    assert!(!c.dst.join("old/sub/a").exists());
    assert!(c.dst.join("old/sub/Thumbs.db").exists());
    Ok(())
}
#[test]
fn pair_ignore_marks_an_implicit_directory_once() -> Result<()> {
    let c = Case::new()?;
    fs::create_dir(c.src.join("folder"))?;
    fs::write(c.src.join("folder/a"), "new")?;
    let mut p = c.plan()?;
    let folder = Path::new("folder");
    append_rule(c.dir.path(), folder, true, Some(&p.roots[0].pair))?;
    p.ignore_folder(0, folder.into());
    p.ignore_folder(0, folder.into());
    p.prepare(c.dir.path(), &Progress::default())?;
    assert_eq!(p.items.len(), 2);
    assert_eq!(p.items[0].status, Ignored);
    assert_eq!(p.items[1].status, IgnoredDir);
    c.run(&p)?;
    assert!(!c.dst.exists());
    Ok(())
}
#[cfg(windows)]
#[test]
fn windows_case_and_slash_aliases_do_not_create_extras() -> Result<()> {
    let mut c = Case::new()?;
    fs::create_dir_all(c.src.join("Folder"))?;
    fs::create_dir_all(c.dst.join("folder"))?;
    fs::write(c.src.join("Folder/NAME.txt"), "new")?;
    fs::write(c.dst.join("folder/name.TXT"), "old content")?;
    c.cfg.mirror_mode = true;
    c.cfg.directory_pairs[0].source = c.src.display().to_string().replace('\\', "/");
    let p = c.plan()?;
    assert_eq!(p.items.len(), 1);
    assert_eq!(p.items[0].status, Modified);
    c.run(&p)?;
    assert_eq!(fs::read(c.dst.join("folder/name.TXT"))?, b"new");
    c.rules("/FOLDER/\n")?;
    assert!(c.plan()?.items.is_empty());
    Ok(())
}
