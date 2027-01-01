use super::*;
use ignore::gitignore::{Gitignore, GitignoreBuilder};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
const DEFAULT: &str = "# DataSynchronizer ignore rules (relative to each path pair).\n# @global\nThumbs.db\nthumbs.db\ndesktop.ini\nDesktop.ini\n.DS_Store\n$RECYCLE.BIN/\n";
#[derive(Clone, Hash, PartialEq, Eq, Serialize, Deserialize)]
struct Scope {
    source: String,
    target: String,
    #[serde(default)]
    target_is_file: bool,
}
impl Scope {
    fn normalized(self) -> Result<Self> {
        let norm = |s: String| -> Result<String> {
            ensure!(!s.is_empty(), "Invalid # @pair");
            Ok(canonical_key(&std::path::absolute(s)?))
        };
        Ok(Self {
            source: norm(self.source)?,
            target: norm(self.target)?,
            ..self
        })
    }
    fn new(p: &Pair) -> Result<Self> {
        Self {
            source: p.source.clone(),
            target: p.target.clone(),
            target_is_file: p.file(),
        }
        .normalized()
    }
}
pub struct Rules {
    global: Gitignore,
    pairs: HashMap<Scope, Gitignore>,
}
#[derive(PartialEq, Eq)]
pub enum Match {
    Hidden,
    Ignored,
    Visible,
}
pub fn ensure_rules(dir: &Path) -> Result<()> {
    let p = dir.join(".syncignore");
    if !p.try_exists()? {
        atomic(&p, DEFAULT.as_bytes())?;
    }
    Ok(())
}
impl Rules {
    pub fn load(dir: &Path) -> Result<Self> {
        ensure_rules(dir)?;
        Self::parse(&fs::read_to_string(dir.join(".syncignore"))?)
    }
    fn parse(text: &str) -> Result<Self> {
        let mut groups: HashMap<Option<Scope>, GitignoreBuilder> = HashMap::new();
        let mut scope = None;
        for line in text.trim_start_matches('\u{feff}').lines() {
            if line.trim() == "# @global" {
                scope = None
            } else if let Some(s) = line.trim().strip_prefix("# @pair ") {
                scope = Some(serde_json::from_str::<Scope>(s)?.normalized()?);
            } else {
                let b = groups
                    .entry(scope.clone())
                    .or_insert_with(|| GitignoreBuilder::new(""));
                b.case_insensitive(cfg!(windows))?.add_line(None, line)?;
            }
        }
        let global = groups
            .remove(&None)
            .map(|b| b.build())
            .transpose()?
            .unwrap_or_else(Gitignore::empty);
        let mut pairs = HashMap::new();
        for (s, b) in groups {
            pairs.insert(s.unwrap(), b.build()?);
        }
        Ok(Self { global, pairs })
    }
    pub fn matcher(&self, p: &Pair) -> Result<impl Fn(&Path, bool) -> Match + '_> {
        let pair = self.pairs.get(&Scope::new(p)?);
        Ok(move |rel: &Path, dir: bool| {
            let matches = |g: &Gitignore| {
                rel.ancestors()
                    .take_while(|a| !a.as_os_str().is_empty())
                    .any(|a| g.matched(a, dir || a != rel).is_ignore())
            };
            if rel
                .components()
                .any(|c| key(Path::new(c.as_os_str())) == ".ds-sync")
                || matches(&self.global)
            {
                Match::Hidden
            } else if pair.is_some_and(matches) {
                Match::Ignored
            } else {
                Match::Visible
            }
        })
    }
}
pub fn append_rule(dir: &Path, rel: &Path, folder: bool, pair: Option<&Pair>) -> Result<()> {
    ensure_rules(dir)?;
    let path = dir.join(".syncignore");
    let mut text = fs::read_to_string(&path)?;
    let name = rel
        .to_str()
        .context("Unsupported filename")?
        .replace('\\', "/");
    ensure!(
        !name.is_empty() && !name.contains(['\n', '\r']),
        "Invalid ignore path"
    );
    if !text.ends_with('\n') {
        text.push('\n')
    }
    match pair {
        Some(p) => text.push_str(&format!(
            "# @pair {}\n",
            serde_json::to_string(&Scope::new(p)?)?
        )),
        None => text.push_str("# @global\n"),
    }
    text.push('/');
    for c in name.chars() {
        if "*?[]#! {}".contains(c) {
            text.push('\\')
        }
        text.push(c)
    }
    if folder {
        text.push('/')
    }
    text.push('\n');
    Rules::parse(&text)?;
    atomic(&path, text.as_bytes())
}
