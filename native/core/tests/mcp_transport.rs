use mib_core::capture::Observation;
use mib_core::store::MemoryStore;
use mib_core::wire::{PROTOCOL, read_frame, send_frame};
use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[test]
fn an_unconfigured_client_discovers_no_memory_tools() {
    let home = std::env::temp_dir().join(format!("mib-mcp-{}", Uuid::new_v4().simple()));
    let replies = query_stdio(
        &home,
        None,
        &[
            ("tools/list", json!({})),
            ("tools/call", search("synthetic fixture")),
        ],
    );
    assert_eq!(replies.len(), 3);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-11-25");
    assert!(replies[0]["result"].get("ttlMs").is_none());
    assert!(replies[0]["result"].get("cacheScope").is_none());
    assert_eq!(replies[1]["result"]["tools"], json!([]));
    assert_eq!(replies[2]["result"]["isError"], true);
}

fn query_stdio(home: &Path, token: Option<&str>, operations: &[(&str, Value)]) -> Vec<Value> {
    let mut messages = vec![
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-11-25"}}),
        json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
    ];
    for (i, (method, params)) in operations.iter().enumerate() {
        messages.push(json!({"jsonrpc":"2.0","id":i+2,"method":method,"params":params}));
    }
    raw_stdio(home, token, messages)
}

fn raw_stdio(home: &Path, token: Option<&str>, messages: Vec<Value>) -> Vec<Value> {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mib-core"));
    command
        .arg("mcp")
        .env("MIB_HOME", home)
        .env_remove("MIB_MCP_TOKEN");
    if let Some(token) = token {
        command.env("MIB_MCP_TOKEN", token);
    }
    let mut server = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = server.stdin.take().unwrap();
    for message in messages {
        writeln!(input, "{message}").unwrap();
    }
    drop(input);
    let output = server.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "the stdio server must start with access off"
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn stateless_mcp_requests_discover_the_same_disabled_tools() {
    let home = PathBuf::from(format!("/tmp/mib-mcp-{}", Uuid::new_v4().simple()));
    let params = json!({"_meta":{
        "io.modelcontextprotocol/protocolVersion":"2026-07-28",
        "io.modelcontextprotocol/clientCapabilities":{}
    }});
    let replies = raw_stdio(
        &home,
        None,
        vec![
            json!({"jsonrpc":"2.0","method":"server/discover","id":1,"params":params}),
            json!({"jsonrpc":"2.0","method":"tools/list","id":2,"params":params}),
            json!({"jsonrpc":"2.0","method":"tools/list","id":3,"params":{"_meta":{
                "io.modelcontextprotocol/protocolVersion":"2026-07-28"
            }}}),
        ],
    );
    assert_eq!(replies[0]["result"]["supportedVersions"][0], "2026-07-28");
    assert_eq!(replies[0]["result"]["resultType"], "complete");
    assert_eq!(replies[0]["result"]["ttlMs"], 0);
    assert_eq!(replies[0]["result"]["cacheScope"], "private");
    assert_eq!(replies[1]["result"]["tools"], json!([]));
    assert!(replies[1]["result"].get("ttlMs").is_none());
    assert_eq!(replies[1]["result"]["resultType"], "complete");
    assert_eq!(replies[2]["error"]["code"], -32602);
}

fn search(query: &str) -> Value {
    json!({"name":"search_memory","arguments":{"query":query}})
}

struct RunningCore {
    home: PathBuf,
    child: Child,
}

impl RunningCore {
    fn boot(home: &Path) -> Child {
        let mut process = Command::new(env!("CARGO_BIN_EXE_mib-core"))
            .args(["run", "--app-keys-stdin"])
            .env("MIB_HOME", home)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let mut pipe = process.stdin.take().unwrap();
        pipe.write_all(&[b'k'; 32]).unwrap();
        pipe.write_all(&[b'a'; 32]).unwrap();
        drop(pipe);
        let deadline = Instant::now() + Duration::from_secs(5);
        while UnixStream::connect(home.join("core.sock")).is_err() {
            assert!(
                process.try_wait().unwrap().is_none(),
                "the core must start as the App"
            );
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(20));
        }
        process
    }

    fn restart(&mut self) {
        self.child.kill().unwrap();
        self.child.wait().unwrap();
        self.child = Self::boot(&self.home);
    }

    fn request(&self, client: &str, token: &str, request: Value) -> Value {
        let mut socket = UnixStream::connect(self.home.join("core.sock")).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        send_frame(
            &mut socket,
            &json!({"type":"hello","client":client,"protocol":PROTOCOL,"token":token}),
        )
        .unwrap();
        send_frame(&mut socket, &request).unwrap();
        read_frame(&mut socket).unwrap().unwrap()
    }
}

impl Drop for RunningCore {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn fixture_core() -> (RunningCore, String, String, String) {
    let home = PathBuf::from(format!("/tmp/mib-mcp-{}", Uuid::new_v4().simple()));
    fs::create_dir(&home).unwrap();
    let (public, other, protected) = {
        let mut memory = MemoryStore::open(&home.join("memory.sqlite3"), [b'k'; 32]).unwrap();
        let public = memory
            .save(
                "https://fixture.test/bridge/",
                "Shared synthetic bridge",
                "fixture",
                "test",
                &Observation::default(),
            )
            .unwrap()
            .unwrap();
        let other = memory
            .save(
                "https://fixture.test/pond/",
                "Unshared synthetic pond",
                "fixture",
                "test",
                &Observation::default(),
            )
            .unwrap()
            .unwrap();
        // Simulate a saved record from an older release whose URL is now excluded.
        let protected = memory.connection().query_row(
            "INSERT INTO pages(url,title,body,page_key)
             VALUES ('http://127.0.0.1/fixture/','Excluded synthetic fixture','never disclose','legacy-test') RETURNING id",
             [], |row| row.get::<_,i64>(0),
        ).unwrap();
        (
            format!("page:{public}"),
            format!("page:{other}"),
            format!("page:{protected}"),
        )
    };
    let child = RunningCore::boot(&home);
    let core = RunningCore { home, child };
    (core, public, other, protected)
}

#[test]
fn real_stdio_grants_scope_every_result_and_revocation_applies_to_fresh_sessions() {
    let (core, public, other, protected) = fixture_core();
    let request = json!({
        "type":"mcp_grant","client_name":"Offline fixture client","destination":"This Mac",
        "delivery":"local","tools":["search_memory","get_page","list_topics","get_topic"],
        "record_ids":[public,protected]
    });
    let rejected = core.request("mcp_admin", &"62".repeat(32), request.clone());
    assert_eq!(rejected["type"], "error");
    let admin = "61".repeat(32);
    let grant = core.request("mcp_admin", &admin, request);
    let token = grant["token"]
        .as_str()
        .expect("the authorized app can grant access");
    let mut operations = vec![("tools/list", json!({}))];
    operations.extend((0..48).map(|_| ("tools/call", search("fixture"))));
    for id in [&other, &protected] {
        operations.push((
            "tools/call",
            json!({"name":"get_page","arguments":{"record_id":id}}),
        ));
    }
    let replies = query_stdio(&core.home, Some(token), &operations);
    assert_eq!(replies[1]["result"]["tools"].as_array().unwrap().len(), 4);
    for reply in &replies[2..50] {
        let result: Value =
            serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(result["records"].as_array().unwrap().len(), 1);
        assert_eq!(result["records"][0]["record_id"], public);
    }
    assert!(
        replies[50..]
            .iter()
            .all(|reply| reply["result"]["isError"] == true)
    );
    let log = core.request("mcp_admin", &admin, json!({"type":"mcp_log"}));
    assert_eq!(log["calls"].as_array().unwrap().len(), 50);
    assert_eq!(log["calls"][0]["record_ids"], json!([public]));
    assert_eq!(log["calls"][48]["record_ids"], json!([]));
    assert_eq!(
        core.request(
            "mcp_admin",
            &admin,
            json!({
                "type":"mcp_revoke","grant_id":grant["grant_id"]
            })
        )["type"],
        "mcp_revoked"
    );
    let revoked = query_stdio(
        &core.home,
        Some(token),
        &[("tools/list", json!({})), ("tools/call", search("fixture"))],
    );
    assert_eq!(revoked[1]["result"]["tools"], json!([]));
    assert_eq!(revoked[2]["result"]["isError"], true);
}

#[test]
fn external_result_waits_for_the_exact_preview_and_cancel_withholds_it() {
    let (core, public, _, _) = fixture_core();
    let admin = "61".repeat(32);
    let destination = "Synthetic external receiver";
    let grant = core.request(
        "mcp_admin",
        &admin,
        json!({
            "type":"mcp_grant","client_name":"Approval fixture","destination":destination,
            "delivery":"external","tools":["search_memory"],"record_ids":[public]
        }),
    );
    let token = grant["token"].as_str().unwrap();
    for decision in ["cancel", "approve"] {
        thread::scope(|threads| {
            let call = threads.spawn(|| {
                query_stdio(&core.home, Some(token), &[("tools/call", search("bridge"))])
            });
            let deadline = Instant::now() + Duration::from_secs(2);
            let preview = loop {
                let pending = core.request("mcp_admin", &admin, json!({"type":"mcp_pending"}));
                if let Some(preview) = pending["requests"]
                    .as_array()
                    .and_then(|items| items.first())
                {
                    break preview.clone();
                }
                assert!(
                    !call.is_finished(),
                    "external results must wait for an app decision"
                );
                assert!(Instant::now() < deadline, "the app needs a visible preview");
                thread::sleep(Duration::from_millis(15));
            };
            assert_eq!(preview["destination"], destination);
            assert!(preview.get("payload_text").is_none());
            let detail = core.request(
                "mcp_admin",
                &admin,
                json!({"type":"mcp_pending_detail","id":preview["id"]}),
            );
            assert_eq!(detail["payload_sha256"], preview["payload_sha256"]);
            let payload: Value =
                serde_json::from_str(detail["payload_text"].as_str().unwrap()).unwrap();
            assert_eq!(payload["records"][0]["record_id"], public);
            let mut choice = json!({
                "type":"mcp_decide","id":preview["id"],"decision":decision,
                "destination":preview["destination"],"payload_sha256":"wrong"
            });
            assert_eq!(
                core.request("mcp_admin", &admin, choice.clone())["type"],
                "mcp_error"
            );
            assert!(!call.is_finished());
            choice["payload_sha256"] = preview["payload_sha256"].clone();
            assert_eq!(
                core.request("mcp_admin", &admin, choice)["type"],
                "mcp_decided"
            );
            let replies = call.join().unwrap();
            let reply = &replies[1]["result"];
            if decision == "approve" {
                assert_eq!(reply["isError"], false);
                let sent: Value =
                    serde_json::from_str(reply["content"][0]["text"].as_str().unwrap()).unwrap();
                assert_eq!(sent, payload);
            } else {
                assert_eq!(reply["isError"], true);
                assert!(!reply.to_string().contains("Shared synthetic bridge"));
            }
        });
    }
    let log = core.request("mcp_admin", &admin, json!({"type":"mcp_log"}));
    let calls = log["calls"].as_array().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0]["outcome"], "cancelled");
    assert_eq!(calls[0]["record_ids"], json!([]));
    assert_eq!(calls[1]["outcome"], "approved");
    assert_eq!(calls[1]["record_ids"], json!([public]));
}

#[test]
fn an_existing_run_journal_is_replayed_and_searchable_after_core_restart() {
    let (mut core, _, _, _) = fixture_core();
    let run = Uuid::new_v4().to_string();
    let path = core.home.join("validation").join(&run);
    fs::create_dir_all(&path).unwrap();
    let mut journal = fs::File::create(path.join("journal.ndjson")).unwrap();
    let candidate = "f".repeat(40);
    let definitions = [
        json!({"kind":"started","objective":"Synthetic bridge verification","candidate":candidate,
            "version":"0.5.0","profile":"validation fixture","checks":["cold_search"],"limit_ms":180000,"mode":"regression"}),
        json!({"kind":"step_started","check":"cold_search","action":"Search the test article"}),
        json!({"kind":"step_finished","check":"cold_search","outcome":"passed",
            "expected":"Find the article","observed":"One source opened","evidence":"cold-search.json"}),
        json!({"kind":"finished","reason":"complete","report":"One source opened",
            "proposal":{"check":"cold_search","action":"Verify the stored source after restarting"}}),
    ];
    for (index, definition) in definitions.iter().enumerate() {
        let mut event = definition.clone();
        event["run_id"] = json!(run);
        event["sequence"] = json!(index + 1);
        event["time"] = json!("2026-12-05T01:30:00Z");
        event["elapsed_ms"] = json!([0, 100, 3900, 4000][index]);
        writeln!(journal, "{event}").unwrap();
    }
    // A writer or machine can stop before flushing the final newline.
    write!(journal, "{{\"run_id\":").unwrap();
    drop(journal);
    let admin = "61".repeat(32);
    let replay = core.request(
        "mcp_admin",
        &admin,
        json!({"type":"validation_sync","run_id":run}),
    );
    assert_eq!(replay["type"], "validation_status");
    assert_eq!(replay["run"]["events"].as_array().unwrap().len(), 4);
    assert_eq!(replay["run"]["active_ms"], 3800);
    let grant = core.request("mcp_admin", &admin, json!({
        "type":"mcp_grant","client_name":"Read the saved result","destination":"This Mac",
        "delivery":"local","tools":["search_memory","get_page"],"record_ids":[format!("run:{run}")]
    }));
    let token = grant["token"].as_str().unwrap();
    core.restart();
    let replay = core.request(
        "mcp_admin",
        &admin,
        json!({"type":"validation_sync","run_id":run}),
    );
    assert_eq!(replay["run"]["events"].as_array().unwrap().len(), 4);
    let replies = query_stdio(
        &core.home,
        Some(token),
        &[
            ("tools/call", search("bridge")),
            (
                "tools/call",
                json!({"name":"get_page","arguments":{"record_id":format!("run:{run}")}}),
            ),
        ],
    );
    for reply in &replies[1..] {
        assert_eq!(reply["result"]["isError"], false);
        assert!(
            reply["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains(&run)
        );
    }
    assert!(
        replies[2]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Verify the stored source")
    );
}

#[test]
fn only_a_confirmed_question_reaches_the_chosen_client_once() {
    let (core, public, _, _) = fixture_core();
    let admin = "61".repeat(32);
    let grant_for = |name| {
        core.request(
            "mcp_admin",
            &admin,
            json!({
                "type":"mcp_grant","client_name":name,"destination":name,
                "delivery":"external","tools":["get_page"],"record_ids":[public]
            }),
        )
    };
    let approved = grant_for("Synthetic external A");
    let unapproved = grant_for("Synthetic external B");
    let draft = json!({
        "type":"mcp_handoff_preview","grant_id":approved["grant_id"],
        "question":"What did this synthetic verification prove?"
    });
    let first = core.request("mcp_admin", &admin, draft.clone());
    assert_eq!(first["destination"], "Synthetic external A");
    let token = approved["token"].as_str().unwrap();
    let prompts = [("prompts/list", json!({}))];
    assert_eq!(
        query_stdio(&core.home, Some(token), &prompts)[1]["result"]["prompts"],
        json!([])
    );
    let choose = |preview: &Value, decision: &str| {
        core.request(
            "mcp_admin",
            &admin,
            json!({
                "type":"mcp_handoff_decide","decision":decision,"grant_id":approved["grant_id"],
                "question":preview["question"],"destination":preview["destination"],
                "payload_sha256":preview["payload_sha256"],"id":preview["id"]
            }),
        )
    };
    assert_eq!(choose(&first, "cancel")["type"], "mcp_handoff_cancelled");
    assert_eq!(choose(&first, "approve")["type"], "mcp_error");
    let preview = core.request("mcp_admin", &admin, draft);
    assert_eq!(choose(&preview, "approve")["type"], "mcp_handoff_queued");
    assert_eq!(choose(&preview, "approve")["type"], "mcp_error");
    let other = unapproved["token"].as_str().unwrap();
    assert_eq!(
        query_stdio(&core.home, Some(other), &prompts)[1]["result"]["prompts"],
        json!([])
    );
    let list = query_stdio(&core.home, Some(token), &prompts);
    let name = &list[1]["result"]["prompts"][0]["name"];
    let ask = [("prompts/get", json!({"name":name}))];
    assert_eq!(
        query_stdio(&core.home, Some(token), &ask)[1]["result"],
        preview["payload"]
    );
    assert!(query_stdio(&core.home, Some(token), &ask)[1]["error"].is_object());
    let log = core.request("mcp_admin", &admin, json!({"type":"mcp_log"}));
    assert_eq!(log["calls"][0]["tool"], "handoff");
    assert_eq!(log["calls"][0]["destination"], "Synthetic external A");
    assert_eq!(log["calls"][0]["payload_sha256"], preview["payload_sha256"]);
}

#[test]
fn configured_client_can_distinguish_core_unavailable_from_no_tools() {
    let home = std::env::temp_dir().join(format!("mib-mcp-{}", Uuid::new_v4().simple()));
    let operations = [("tools/list", json!({})), ("prompts/list", json!({}))];
    let unconfigured = query_stdio(&home, None, &operations);
    assert_eq!(unconfigured[1]["result"]["tools"], json!([]));
    assert_eq!(unconfigured[2]["result"]["prompts"], json!([]));
    let configured = query_stdio(&home, Some(&"64".repeat(32)), &operations);
    for reply in &configured[1..] {
        assert_eq!(reply["error"]["code"], -32001);
        assert!(
            reply["error"]["message"]
                .as_str()
                .unwrap()
                .contains("retry")
        );
    }
}
