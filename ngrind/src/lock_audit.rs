use std::fs;
use std::path::Path;

const ENTRY_POINTS: &[(&str, &str)] = &[
    ("CudaContext::new(", "exclusive()"),
    ("adapters().await", "exclusive()"),
];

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
        let text = fs::read_to_string(&file).unwrap();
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
    let text = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/wgpu/device.rs"))
        .unwrap();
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
