//! Build the complete index off the GUI thread. Index zero is the invisible root.
use crate::bridge::ffi::Node;
use data_synchronizer::{Plan, Progress};
use std::{collections::HashMap, path::PathBuf, sync::atomic::Ordering};

pub fn build(plan: &Plan, p: &Progress) -> anyhow::Result<Vec<Node>> {
    let mut nodes = vec![Node::default()];
    let mut ids = HashMap::new();
    for d in &plan.items {
        anyhow::ensure!(!p.cancel.load(Ordering::Relaxed), "Cancelled");
        let root = &plan.roots[d.group];
        let mut rel = PathBuf::new();
        let mut parent = 0;
        for part in std::iter::once(None).chain(d.rel.iter().map(Some)) {
            if let Some(name) = part {
                rel.push(name);
            }
            let key = if cfg!(windows) {
                rel.to_string_lossy().to_lowercase()
            } else {
                rel.display().to_string()
            };
            parent = *ids.entry((d.group, key)).or_insert_with(|| {
                let id = nodes.len();
                let name = part.map_or_else(
                    || {
                        format!(
                            "[{}] {} -> {}",
                            d.group + 1,
                            root.pair.source,
                            root.pair.target
                        )
                    },
                    |s| s.to_string_lossy().into_owned(),
                );
                nodes.push(Node {
                    parent,
                    group: d.group,
                    rel: rel.display().to_string(),
                    path: root.src(&rel).display().to_string(),
                    label: format!("[DIR] {name}"),
                    folder: true,
                    ..Node::default()
                });
                nodes[parent].children.push(id);
                id
            });
        }
        let node = &mut nodes[parent];
        node.status = d.status.label().into();
        node.path = d.path.display().to_string();
        node.folder = d.status.folder();
        node.extra = d.extra_group;
        node.label = format!(
            "[{}] {}",
            node.status,
            d.rel.file_name().unwrap().to_string_lossy()
        );
        if !node.folder {
            node.label.push_str(&format!(" ({} bytes)", d.size));
        }
    }
    drop(ids);
    for parent in 0..nodes.len() {
        if nodes[parent].children.is_empty() {
            continue;
        }
        anyhow::ensure!(!p.cancel.load(Ordering::Relaxed), "Cancelled");
        let mut buckets: [Vec<usize>; 4] = Default::default();
        for id in std::mem::take(&mut nodes[parent].children) {
            let n = &nodes[id];
            buckets[2 * usize::from(n.extra) + usize::from(!n.folder)].push(id);
        }
        let mut visible = vec![];
        for (i, mut bucket) in buckets.into_iter().enumerate() {
            if i % 2 == 1 && bucket.len() > 10 {
                let more = bucket.split_off(10);
                bucket.push(nodes.len());
                nodes.push(Node {
                    parent,
                    more,
                    label: "... Show All".into(),
                    extra: i == 3,
                    ..Node::default()
                });
            }
            visible.append(&mut bucket);
        }
        for (row, &id) in visible.iter().enumerate() {
            nodes[id].row = row;
        }
        nodes[parent].children = visible;
    }
    Ok(nodes)
}
