//! Dependencies point inward only (CLAUDE.md → Architecture): no layer
//! names one further out, in code or in tests.

use std::path::Path;

fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn no_layer_imports_an_outer_one() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let rules = [
        ("domain", &["application", "adapters", "infrastructure"][..]),
        ("application", &["adapters", "infrastructure"][..]),
        ("adapters", &["infrastructure"][..]),
    ];
    let mut broken = Vec::new();
    for (layer, outer) in rules {
        let mut files = Vec::new();
        sources(&root.join(layer), &mut files);
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            for (n, line) in text.lines().enumerate() {
                if line.trim_start().starts_with("//") {
                    continue;
                }
                for o in outer {
                    if line.contains(&format!("crate::{o}::"))
                        || line.contains(&format!("crate::{o};"))
                    {
                        broken.push(format!("{}:{}: {}", file.display(), n + 1, line.trim()));
                    }
                }
            }
        }
    }
    assert!(
        broken.is_empty(),
        "inner layer imports an outer one:\n{}",
        broken.join("\n")
    );
}
