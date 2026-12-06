use base64::{Engine, engine::general_purpose::STANDARD};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::env;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const HOST: &str = "dev.memexinbrowser.relay";
const MANIFEST: &str = "dev.memexinbrowser.relay.json";
const JOURNAL: &str = ".native-host-journal";
const MAX_FILE: u64 = 1_000_000;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(1);

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Config {
    launch: Vec<String>,
    #[serde(default)]
    manifests: Vec<PathBuf>,
}

#[derive(Deserialize, Serialize)]
struct Change {
    path: PathBuf,
    before: Option<String>,
    after: Option<String>,
}

fn expected_mode(path: &Path) -> u32 {
    match path.file_name().and_then(|name| name.to_str()) {
        Some(MANIFEST) => 0o644,
        Some("mib-relay") => 0o755,
        _ => 0o600,
    }
}

pub(crate) fn read(path: &Path) -> io::Result<Option<String>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() && metadata.len() <= MAX_FILE => {
            let mut contents = String::new();
            File::open(path)?
                .take(MAX_FILE + 1)
                .read_to_string(&mut contents)?;
            if contents.len() as u64 > MAX_FILE {
                return Err(io::Error::other(format!(
                    "file too large: {}",
                    path.display()
                )));
            }
            Ok(Some(contents))
        }
        Ok(_) => Err(io::Error::other(format!(
            "unexpected file type or size: {}",
            path.display()
        ))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn sync_parent(path: &Path) -> io::Result<()> {
    File::open(
        path.parent()
            .ok_or_else(|| io::Error::other("path has no parent"))?,
    )?
    .sync_all()
}

pub(crate) fn atomic_write(path: &Path, value: Option<&str>) -> io::Result<()> {
    let Some(value) = value else {
        match fs::remove_file(path) {
            Ok(()) => return sync_parent(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        }
    };
    let temporary = path.with_extension(format!(
        "memex-{}-{}.tmp",
        std::process::id(),
        NEXT_TEMP.fetch_add(1, Ordering::Relaxed),
    ));
    let mode = expected_mode(path);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(&temporary)?;
    let result = (|| -> io::Result<()> {
        file.set_permissions(Permissions::from_mode(mode))?;
        file.write_all(value.as_bytes())?;
        file.sync_all()?;
        fs::rename(&temporary, path)?;
        sync_parent(path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

pub(crate) fn lock(path: &Path) -> io::Result<File> {
    let file = File::open(path)?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match FileExt::try_lock_exclusive(&file) {
            Ok(()) => return Ok(file),
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                thread::sleep(Duration::from_millis(50));
            }
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    format!("another installer is using {}", path.display()),
                ));
            }
            Err(error) => return Err(error),
        }
    }
}

fn parse<T: serde::de::DeserializeOwned>(text: &str, path: &Path) -> io::Result<T> {
    serde_json::from_str(text).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{}: {}", path.display(), error),
        )
    })
}

fn json_text(item: &impl Serialize) -> io::Result<String> {
    Ok(serde_json::to_string_pretty(item).map_err(io::Error::other)? + "\n")
}

fn canonical_target(path: &Path) -> io::Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| io::Error::other("missing file name"))?;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing parent directory"))?;
    Ok(fs::canonicalize(parent)?.join(name))
}

fn owned_manifest(value: &str, path: &Path, wrapper: &Path) -> io::Result<()> {
    let manifest: Value = parse(value, path)?;
    let owner = manifest["path"]
        .as_str()
        .map(Path::new)
        .filter(|path| path.is_absolute());
    if manifest["name"] == HOST
        && manifest["type"] == "stdio"
        && owner
            .and_then(|path| canonical_target(path).ok())
            .as_deref()
            == Some(wrapper)
    {
        return Ok(());
    }
    Err(io::Error::other(format!(
        "manifest belongs to a different installation: {}",
        path.display()
    )))
}

fn valid_target(target: &Path, home: &Path) -> bool {
    target.is_absolute()
        && (target == home.join("bin/mib-relay")
            || target == home.join("relay.json")
            || target.file_name().is_some_and(|name| name == MANIFEST))
}

fn restore(journal: &Path, changes: &[Change]) -> io::Result<()> {
    for change in changes.iter().rev() {
        let current = read(&change.path)?;
        if current == change.before {
            continue;
        }
        if current != change.after {
            return Err(io::Error::other(format!(
                "installation changed during recovery: {}",
                change.path.display()
            )));
        }
        atomic_write(&change.path, change.before.as_deref())?;
    }
    atomic_write(journal, None)
}

fn transact(journal: &Path, changes: Vec<Change>) -> io::Result<()> {
    if changes.iter().all(|change| change.before == change.after) {
        return Ok(());
    }
    let transaction = json_text(&changes)?;
    if transaction.len() as u64 > MAX_FILE {
        return Err(io::Error::other("native host transaction is too large"));
    }
    atomic_write(journal, Some(&transaction))?;
    for change in &changes {
        if let Err(error) = atomic_write(&change.path, change.after.as_deref()) {
            restore(journal, &changes)?;
            return Err(error);
        }
    }
    atomic_write(journal, None)
}

fn quote(path: &Path) -> io::Result<String> {
    let path = path
        .to_str()
        .ok_or_else(|| io::Error::other("Chrome requires a UTF-8 path"))?;
    Ok(format!("'{}'", path.replace('\'', "'\"'\"'")))
}

fn fixed_origin() -> String {
    let manifest: Value = serde_json::from_str(include_str!("../../../extension/manifest.json"))
        .expect("extension manifest is valid JSON");
    let encoded = manifest["key"]
        .as_str()
        .expect("extension manifest has a key");
    let key = STANDARD
        .decode(encoded)
        .expect("extension key is valid base64");
    let digest = Sha256::digest(key);
    let id: String = digest[..16]
        .iter()
        .flat_map(|byte| {
            [
                char::from(b'a' + (byte >> 4)),
                char::from(b'a' + (byte & 15)),
            ]
        })
        .collect();
    format!("chrome-extension://{id}/")
}

fn launch_command(
    home: &Path,
    app: &Path,
    manifests: &BTreeSet<PathBuf>,
) -> io::Result<Vec<String>> {
    let isolated = home.parent().is_some_and(|root| {
        fs::symlink_metadata(root.join(".memex-validation")).is_ok_and(|marker| marker.is_file())
            && app.starts_with(root)
            && !manifests.is_empty()
            && manifests.iter().all(|path| path.starts_with(root))
    });
    if isolated {
        let executable = app.join("Contents/MacOS/MemexInBrowserApp");
        return Ok(vec![
            executable
                .to_str()
                .ok_or_else(|| io::Error::other("use a UTF-8 app path"))?
                .into(),
            "--qa-background".into(),
        ]);
    }
    let default = env::var_os("HOME").map(PathBuf::from).and_then(|base| {
        fs::canonicalize(base.join("Library/Application Support/MemexInBrowser")).ok()
    });
    let mut launch = vec!["/usr/bin/open".into(), "-g".into()];
    if default.as_deref() != Some(home) {
        launch.push("-n".into());
    }
    launch.extend([
        "-a".into(),
        app.to_str()
            .ok_or_else(|| io::Error::other("use a UTF-8 app path"))?
            .into(),
        "--env".into(),
        format!("MIB_HOME={}", home.display()),
    ]);
    Ok(launch)
}

pub(crate) fn settings(
    home: &Path,
    requested: &[PathBuf],
    app: Option<&Path>,
) -> io::Result<Vec<PathBuf>> {
    if !home.is_absolute() {
        return Err(io::Error::other("use an absolute data folder path"));
    }
    if app.is_none() && !home.exists() {
        return Ok(Vec::new());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(home)?;
    let home = fs::canonicalize(home)?;
    if home.parent().is_none() || fs::metadata(&home)?.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::other(
            "the data folder must be a private directory",
        ));
    }
    let _home_lock = lock(&home)?;
    if home.join("install.journal").exists() {
        return Err(io::Error::other(
            "an interrupted legacy host installation still has its recovery journal",
        ));
    }

    let wrapper = home.join("bin/mib-relay");
    let bin = wrapper.parent().expect("wrapper parent");
    match fs::symlink_metadata(bin) {
        Ok(metadata) if metadata.is_dir() && fs::canonicalize(bin)? == bin => {}
        Ok(_) => {
            return Err(io::Error::other(
                "the data folder's bin path is not an owned directory",
            ));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let config_path = home.join("relay.json");
    let journal = home.join(JOURNAL);
    let recovery: Vec<Change> = read(&journal)?
        .map(|text| parse(&text, &journal))
        .transpose()?
        .unwrap_or_default();
    let mut recovered = BTreeSet::new();
    for change in &recovery {
        if !valid_target(&change.path, &home)
            || canonical_target(&change.path)? != change.path
            || !recovered.insert(change.path.clone())
        {
            return Err(io::Error::other("invalid native host recovery journal"));
        }
        if change.path.file_name().is_some_and(|name| name == MANIFEST) {
            for value in [change.before.as_deref(), change.after.as_deref()]
                .into_iter()
                .flatten()
            {
                owned_manifest(value, &change.path, &wrapper)?;
            }
        }
    }

    let mut desired = BTreeSet::new();
    for dir in requested {
        if !dir.is_absolute() {
            return Err(io::Error::other("use absolute native host directories"));
        }
        fs::create_dir_all(dir)?;
        desired.insert(fs::canonicalize(dir)?.join(MANIFEST));
    }
    let config_text = read(&config_path)?;
    let config: Config = config_text
        .as_deref()
        .map(|text| parse(text, &config_path))
        .transpose()?
        .unwrap_or_default();
    let recovery_config = recovery
        .iter()
        .find(|change| change.path == config_path)
        .and_then(|change| change.before.as_deref())
        .map(|text| parse::<Config>(text, &config_path))
        .transpose()?
        .unwrap_or_default();
    let mut recorded = BTreeSet::new();
    for path in config
        .manifests
        .into_iter()
        .chain(recovery_config.manifests)
    {
        if !path.is_absolute() || path.file_name().is_none_or(|name| name != MANIFEST) {
            return Err(io::Error::other("invalid registered native host path"));
        }
        match canonical_target(&path) {
            Ok(path) => {
                recorded.insert(path);
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    let folders = desired
        .iter()
        .chain(&recorded)
        .chain(&recovered)
        .filter(|path| path.file_name().is_some_and(|name| name == MANIFEST))
        .filter_map(|path| path.parent())
        .filter(|path| *path != home)
        .collect::<BTreeSet<_>>();
    let _shared_locks = folders
        .into_iter()
        .map(lock)
        .collect::<io::Result<Vec<_>>>()?;

    if !recovery.is_empty() {
        restore(&journal, &recovery)?;
    } else if journal.exists() {
        return Err(io::Error::other("empty native host recovery journal"));
    }
    let config_text = read(&config_path)?;
    let wrapper_text = read(&wrapper)?;
    if config_text.is_none() && wrapper_text.is_some() {
        return Err(io::Error::other("the wrapper has no installation record"));
    }

    let mut owned = BTreeSet::new();
    for path in recorded.iter().chain(&desired) {
        if owned.contains(path) {
            continue;
        }
        if let Some(text) = read(path)? {
            owned_manifest(&text, path, &wrapper)?;
            owned.insert(path.clone());
        }
    }

    let mut changes = Vec::new();
    let (wrapper_after, config_after) = match app {
        Some(app) => {
            let app = fs::canonicalize(app)?;
            let relay = app.join("Contents/MacOS/mib-relay");
            if !relay.is_file() || !app.join("Contents/MacOS/MemexInBrowserApp").is_file() {
                return Err(io::Error::other(
                    "the Mac app is missing its native executables",
                ));
            }
            fs::DirBuilder::new()
                .mode(0o700)
                .recursive(true)
                .create(bin)?;
            let body = format!(
                "#!/bin/sh\nexport MIB_HOME={}\nexec {} \"$@\"\n",
                quote(&home)?,
                quote(&relay)?
            );
            let manifest = json_text(&json!({
                "name":HOST,"description":"Memex in Browser relay to the core on this Mac",
                "path":wrapper,"type":"stdio","allowed_origins":[fixed_origin()],
            }))?;
            owned.extend(desired);
            for path in &owned {
                changes.push(Change {
                    path: path.clone(),
                    before: read(path)?,
                    after: Some(manifest.clone()),
                });
            }
            let config = Config {
                launch: launch_command(&home, &app, &owned)?,
                manifests: owned.iter().cloned().collect(),
            };
            (Some(body), Some(json_text(&config)?))
        }
        None => {
            if config_text.is_none() && wrapper_text.is_none() {
                return Ok(Vec::new());
            }
            for path in &owned {
                changes.push(Change {
                    path: path.clone(),
                    before: read(path)?,
                    after: None,
                });
            }
            (None, None)
        }
    };
    changes.insert(
        0,
        Change {
            path: wrapper,
            before: wrapper_text,
            after: wrapper_after,
        },
    );
    changes.push(Change {
        path: config_path,
        before: config_text,
        after: config_after,
    });
    transact(&journal, changes)?;
    Ok(owned.into_iter().collect())
}

pub fn run(command: &str) -> io::Result<()> {
    let mut home = None;
    let mut app = None;
    let mut incoming = None;
    let mut requested = Vec::new();
    let mut args = env::args_os().skip(2);
    while let Some(flag) = args.next() {
        let value = args
            .next()
            .ok_or_else(|| io::Error::other("every host option requires a path"))?;
        match flag.to_str() {
            Some("--home") if home.is_none() => home = Some(PathBuf::from(value)),
            Some("--app") if app.is_none() => app = Some(PathBuf::from(value)),
            Some("--incoming") if incoming.is_none() => incoming = Some(PathBuf::from(value)),
            Some("--manifest-dir") => requested.push(PathBuf::from(value)),
            _ => return Err(io::Error::other("expected --home, --app or --manifest-dir")),
        }
    }
    let home = home
        .or_else(super::home)
        .ok_or_else(|| io::Error::other("missing data folder path"))?;
    if matches!(command, "install-host" | "install-app") {
        if app.is_none() {
            return Err(io::Error::other("installation requires --app"));
        }
        if requested.is_empty() {
            let base =
                env::var_os("HOME").ok_or_else(|| io::Error::other("missing home directory"))?;
            requested.push(
                PathBuf::from(base)
                    .join("Library/Application Support/Google/Chrome/NativeMessagingHosts"),
            );
        }
    }
    match command {
        "install-app" => {
            let source =
                incoming.ok_or_else(|| io::Error::other("install-app requires --incoming"))?;
            crate::lifecycle::install_app(
                &home,
                app.as_deref().expect("checked app"),
                &source,
                &requested,
            )
        }
        "uninstall-app" => {
            if incoming.is_some() || !requested.is_empty() {
                return Err(io::Error::other("uninstall-app accepts --app and --home"));
            }
            let app = app.ok_or_else(|| io::Error::other("uninstall-app requires --app"))?;
            crate::lifecycle::uninstall_app(&home, &app)
        }
        _ => {
            if incoming.is_some()
                || (command == "uninstall-host" && (app.is_some() || !requested.is_empty()))
            {
                return Err(io::Error::other("unexpected native host setup options"));
            }
            for path in settings(&home, &requested, app.as_deref())? {
                println!("{}", path.display());
            }
            Ok(())
        }
    }
}
