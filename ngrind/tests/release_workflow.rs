use std::fs;

fn workflow() -> String {
    fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../.github/workflows/release.yml")).unwrap()
}

#[test]
fn manual_run_takes_the_tag_from_an_input() {
    let text = workflow();
    assert!(text.contains("workflow_dispatch:\n    inputs:\n      tag:"));
    assert!(!text.contains("GITHUB_REF_NAME"));
    assert!(!text.contains("github.ref_name }}/") && !text.contains("${{ github.ref_name }}-"));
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
fn publishing_stays_on_tag_pushes() {
    let text = workflow();
    assert!(text.contains("if: startsWith(github.ref, 'refs/tags/')"));
}
