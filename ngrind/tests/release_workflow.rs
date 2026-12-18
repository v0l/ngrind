use std::fs;

fn parse(raw: &str) -> String {
    raw.replace("\r\n", "\n")
}

fn raw_workflow() -> String {
    fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../.github/workflows/release.yml"
    ))
    .unwrap()
}

fn workflow() -> String {
    parse(&raw_workflow())
}

fn manual_run_input_is_declared(text: &str) -> bool {
    text.contains("workflow_dispatch:\n    inputs:\n      tag:")
}

#[test]
fn manual_run_takes_the_tag_from_an_input() {
    let text = workflow();
    assert!(manual_run_input_is_declared(&text));
    assert!(!text.contains("GITHUB_REF_NAME"));
    assert!(!text.contains("github.ref_name }}/") && !text.contains("${{ github.ref_name }}-"));
}

#[test]
fn a_crlf_checkout_reads_the_same_as_an_lf_one() {
    let crlf = raw_workflow().replace("\r\n", "\n").replace('\n', "\r\n");
    assert!(crlf.contains("\r\n"));
    let text = parse(&crlf);
    assert_eq!(text, workflow());
    assert!(manual_run_input_is_declared(&text));
}

#[test]
fn no_checkout_uses_the_tag_input() {
    let text = workflow();
    let checkouts = text.matches("actions/checkout@").count();
    let refs = text.matches("ref: ${{ github.ref }}").count();
    assert!(checkouts > 0);
    assert_eq!(checkouts, refs);
    assert!(!text.contains("inputs.tag || github.ref }}"));
}

#[test]
fn manual_run_without_a_tag_fails_with_a_clear_message() {
    let text = workflow();
    assert!(text.contains("TAG: ${{ github.event.inputs.tag || github.ref_name }}"));
    assert!(text.contains("give -f tag=vX.Y.Z for a manual run"));
    assert!(text.contains("=~ ^v[0-9]"));
}

#[test]
fn windows_cuda_build_tolerates_a_newer_msvc_stl() {
    let text = workflow();
    assert!(text.contains("cuda: \"13.2.2\""));
    let step = text
        .split("- name: allow newer msvc stl for nvcc")
        .nth(1)
        .expect("msvc stl step");
    let step = step.split("\n      - ").next().unwrap();
    assert!(step.contains("runner.os == 'Windows'"));
    assert!(step.contains("NVCC_APPEND_FLAGS=-D_ALLOW_COMPILER_AND_STL_VERSION_MISMATCH"));
    assert!(step.contains("GITHUB_ENV"));
}

#[test]
fn publishing_stays_on_tag_pushes() {
    let text = workflow();
    assert!(text.contains("if: startsWith(github.ref, 'refs/tags/')"));
}
