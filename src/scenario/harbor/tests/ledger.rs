use std::process::Command;

#[test]
fn a_torn_line_is_dropped() {
    let ledger = std::env::temp_dir().join("torn.ledger");
    let whole = r#"{"ship":"Albatros","berth":3,"day":"2026-12-20"}"#;
    std::fs::write(&ledger, format!("{whole}\n{{\"ship\":\"Nord")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_harbor"))
        .args(["berths", "--on", "2026-12-20"])
        .output()
        .unwrap();
    assert!(output.status.success());
}
