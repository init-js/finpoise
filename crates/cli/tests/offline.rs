use std::process::Command;

#[test]
fn offline_commands_never_require_a_secret() {
    let home = tempfile::tempdir().unwrap();
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_finpoise-cli"))
            .env_clear()
            .env("HOME", home.path())
            .arg("symbols")
            .args(args)
            .output()
            .unwrap()
    };
    let out = cli(&["rebuild", "--exchange", "tsx"]);
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("No cached TO"));
    for cmd in [
        &["status"][..],
        &["search", "demo", "--exchange", "NYSE", "--currency", "USD"],
    ] {
        assert!(cli(cmd).status.success())
    }
}

#[test]
fn invalid_config_does_not_print_its_contents() {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join(".config/finpoise");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("secrets.toml");
    std::fs::write(&path, "[eodhd]\napi_key = 'synthetic-marker").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
    }
    let out = Command::new(env!("CARGO_BIN_EXE_finpoise-cli"))
        .env_clear()
        .env("HOME", home.path())
        .args(["symbols", "rebuild", "--re-fetch"])
        .output()
        .unwrap();
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success());
    assert!(error.contains("secrets.toml"));
    assert!(!error.contains("synthetic-marker"));
}
