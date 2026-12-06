use crate::{store::keyword_expression, topics, validation, wiki, wire::OUTBOUND_LIMIT};
use chrono::{SecondsFormat, Utc};
use hmac::digest::CtOutput;
use mib_reading_rules::capture_allowed;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};
use uuid::Uuid;

struct Tool {
    name: &'static str,
    description: &'static str,
    argument: Option<&'static str>,
}

const TOOLS: [Tool; 4] = [
    Tool {
        name: "search_memory",
        description: "Find permitted saved memories by keyword.",
        argument: Some("query"),
    },
    Tool {
        name: "get_page",
        description: "Read one permitted record by its ID from search_memory.",
        argument: Some("record_id"),
    },
    Tool {
        name: "list_topics",
        description: "List topics computed from permitted sources.",
        argument: None,
    },
    Tool {
        name: "get_topic",
        description: "Read the permitted sources by topic ID from list_topics.",
        argument: Some("topic_id"),
    },
];
const MAX_SCOPE: usize = 200;
const APPROVAL_LIFETIME: Duration = Duration::from_secs(30);

pub fn matches_admin_key(key: Option<&[u8; 32]>, token: &str) -> bool {
    let Some(key) = key.filter(|_| token.len() == 64 && token.is_ascii()) else {
        return false;
    };
    let mut supplied = [0; 32];
    for (i, value) in supplied.iter_mut().enumerate() {
        let Ok(byte) = u8::from_str_radix(&token[i * 2..i * 2 + 2], 16) else {
            return false;
        };
        *value = byte;
    }
    CtOutput::<Sha256>::new((*key).into()) == CtOutput::<Sha256>::new(supplied.into())
}

#[derive(Deserialize)]
struct NewGrant {
    client_name: String,
    destination: String,
    delivery: String,
    tools: BTreeSet<String>,
    record_ids: BTreeSet<String>,
}

struct Grant {
    id: String,
    tools: BTreeSet<String>,
    external: bool,
    revoked: bool,
    client_name: String,
    destination: String,
}

#[derive(Serialize)]
struct Page {
    record_id: String,
    url: String,
    title: String,
    body: String,
}

impl Page {
    fn allowed(&self) -> bool {
        capture_allowed(&self.url, &self.title, &self.body)
            && !wiki::sensitive(&self.title)
            && !wiki::sensitive(&self.body)
    }
}

#[derive(PartialEq)]
struct ResultWithRecords {
    payload: Value,
    ids: Vec<String>,
}

#[derive(Default)]
pub struct Approvals {
    requests: BTreeMap<String, Pending>,
    handoffs: BTreeMap<String, HandoffDraft>,
}

struct HandoffDraft {
    grant_id: String,
    digest: String,
    expires: Instant,
}

struct Pending {
    grant_id: String,
    client_name: String,
    destination: String,
    tool: String,
    arguments: Value,
    result: ResultWithRecords,
    digest: String,
    until: Instant,
    decision: Option<bool>,
}

impl Approvals {
    fn preview(&self) -> Value {
        let now = Instant::now();
        let requests: Vec<_> = self
            .requests
            .iter()
            .filter(|(_, pending)| pending.decision.is_none() && pending.until > now)
            .map(|(id, pending)| {
                json!({
                    "id":id, "client":pending.client_name, "destination":pending.destination,
                    "tool":pending.tool, "payload_sha256":pending.digest
                })
            })
            .collect();
        bounded_preview(json!({"type":"mcp_pending","requests":requests}))
    }

    fn detail(&self, id: &str) -> Value {
        let Some(pending) = self
            .requests
            .get(id)
            .filter(|pending| pending.decision.is_none() && pending.until > Instant::now())
        else {
            return error("approval_not_available");
        };
        bounded_preview(preview_detail(id, pending))
    }

    fn decide(&mut self, request: &Value) -> Value {
        let Some(pending) = request["id"]
            .as_str()
            .and_then(|id| self.requests.get_mut(id))
        else {
            return error("approval_not_available");
        };
        if pending.decision.is_some()
            || pending.until <= Instant::now()
            || request["destination"] != pending.destination
            || request["payload_sha256"] != pending.digest
        {
            return error("preview_changed");
        }
        pending.decision = match request["decision"].as_str() {
            Some("approve") => Some(true),
            Some("cancel") => Some(false),
            _ => return error("invalid_decision"),
        };
        json!({"type":"mcp_decided"})
    }

    fn enqueue(
        &mut self,
        grant: &Grant,
        tool: &str,
        arguments: &Value,
        result: ResultWithRecords,
    ) -> Result<Value, &'static str> {
        let now = Instant::now();
        self.requests.retain(|_, pending| pending.until > now);
        if self.requests.len() >= 12
            || self
                .requests
                .values()
                .any(|request| request.grant_id == grant.id)
        {
            return Err("approval_busy");
        }
        let id = Uuid::new_v4().to_string();
        let digest = payload_digest(&result.payload);
        let pending = Pending {
            grant_id: grant.id.clone(),
            client_name: grant.client_name.clone(),
            destination: grant.destination.clone(),
            tool: tool.to_owned(),
            arguments: arguments.clone(),
            result,
            digest,
            until: now + APPROVAL_LIFETIME,
            decision: None,
        };
        if preview_detail(&id, &pending).to_string().len() > OUTBOUND_LIMIT {
            return Err("result_too_large");
        }
        self.requests.insert(id.clone(), pending);
        Ok(json!({"type":"mcp_await","id":id}))
    }

    pub fn finish(
        &mut self,
        db: &Connection,
        token: &str,
        id: &str,
    ) -> rusqlite::Result<Option<Value>> {
        let Some(pending) = self.requests.get(id) else {
            return Ok(Some(error("approval_not_available")));
        };
        let current = match grant(db, token) {
            Ok(current) => current,
            Err(error) => {
                self.requests.remove(id);
                return Err(error);
            }
        };
        let allowed = current.as_ref().is_some_and(|grant| {
            grant.id == pending.grant_id
                && !grant.revoked
                && grant.external
                && grant.tools.contains(&pending.tool)
        });
        if allowed && pending.decision.is_none() && pending.until > Instant::now() {
            return Ok(None);
        }
        let pending = self
            .requests
            .remove(id)
            .expect("approval was read under the core lock");
        let Some(current) = current else {
            return Ok(Some(error("access_denied")));
        };
        let outcome = if !allowed {
            "revoked"
        } else if pending.decision.is_none() {
            "expired"
        } else if pending.decision == Some(false) {
            "cancelled"
        } else if call(db, &current, &pending.tool, &pending.arguments)?.as_ref()
            != Some(&pending.result)
        {
            "changed"
        } else {
            let id = log(
                db,
                &current,
                &pending.tool,
                "approved",
                Some(&pending.result),
            )?;
            return Ok(Some(
                json!({"type":"mcp_result","exposure_id":id,"payload":pending.result.payload}),
            ));
        };
        log(db, &current, &pending.tool, outcome, None)?;
        Ok(Some(error(outcome)))
    }
}

fn preview_detail(id: &str, pending: &Pending) -> Value {
    json!({
        "type":"mcp_pending_detail", "id":id, "payload_sha256":pending.digest,
        "payload_text":pending.result.payload.to_string()
    })
}

fn bounded_preview(response: Value) -> Value {
    if response.to_string().len() <= OUTBOUND_LIMIT {
        response
    } else {
        error("result_too_large")
    }
}

fn valid_text(value: &str, len: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= len && !value.chars().any(char::is_control)
}

fn valid_record_id(id: &str) -> bool {
    id.strip_prefix("page:")
        .is_some_and(|n| n.parse::<i64>().is_ok_and(|number| number > 0))
        || id
            .strip_prefix("run:")
            .is_some_and(|id| Uuid::parse_str(id).is_ok())
}

fn grant(db: &Connection, token: &str) -> rusqlite::Result<Option<Grant>> {
    if token.len() != 64 || !token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let digest: [u8; 32] = Sha256::digest(token).into();
    db.query_row(
        "SELECT id,tools,external,revoked,client_name,destination FROM mcp_grants WHERE token_digest=?1",
        [digest.as_slice()],
        read_grant,
    )
    .optional()
}

fn read_grant(row: &rusqlite::Row<'_>) -> rusqlite::Result<Grant> {
    let tools: String = row.get(1)?;
    Ok(Grant {
        id: row.get(0)?,
        tools: serde_json::from_str(&tools).unwrap_or_default(),
        external: row.get(2)?,
        revoked: row.get(3)?,
        client_name: row.get(4)?,
        destination: row.get(5)?,
    })
}

fn grant_by_id(db: &Connection, id: &str) -> rusqlite::Result<Option<Grant>> {
    db.query_row(
        "SELECT id,tools,external,revoked,client_name,destination FROM mcp_grants WHERE id=?1",
        [id],
        read_grant,
    )
    .optional()
}

fn create_grant(db: &mut Connection, request: &Value) -> rusqlite::Result<Value> {
    let Ok(args) = serde_json::from_value::<NewGrant>(request.clone()) else {
        return Ok(error("invalid_grant"));
    };
    let external = match args.delivery.as_str() {
        "local" => false,
        "external" => true,
        _ => return Ok(error("invalid_destination")),
    };
    if !valid_text(&args.client_name, 100)
        || !valid_text(&args.destination, 240)
        || args.tools.is_empty()
        || args.record_ids.is_empty()
        || args.record_ids.len() > MAX_SCOPE
        || args
            .tools
            .iter()
            .any(|tool| !TOOLS.iter().any(|item| item.name == tool))
        || args.record_ids.iter().any(|id| !valid_record_id(id))
    {
        return Ok(error("invalid_grant"));
    }
    let id = Uuid::new_v4().to_string();
    let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
    let digest: [u8; 32] = Sha256::digest(&token).into();
    let tx = db.transaction()?;
    tx.execute(
        "INSERT INTO mcp_grants(id,token_digest,client_name,destination,external,tools)
         VALUES (?1,?2,?3,?4,?5,?6)",
        params![
            id,
            digest.as_slice(),
            args.client_name,
            args.destination,
            external,
            json!(args.tools).to_string()
        ],
    )?;
    for record in args.record_ids {
        let exists = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pages WHERE 'page:' || id = ?1
             UNION ALL SELECT 1 FROM validation_runs WHERE 'run:' || id = ?1)",
            [&record],
            |row| row.get::<_, bool>(0),
        )?;
        if !exists {
            return Ok(error("unknown_record"));
        }
        tx.execute(
            "INSERT INTO mcp_record_scope(grant_id,record_id) VALUES (?1,?2)",
            params![id, record],
        )?;
    }
    tx.commit()?;
    Ok(json!({"type":"mcp_granted","grant_id":id,"token":token}))
}

fn error(code: &str) -> Value {
    json!({"type":"mcp_error","code":code})
}

pub fn admin(
    db: &mut Connection,
    approvals: &mut Approvals,
    request: &Value,
) -> rusqlite::Result<Value> {
    match request["type"].as_str() {
        Some("mcp_pending") => Ok(approvals.preview()),
        Some("mcp_pending_detail") => {
            Ok(approvals.detail(request["id"].as_str().unwrap_or_default()))
        }
        Some("mcp_decide") => Ok(approvals.decide(request)),
        Some("mcp_settings") => settings(db),
        Some("mcp_handoff_preview" | "mcp_handoff_decide") => handoff_admin(db, approvals, request),
        Some("mcp_log_open") => exposure_record(db, request),
        Some("mcp_grant") => create_grant(db, request),
        Some("mcp_revoke") => {
            let tx = db.transaction()?;
            let id = request["grant_id"].as_str().unwrap_or_default();
            let count = tx.execute(
                "UPDATE mcp_grants SET revoked=1 WHERE id=?1 AND revoked=0",
                [id],
            )?;
            tx.execute("DELETE FROM mcp_handoffs WHERE grant_id=?1", [id])?;
            tx.commit()?;
            Ok(json!({"type":"mcp_revoked","changed":count==1}))
        }
        Some("mcp_log") => {
            let mut query = db.prepare(
                "SELECT e.id,g.client_name,g.destination,e.tool,e.record_ids,e.outcome,e.occurred_at,e.payload_sha256
                 FROM mcp_exposures e JOIN mcp_grants g ON g.id=e.grant_id
                 ORDER BY e.id DESC LIMIT 200",
            )?;
            let mut calls = query
                .query_map([], |row| {
                    let ids: String = row.get(4)?;
                    Ok(json!({
                        "id":row.get::<_,i64>(0)?,"client":row.get::<_,String>(1)?,
                        "destination":row.get::<_,String>(2)?,"tool":row.get::<_,String>(3)?,
                        "record_ids":serde_json::from_str::<Value>(&ids).unwrap_or_default(),
                        "outcome":row.get::<_,String>(5)?,"time":row.get::<_,String>(6)?,
                        "payload_sha256":row.get::<_,Option<String>>(7)?
                    }))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            calls.reverse();
            Ok(json!({"type":"mcp_log","calls":calls}))
        }
        _ => Ok(error("unknown_request")),
    }
}

fn handoff_payload(question: &str) -> Value {
    json!({"messages":[{"role":"user","content":{"type":"text","text":question}}]})
}

fn handoff_admin(
    db: &Connection,
    approvals: &mut Approvals,
    request: &Value,
) -> rusqlite::Result<Value> {
    let grant = grant_by_id(db, request["grant_id"].as_str().unwrap_or_default())?;
    let Some(grant) = grant.filter(|grant| !grant.revoked) else {
        return Ok(error("access_denied"));
    };
    let Some(question) = request["question"]
        .as_str()
        .filter(|text| valid_text(text, 800))
    else {
        return Ok(error("invalid_question"));
    };
    let payload = handoff_payload(question);
    let digest = payload_digest(&payload);
    if request["type"] == "mcp_handoff_preview" {
        let now = Instant::now();
        approvals.handoffs.retain(|_, draft| draft.expires > now);
        if approvals.handoffs.len() >= 20 {
            return Ok(error("approval_busy"));
        }
        let id = Uuid::new_v4().to_string();
        approvals.handoffs.insert(
            id.clone(),
            HandoffDraft {
                grant_id: grant.id.clone(),
                digest: digest.clone(),
                expires: now + APPROVAL_LIFETIME,
            },
        );
        return Ok(
            json!({"type":"mcp_handoff_preview","id":id,"grant_id":grant.id,"question":question,
            "destination":grant.destination,"payload_sha256":digest,"payload":payload}),
        );
    }
    let id = request["id"].as_str().unwrap_or_default();
    let matches = approvals.handoffs.get(id).is_some_and(|draft| {
        draft.grant_id == grant.id && draft.digest == digest && draft.expires > Instant::now()
    });
    if !matches
        || request["destination"] != grant.destination
        || request["payload_sha256"] != digest
    {
        return Ok(error("preview_changed"));
    }
    if request["decision"] == "cancel" {
        approvals.handoffs.remove(id);
        return Ok(json!({"type":"mcp_handoff_cancelled"}));
    }
    if request["decision"] != "approve" {
        return Ok(error("invalid_decision"));
    }
    let now = Utc::now().timestamp();
    db.execute("DELETE FROM mcp_handoffs WHERE expires<=?1", [now])?;
    db.execute(
        "INSERT INTO mcp_handoffs(id,grant_id,question,expires) VALUES(?1,?2,?3,?4)",
        params![id, grant.id, question, now + 15 * 60],
    )?;
    approvals.handoffs.remove(id);
    Ok(json!({"type":"mcp_handoff_queued","id":id}))
}

fn consume_handoff(db: &Connection, grant: &Grant, name: &str) -> rusqlite::Result<Value> {
    let Some(id) = name.strip_prefix("memex_handoff_") else {
        return Ok(error("not_available"));
    };
    let tx = db.unchecked_transaction()?;
    let question: Option<String> = tx.query_row(
        "DELETE FROM mcp_handoffs WHERE id=?1 AND grant_id=?2 AND expires>?3 RETURNING question",
        params![id,grant.id,Utc::now().timestamp()], |row| row.get(0),
    ).optional()?;
    let Some(question) = question else {
        return Ok(error("not_available"));
    };
    let result = ResultWithRecords {
        ids: Vec::new(),
        payload: handoff_payload(&question),
    };
    log(&tx, grant, "handoff", "approved", Some(&result))?;
    tx.commit()?;
    Ok(json!({"type":"mcp_handoff","payload":result.payload}))
}

fn exposure_record(db: &Connection, request: &Value) -> rusqlite::Result<Value> {
    let Some(record) = request["record_id"].as_str() else {
        return Ok(error("not_available"));
    };
    let Some(exposure) = request["exposure_id"].as_i64() else {
        return Ok(error("not_available"));
    };
    let exposure = db
        .query_row(
            "SELECT grant_id,record_ids FROM mcp_exposures WHERE id=?1",
            [exposure],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?;
    let Some((grant_id, records)) = exposure else {
        return Ok(error("not_available"));
    };
    let ids: Vec<String> = serde_json::from_str(&records).unwrap_or_default();
    if !ids.iter().any(|id| id == record) {
        return Ok(error("not_available"));
    }
    let Some(grant) = grant_by_id(db, &grant_id)?.filter(|grant| !grant.revoked) else {
        return Ok(error("access_denied"));
    };
    let Some(result) = page(db, &grant, record)? else {
        return Ok(error("not_available"));
    };
    Ok(json!({"type":"mcp_log_record","record":result.payload["record"]}))
}

fn settings(db: &Connection) -> rusqlite::Result<Value> {
    let mut clients = db.prepare(
        "SELECT id,client_name,destination,external,tools FROM mcp_grants
         WHERE revoked=0 ORDER BY client_name,id",
    )?;
    let clients = clients
        .query_map([], |row| {
            let tools: String = row.get(4)?;
            Ok(json!({
                "id":row.get::<_,String>(0)?, "name":row.get::<_,String>(1)?,
                "destination":row.get::<_,String>(2)?, "external":row.get::<_,bool>(3)?,
                "tools":serde_json::from_str::<Value>(&tools).unwrap_or_default()
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let mut query =
        db.prepare("SELECT 'page:' || id,url,title,body FROM pages ORDER BY id DESC LIMIT 200")?;
    let mut records = Vec::new();
    for page in query.query_map([], read_page)? {
        let page = page?;
        if page.allowed() {
            records.push(json!({"id":page.record_id,"title":page.title}));
        }
    }
    let mut runs = db.prepare(
        "SELECT 'run:'||id, objective FROM validation_runs ORDER BY started_at DESC,id LIMIT 50",
    )?;
    records.extend(
        runs.query_map([], |row| {
            Ok(json!({
                "id":row.get::<_,String>(0)?,"title":row.get::<_,String>(1)?,
            }))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?,
    );
    Ok(json!({"type":"mcp_settings","clients":clients,"records":records}))
}

fn read_page(row: &rusqlite::Row<'_>) -> rusqlite::Result<Page> {
    Ok(Page {
        record_id: row.get(0)?,
        url: row.get(1)?,
        title: row.get(2)?,
        body: row.get(3)?,
    })
}

fn find_records(
    db: &Connection,
    grant: &Grant,
    query: &str,
) -> rusqlite::Result<ResultWithRecords> {
    let expression = keyword_expression(query);
    let mut records = Vec::new();
    let mut ids = Vec::new();
    if !expression.is_empty() {
        let mut statement = db.prepare(
            "SELECT s.record_id,p.url,p.title,p.body FROM pages_fts JOIN pages p ON p.id=pages_fts.rowid
             JOIN mcp_record_scope s ON s.record_id='page:' || p.id
             WHERE pages_fts MATCH ?1 AND s.grant_id=?2 ORDER BY bm25(pages_fts),p.id",
        )?;
        for page in statement.query_map(params![expression, grant.id], read_page)? {
            let page = page?;
            if page.allowed() {
                ids.push(page.record_id.clone());
                records.push(json!({"record_id":page.record_id,"url":page.url,"title":page.title}));
                if records.len() == 20 {
                    break;
                }
            }
        }
        let terms: Vec<_> = query
            .split_whitespace()
            .map(str::to_lowercase)
            .take(16)
            .collect();
        let mut runs = db.prepare(
            "SELECT s.record_id,r.objective,r.started_at,r.candidate,r.search_text FROM validation_runs r
             JOIN mcp_record_scope s ON s.record_id='run:'||r.id
             WHERE s.grant_id=?1 ORDER BY r.started_at DESC,r.id",
        )?;
        for row in runs.query_map([&grant.id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
            ))
        })? {
            let (record, title, date, candidate, text) = row?;
            let searchable = text.to_lowercase();
            if terms.iter().all(|term| searchable.contains(term)) {
                ids.push(record.clone());
                records.push(
                    json!({"record_id":record,"title":title,"time":date,"candidate":candidate}),
                );
                if records.len() == 30 {
                    break;
                }
            }
        }
    }
    Ok(ResultWithRecords {
        payload: json!({"records":records}),
        ids,
    })
}

fn page(
    db: &Connection,
    grant: &Grant,
    record: &str,
) -> rusqlite::Result<Option<ResultWithRecords>> {
    if let Some(id) = record.strip_prefix("run:") {
        let granted = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM mcp_record_scope WHERE grant_id=?1 AND record_id=?2)",
            params![grant.id, record],
            |row| row.get::<_, bool>(0),
        )?;
        if !granted {
            return Ok(None);
        }
        return Ok(validation::record(db, id)?.map(|run| ResultWithRecords {
            ids: vec![record.to_owned()],
            payload: json!({"record":run}),
        }));
    }
    let page = db
        .query_row(
            "SELECT s.record_id,p.url,p.title,p.body FROM pages p
         JOIN mcp_record_scope s ON s.record_id='page:' || p.id
         WHERE s.grant_id=?1 AND s.record_id=?2",
            params![grant.id, record],
            read_page,
        )
        .optional()?;
    Ok(page.filter(Page::allowed).map(|page| ResultWithRecords {
        ids: vec![page.record_id.clone()],
        payload: json!({"record":page}),
    }))
}

fn topic_results(
    db: &Connection,
    grant: &Grant,
    topic: Option<&str>,
) -> rusqlite::Result<Option<ResultWithRecords>> {
    let mut statement = db.prepare(
        "SELECT s.record_id,p.url,p.title,p.body FROM mcp_record_scope s
         JOIN pages p ON s.record_id='page:' || p.id WHERE s.grant_id=?1",
    )?;
    let mut allowed = BTreeSet::new();
    for page in statement.query_map([&grant.id], read_page)? {
        let page = page?;
        if page.allowed() {
            allowed.insert(page.record_id);
        }
    }
    let projection = topics::build_for(db, |source| {
        allowed.contains(&format!("page:{}", source.page_id))
    })?;
    let ids_for = |topic: &topics::Topic| {
        topic
            .sources
            .iter()
            .map(|source| format!("page:{}", source.page_id))
            .collect::<Vec<_>>()
    };
    Ok(if let Some(key) = topic {
        projection
            .topics
            .into_iter()
            .find(|topic| topic.key == key)
            .map(|topic| ResultWithRecords {
                ids: ids_for(&topic),
                payload: json!({"topic":topic}),
            })
    } else {
        let topics: Vec<_> = projection.topics.iter().take(20).collect();
        let ids = topics.iter().flat_map(|topic| ids_for(topic)).collect();
        let items: Vec<_> = topics
            .iter()
            .map(
                |topic| json!({"topic_id":topic.key,"title":topic.title,"readings":topic.readings}),
            )
            .collect();
        Some(ResultWithRecords {
            ids,
            payload: json!({"topics":items}),
        })
    })
}

fn call(
    db: &Connection,
    grant: &Grant,
    tool: &str,
    args: &Value,
) -> rusqlite::Result<Option<ResultWithRecords>> {
    match tool {
        "search_memory" => match args["query"]
            .as_str()
            .filter(|query| valid_text(query, 500))
        {
            Some(query) => find_records(db, grant, query).map(Some),
            None => Ok(None),
        },
        "get_page" => match args["record_id"].as_str().filter(|id| valid_text(id, 100)) {
            Some(id) => page(db, grant, id),
            None => Ok(None),
        },
        "list_topics" => topic_results(db, grant, None),
        "get_topic" => match args["topic_id"].as_str().filter(|id| valid_text(id, 200)) {
            Some(id) => topic_results(db, grant, Some(id)),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

fn log(
    db: &Connection,
    grant: &Grant,
    tool: &str,
    outcome: &str,
    result: Option<&ResultWithRecords>,
) -> rusqlite::Result<i64> {
    let ids = result.map_or(&[][..], |result| result.ids.as_slice());
    let digest = result.map(|result| payload_digest(&result.payload));
    db.query_row(
        "INSERT INTO mcp_exposures(grant_id,tool,record_ids,outcome,occurred_at,payload_sha256)
         VALUES (?1,?2,?3,?4,?5,?6) RETURNING id",
        params![
            grant.id,
            tool,
            json!(ids).to_string(),
            outcome,
            Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            digest
        ],
        |row| row.get(0),
    )
}

fn payload_digest(payload: &Value) -> String {
    format!("{:x}", Sha256::digest(payload.to_string()))
}

fn definitions(grant: &Grant) -> Vec<Value> {
    TOOLS
        .iter()
        .filter(|tool| grant.tools.contains(tool.name))
        .map(|tool| {
            let mut schema = json!({"type":"object","additionalProperties":false,"properties":{}});
            if let Some(name) = tool.argument {
                schema["properties"][name] = json!({"type":"string"});
                schema["required"] = json!([name]);
            }
            json!({"name":tool.name,"description":tool.description,"inputSchema":schema,
                "annotations":{"readOnlyHint":true,"destructiveHint":false,"openWorldHint":false}})
        })
        .collect()
}

pub fn client(
    db: &Connection,
    approvals: &mut Approvals,
    token: &str,
    request: &Value,
) -> rusqlite::Result<Value> {
    let grant = grant(db, token)?;
    if request["type"] == "mcp_list" {
        let tools = grant
            .as_ref()
            .filter(|grant| !grant.revoked)
            .map(definitions)
            .unwrap_or_default();
        return Ok(json!({"type":"mcp_tools","tools":tools}));
    }
    if request["type"] == "mcp_prompt_list" {
        let mut prompts = Vec::new();
        if let Some(grant) = grant.filter(|grant| !grant.revoked) {
            let mut query = db.prepare(
                "SELECT id FROM mcp_handoffs WHERE grant_id=?1 AND expires>?2 ORDER BY expires,id LIMIT 20",
            )?;
            prompts = query.query_map(params![grant.id,Utc::now().timestamp()], |row| {
                let id: String = row.get(0)?;
                Ok(json!({"name":format!("memex_handoff_{id}"),"description":"An approved question from the Memex app."}))
            })?.collect::<rusqlite::Result<Vec<_>>>()?;
        }
        return Ok(json!({"type":"mcp_prompts","prompts":prompts}));
    }
    let Some(grant) = grant else {
        return Ok(error("access_denied"));
    };
    let tool = request["tool"]
        .as_str()
        .filter(|tool| valid_text(tool, 64))
        .unwrap_or("unknown");
    if request["type"] == "mcp_prompt_get" && !grant.revoked {
        return consume_handoff(db, &grant, request["name"].as_str().unwrap_or_default());
    }
    if request["type"] != "mcp_call" || grant.revoked || !grant.tools.contains(tool) {
        log(db, &grant, tool, "denied", None)?;
        return Ok(error("access_denied"));
    }
    let Some(result) = call(db, &grant, tool, &request["arguments"])? else {
        log(db, &grant, tool, "denied", None)?;
        return Ok(error("not_available"));
    };
    if grant.external {
        return match approvals.enqueue(&grant, tool, &request["arguments"], result) {
            Ok(wait) => Ok(wait),
            Err(code) => {
                log(db, &grant, tool, code, None)?;
                Ok(error(code))
            }
        };
    }
    let id = log(db, &grant, tool, "returned", Some(&result))?;
    Ok(json!({"type":"mcp_result","exposure_id":id,"payload":result.payload}))
}

#[cfg(test)]
mod approval_tests {
    use super::*;

    fn receiver(id: &str) -> Grant {
        Grant {
            id: id.into(),
            tools: ["get_page".to_owned()].into(),
            external: true,
            revoked: false,
            client_name: "Synthetic receiver".into(),
            destination: "Synthetic transport".into(),
        }
    }

    fn fixture(text: String) -> ResultWithRecords {
        ResultWithRecords {
            payload: json!({"record":{"body":text}}),
            ids: vec!["page:1".into()],
        }
    }

    #[test]
    fn pending_lists_an_id_and_exact_digest_without_combining_payloads() {
        let mut approvals = Approvals::default();
        let text = "한".repeat(64_000);
        let mut db = Connection::open_in_memory().unwrap();
        for id in ["a", "b", "c"] {
            approvals
                .enqueue(&receiver(id), "get_page", &json!({}), fixture(text.clone()))
                .unwrap();
        }
        let preview = approvals.preview();
        let pending = preview["requests"].as_array().unwrap();
        assert_eq!(pending.len(), 3);
        assert!(
            pending
                .iter()
                .all(|item| item.get("payload_text").is_none() && item.get("payload").is_none())
        );
        assert!(preview.to_string().len() < 10_000);
        let item = &pending[0];
        let detail = admin(
            &mut db,
            &mut approvals,
            &json!({"type":"mcp_pending_detail","id":item["id"]}),
        )
        .unwrap();
        let text = detail["payload_text"].as_str().unwrap();
        assert_eq!(detail["id"], item["id"]);
        assert_eq!(detail["payload_sha256"], item["payload_sha256"]);
        assert_eq!(
            format!("{:x}", Sha256::digest(text)),
            item["payload_sha256"]
        );
        assert_eq!(
            serde_json::from_str::<Value>(text).unwrap()["record"]["body"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            64_000
        );
        assert_eq!(
            approvals.enqueue(
                &receiver("large"),
                "get_page",
                &json!({}),
                fixture("한".repeat(400_000))
            ),
            Err("result_too_large")
        );
    }

    #[test]
    fn polling_errors_and_expired_requests_free_the_approval_slot() {
        let mut approvals = Approvals::default();
        let client = receiver("receiver");
        let db = Connection::open_in_memory().unwrap();
        let pending = approvals
            .enqueue(&client, "get_page", &json!({}), fixture("first".into()))
            .unwrap();
        let id = pending["id"].as_str().unwrap();
        assert!(approvals.finish(&db, &"aa".repeat(32), id).is_err());
        assert!(!approvals.requests.contains_key(id));
        let pending = approvals
            .enqueue(&client, "get_page", &json!({}), fixture("second".into()))
            .unwrap();
        let id = pending["id"].as_str().unwrap();
        approvals.requests.get_mut(id).unwrap().until = Instant::now();
        assert!(
            approvals
                .enqueue(&client, "get_page", &json!({}), fixture("third".into()))
                .is_ok()
        );
        assert!(!approvals.requests.contains_key(id));
    }
}
