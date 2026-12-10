#[cfg(unix)]
#[test]
fn offline_harness_contracts() {
    let result = std::process::Command::new("python3")
        .args(["tests/contracts.py", env!("CARGO_BIN_EXE_chimera")])
        .status()
        .unwrap();
    assert!(result.success());
}

#[cfg(any(
    all(target_os = "linux", target_arch = "x86_64"),
    all(target_os = "macos", target_arch = "aarch64")
))]
#[test]
fn documented_binary_install_and_upgrade() {
    let result = std::process::Command::new("python3")
        .args(["tests/install_fixture.py", env!("CARGO_BIN_EXE_chimera")])
        .status()
        .unwrap();
    assert!(result.success());
}
