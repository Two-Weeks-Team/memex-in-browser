use chrono::{SecondsFormat, Utc};
use fs2::FileExt;
use mib_core::capture::Observation;
use mib_core::embedding::{Index, Model, SWIFT_MODEL_REVISION};
use mib_core::wire::{PROTOCOL, read_frame, send_frame};
use mib_core::{access, feed, speech, store::MemoryStore, topics, validation, wiki};
use serde_json::{Value, json};
#[cfg(feature = "test-inject")]
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::env;
use std::fs::{self, OpenOptions, Permissions};
use std::io::{self, Read};
use std::net::Shutdown;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::Duration;
use uuid::Uuid;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const BUSY: u8 = 3;
static NEXT_PEER: AtomicU64 = AtomicU64::new(1);

struct Core {
    home: PathBuf,
    memory: Option<MemoryStore>,
    admin_key: Option<[u8; 32]>,
    approvals: access::Approvals,
    validation_ingestion: validation::Ingestion,
    index: Option<Arc<Index>>,
    wiki_model: Option<Arc<Mutex<Model>>>,
    connections: HashMap<String, (String, usize)>,
    device: String,
    speech: speech::Speech,
}

impl Core {
    fn status(&self) -> Value {
        let profiles = self.profiles();
        json!({
            "type": "status", "profiles": profiles, "soul_name": self.speech.soul.name,
            "soul_version": self.speech.soul.version, "soul_error": self.speech.soul.error,
            "protocol": PROTOCOL, "version": VERSION,
            "memory_available": self.memory.is_some(),
            "embedding_pending": self.memory.as_ref().and_then(|memory| memory.pending_count().ok()),
            "embedding_failed": self.memory.as_ref().and_then(|memory| memory.failed_count().ok()),
        })
    }

    fn profiles(&self) -> Vec<Value> {
        let mut profiles = Vec::new();
        if let Some(memory) = &self.memory
            && let Ok(mut statement) = memory
                .connection()
                .prepare("SELECT profile_id, name FROM profiles ORDER BY first_seen, profile_id")
            && let Ok(rows) = statement.query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
        {
            profiles.extend(rows.filter_map(Result::ok).map(|(id, name)| {
                json!({"profile_name": name, "connected": self.connections.contains_key(&id), "profile_id": id})
            }));
        }
        if self.memory.is_none() {
            profiles.extend(self.connections.iter().map(|(id, (name, _))| {
                json!({"profile_id": id, "profile_name": name, "connected": true})
            }));
        }
        profiles
    }

    fn update_profile(&self, identifier: &str, name: &str) -> rusqlite::Result<()> {
        if let Some(memory) = &self.memory {
            let timestamp = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
            memory.connection().execute(
                "INSERT INTO profiles(profile_id,name,device_id,first_seen,last_seen) VALUES (?1,?2,?3,?4,?4)
                 ON CONFLICT(profile_id) DO UPDATE SET name=excluded.name, device_id=excluded.device_id,
                 last_seen=excluded.last_seen",
                (identifier, name, &self.device, timestamp),
            )?;
        }
        Ok(())
    }

    fn connect_profile(&mut self, identifier: &str, name: &str) -> io::Result<()> {
        self.update_profile(identifier, name)
            .map_err(io::Error::other)?;
        let connection = self
            .connections
            .entry(identifier.into())
            .or_insert((name.into(), 0));
        connection.0 = name.into();
        connection.1 += 1;
        Ok(())
    }

    fn disconnect_profile(&mut self, identifier: &str) {
        if let Some((_, count)) = self.connections.get_mut(identifier) {
            *count -= 1;
            if *count == 0 {
                self.connections.remove(identifier);
            }
        }
    }

    fn speech_candidate(&mut self, candidate: speech::Candidate) -> Option<Value> {
        let memory = self.memory.as_mut()?;
        self.speech
            .submit(memory.writer(), &self.device, candidate)
            .ok()
    }

    fn tick(&mut self) {
        self.speech.refresh_soul();
        if let Some(memory) = &mut self.memory {
            self.speech.tick(memory.writer(), &self.device);
            self.validation_ingestion.tick(memory.writer(), &self.home);
        }
    }

    fn memory_reply(&mut self, profile: &str, kind: &str, message: &Value) -> Value {
        let Some(request) = message["req_id"]
            .as_str()
            .filter(|id| !id.is_empty() && id.len() <= 64)
        else {
            return json!({"type": "memory_error", "code": "bad_request"});
        };
        let error = |code| json!({"type": "memory_error", "req_id": request, "code": code});
        let Some(memory) = &mut self.memory else {
            return error("memory_unavailable");
        };
        match kind {
            "save_page" => {
                let fields = (
                    message["url"].as_str(),
                    message["title"].as_str(),
                    message["body"].as_str(),
                );
                let (Some(url), Some(title), Some(body)) = fields else {
                    return error("bad_capture");
                };
                let observation = Observation::from_message(message);
                match memory.save(url, title, body, profile, &observation) {
                    Ok(Some(page)) => {
                        json!({"type": "memory_saved", "req_id": request, "page_id": page})
                    }
                    Ok(None) => error("capture_excluded"),
                    Err(_) => error("memory_unavailable"),
                }
            }
            "search_memory" => {
                let Some(query) = message["query"]
                    .as_str()
                    .map(str::trim)
                    .filter(|query| !query.is_empty() && query.chars().count() <= 500)
                else {
                    return error("bad_query");
                };
                match message["mode"].as_str().unwrap_or("keyword") {
                    "keyword" => match memory.keywords(query) {
                        Ok(results) => {
                            json!({"type": "memory_results", "req_id": request, "results": results})
                        }
                        Err(_) => error("memory_unavailable"),
                    },
                    "meaning" | "image" => error("meaning_unavailable"),
                    _ => error("bad_request"),
                }
            }
            "clear_youtube" => match feed::clear_profile(memory.writer(), profile) {
                Ok(removed) => {
                    if removed > 0 {
                        self.speech.clear_feed_candidates();
                    }
                    json!({"type":"youtube_cleared","req_id":request,"removed":removed})
                }
                Err(_) => error("memory_unavailable"),
            },
            "import_history" => {
                let Some(items) = message["pages"]
                    .as_array()
                    .filter(|items| items.len() <= 25)
                else {
                    return error("bad_request");
                };
                let pages = items
                    .iter()
                    .filter_map(|entry| {
                        Some((
                            entry["url"].as_str()?.to_owned(),
                            entry["title"].as_str()?.to_owned(),
                        ))
                    })
                    .collect::<Vec<_>>();
                match memory.import_history(&pages, profile) {
                    Ok(added) => json!({"type":"memory_imported","req_id":request,"added":added}),
                    Err(_) => error("memory_unavailable"),
                }
            }
            "delete_memory" => {
                let fields = (message["page_id"].as_i64(), message["url"].as_str());
                let (Some(page), Some(url)) = fields else {
                    return error("bad_request");
                };
                match memory.delete(page, url) {
                    Ok(_) => json!({"type": "memory_deleted", "req_id": request, "page_id": page}),
                    Err(_) => error("memory_unavailable"),
                }
            }
            _ => error("bad_request"),
        }
    }
}

#[cfg(feature = "test-inject")]
fn test_candidate(value: &Value) -> Option<speech::Candidate> {
    let rule = value["rule"].as_str()?.to_owned();
    let profile = value["profile_id"].as_str()?.to_owned();
    let page = value["page_url"].as_str()?.to_owned();
    let evidence = value["evidence_ids"]
        .as_array()?
        .iter()
        .map(|id| id.as_str().unwrap_or_default().to_owned())
        .collect();
    let mut values = BTreeMap::new();
    let mut links = Vec::new();
    let facts = &value["facts"];
    if rule == "revisit"
        && let (Some(timestamp), Some(name), Some(seconds), Some(title)) = (
            facts["last_visit_at"].as_str(),
            facts["profile_name"].as_str(),
            facts["dwell_seconds"].as_f64(),
            facts["title"].as_str(),
        )
        && let Some((when, minutes)) =
            speech::date_and_minutes(timestamp, (seconds * 1000.0) as i64)
    {
        values.extend([
            ("when", when),
            ("profile_name", name.to_owned()),
            ("minutes", minutes),
        ]);
        links.push(speech::Link {
            url: page.clone(),
            title: title.to_owned(),
        });
    }
    if rule == "wiki_updated"
        && let (Some(topic), Some(_)) = (facts["topic"].as_str(), facts["topic_id"].as_str())
    {
        values.insert("topic", topic.into());
    }
    if rule == "feed_ready"
        && let Some(period) = facts["period"].as_str()
    {
        values.insert("period", period.into());
    }
    Some(speech::Candidate {
        rule,
        profile,
        page,
        evidence,
        values,
        links,
        pages: Vec::new(),
    })
}

fn session(mut stream: UnixStream, core: &Mutex<Core>) -> io::Result<()> {
    let Some(hello) = read_frame(&mut stream)? else {
        return Ok(());
    };
    if hello["type"] != "hello" || hello["protocol"].as_u64() != Some(PROTOCOL) {
        return send_frame(
            &mut stream,
            &json!({
                "type":"error", "code":"protocol_mismatch", "message":"Memex expects protocol 1 and a hello",
            }),
        );
    }
    if matches!(hello["client"].as_str(), Some("mcp" | "mcp_admin")) {
        let Some(request) = read_frame(&mut stream)? else {
            return Ok(());
        };
        let token = hello["token"].as_str().unwrap_or_default();
        let response = {
            let mut state = core
                .lock()
                .map_err(|_| io::Error::other("core lock poisoned"))?;
            let admin = hello["client"] == "mcp_admin";
            if admin && !access::matches_admin_key(state.admin_key.as_ref(), token) {
                json!({"type":"error","code":"admin_denied","message":"App authorization required"})
            } else {
                let Core {
                    home,
                    memory,
                    approvals,
                    ..
                } = &mut *state;
                let reply = memory.as_mut().and_then(|memory| {
                    if admin {
                        match request["type"].as_str() {
                            Some("validation_sync") => {
                                let id = request["run_id"].as_str()?.parse::<Uuid>().ok()?;
                                validation::replay(memory.writer(), home, id).ok()?;
                                let run = validation::record(memory.connection(), &id.to_string())
                                    .ok()?;
                                Some(json!({"type":"validation_status","run":run}))
                            }
                            Some("validation_recent") => {
                                let runs = validation::recent(memory.connection()).ok()?;
                                Some(json!({"type":"validation_recent","runs":runs}))
                            }
                            Some("validation_stop") => {
                                let id = request["run_id"].as_str()?.parse::<Uuid>().ok()?;
                                validation::replay(memory.writer(), home, id).ok()?;
                                let run = validation::record(memory.connection(), &id.to_string())
                                    .ok()??;
                                if run["state"] != "running" {
                                    return Some(
                                        json!({"type":"mcp_error","code":"run_already_ended"}),
                                    );
                                }
                                mib_core::validation_runner::stop(home, id).ok()?;
                                Some(json!({"type":"validation_stopping","run_id":id.to_string()}))
                            }
                            _ => access::admin(memory.writer(), approvals, &request).ok(),
                        }
                    } else {
                        access::client(memory.connection(), approvals, token, &request).ok()
                    }
                });
                reply.unwrap_or_else(|| json!({"type":"mcp_error","code":"store_unavailable"}))
            }
        };
        if response["type"] == "mcp_await"
            && let Some(id) = response["id"].as_str()
        {
            loop {
                let result = {
                    let mut state = core
                        .lock()
                        .map_err(|_| io::Error::other("core lock poisoned"))?;
                    let Core {
                        memory, approvals, ..
                    } = &mut *state;
                    match memory
                        .as_ref()
                        .map(|memory| approvals.finish(memory.connection(), token, id))
                    {
                        Some(Ok(reply)) => reply,
                        _ => Some(json!({"type":"mcp_error","code":"store_unavailable"})),
                    }
                };
                if let Some(reply) = result {
                    return send_frame(&mut stream, &reply);
                }
                thread::sleep(Duration::from_millis(100));
            }
        }
        return send_frame(&mut stream, &response);
    }
    if hello["client"] == "cli" {
        while let Some(request) = read_frame(&mut stream)? {
            let reply = match request["type"].as_str() {
                Some("status") => core
                    .lock()
                    .map_err(|_| io::Error::other("core lock poisoned"))?
                    .status(),
                #[cfg(feature = "test-inject")]
                Some("inject") => {
                    let mut state = core
                        .lock()
                        .map_err(|_| io::Error::other("core lock poisoned"))?;
                    test_candidate(&request["candidate"])
                        .and_then(|candidate| state.speech_candidate(candidate))
                        .unwrap_or_else(|| json!({"type":"error","code":"bad_candidate"}))
                }
                _ => json!({"type":"error","code":"unknown_type"}),
            };
            send_frame(&mut stream, &reply)?;
        }
        return Ok(());
    }
    let (Some(identifier), Some("extension")) =
        (hello["profile_id"].as_str(), hello["client"].as_str())
    else {
        return send_frame(
            &mut stream,
            &json!({"type":"error","code":"bad_hello","message":"profile_id is required"}),
        );
    };
    if identifier.is_empty() || identifier.len() > 128 {
        return send_frame(
            &mut stream,
            &json!({"type":"error","code":"bad_hello","message":"profile_id is required"}),
        );
    }
    let name = hello["profile_name"]
        .as_str()
        .filter(|name| !name.is_empty() && name.chars().count() <= 100)
        .unwrap_or(identifier);
    let peer = NEXT_PEER.fetch_add(1, Ordering::Relaxed);
    let (sender, messages) = mpsc::sync_channel(64);
    let mut writer = stream.try_clone()?;
    writer.set_write_timeout(Some(Duration::from_secs(5)))?;
    {
        let mut state = core
            .lock()
            .map_err(|_| io::Error::other("core lock poisoned"))?;
        state.connect_profile(identifier, name)?;
        let welcome = json!({"type":"welcome","device_id":state.device,
            "soul_name":state.speech.soul.name,"protocol":PROTOCOL});
        sender.send(welcome).map_err(io::Error::other)?;
        sender
            .send(json!({"type":"cat_state","tab_id":null,"state":"idle"}))
            .map_err(io::Error::other)?;
        state.speech.connect(peer, identifier, sender.clone());
    }
    thread::spawn(move || {
        for reply in messages {
            if send_frame(&mut writer, &reply).is_err() {
                break;
            }
        }
        let _ = writer.shutdown(Shutdown::Both);
    });
    let result = extension_roundtrip(&mut stream, core, identifier, peer, &sender);
    if let Ok(mut core) = core.lock() {
        core.disconnect_profile(identifier);
        core.speech.disconnect(peer);
    }
    result
}

fn semantic_search(core: &Mutex<Core>, message: &Value, images: bool) -> Value {
    let error = |code| json!({"type":"memory_error", "req_id": message["req_id"], "code": code});
    let Some(request) = message["req_id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 64)
    else {
        return json!({"type":"memory_error", "code":"bad_request"});
    };
    let Some(query) = message["query"]
        .as_str()
        .map(str::trim)
        .filter(|text| !text.is_empty() && text.chars().count() <= 500)
    else {
        return error("bad_query");
    };
    let (reader, index) = {
        let Ok(state) = core.lock() else {
            return error("memory_unavailable");
        };
        let Some(memory) = &state.memory else {
            return error("memory_unavailable");
        };
        let Some(index) = state.index.clone() else {
            return error("meaning_unavailable");
        };
        if memory.pending_count().is_ok_and(|count| count > 0) {
            return error("meaning_indexing");
        }
        let Ok(reader) = memory.open_reader() else {
            return error("memory_unavailable");
        };
        (reader, index)
    };

    let Ok(vector) = index.search_vector(query) else {
        return error("meaning_unavailable");
    };
    let mut rows = if images {
        let Ok(hits) = reader.images(&vector) else {
            return error("memory_unavailable");
        };
        hits.into_iter()
            .map(|row| (row.page.clone(), json!(row)))
            .collect::<Vec<_>>()
    } else {
        let Ok(hits) = reader.meaning(&vector) else {
            return error("memory_unavailable");
        };
        hits.into_iter()
            .map(|row| (row.clone(), json!(row)))
            .collect::<Vec<_>>()
    };
    let Ok(current) = core.lock() else {
        return error("memory_unavailable");
    };
    let Some(memory) = &current.memory else {
        return error("memory_unavailable");
    };
    rows.retain(|(hit, _)| memory.exists(hit).unwrap_or(false));
    let results = rows
        .into_iter()
        .map(|(_, result)| result)
        .collect::<Vec<_>>();
    json!({"type":"memory_results","req_id":request,"results":results})
}

fn budgeted(item: &impl serde::Serialize, remaining: &mut usize, incomplete: &mut bool) -> bool {
    if let Ok(encoded) = serde_json::to_vec(item)
        && let Some(remaining_bytes) = remaining.checked_sub(encoded.len() + 2)
    {
        *remaining = remaining_bytes;
        return true;
    }
    *incomplete = true;
    false
}

fn reading_dashboard(core: &Mutex<Core>, message: &Value) -> Value {
    let Some(request) = message["req_id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 64)
    else {
        return json!({"type":"memory_error","code":"bad_request"});
    };
    let error = json!({"type":"memory_error","req_id":request,"code":"memory_unavailable"});
    let (reader, wiki_available) = {
        let Some(state) = core.lock().ok() else {
            return error;
        };
        let Some(reader) = state
            .memory
            .as_ref()
            .and_then(|store| store.open_reader().ok())
        else {
            return error;
        };
        (reader, state.wiki_model.is_some() && state.index.is_some())
    };
    let snapshot = reader.connection();
    let (Ok(mut reading), Ok(youtube), Ok(sentences)) = (
        topics::build(snapshot),
        feed::report(snapshot, Utc::now().timestamp()),
        wiki::sentences(snapshot),
    ) else {
        return error;
    };
    let total_readings = reading
        .readings_by_profile
        .values()
        .map(|profile| u64::from(profile.count))
        .sum::<u64>();
    let truncated = reading.topics.len() > 40;
    reading.topics.truncate(40);
    for topic in &mut reading.topics {
        topic.sources.truncate(8);
        if let Some(day) = topic.visits_by_day.keys().rev().nth(13).cloned() {
            topic.visits_by_day = topic.visits_by_day.split_off(&day);
        }
    }
    let mut topic_budget = 470_000;
    let mut wiki_budget = 320_000;
    let mut profile_budget = 100_000;
    let mut incomplete = truncated;
    reading
        .topics
        .retain(|topic| budgeted(topic, &mut topic_budget, &mut incomplete));
    reading
        .readings_by_profile
        .retain(|id, profile| budgeted(&(id, profile), &mut profile_budget, &mut incomplete));
    let mut sentences = sentences;
    sentences.retain(|sentence| budgeted(sentence, &mut wiki_budget, &mut incomplete));
    json!({
        "type":"memory_dashboard", "req_id":request, "reading":reading, "youtube":youtube,
        "wiki":sentences, "wiki_available":wiki_available, "total_readings":total_readings, "truncated":incomplete,
    })
}

fn build_wiki(core: &Mutex<Core>, profile: &str, message: &Value) -> Value {
    let Some(request) = message["req_id"]
        .as_str()
        .filter(|id| !id.is_empty() && id.len() <= 64)
    else {
        return json!({"type":"memory_error","code":"bad_request"});
    };
    let error = |code| json!({"type":"memory_error","req_id":request,"code":code});
    let Some(key) = message["topic"].as_str().filter(|topic| {
        topic
            .strip_prefix("page:")
            .is_some_and(|id| id.parse::<i64>().is_ok_and(|id| id > 0))
    }) else {
        return error("bad_request");
    };
    let (reader, model, index) = {
        let Ok(state) = core.lock() else {
            return error("memory_unavailable");
        };
        let Some(reader) = state
            .memory
            .as_ref()
            .and_then(|store| store.open_reader().ok())
        else {
            return error("memory_unavailable");
        };
        let Some(model) = state.wiki_model.clone() else {
            return error("wiki_unavailable");
        };
        let Some(index) = state.index.clone() else {
            return error("wiki_unavailable");
        };
        (reader, model, index)
    };
    let Ok(mut model) = model.try_lock() else {
        return error("wiki_busy");
    };
    let Ok(mut candidates) = wiki::candidates(reader.connection(), key) else {
        return error("memory_unavailable");
    };
    let Ok(screening) = wiki::screening_inputs(reader.connection(), &candidates) else {
        return error("memory_unavailable");
    };
    drop(reader);
    let selection = (|| -> io::Result<Option<String>> {
        let mut general = std::collections::BTreeMap::new();
        for (id, input) in screening {
            if wiki::permitted_source(&index, &mut model, &input)? {
                general.insert(id, input.title);
            }
        }
        for item in std::mem::take(&mut candidates) {
            if let Some(title) = general.get(&item.page_id)
                && !index.sensitive_wiki_source(title, &item.text)?
            {
                candidates.push(item);
            }
        }
        if candidates.is_empty() {
            return Ok(None);
        }
        Ok(Some(model.generate(&wiki::prompt(&candidates), "select")?))
    })();
    model.close();
    let answer = match selection {
        Ok(Some(answer)) => answer,
        Ok(None) => return error("wiki_no_sources"),
        Err(_) => return error("wiki_unavailable"),
    };
    let Ok(mut state) = core.lock() else {
        return error("memory_unavailable");
    };
    let Some(store) = &mut state.memory else {
        return error("memory_unavailable");
    };
    match wiki::replace_with_selection(
        store.writer(),
        key,
        &candidates,
        &answer,
        Utc::now().timestamp(),
    ) {
        Ok(Some(count)) if count > 0 => {
            let open_sources = wiki::sentences(store.connection())
                .unwrap_or_default()
                .into_iter()
                .filter(|item| item.topic == key)
                .map(|item| item.source.url)
                .collect::<Vec<_>>();
            if let Some(page) = open_sources
                .iter()
                .find(|page| state.speech.is_open(profile, page))
                && let Some(store) = &state.memory
                && let Ok(Some(candidate)) = speech::wiki_notice(store.connection(), profile, page)
            {
                state.speech_candidate(candidate);
            }
            json!({"type":"wiki_built","req_id":request,"topic":key,"sentences":count})
        }
        Ok(_) => error("wiki_no_selection"),
        Err(_) => error("memory_unavailable"),
    }
}

fn mention_reading(core: &Mutex<Core>, profile: &str, page: &str) {
    let reader = core
        .lock()
        .ok()
        .and_then(|state| state.memory.as_ref()?.open_reader().ok());
    let Some(reader) = reader else {
        return;
    };
    let candidate = speech::wiki_notice(reader.connection(), profile, page)
        .ok()
        .flatten()
        .or_else(|| {
            speech::previous(reader.connection(), profile, page)
                .ok()
                .flatten()
        })
        .or_else(|| {
            speech::feed_ready(reader.connection(), profile, page)
                .ok()
                .flatten()
        })
        .or_else(|| speech::related(&reader, profile, page).ok().flatten());
    if let Some(candidate) = candidate
        && let Ok(mut state) = core.lock()
    {
        state.speech_candidate(candidate);
    }
}

fn extension_roundtrip(
    stream: &mut UnixStream,
    core: &Mutex<Core>,
    profile: &str,
    peer: u64,
    sender: &mpsc::SyncSender<Value>,
) -> io::Result<()> {
    while let Some(message) = read_frame(stream)? {
        let Some(kind) = message["type"].as_str() else {
            continue;
        };
        if kind == "search_memory"
            && let Some(mode @ ("meaning" | "image")) = message["mode"].as_str()
        {
            sender
                .send(semantic_search(core, &message, mode == "image"))
                .map_err(io::Error::other)?;
            continue;
        }
        if matches!(kind, "memory_dashboard" | "build_wiki") {
            let reply = if kind == "memory_dashboard" {
                reading_dashboard(core, &message)
            } else {
                build_wiki(core, profile, &message)
            };
            sender.send(reply).map_err(io::Error::other)?;
            continue;
        }
        let mut shared = core
            .lock()
            .map_err(|_| io::Error::other("core lock poisoned"))?;
        let reply = match kind {
            "youtube_feed_event" => {
                if let Some(memory) = &shared.memory {
                    let _ = feed::receive(
                        memory.connection(),
                        profile,
                        &message["event"],
                        Utc::now().timestamp(),
                    );
                }
                None
            }
            "save_page" | "search_memory" | "delete_memory" | "import_history"
            | "clear_youtube" => Some(shared.memory_reply(profile, kind, &message)),
            "tab" => {
                let page = shared.speech.tab(peer, &message);
                drop(shared);
                if let Some(page) = page {
                    mention_reading(core, profile, &page);
                }
                continue;
            }
            "tab_closed" => {
                shared.speech.forget_tab(peer, &message);
                None
            }
            "input" => {
                shared.speech.input(peer, &message, Utc::now());
                None
            }
            "shown" => {
                if let Some(memory) = &shared.memory {
                    let _ = speech::mark_shown(memory.connection(), profile, &message);
                }
                None
            }
            "get_log" => Some(
                shared
                    .memory
                    .as_ref()
                    .and_then(|memory| speech::log(memory.connection(), profile, &message).ok())
                    .unwrap_or_else(|| json!({"type":"log","req_id":message["req_id"],"rows":[]})),
            ),

            "set_profile_name" => {
                if let Some(name) = message["name"]
                    .as_str()
                    .map(str::trim)
                    .filter(|name| !name.is_empty() && name.chars().count() <= 100)
                {
                    shared
                        .update_profile(profile, name)
                        .map_err(io::Error::other)?;
                    if let Some((current, _)) = shared.connections.get_mut(profile) {
                        *current = name.into();
                    }
                }
                None
            }
            _ => None,
        };
        if matches!(kind, "save_page" | "import_history")
            && let Some(index) = &shared.index
        {
            index.wake();
        }
        drop(shared);
        if let Some(reply) = reply {
            sender.send(reply).map_err(io::Error::other)?;
        }
    }
    Ok(())
}

fn device_id(home: &Path) -> io::Result<String> {
    let path = home.join("device_id");
    if let Ok(value) = fs::read_to_string(&path)
        && !value.trim().is_empty()
    {
        return Ok(value.trim().into());
    }
    let device = Uuid::new_v4().simple().to_string();
    fs::write(path, format!("{device}\n"))?;
    Ok(device)
}

fn run(home: PathBuf, key: Option<[u8; 32]>, admin_key: Option<[u8; 32]>) -> io::Result<ExitCode> {
    fs::create_dir_all(&home)?;
    fs::set_permissions(&home, Permissions::from_mode(0o700))?;
    let lock = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .open(home.join("core.lock"))?;
    if let Err(error) = FileExt::try_lock_exclusive(&lock) {
        if error.kind() == io::ErrorKind::WouldBlock {
            return Ok(ExitCode::from(BUSY));
        }
        return Err(error);
    }
    let path = home.join("core.sock");
    match fs::remove_file(&path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let device = device_id(&home)?;
    let mut memory = key.and_then(|key| MemoryStore::open(&home.join("memory.sqlite3"), key).ok());
    let index = if let Some(store) = &mut memory
        && let Some(model) = Model::discover(&home)
    {
        store
            .prepare_model(SWIFT_MODEL_REVISION)
            .map_err(io::Error::other)?;
        Some(Arc::new(Index::new(model)))
    } else {
        None
    };
    let core = Arc::new(Mutex::new(Core {
        home: home.clone(),
        memory,
        admin_key,
        approvals: access::Approvals::default(),
        validation_ingestion: validation::Ingestion::default(),
        index: index.clone(),
        wiki_model: Model::discover_wiki(&home).map(|model| Arc::new(Mutex::new(model))),
        connections: HashMap::new(),
        device,
        speech: speech::Speech::new(&home),
    }));
    let housekeeping = Arc::clone(&core);
    thread::spawn(move || {
        loop {
            thread::sleep(Duration::from_millis(250));
            let Ok(mut state) = housekeeping.lock() else {
                return;
            };
            state.tick();
        }
    });
    if let Some(index) = index {
        index.start(core.clone(), |core| core.memory.as_mut());
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, Permissions::from_mode(0o600))?;
    for stream in listener.incoming() {
        let stream = stream?;
        let core = Arc::clone(&core);
        thread::spawn(move || {
            let _ = session(stream, &core);
        });
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let home = env::var_os("MIB_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME").map(|value| {
                PathBuf::from(value).join("Library/Application Support/MemexInBrowser")
            })
        });
    let Some(home) = home else {
        return ExitCode::FAILURE;
    };
    let (key, admin_key) = match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["validation", operations @ ..] => {
            return match mib_core::validation_runner::dispatch(&home, operations) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            };
        }
        ["mcp"] => {
            return match mib_core::mcp::stdio(&home) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("Memex MCP stopped: {}", error.kind());
                    ExitCode::FAILURE
                }
            };
        }
        ["run"] => (None, None),
        ["run", option @ ("--memory-key-stdin" | "--app-keys-stdin")] => {
            let mut key = [0u8; 32];
            let mut input = io::stdin().lock();
            if input.read_exact(&mut key).is_err() {
                eprintln!("expected a 32-byte memory key");
                return ExitCode::from(2);
            }
            let admin = if *option == "--app-keys-stdin" {
                let mut admin = [0u8; 32];
                if input.read_exact(&mut admin).is_err() {
                    eprintln!("expected a 32-byte App capability");
                    return ExitCode::from(2);
                }
                Some(admin)
            } else {
                None
            };
            (Some(key), admin)
        }
        _ => {
            eprintln!("usage: mib-core run [--memory-key-stdin] | mcp");
            return ExitCode::from(2);
        }
    };
    match run(home, key, admin_key) {
        Ok(status) => status,
        Err(error) => {
            eprintln!("Memex core could not start: {}", error.kind());
            ExitCode::FAILURE
        }
    }
}
