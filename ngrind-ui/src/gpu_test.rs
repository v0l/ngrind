use std::path::Path;
use std::sync::{Mutex, MutexGuard};

const GPU_ENTRY_POINTS: &[&str] = &["render_probe(", "Run::start(", "backend::available("];

static LOCK: Mutex<()> = Mutex::new(());

pub fn exclusive() -> MutexGuard<'static, ()> {
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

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

fn test_functions(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        if line.trim() != "#[test]" {
            continue;
        }
        let start = (at..lines.len())
            .find(|&i| lines[i].contains("fn "))
            .unwrap();
        let end = (start + 1..lines.len())
            .find(|&i| lines[i].starts_with("    }"))
            .unwrap_or(lines.len() - 1);
        found.push((start + 1, lines[start..=end].join("\n")));
    }
    found
}

#[test]
fn every_test_that_touches_a_gpu_takes_the_shared_lock() {
    let mut files = Vec::new();
    sources(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
    let mut touching = 0;
    let mut missing = Vec::new();
    for file in files {
        if file.ends_with("gpu_test.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&file)
            .unwrap()
            .replace("\r\n", "\n");
        for (line, body) in test_functions(&text) {
            if GPU_ENTRY_POINTS.iter().any(|call| body.contains(call)) {
                touching += 1;
                if !body.contains("gpu_test::exclusive()") {
                    missing.push(format!("{}:{line}", file.display()));
                }
            }
        }
    }
    assert!(touching >= 4, "the audit found only {touching} tests");
    assert!(missing.is_empty(), "no shared gpu lock: {missing:?}");
}
