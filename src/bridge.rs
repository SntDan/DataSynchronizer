use crate::tree;
use anyhow::{Result, ensure};
use data_synchronizer::{
    Config, Pair, Plan, Progress, Status::*, append_rule, initialize, scan, sync,
};
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering::Relaxed},
    thread,
    time::Instant,
};

#[cxx::bridge(namespace = "ds")]
pub mod ffi {
    struct Paths {
        source: String,
        target: String,
        kind: String,
    }
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Phase {
        Idle,
        Scan,
        Prepare,
        Refresh,
        Sync,
    }
    #[derive(Default)]
    struct Node {
        group: usize,
        rel: String,
        path: String,
        label: String,
        status: String,
        folder: bool,
        extra: bool,
        parent: usize,
        row: usize,
        children: Vec<usize>,
        more: Vec<usize>,
    }
    #[derive(Default)]
    struct Update {
        finished: bool,
        replace_tree: bool,
        stopped: bool,
        status: String,
        error: String,
        confirmation: String,
        name: String,
        speed: String,
        done: usize,
        total: usize,
    }
    unsafe extern "C++" {
        include!("ui/app.h");
        fn run() -> Result<i32>;
        #[cfg(feature = "ui-tests")]
        #[allow(dead_code)]
        fn verify_ui(output: &str) -> Result<()>;
    }
    extern "Rust" {
        type Engine;
        fn create(directory: &str) -> Box<Engine>;
        fn startup_error(self: &Engine) -> &str;
        fn text(self: &Engine, key: &str) -> &'static str;
        fn paths(self: &Engine) -> Vec<Paths>;
        fn save_paths(self: &mut Engine, paths: Vec<Paths>) -> Result<()>;
        fn chinese(self: &Engine) -> bool;
        fn verify(self: &Engine) -> bool;
        fn mirror(self: &Engine) -> bool;
        fn settings(self: &mut Engine, chinese: bool, verify: bool, mirror: bool) -> Result<()>;
        fn clear(self: &mut Engine);
        fn can_sync(self: &Engine) -> bool;
        fn summary(self: &Engine) -> String;
        fn count(self: &Engine) -> usize;
        fn take_nodes(self: &mut Engine) -> Vec<Node>;
        fn scan_paths(self: &mut Engine, paths: Vec<Paths>) -> Result<()>;
        fn ignore(
            self: &mut Engine,
            group: usize,
            rel: &str,
            folder: bool,
            global: bool,
        ) -> Result<()>;
        fn prepare(self: &mut Engine) -> Result<()>;
        fn confirm(self: &mut Engine) -> Result<()>;
        fn cancel(self: &Engine);
        fn phase(self: &Engine) -> Phase;
        fn poll(self: &mut Engine) -> Update;
    }
}
use ffi::{Node, Paths, Phase, Update};

type WorkerResult = Result<Option<(Plan, Vec<Node>)>>;
struct Worker {
    phase: Phase,
    progress: Arc<Progress>,
    handle: thread::JoinHandle<WorkerResult>,
    sample: (Instant, u64),
    name: String,
    speed: String,
}
pub struct Engine {
    dir: PathBuf,
    cfg: Config,
    startup_error: String,
    plan: Arc<Plan>,
    nodes: Vec<Node>,
    counts: [usize; 8],
    ready: bool,
    worker: Option<Worker>,
}
fn create(directory: &str) -> Box<Engine> {
    let dir = PathBuf::from(directory);
    let mut error = String::new();
    let cfg = Config::load(&dir).unwrap_or_else(|e| {
        error = e.to_string();
        Config::default()
    });
    if let Err(e) = initialize(&dir) {
        error = cfg.lang().format("ignore_error", &[&e]);
    }
    Box::new(Engine {
        dir,
        cfg,
        startup_error: error,
        plan: Arc::default(),
        nodes: vec![],
        counts: [0; 8],
        ready: false,
        worker: None,
    })
}
fn pairs(paths: Vec<Paths>) -> Vec<Pair> {
    paths
        .into_iter()
        .map(|p| Pair {
            source: p.source.trim().into(),
            target: p.target.trim().into(),
            target_type: p.kind,
        })
        .collect()
}
impl Engine {
    fn startup_error(&self) -> &str {
        &self.startup_error
    }
    fn text(&self, key: &str) -> &'static str {
        self.cfg.lang().get(key)
    }
    fn chinese(&self) -> bool {
        self.cfg.lang().0
    }
    fn verify(&self) -> bool {
        self.cfg.verify_contents
    }
    fn mirror(&self) -> bool {
        self.cfg.mirror_mode
    }
    fn paths(&self) -> Vec<Paths> {
        self.cfg
            .directory_pairs
            .iter()
            .map(|p| Paths {
                source: p.source.clone(),
                target: p.target.clone(),
                kind: p.target_type.clone(),
            })
            .collect()
    }
    fn save_paths(&mut self, paths: Vec<Paths>) -> Result<()> {
        let mut cfg = self.cfg.clone();
        cfg.directory_pairs = pairs(paths);
        cfg.save(&self.dir, true)?;
        self.cfg = cfg;
        Ok(())
    }
    fn settings(&mut self, chinese: bool, verify: bool, mirror: bool) -> Result<()> {
        let cfg = Config {
            default_language: if chinese { "zh_CN" } else { "en_US" }.into(),
            verify_contents: verify,
            mirror_mode: mirror,
            ..self.cfg.clone()
        };
        cfg.save(&self.dir, false)?;
        if self.verify() != verify {
            self.clear();
        }
        self.cfg = cfg;
        Ok(())
    }
    fn count(&self) -> usize {
        self.plan.items.len()
    }
    fn take_nodes(&mut self) -> Vec<Node> {
        std::mem::take(&mut self.nodes)
    }
    fn clear(&mut self) {
        self.plan = Arc::default();
        self.nodes.clear();
        self.ready = false;
        self.counts = [0; 8];
    }
    fn can_sync(&self) -> bool {
        self.ready
            && self.worker.is_none()
            && (self.counts[New as usize] + self.counts[Modified as usize] > 0
                || self.mirror()
                    && self.counts[Extra as usize] + self.counts[ExtraDir as usize] > 0)
    }
    fn summary(&self) -> String {
        let c = |s| self.counts[s as usize];
        self.cfg.lang().format(
            "scan_done",
            &[
                &c(New),
                &c(Modified),
                &(c(Extra) + c(ExtraDir)),
                &(c(Ignored) + c(IgnoredDir)),
                &c(ReadOnly),
            ],
        )
    }
    fn confirmation(&self) -> String {
        let lang = self.cfg.lang();
        let c = |s| self.counts[s as usize];
        let mut msg = lang.format(
            "sync_confirm_msg",
            &[&self.plan.roots.len(), &c(New), &c(Modified)],
        );
        msg += &if self.mirror() {
            lang.format("sync_confirm_mirror", &[&c(Extra), &c(ExtraDir)])
        } else {
            lang.format("sync_confirm_no_mirror", &[&(c(Extra) + c(ExtraDir))])
        };
        if c(ReadOnly) > 0 {
            msg += &lang.format("sync_read_only", &[&c(ReadOnly)])
        }
        msg
    }
    fn scan_paths(&mut self, paths: Vec<Paths>) -> Result<()> {
        let rows = pairs(paths);
        ensure!(
            !rows.is_empty()
                && rows
                    .iter()
                    .all(|p| !p.source.is_empty() && !p.target.is_empty()),
            "{}",
            self.text("warn_empty")
        );
        self.cfg.directory_pairs = rows;
        self.clear();
        self.start(Phase::Scan)
    }
    fn ignore(&mut self, group: usize, rel: &str, folder: bool, global: bool) -> Result<()> {
        let rel = PathBuf::from(rel);
        let root = self
            .plan
            .roots
            .get(group)
            .ok_or_else(|| anyhow::anyhow!("Unknown pair"))?;
        append_rule(&self.dir, &rel, folder, (!global).then_some(&root.pair))?;
        if folder && !global {
            Arc::make_mut(&mut self.plan).ignore_folder(group, rel);
        }
        self.start(Phase::Refresh)
    }
    fn prepare(&mut self) -> Result<()> {
        ensure!(self.can_sync(), "No pending changes");
        self.start(Phase::Prepare)
    }
    fn confirm(&mut self) -> Result<()> {
        ensure!(self.can_sync(), "No pending changes");
        self.ready = false;
        self.start(Phase::Sync)
    }
    fn phase(&self) -> Phase {
        self.worker.as_ref().map_or(Phase::Idle, |w| w.phase)
    }
    fn cancel(&self) {
        if let Some(w) = &self.worker {
            w.progress.cancel.store(true, Relaxed)
        }
    }
    fn start(&mut self, phase: Phase) -> Result<()> {
        ensure!(self.worker.is_none(), "Worker already running");
        let cfg = self.cfg.clone();
        let dir = self.dir.clone();
        let plan = self.plan.clone();
        let progress = Arc::new(Progress::default());
        let p = progress.clone();
        let handle = thread::Builder::new()
            .name("synchronizer".into())
            .spawn(move || {
                let result = match phase {
                    Phase::Scan => scan(&dir, &cfg, &p)?,
                    Phase::Prepare | Phase::Refresh => {
                        let mut next = (*plan).clone();
                        if phase == Phase::Prepare {
                            next.prepare_confirmation(&dir, &p)?;
                        } else {
                            next.prepare(&dir, &p)?;
                        }
                        next
                    }
                    Phase::Sync => {
                        sync(&dir, &cfg, &plan, &p)?;
                        return Ok(None);
                    }
                    _ => unreachable!(),
                };
                let nodes = tree::build(&result, &p)?;
                Ok(Some((result, nodes)))
            })?;
        self.worker = Some(Worker {
            phase,
            progress,
            handle,
            sample: (Instant::now(), 0),
            speed: "0 B/s".into(),
            name: String::new(),
        });
        Ok(())
    }
    fn poll(&mut self) -> Update {
        let mut u = Update::default();
        let Some(w) = &mut self.worker else { return u };
        let lang = self.cfg.lang();
        let p = &w.progress;
        if w.phase == Phase::Sync {
            u.done = p.done.load(Relaxed);
            u.total = p.total.load(Relaxed);
            u.status = lang.format("sync_prog", &[&u.done, &u.total]);
            if w.sample.0.elapsed().as_millis() >= 500 {
                let bytes = p.bytes.load(Relaxed);
                w.speed = speed((bytes - w.sample.1) as f64 / w.sample.0.elapsed().as_secs_f64());
                w.sample = (Instant::now(), bytes);
                w.name = p
                    .active
                    .lock()
                    .unwrap()
                    .values()
                    .next()
                    .and_then(|s| s.file_name())
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
            }
            u.speed = w.speed.clone();
            u.name = w.name.clone();
        } else if p.cancel.load(Relaxed) {
            u.status = lang.get("stopping").into()
        } else {
            u.status = p.status.lock().unwrap().clone()
        }
        if !w.handle.is_finished() {
            return u;
        }
        let w = self.worker.take().unwrap();
        let result = w
            .handle
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("Worker stopped unexpectedly")));
        u.finished = true;
        if w.progress.cancel.load(Relaxed) {
            self.clear();
            u.stopped = true;
            u.status = lang.get("scan_stopped").into();
            return u;
        }
        match result {
            Err(e) => {
                let msg = format!("{e:#}");
                u.error = match w.phase {
                    Phase::Sync => msg,
                    Phase::Refresh => lang.format("ignore_error", &[&msg]),
                    _ => lang.format("scan_error", &[&msg]),
                };
                u.status = if w.phase == Phase::Sync {
                    lang.format("sync_failed", &[&w.progress.failed.load(Relaxed).max(1)])
                } else {
                    u.error.clone()
                };
            }
            Ok(None) => u.status = lang.get("sync_done").into(),
            Ok(Some((plan, nodes))) => {
                if w.phase == Phase::Scan {
                    self.ready = true;
                    self.cfg.directory_pairs = plan.roots.iter().map(|r| r.pair.clone()).collect();
                }
                self.counts = [0; 8];
                for d in &plan.items {
                    self.counts[d.status as usize] += 1
                }
                self.plan = Arc::new(plan);
                self.nodes = nodes;
                u.replace_tree = true;
                u.status = self.summary();
                if w.phase == Phase::Prepare && self.can_sync() {
                    u.confirmation = self.confirmation();
                }
            }
        }
        u
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        self.cancel();
        if let Some(w) = self.worker.take() {
            let _ = w.handle.join();
        }
    }
}
fn speed(mut n: f64) -> String {
    for unit in ["B/s", "KB/s", "MB/s", "GB/s", "TB/s"] {
        if n < 1024. || unit == "TB/s" {
            return if unit == "B/s" {
                format!("{n:.0} {unit}")
            } else {
                format!("{n:.1} {unit}")
            };
        }
        n /= 1024.;
    }
    unreachable!()
}

#[cfg(all(test, feature = "ui-tests"))]
#[test]
fn qt_widgets_regression() -> Result<()> {
    let output = std::env::var("DS_RENDER_DIR").unwrap_or_else(|_| "target/qt-check".into());
    ffi::verify_ui(&output)?;
    Ok(())
}

#[cfg(test)]
#[test]
fn confirmation_is_required_and_consumed() -> Result<()> {
    use std::{fs, time::Duration};
    fn finish(engine: &mut Engine) -> Result<Update> {
        let start = Instant::now();
        loop {
            let update = engine.poll();
            ensure!(update.error.is_empty(), "{}", update.error);
            if update.finished {
                return Ok(update);
            }
            ensure!(start.elapsed() < Duration::from_secs(10), "Worker timeout");
            thread::sleep(Duration::from_millis(5));
        }
    }
    let temp = tempfile::tempdir()?;
    let src = temp.path().join("source");
    let dst = temp.path().join("target");
    fs::create_dir(&src)?;
    fs::create_dir(&dst)?;
    fs::write(src.join("测试.txt"), "hello")?;
    let mut engine = create(temp.path().to_str().unwrap());
    engine.scan_paths(vec![Paths {
        source: src.display().to_string(),
        target: dst.display().to_string(),
        kind: "directory".into(),
    }])?;
    assert!(finish(&mut engine)?.replace_tree);
    assert!(engine.can_sync());
    for _ in 0..2 {
        engine.prepare()?;
        assert!(!finish(&mut engine)?.confirmation.is_empty());
        assert!(!dst.join("测试.txt").exists());
    }
    engine.confirm()?;
    finish(&mut engine)?;
    assert_eq!(fs::read_to_string(dst.join("测试.txt"))?, "hello");
    assert!(!engine.can_sync());
    assert!(engine.confirm().is_err());
    Ok(())
}
