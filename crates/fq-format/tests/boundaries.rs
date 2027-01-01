//! Checks which of our crates may depend on which, as `docs/architecture.md` promises.
//!
//! It covers the whole workspace. It is here because this crate already has `serde_json`,
//! which reads what cargo says about the workspace.

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    process::Command,
};

use serde_json::Value;

/// Crates that know nothing about the window, the interface or the operating system.
const CORE: [&str; 5] = ["fq-engine", "fq-time", "fq-model", "fq-dsp", "fq-devices"];
const NOT_IN_CORE: [&str; 6] = ["fq-ui", "fq-gfx", "fq-platform", "fq-app", "winit", "wgpu"];
const NOT_IN_UI: [&str; 2] = ["fq-platform", "winit"];

/// What cargo knows about every package, with all optional parts turned on, for every system.
fn metadata() -> Value {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--offline", "--locked", "--all-features"])
        .args(["--format-version", "1"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "cargo could not list the packages. If any are not downloaded yet, run \
         `cargo fetch --locked`.\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().unwrap()
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap()
}

/// Every package that `from` reaches, directly or not, with a shortest way to it.
fn reached(metadata: &Value, from: &str) -> BTreeMap<String, String> {
    let names: HashMap<_, _> = list(&metadata["packages"])
        .iter()
        .map(|package| (text(&package["id"]), text(&package["name"])))
        .collect();
    let nodes: HashMap<_, _> = list(&metadata["resolve"]["nodes"])
        .iter()
        .map(|node| (text(&node["id"]), list(&node["deps"])))
        .collect();
    let (start, _) = names.iter().find(|(_, name)| **name == from).unwrap();
    let mut ways = BTreeMap::new();
    let mut seen = HashSet::from([*start]);
    let mut waiting = VecDeque::from([(*start, from.to_owned())]);
    while let Some((id, way)) = waiting.pop_front() {
        for dependency in nodes[id] {
            let id = text(&dependency["pkg"]);
            if seen.insert(id) {
                let way = format!("{way} -> {}", names[id]);
                ways.entry(names[id].to_owned()).or_insert(way.clone());
                waiting.push_back((id, way));
            }
        }
    }
    ways
}

#[test]
fn crates_stay_within_their_boundaries() {
    let metadata = metadata();
    let packages = list(&metadata["packages"]);
    let rules = CORE
        .map(|from| (from, &NOT_IN_CORE[..]))
        .into_iter()
        .chain([("fq-ui", &NOT_IN_UI[..])]);
    let mut broken = Vec::new();
    for (from, forbidden) in rules {
        let ways = reached(&metadata, from);
        for name in forbidden {
            // Otherwise a renamed crate would pass without being checked.
            assert!(
                packages.iter().any(|package| package["name"] == *name),
                "there is no package called {name}, so change this test"
            );
            if let Some(way) = ways.get(*name) {
                broken.push(format!("{from} must not depend on {name}: {way}"));
            }
        }
    }

    let engine = packages
        .iter()
        .find(|package| package["name"] == "fq-engine");
    for dependency in list(&engine.unwrap()["dependencies"]) {
        let name = text(&dependency["name"]);
        if name != "rtsan-standalone" {
            broken.push(format!("fq-engine must not depend on {name}"));
        } else if dependency["optional"] != true {
            broken.push(format!("fq-engine must keep {name} optional"));
        }
    }
    assert!(broken.is_empty(), "\n{}", broken.join("\n"));
}
