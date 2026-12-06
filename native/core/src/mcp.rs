use crate::wire::{PROTOCOL, read_frame, send_frame};
use serde_json::{Value, json};
use std::env;
use std::io::{self, BufRead, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

const LATEST: &str = "2025-11-25";
const SUPPORTED: &[&str] = &[LATEST, "2025-06-18", "2025-03-26", "2024-11-05"];
const STATELESS: &str = "2026-07-28";
const MAX_REQUEST_BYTES: usize = 64 * 1024;

pub fn stdio(home: &Path) -> io::Result<()> {
    let token = env::var("MIB_MCP_TOKEN")
        .ok()
        .filter(|token| token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()));
    serve(io::stdin().lock(), io::stdout().lock(), |request| {
        token
            .as_deref()
            .map(|token| exchange(home, token, request))
            .transpose()
    })
}

fn exchange(home: &Path, token: &str, request: Value) -> io::Result<Value> {
    let mut stream = UnixStream::connect(home.join("core.sock"))?;
    stream.set_read_timeout(Some(Duration::from_secs(45)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    send_frame(
        &mut stream,
        &json!({"type":"hello","client":"mcp","protocol":PROTOCOL,"token":token}),
    )?;
    send_frame(&mut stream, &request)?;
    read_frame(&mut stream)?
        .ok_or_else(|| io::Error::new(io::ErrorKind::UnexpectedEof, "Memex closed the request"))
}

fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    mut request_to_core: impl FnMut(Value) -> io::Result<Option<Value>>,
) -> io::Result<()> {
    let mut initialized = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        let read = (&mut input)
            .take((MAX_REQUEST_BYTES + 1) as u64)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(());
        }
        if read > MAX_REQUEST_BYTES {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "MCP request too large",
            ));
        }
        let reply = match serde_json::from_slice::<Value>(&line) {
            Ok(request) => handle(request, &mut initialized, &mut request_to_core),
            Err(_) => Some(rpc_error(&Value::Null, -32700, "Invalid JSON")),
        };
        if let Some(reply) = reply {
            serde_json::to_writer(&mut output, &reply).map_err(io::Error::other)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
}

fn handle(
    request: Value,
    initialized: &mut bool,
    core: &mut impl FnMut(Value) -> io::Result<Option<Value>>,
) -> Option<Value> {
    let id = &request["id"];
    if request["jsonrpc"] != "2.0" || !request["method"].is_string() {
        return Some(rpc_error(id, -32600, "Invalid request"));
    }
    let method = request["method"].as_str()?;
    request.get("id")?;
    if !(id.is_string() || id.is_i64() || id.is_u64()) {
        return Some(rpc_error(&Value::Null, -32600, "Invalid request id"));
    }
    let meta = &request["params"]["_meta"];
    let version = meta["io.modelcontextprotocol/protocolVersion"].as_str();
    let modern = version.is_some() || method == "server/discover";
    let server = json!({"name":"memex-in-browser","version":env!("CARGO_PKG_VERSION")});
    let capabilities = json!({"tools":{},"prompts":{}});
    if modern {
        let Some(version) =
            version.filter(|_| meta["io.modelcontextprotocol/clientCapabilities"].is_object())
        else {
            return Some(rpc_error(
                id,
                -32602,
                "Per-request MCP version and capabilities are required",
            ));
        };
        if version != STATELESS {
            return Some(json!({"jsonrpc":"2.0","id":id,"error":{
                "code":-32022,"message":"Unsupported protocol version",
                "data":{"supported":[STATELESS,LATEST],"requested":version}
            }}));
        }
    }
    let mut result = match method {
        "server/discover" => {
            json!({
                "supportedVersions":[STATELESS,LATEST],
                "capabilities":capabilities,
                "ttlMs":0,
                "cacheScope":"private"
            })
        }
        "initialize" if !*initialized && !modern => {
            *initialized = true;
            let version = request["params"]["protocolVersion"]
                .as_str()
                .filter(|version| SUPPORTED.contains(version))
                .unwrap_or(LATEST);
            json!({
                "protocolVersion":version,
                "capabilities":capabilities,
                "serverInfo":server
            })
        }
        "ping" => json!({}),
        _ if !*initialized && !modern => {
            return Some(rpc_error(id, -32600, "Initialize the MCP connection"));
        }
        "tools/list" | "prompts/list" => {
            let (request_type, reply_type, key) = if method == "tools/list" {
                ("mcp_list", "mcp_tools", "tools")
            } else {
                ("mcp_prompt_list", "mcp_prompts", "prompts")
            };
            match core(json!({"type":request_type})) {
                Ok(None) => json!({(key):[]}),
                Ok(Some(reply)) if reply["type"] == reply_type && reply[key].is_array() => {
                    json!({(key):reply[key]})
                }
                _ => return Some(core_unavailable(id)),
            }
        }
        "prompts/get" => {
            match core(json!({"type":"mcp_prompt_get","name":request["params"]["name"]})) {
                Ok(Some(reply)) if reply["type"] == "mcp_handoff" => reply["payload"].clone(),
                Ok(Some(reply)) if store_unavailable(&reply) => return Some(core_unavailable(id)),
                Err(_) => return Some(core_unavailable(id)),
                _ => return Some(rpc_error(id, -32602, "No approved question is available")),
            }
        }
        "tools/call" => {
            let reply = core(json!({
                "type":"mcp_call","tool":request["params"]["name"],
                "arguments":request["params"]["arguments"],
            }));
            match reply {
                Ok(Some(reply)) if reply["type"] == "mcp_result" => {
                    tool_result(&reply["payload"].to_string(), false)
                }
                Ok(Some(reply)) if store_unavailable(&reply) => return Some(core_unavailable(id)),
                Err(_) => return Some(core_unavailable(id)),
                _ => tool_result("Memory access is unavailable or not granted.", true),
            }
        }
        _ => return Some(rpc_error(id, -32601, "Method not found")),
    };
    if modern {
        result["resultType"] = json!("complete");
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo":server});
    }
    Some(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn tool_result(text: &str, is_error: bool) -> Value {
    json!({"isError":is_error,"content":[{"type":"text","text":text}]})
}

fn store_unavailable(reply: &Value) -> bool {
    reply["type"] == "mcp_error" && reply["code"] == "store_unavailable"
}

fn core_unavailable(id: &Value) -> Value {
    rpc_error(
        id,
        -32001,
        "The Memex core is unavailable. Please retry when it is ready.",
    )
}

fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}
