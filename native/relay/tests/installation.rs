use serde_json::{Value, json};
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const HOST: &str = "dev.memexinbrowser.relay.json";

fn command(action: &str, home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mib-relay"));
    command.args([action, "--home"]).arg(home);
    command
}

fn install(home: &Path, app: &Path, profiles: &[PathBuf]) -> Output {
    let mut command = command("install-host", home);
    command.arg("--app").arg(app);
    for profile in profiles {
        command.arg("--manifest-dir").arg(profile);
    }
    command.output().unwrap()
}

fn fixture(suffix: &str) -> (PathBuf, PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("mib-host-{}-{suffix}", std::process::id()));
    DirBuilder::new().mode(0o700).create(&root).unwrap();
    let app = root.join("test ' app.app");
    let executables = app.join("Contents/MacOS");
    fs::create_dir_all(&executables).unwrap();
    fs::copy(
        env!("CARGO_BIN_EXE_mib-relay"),
        executables.join("mib-relay"),
    )
    .unwrap();
    fs::write(executables.join("MemexInBrowserApp"), "").unwrap();
    let home = root.join("data");
    (root, home, app)
}

#[test]
fn migrates_a_python_host_and_removes_only_its_three_registrations() {
    let (root, home, app) = fixture("upgrade");
    let profiles: Vec<_> = (0..3)
        .map(|index| root.join(format!("Chrome {index}")))
        .collect();
    let existing = profiles[0].join(HOST);
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(home.join("bin"))
        .unwrap();
    fs::create_dir_all(&profiles[0]).unwrap();
    let wrapper = home.join("bin/mib-relay");
    fs::write(&wrapper, "#!/bin/sh\nexec previous/python\n").unwrap();
    fs::write(
        &existing,
        json!({
            "name":"dev.memexinbrowser.relay","type":"stdio","path":wrapper,
            "allowed_origins":["chrome-extension://hcdlhofaldajpddckbdlldojoahghofg/"],
        })
        .to_string(),
    )
    .unwrap();
    fs::write(
        home.join("relay.json"),
        json!({"launch":["old"],"manifests":[existing]}).to_string(),
    )
    .unwrap();
    fs::write(home.join("untouched"), "memory").unwrap();

    let result = install(&home, &app, &profiles);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let body = fs::read_to_string(&wrapper).unwrap();
    assert!(body.contains("Contents/MacOS/mib-relay") && !body.contains("python"));
    for profile in &profiles {
        let manifest: Value =
            serde_json::from_slice(&fs::read(profile.join(HOST)).unwrap()).unwrap();
        assert_eq!(
            manifest["path"],
            fs::canonicalize(&wrapper).unwrap().to_str().unwrap()
        );
        assert_eq!(
            manifest["allowed_origins"][0],
            "chrome-extension://hcdlhofaldajpddckbdlldojoahghofg/"
        );
    }
    let listener = UnixListener::bind(home.join("core.sock")).unwrap();
    let runtime = Command::new(&wrapper)
        .arg("chrome-extension://hcdlhofaldajpddckbdlldojoahghofg/")
        .output()
        .unwrap();
    assert!(runtime.status.success());
    drop(listener);
    let result = command("uninstall-host", &home).output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    for profile in &profiles {
        assert!(!profile.join(HOST).exists());
    }
    assert!(!home.join("relay.json").exists() && !wrapper.exists());
    assert_eq!(
        fs::read_to_string(home.join("untouched")).unwrap(),
        "memory"
    );
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn refuses_to_replace_another_data_folders_manifest() {
    let (root, first, app) = fixture("conflict");
    let second = root.join("second");
    let dir = root.join("shared");
    assert!(
        install(&first, &app, std::slice::from_ref(&dir))
            .status
            .success()
    );
    let manifest = dir.join(HOST);
    let prior = fs::read(&manifest).unwrap();
    assert!(!install(&second, &app, &[dir]).status.success());
    assert_eq!(fs::read(manifest).unwrap(), prior);
    assert!(!second.join("relay.json").exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn recovers_a_partially_written_wrapper_before_retrying() {
    let (root, home, app) = fixture("recover");
    let dir = root.join("Chrome");
    assert!(
        install(&home, &app, std::slice::from_ref(&dir))
            .status
            .success()
    );
    let wrapper = fs::canonicalize(home.join("bin/mib-relay")).unwrap();
    let original = fs::read_to_string(&wrapper).unwrap();
    let partial = "partial host change";
    let journal = home.join(".native-host-journal");
    fs::write(&wrapper, partial).unwrap();
    fs::write(
        &journal,
        json!([{
            "path":wrapper,"before":original,"after":partial
        }])
        .to_string(),
    )
    .unwrap();
    let retry = install(&home, &app, &[dir]);
    assert!(
        retry.status.success(),
        "{}",
        String::from_utf8_lossy(&retry.stderr)
    );
    assert_eq!(fs::read_to_string(wrapper).unwrap(), original);
    assert!(!journal.exists());
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn normal_install_reuses_the_app_and_registered_qa_starts_without_a_menu() {
    let (root, _, app) = fixture("launch-policy");
    let account = root.join("account");
    let default_home = account.join("Library/Application Support/MemexInBrowser");
    let default_host = account.join("Chrome/NativeMessagingHosts");
    let output = command("install-host", &default_home)
        .arg("--app")
        .arg(&app)
        .arg("--manifest-dir")
        .arg(&default_host)
        .env("HOME", &account)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let configured: Value =
        serde_json::from_slice(&fs::read(default_home.join("relay.json")).unwrap()).unwrap();
    assert_eq!(configured["launch"][0], "/usr/bin/open");
    assert!(
        !configured["launch"]
            .as_array()
            .unwrap()
            .contains(&json!("-n"))
    );

    let qa_home = root.join("data");
    let qa_host = root.join("profiles/chrome/NativeMessagingHosts");
    fs::write(root.join(".memex-validation"), "").unwrap();
    let output = install(&qa_home, &app, &[qa_host]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let configured: Value =
        serde_json::from_slice(&fs::read(qa_home.join("relay.json")).unwrap()).unwrap();
    assert!(
        configured["launch"][0]
            .as_str()
            .unwrap()
            .ends_with("Contents/MacOS/MemexInBrowserApp")
    );
    assert_eq!(configured["launch"][1], "--qa-background");
    fs::remove_dir_all(root).unwrap();
}
