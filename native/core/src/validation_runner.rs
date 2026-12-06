use crate::StoreResult;
use crate::validation::{self, Event, Journal, Kind, Proposal};
use chrono::{SecondsFormat, Utc};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

const TERMINATION_GRACE: Duration = Duration::from_secs(2);
const HEARTBEAT: Duration = Duration::from_secs(15 * 60);
static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn interrupt(_: libc::c_int) {
    INTERRUPTED.store(true, Ordering::Relaxed);
}

fn catch_interrupts() -> io::Result<()> {
    // The handler performs only a lock-free flag store. The supervisor owns cleanup.
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = interrupt as *const () as usize;
    unsafe {
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                return Err(io::Error::last_os_error());
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Check {
    RustTests,
    RustLint,
    SwiftTests,
    ExtensionTests,
    NativeBrowser,
    BrowserLifecycle,
    InstalledBoundary,
    SemanticCorpus,
    WikiCorpus,
}

impl Check {
    fn name(self) -> &'static str {
        match self {
            Self::RustTests => "rust_tests",
            Self::RustLint => "rust_lint",
            Self::SwiftTests => "swift_tests",
            Self::ExtensionTests => "extension_tests",
            Self::NativeBrowser => "native_browser",
            Self::BrowserLifecycle => "browser_lifecycle",
            Self::InstalledBoundary => "installed_boundary",
            Self::SemanticCorpus => "semantic_corpus",
            Self::WikiCorpus => "wiki_corpus",
        }
    }

    fn expected(self) -> &'static str {
        match self {
            Self::RustTests => "The locked Rust workspace tests pass.",
            Self::RustLint => "The locked Rust workspace passes Clippy.",
            Self::SwiftTests => "The macOS app test suite passes.",
            Self::ExtensionTests => "The extension unit tests pass.",
            Self::NativeBrowser => {
                "The packaged relay, memory, wiki and feed browser regressions pass."
            }
            Self::BrowserLifecycle => {
                "Chrome connects to the installed candidate, saves, restores and opens the fixture."
            }
            Self::InstalledBoundary => {
                "The four local MCP tools honor scope, record every read, and enforce revocation."
            }
            Self::SemanticCorpus => {
                "New bilingual fixtures index and remain searchable through an installed core restart."
            }
            Self::WikiCorpus => {
                "Wiki screening excludes sensitive generated fixtures and preserves source links."
            }
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    objective: String,
    candidate: String,
    version: String,
    mode: String,
    limit_seconds: u64,
    checks: Vec<Check>,
    workspace: PathBuf,
    bundle: PathBuf,
    chrome_profile: PathBuf,
    cargo: PathBuf,
    node: PathBuf,
    python: PathBuf,
    #[serde(default)]
    corpus_pages: Option<usize>,
    #[serde(default)]
    corpus_images: Option<usize>,
    #[serde(default)]
    wiki_sources: Option<usize>,
}

impl Plan {
    fn read(path: &Path) -> StoreResult<(Self, String)> {
        let bytes = fs::read(path)?;
        if bytes.len() > 24 * 1024 {
            return Err("validation plan is too large".into());
        }
        let plan: Self = serde_json::from_slice(&bytes)?;
        if plan.objective.trim().is_empty()
            || plan.objective.len() > 300
            || plan.candidate.len() != 40
            || !plan.candidate.bytes().all(|byte| byte.is_ascii_hexdigit())
            || plan.version.trim().is_empty()
            || plan.version.len() > 40
            || plan.checks.is_empty()
            || plan.checks.len() > 9
            || plan
                .checks
                .iter()
                .enumerate()
                .any(|(index, check)| plan.checks[..index].contains(check))
            || plan.limit_seconds < 10
            || plan.limit_seconds > validation::MAX_RUN_MS / 1000
            || !matches!(plan.mode.as_str(), "regression" | "acceptance")
            || (plan.mode == "acceptance"
                && (plan.limit_seconds * 1000 < validation::MIN_ACCEPTANCE_LIMIT_MS
                    || plan.checks.len() != 9))
            || plan
                .corpus_pages
                .is_some_and(|pages| !(100..=200_000).contains(&pages))
            || plan
                .corpus_images
                .is_some_and(|images| images > 20_000 || images > plan.corpus_pages.unwrap_or(100))
            || plan
                .wiki_sources
                .is_some_and(|sources| !(10..=6_000).contains(&sources))
            || [
                &plan.workspace,
                &plan.bundle,
                &plan.chrome_profile,
                &plan.cargo,
                &plan.node,
                &plan.python,
            ]
            .iter()
            .any(|path| !path.is_absolute())
        {
            return Err("invalid validation plan".into());
        }
        Ok((plan, format!("{:x}", Sha256::digest(bytes))))
    }

    fn check_environment(&self, home: &Path) -> StoreResult<PathBuf> {
        let home = fs::canonicalize(home)?;
        let workspace = fs::canonicalize(&self.workspace)?;
        let bundle = fs::canonicalize(&self.bundle)?;
        let profile = fs::canonicalize(&self.chrome_profile)?;
        let root = home
            .parent()
            .ok_or("validation home needs an isolated parent")?;
        if qa_root(&bundle) != Some(root)
            || qa_root(&profile) != Some(root)
            || profile.starts_with(&home)
            || !profile
                .join("NativeMessagingHosts/dev.memexinbrowser.relay.json")
                .is_file()
        {
            return Err(
                "validation requires an isolated app, data and registered Chrome profile".into(),
            );
        }
        let app = bundle.join("Contents/MacOS/mib-core");
        if env::current_exe()?.canonicalize()? != app.canonicalize()?
            || self.version != env!("CARGO_PKG_VERSION")
            || fs::read_to_string(bundle.join("Contents/Resources/BuildRevision"))?.trim()
                != self.candidate
        {
            return Err("validation must run from the exact installed candidate".into());
        }
        let sha = Command::new("/usr/bin/git")
            .current_dir(&workspace)
            .args(["rev-parse", "HEAD"])
            .output()?;
        let status = Command::new("/usr/bin/git")
            .current_dir(&workspace)
            .args(["status", "--porcelain", "--untracked-files=all"])
            .output()?;
        if !sha.status.success()
            || String::from_utf8(sha.stdout)?.trim() != self.candidate
            || !status.status.success()
            || !status.stdout.is_empty()
        {
            return Err("validation source differs from the approved candidate".into());
        }
        Ok(root.to_path_buf())
    }

    fn command(&self, check: Check, home: &Path, run: &Path) -> Command {
        let mut command = match check {
            Check::RustTests | Check::RustLint => {
                let mut command = Command::new(&self.cargo);
                match check {
                    Check::RustTests => {
                        command.args(["test", "--workspace"]);
                    }
                    Check::RustLint => {
                        command.args(["clippy", "--workspace", "--all-targets", "--all-features"]);
                    }
                    _ => unreachable!(),
                }
                command
                    .args([
                        "--locked",
                        "--offline",
                        "--manifest-path",
                        "native/Cargo.toml",
                    ])
                    .env("CARGO_TARGET_DIR", home.join("validation-build/rust"));
                if check == Check::RustLint {
                    command.args(["--", "-D", "warnings"]);
                }
                command
            }
            Check::SwiftTests => {
                let mut command = Command::new("/usr/bin/swift");
                command
                    .args(["test", "--package-path", "app", "--scratch-path"])
                    .arg(home.join("validation-build/swift"));
                command
            }
            Check::ExtensionTests => {
                let mut command = Command::new(&self.node);
                command.args(["--test", "extension/tests/*.test.js"]);
                command
            }
            Check::NativeBrowser => {
                let mut command = Command::new(&self.python);
                command.args([
                    "-m",
                    "pytest",
                    "-qs",
                    "e2e/test_rust_memory_first.py",
                    "e2e/test_reading_dashboard.py",
                ]);
                command
            }
            Check::BrowserLifecycle
            | Check::InstalledBoundary
            | Check::SemanticCorpus
            | Check::WikiCorpus => {
                let mut command = Command::new(&self.python);
                command.args(["e2e/m3_installed.py", check.name()]);
                command
            }
        };
        let macos = self.bundle.join("Contents/MacOS");
        command
            .current_dir(&self.workspace)
            .env("RUSTUP_TOOLCHAIN", "1.100.0")
            .env("MIB_E2E_NATIVE_APP", &self.bundle)
            .env("MIB_E2E_NATIVE_CORE", macos.join("mib-core"))
            .env("MIB_E2E_ARTIFACTS", run.join(check.name()))
            .env("MIB_VALIDATION_HOME", home)
            .env("MIB_VALIDATION_PROFILE", &self.chrome_profile)
            .env("MIB_VALIDATION_CANDIDATE", &self.candidate)
            .env("MIB_VALIDATION_NODE", &self.node)
            .env("PYTHONPYCACHEPREFIX", run.join("python-cache"))
            .env(
                "MIB_VALIDATION_CORPUS_PAGES",
                self.corpus_pages.unwrap_or(100).to_string(),
            )
            .env(
                "MIB_VALIDATION_CORPUS_IMAGES",
                self.corpus_images.unwrap_or(0).to_string(),
            )
            .env(
                "MIB_VALIDATION_WIKI_SOURCES",
                self.wiki_sources.unwrap_or(10).to_string(),
            )
            .env_remove("MIB_MCP_TOKEN")
            .env_remove("MIB_E2E_NATIVE_SPEECH")
            .env_remove("MIB_HOME")
            .env_remove("MIB_MODEL_BRIDGE")
            .env_remove("MIB_EMBEDDING_MODEL_PATH")
            .env_remove("MIB_WIKI_MODEL_PATH")
            .env_remove("NODE_OPTIONS")
            .env_remove("PYTHONPATH")
            .stdin(Stdio::null())
            .process_group(0);
        if matches!(
            check,
            Check::NativeBrowser | Check::SemanticCorpus | Check::WikiCorpus
        ) {
            command
                .env("MIB_MODEL_BRIDGE", macos.join("mib-model"))
                .env(
                    "MIB_EMBEDDING_MODEL_PATH",
                    home.join("models/embeddinggemma-2-8bit-image70"),
                )
                .env("MIB_WIKI_MODEL_PATH", home.join("models/qwen3-0.6b-4bit"));
        }
        command
    }
}

fn qa_root(path: &Path) -> Option<&Path> {
    path.ancestors().skip(1).find(|parent| {
        fs::symlink_metadata(parent.join(".memex-validation")).is_ok_and(|marker| marker.is_file())
    })
}

fn reserve_qa_root(root: &Path) -> StoreResult<fs::File> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(root.join(".memex-validation"))?;
    FileExt::try_lock_exclusive(&lock).map_err(|error| {
        format!("could not reserve the isolated validation app and profile: {error}")
    })?;
    Ok(lock)
}

struct Run {
    id: Uuid,
    path: PathBuf,
    journal: Journal,
    start: Instant,
    seq: u32,
}

struct CompletedCheck {
    name: &'static str,
    outcome: &'static str,
    observation: String,
    evidence: String,
}

fn observation(run: &Path, name: &str, fallback: String) -> (String, String) {
    let relative = format!("{name}/result.json");
    if let Ok(data) = fs::read(run.join(&relative))
        && data.len() <= 4096
        && let Ok(result) = serde_json::from_slice::<Value>(&data)
        && let Some(summary) = result["summary"].as_str()
        && !summary.trim().is_empty()
        && summary.len() <= 1200
    {
        return (summary.to_owned(), relative);
    }
    (fallback, format!("{name}.log"))
}

impl Run {
    fn append(&mut self, kind: Kind) -> StoreResult<()> {
        let sequence = self.seq + 1;
        let elapsed = if sequence == 1 {
            0
        } else {
            self.start.elapsed().as_millis() as u64
        };
        self.journal.append(Event {
            run_id: self.id.to_string(),
            sequence,
            time: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            elapsed_ms: elapsed,
            kind,
        })?;
        self.seq = sequence;
        Ok(())
    }
}

fn group_signal(child: &Child, signal: &str) -> io::Result<ExitStatus> {
    Command::new("/bin/kill")
        .args(["-s", signal, "--"])
        .arg(format!("-{}", child.id()))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
}

fn stop_group(child: &mut Child) -> io::Result<()> {
    let _ = group_signal(child, "TERM");
    let deadline = Instant::now() + TERMINATION_GRACE;
    while Instant::now() < deadline {
        let _ = child.try_wait()?;
        if !group_signal(child, "0").is_ok_and(|status| status.success()) {
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    let _ = group_signal(child, "KILL");
    let _ = child.wait()?;
    Ok(())
}

fn candidate_processes(bundle: &Path) -> io::Result<Vec<libc::pid_t>> {
    let macos = bundle.canonicalize()?.join("Contents/MacOS");
    let alias = macos
        .strip_prefix("/private/tmp")
        .ok()
        .map(|path| Path::new("/tmp").join(path));
    let processes = Command::new("/bin/ps")
        .args(["-axww", "-o", "pid=,uid=,command="])
        .output()?;
    if !processes.status.success() {
        return Err(io::Error::other("could not read the QA process list"));
    }
    let user = unsafe { libc::geteuid() };
    let mut matched = Vec::new();
    for line in String::from_utf8_lossy(&processes.stdout).lines() {
        let Some((pid, rest)) = line.trim_start().split_once(' ') else {
            continue;
        };
        let Some((uid, command)) = rest.trim_start().split_once(' ') else {
            continue;
        };
        if uid.parse::<libc::uid_t>() != Ok(user) {
            continue;
        }
        let command = command.trim_start();
        if std::iter::once(&macos).chain(alias.iter()).any(|path| {
            command == format!("{}/MemexInBrowserApp", path.display())
                || command == format!("{}/MemexInBrowserApp --qa-background", path.display())
                || matches!(
                    command.strip_prefix(&format!("{}/mib-core run", path.display())),
                    Some("" | " --app-keys-stdin" | " --memory-key-stdin")
                )
        }) && let Ok(pid) = pid.parse::<libc::pid_t>()
        {
            matched.push(pid);
        }
    }
    Ok(matched)
}

fn stop_candidate(bundle: &Path) -> io::Result<()> {
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        for pid in candidate_processes(bundle)? {
            if unsafe { libc::kill(pid, signal) } != 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::ESRCH) {
                    return Err(error);
                }
            }
        }
        let deadline = Instant::now() + Duration::from_millis(900);
        while !candidate_processes(bundle)?.is_empty() {
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        if candidate_processes(bundle)?.is_empty() {
            return Ok(());
        }
    }
    Err(io::Error::other(
        "the isolated app or its core did not exit",
    ))
}

fn supervise(
    command: &mut Command,
    check: Check,
    run: &mut Run,
    deadline: Instant,
) -> StoreResult<(&'static str, String)> {
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            return Ok((
                "failed",
                format!("Could not start the approved check ({})", error.kind()),
            ));
        }
    };
    let mut beat = Instant::now() + HEARTBEAT;
    let result = loop {
        let now = Instant::now();
        if INTERRUPTED.load(Ordering::Relaxed) {
            break Ok((
                "interrupted",
                "The supervisor received a shutdown signal.".into(),
            ));
        }
        if run.path.join("stop").exists() {
            break Ok(("stopped", "Stopped by the operator.".into()));
        }
        if now >= deadline {
            break Ok((
                "deadline",
                "Stopped to leave time for the final report.".into(),
            ));
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                break Ok((
                    if status.success() { "passed" } else { "failed" },
                    format!("Process {status}"),
                ));
            }
            Ok(None) => {}
            Err(error) => break Err(error.into()),
        }
        if now >= beat {
            if let Err(error) = run.append(Kind::Progress {
                check: check.name().to_owned(),
                observation: "The approved check is still running.".into(),
            }) {
                break Err(error);
            }
            beat = now + HEARTBEAT;
        }
        thread::sleep(Duration::from_millis(100));
    };
    stop_group(&mut child)?;
    result
}

fn execute(plan: &Plan, home: &Path, digest: String) -> StoreResult<()> {
    let root = plan.check_environment(home)?;
    let _resources = reserve_qa_root(&root)?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(home.join("validation-run.lock"))?;
    FileExt::try_lock_exclusive(&lock)
        .map_err(|error| format!("could not reserve the isolated validation profile: {error}"))?;
    catch_interrupts()?;
    let id = Uuid::new_v4();
    let path = validation::directory(home, id);
    let journal = Journal::create(home, id)?;
    let start = Instant::now();
    let deadline =
        start + Duration::from_millis(plan.limit_seconds * 1000 - validation::REPORT_RESERVE_MS);
    let mut run = Run {
        id,
        path,
        journal,
        start,
        seq: 0,
    };
    let mut sleep_guard = Command::new("/usr/bin/caffeinate")
        .args(["-i", "-w"])
        .arg(std::process::id().to_string())
        .stdin(Stdio::null())
        .spawn()
        .ok();
    let result = (|| {
        run.append(Kind::Started {
            objective: plan.objective.clone(),
            candidate: plan.candidate.clone(),
            version: plan.version.clone(),
            profile: "Isolated Google Chrome validation profile".into(),
            checks: plan
                .checks
                .iter()
                .map(|check| check.name().to_owned())
                .collect(),
            limit_ms: plan.limit_seconds * 1000,
            mode: plan.mode.clone(),
            plan_sha256: Some(digest),
        })?;
        println!(
            "{}",
            json!({"run_id":id.to_string(),"journal":run.path.join("journal.ndjson")})
        );
        io::stdout().flush()?;
        let mut reason = "complete";
        let mut results = Vec::new();
        for check in &plan.checks {
            if INTERRUPTED.load(Ordering::Relaxed) {
                reason = "interrupted";
                break;
            }
            if run.path.join("stop").exists() {
                reason = "stopped";
                break;
            }
            if Instant::now() >= deadline {
                reason = "deadline";
                break;
            }
            let name = check.name();
            let reference = format!("{name}.log");
            let log = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(run.path.join(&reference))?;
            let mut command = plan.command(*check, home, &run.path);
            command.stdout(log.try_clone()?).stderr(log);
            let action = format!(
                "{} {}",
                Path::new(command.get_program())
                    .file_name()
                    .unwrap_or(command.get_program())
                    .to_string_lossy(),
                command
                    .get_args()
                    .map(|arg| {
                        let path = Path::new(arg);
                        path.strip_prefix(&plan.workspace)
                            .map(|relative| relative.to_string_lossy().into_owned())
                            .or_else(|_| {
                                path.strip_prefix(home)
                                    .map(|relative| format!("<qa-data>/{}", relative.display()))
                            })
                            .unwrap_or_else(|_| arg.to_string_lossy().into_owned())
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            );
            run.append(Kind::StepStarted {
                check: name.into(),
                action,
            })?;
            let (outcome, process_result) = supervise(&mut command, *check, &mut run, deadline)
                .unwrap_or_else(|error| ("failed", format!("Check supervisor failed: {error}")));
            let process_result = if *check == Check::BrowserLifecycle && outcome != "passed" {
                // LaunchServices starts the app outside Chrome's supervised process group.
                match stop_candidate(&plan.bundle) {
                    Ok(()) => format!("{process_result} The isolated app and core exited."),
                    Err(error) => format!("{process_result} App cleanup failed: {error}"),
                }
            } else {
                process_result
            };
            let (observed, evidence) = if outcome == "passed" {
                observation(&run.path, name, process_result)
            } else {
                (process_result, reference)
            };
            run.append(Kind::StepFinished {
                check: name.into(),
                outcome: outcome.into(),
                expected: check.expected().into(),
                observed: observed.clone(),
                evidence: evidence.clone(),
            })?;
            results.push(CompletedCheck {
                name,
                outcome,
                observation: observed,
                evidence,
            });
            if matches!(outcome, "stopped" | "interrupted" | "deadline") {
                reason = outcome;
                break;
            }
        }
        let review = results
            .iter()
            .find(|check| check.outcome == "failed")
            .or_else(|| {
                results
                    .iter()
                    .find(|check| check.name == "installed_boundary")
            })
            .or_else(|| results.last());
        let proposal = review.map(|check| {
            let instruction = match (check.name,check.outcome) {
                (_, "failed") => "Reproduce the failed check on the same candidate and fixture before modifying it.",
                ("installed_boundary","passed") => "Look up the prior revoked read in a fresh client, then compare before and after explicitly granting the same record to that client.",
                (_, "passed") => "Keep this fixture as a comparison when verifying the next candidate.",
                _ => "Resume the unfinished check in a new approved run.",
            };
            let excerpt: String = check.observation.chars().take(180).collect();
            Proposal {
                check:check.name.to_owned(),
                action:format!("{} observed: {} Evidence: {}. {}",check.name,excerpt,check.evidence,instruction),
            }
        });
        let passed = results
            .iter()
            .filter(|check| check.outcome == "passed")
            .count();
        let errors = results
            .iter()
            .filter(|check| check.outcome == "failed")
            .count();
        run.append(Kind::Finished {
            reason: reason.into(),
            report: format!(
                "{} of {} checks passed, {errors} failed, {} incomplete. End reason: {reason}.",
                passed,
                plan.checks.len(),
                plan.checks.len() - passed - errors
            ),
            proposal,
        })?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    })();
    if let Some(child) = &mut sleep_guard {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

pub fn stop(home: &Path, id: Uuid) -> StoreResult<()> {
    let path = validation::directory(home, id);
    if !fs::symlink_metadata(&path)?.is_dir()
        || !fs::symlink_metadata(home.join("validation"))?.is_dir()
    {
        return Err("no such local validation run".into());
    }
    if !validation::supervisor_active(home, id)? {
        return Err("the validation supervisor is no longer running".into());
    }
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path.join("stop"))
    {
        Ok(file) => file.sync_data()?,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

pub fn dispatch(home: &Path, args: &[&str]) -> StoreResult<()> {
    let output: Value =
        match args {
            ["preview", file] => {
                let (plan, sha) = Plan::read(Path::new(file))?;
                json!({"sha256":sha,"plan":plan})
            }
            ["run", file, "--approve", digest] => {
                let (plan, sha) = Plan::read(Path::new(file))?;
                if sha != *digest {
                    return Err("validation approval does not match the plan".into());
                }
                return execute(&plan, home, sha);
            }
            ["stop", id] => {
                stop(home, Uuid::parse_str(id)?)?;
                json!({"run_id":id,"stop_requested":true})
            }
            ["screen-wiki"] => return screen_wiki(home),
            _ => return Err(
                "usage: mib-core validation preview PLAN | run PLAN --approve SHA256 | stop RUN_ID"
                    .into(),
            ),
        };
    println!("{output}");
    Ok(())
}

fn screen_wiki(home: &Path) -> StoreResult<()> {
    let model =
        crate::embedding::Model::discover(home).ok_or("Verified embedding model unavailable")?;
    let index = crate::embedding::Index::new(model);
    let mut writer =
        crate::embedding::Model::discover_wiki(home).ok_or("Verified wiki model unavailable")?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = Vec::new();
    loop {
        line.clear();
        if (&mut input).take(32_001).read_until(b'\n', &mut line)? == 0 {
            return Ok(());
        }
        if line.len() > 32_000 {
            return Err("wiki fixture is too large".into());
        }
        let value: Value = serde_json::from_slice(&line)?;
        let title = value["title"].as_str().ok_or("fixture title is missing")?;
        let body = value["body"].as_str().ok_or("fixture body is missing")?;
        let allowed = match crate::wiki::ScreeningInput::new(title.to_owned(), body.to_owned()) {
            Some(input) => crate::wiki::permitted_source(&index, &mut writer, &input)?,
            None => false,
        };
        writeln!(output, "{}", json!({"permitted":allowed}))?;
        output.flush()?;
    }
}

#[cfg(test)]
mod reservation_tests {
    use super::*;

    #[test]
    fn resources_in_one_marked_root_cannot_be_reserved_by_two_runs() {
        let root =
            std::env::temp_dir().join(format!("mib-reservation-{}", Uuid::new_v4().simple()));
        fs::create_dir_all(root.join("profiles/chrome")).unwrap();
        fs::create_dir_all(root.join("apps/Memex in Browser.app")).unwrap();
        fs::write(root.join(".memex-validation"), "").unwrap();
        assert_eq!(qa_root(&root.join("profiles/chrome")), Some(root.as_path()));
        assert_eq!(
            qa_root(&root.join("apps/Memex in Browser.app")),
            Some(root.as_path())
        );
        let first = reserve_qa_root(&root).unwrap();
        assert!(reserve_qa_root(&root).is_err());
        drop(first);
        assert!(reserve_qa_root(&root).is_ok());
        fs::remove_dir_all(root).unwrap();
    }
}
