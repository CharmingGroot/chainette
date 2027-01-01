//! Verifies the plugin in `plugins/chainette` against the documentation and the command.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn read(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap_or_else(|error| panic!("{path}: {error}"))
}

#[test]
fn the_references_are_copies_of_the_documentation() {
    for name in ["INDEX.md", "RULES.md", "CLI.md"] {
        let copy = format!("plugins/chainette/skills/chainette/references/{name}");
        assert!(
            read(&copy) == read(&format!("docs/{name}")),
            "docs/{name} has changed. Copy it to {copy}"
        );
    }
}

#[test]
fn the_plugin_has_the_version_of_the_workspace() {
    let plugin = read("plugins/chainette/.claude-plugin/plugin.json");
    let plugin: serde_json::Value = serde_json::from_str(&plugin).unwrap();
    assert_eq!(plugin["version"], env!("CARGO_PKG_VERSION"));
    let marketplace = read(".claude-plugin/marketplace.json");
    let marketplace: serde_json::Value = serde_json::from_str(&marketplace).unwrap();
    assert_eq!(marketplace["plugins"][0]["name"], plugin["name"]);
    let source = marketplace["plugins"][0]["source"].as_str().unwrap();
    assert!(
        root()
            .join(source)
            .join(".claude-plugin/plugin.json")
            .is_file()
    );
}

#[test]
fn the_example_of_the_skill_has_the_expected_result() {
    let skill = read("plugins/chainette/skills/chainette/SKILL.md");
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let [rules, topology, events, expected] = [
        "yaml rules",
        "yaml topology",
        "json events",
        "yaml expected",
    ]
    .map(|name| {
        let (_, block) = skill.split_once(&format!("```{name}\n")).expect(name);
        let (text, _) = block.split_once("```").unwrap();
        let path = directory.join(format!("skill-{}", name.replace(' ', "-")));
        fs::write(&path, text).unwrap();
        path
    });
    let output = Command::new(env!("CARGO_BIN_EXE_chainette"))
        .args(["test", "--rules"])
        .arg(rules)
        .arg("--topology")
        .arg(topology)
        .args([events, expected])
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{text}");
}
