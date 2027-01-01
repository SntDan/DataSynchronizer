use super::*;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Pair {
    pub source: String,
    pub target: String,
    pub target_type: String,
}
impl Pair {
    pub fn file(&self) -> bool {
        self.target_type == "file"
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub directory_pairs: Vec<Pair>,
    pub copy_workers: usize,
    pub default_language: String,
    pub verify_contents: bool,
    pub mirror_mode: bool,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            directory_pairs: vec![],
            copy_workers: 4,
            default_language: "en_US".into(),
            verify_contents: false,
            mirror_mode: false,
        }
    }
}
impl Config {
    pub fn lang(&self) -> Lang {
        Lang(self.default_language == "zh_CN")
    }
    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join("config.json");
        if !path.try_exists()? {
            atomic(&path, &serde_json::to_vec_pretty(&Self::default())?)?;
        }
        let mut v: Value = serde_json::from_slice(&fs::read(path)?)?;
        ensure!(v.is_object(), "Invalid config.json");
        if v["directory_pairs"].is_null() {
            let list = |k: &str| -> Result<Vec<String>> {
                if v[k].is_null() {
                    Ok(vec![])
                } else {
                    Ok(serde_json::from_value(v[k].clone())?)
                }
            };
            let (src, dst) = (list("source_directories")?, list("target_directories")?);
            let mut pairs = Vec::new();
            for i in 0..src.len().max(dst.len()) {
                pairs.push(Pair {
                    source: src.get(i).cloned().unwrap_or_default(),
                    target: dst.get(i).cloned().unwrap_or_default(),
                    ..Pair::default()
                });
            }
            v["directory_pairs"] = serde_json::to_value(pairs)?;
        }
        if let Some(n) = v["copy_workers"]
            .as_str()
            .and_then(|s| s.parse::<i64>().ok())
        {
            v["copy_workers"] = json!(n);
        }
        if let Some(n) = v["copy_workers"].as_i64() {
            v["copy_workers"] = json!(n.max(1));
        }
        for k in ["verify_contents", "mirror_mode"] {
            v[k] = json!(v[k].as_bool().unwrap_or(false));
        }
        if v["default_language"] != "zh_CN" {
            v["default_language"] = json!("en_US");
        }
        let mut config: Self = serde_json::from_value(v)?;
        for p in &mut config.directory_pairs {
            if !matches!(p.target_type.as_str(), "file" | "directory") {
                p.target_type.clear();
            }
        }
        Ok(config)
    }
    pub fn save(&self, dir: &Path, groups: bool) -> Result<()> {
        let path = dir.join("config.json");
        let mut data: Value = if path.try_exists()? {
            serde_json::from_slice(&fs::read(&path)?)?
        } else {
            serde_json::to_value(Self::default())?
        };
        ensure!(data.is_object(), "Invalid config.json");
        if groups {
            data["directory_pairs"] = json!(self.directory_pairs)
        } else {
            data["default_language"] = json!(self.default_language);
            data["mirror_mode"] = json!(self.mirror_mode);
            data["verify_contents"] = json!(self.verify_contents);
        }
        atomic(&path, &serde_json::to_vec_pretty(&data)?)
    }
}
