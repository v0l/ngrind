use std::fs;
use std::path::Path;

const ENTRY_POINTS: &[(&str, &str)] = &[
    ("CudaContext::new(", "exclusive()"),
    ("adapters().await", "exclusive()"),
];

fn read_source(path: &Path) -> String {
    fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

fn sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn enclosing_fn_before(lines: &[&str], at: usize) -> String {
    let start = (0..=at)
        .rev()
        .find(|&i| lines[i].contains("fn "))
        .unwrap_or(0);
    lines[start..=at].join("\n")
}

fn production_lines(text: &str) -> Vec<&str> {
    let cut = text.find("#[cfg(test)]\nmod tests").unwrap_or(text.len());
    text[..cut].lines().collect()
}

#[test]
fn every_device_entry_point_takes_the_shared_test_lock() {
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut seen = 0;
    let mut missing = Vec::new();
    for file in files {
        if file.ends_with("lock_audit.rs") {
            continue;
        }
        let text = read_source(&file);
        let lines = production_lines(&text);
        for (at, line) in lines.iter().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for (call, lock) in ENTRY_POINTS {
                if line.contains(call) {
                    seen += 1;
                    if !enclosing_fn_before(&lines, at).contains(lock) {
                        missing.push(format!("{}:{}: {call}", file.display(), at + 1));
                    }
                }
            }
        }
    }
    assert!(seen >= 4, "the audit found only {seen} entry points");
    assert!(missing.is_empty(), "no shared test lock: {missing:?}");
}

#[test]
fn wgpu_instances_are_made_only_inside_adapters() {
    let text = read_source(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/wgpu/device.rs"));
    let lines = production_lines(&text);
    for (at, line) in lines.iter().enumerate() {
        if line.contains("Instance::new(") {
            assert!(
                enclosing_fn_before(&lines, at).contains("fn adapters"),
                "wgpu Instance::new outside adapters at line {}",
                at + 1
            );
        }
    }
}

const NON_WASM_SECTION: &str = "[target.'cfg(not(target_arch = \"wasm32\"))'.dependencies]";
const NON_WASM_GATE: &str = "not(target_arch = \"wasm32\")";

fn dependency_names(section: &str) -> Vec<String> {
    let manifest =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    manifest
        .lines()
        .skip_while(|l| l.trim() != section)
        .skip(1)
        .take_while(|l| !l.trim_start().starts_with('['))
        .filter_map(|l| l.split('=').next().map(str::trim))
        .filter(|name| !name.is_empty())
        .map(|name| name.replace('-', "_"))
        .collect()
}

fn non_wasm_dependencies() -> Vec<String> {
    let manifest =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let shared: Vec<String> = manifest
        .lines()
        .filter(|l| l.starts_with('['))
        .filter(|l| l.contains("dependencies]") && *l != NON_WASM_SECTION)
        .flat_map(dependency_names)
        .collect();
    dependency_names(NON_WASM_SECTION)
        .into_iter()
        .filter(|d| !shared.contains(d))
        .collect()
}

#[test]
fn non_wasm_dependencies_are_only_named_behind_a_wasm_gate() {
    let deps = non_wasm_dependencies();
    assert!(deps.iter().any(|d| d == "flexi_logger"), "{deps:?}");
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut ungated = Vec::new();
    for file in files {
        if file.ends_with("lock_audit.rs") {
            continue;
        }
        let text = read_source(&file);
        let lines = production_lines(&text);
        let lines: Vec<&str> = lines
            .into_iter()
            .take_while(|l| l.trim() != "mod tests {")
            .collect();
        for (at, line) in lines.iter().enumerate() {
            if line.trim_start().starts_with("//") {
                continue;
            }
            for dep in &deps {
                if !line.contains(&format!("{dep}::")) {
                    continue;
                }
                let start = (0..=at)
                    .rev()
                    .find(|&i| {
                        let l = lines[i];
                        !l.is_empty()
                            && !l.starts_with([' ', '}', ')', ']', '#', '/'])
                    })
                    .unwrap_or(0);
                let attrs = (0..start)
                    .rev()
                    .take_while(|&i| lines[i].starts_with('#'))
                    .collect::<Vec<_>>();
                let gated = lines[start..=at]
                    .iter()
                    .chain(attrs.iter().map(|&i| &lines[i]))
                    .any(|l| l.contains("#[cfg") && l.contains(NON_WASM_GATE));
                if !gated {
                    ungated.push(format!("{}:{} names {dep}", file.display(), at + 1));
                }
            }
        }
    }
    assert!(ungated.is_empty(), "{ungated:#?}");
}
