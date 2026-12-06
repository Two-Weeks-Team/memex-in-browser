use crate::capture::Observation;
use crate::{StoreResult, open_memory};
use base64::{Engine, engine::general_purpose::STANDARD};
use chrono::{SecondsFormat, Utc};
use hmac::{Hmac, Mac};
use mib_reading_rules::{capture_allowed, normalize_url};
use regex::Regex;
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use sha2::Sha256;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

pub const DIMENSIONS: usize = 256;
const SEARCH_LIMIT: usize = 5;
static TERMS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\W_]+").expect("the static expression is valid"));

pub(crate) fn keyword_expression(query: &str) -> String {
    TERMS
        .find_iter(query)
        .take(16)
        .map(|term| format!("\"{}\"*", term.as_str()))
        .collect::<Vec<_>>()
        .join(" AND ")
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SearchHit {
    pub id: i64,
    pub url: String,
    pub title: String,
}

pub struct MemoryStore {
    db: Connection,
    key: [u8; 32],
    path: PathBuf,
}

pub enum Pending {
    Text {
        id: i64,
        title: String,
        body: String,
    },
    Image {
        id: i64,
        bytes: Vec<u8>,
        encoded: String,
    },
}

#[derive(Serialize)]
pub struct ImageHit {
    #[serde(flatten)]
    pub page: SearchHit,
    pub alt: String,
    pub jpeg: String,
}

fn digest(key: &[u8; 32], canonical: &str) -> [u8; 32] {
    let mut tag = Hmac::<Sha256>::new_from_slice(key).expect("SHA-256 HMAC accepts a 32-byte key");
    tag.update(b"memex-deleted-page:");
    tag.update(canonical.as_bytes());
    tag.finalize().into_bytes().into()
}

fn find_canonical(db: &Connection, key: &str) -> rusqlite::Result<Option<(i64, String)>> {
    db.query_row(
        "SELECT id, url FROM pages WHERE page_key=?1 ORDER BY id LIMIT 1",
        [key],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
    .optional()
}

fn record_profile(db: &Connection, identifier: i64, profile: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO page_profiles(page_id, profile_id) VALUES (?1, ?2) ON CONFLICT DO NOTHING",
        (identifier, profile),
    )?;
    Ok(())
}

fn hit(row: &rusqlite::Row<'_>) -> rusqlite::Result<SearchHit> {
    Ok(SearchHit {
        id: row.get(0)?,
        url: row.get(1)?,
        title: row.get(2)?,
    })
}

impl MemoryStore {
    pub fn open(path: &Path, key: [u8; 32]) -> StoreResult<Self> {
        Ok(Self {
            db: open_memory(path, &key)?,
            key,
            path: path.to_owned(),
        })
    }

    pub fn open_reader(&self) -> StoreResult<Self> {
        let db = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        crate::apply_key(&db, &self.key)?;
        db.execute_batch("PRAGMA temp_store=MEMORY; BEGIN")?;
        Ok(Self {
            db,
            key: self.key,
            path: self.path.clone(),
        })
    }

    pub fn prepare_model(&mut self, revision: &str) -> rusqlite::Result<()> {
        let previous: Option<(String, u32)> = self
            .db
            .query_row(
                "SELECT revision, dimensions FROM embedding_model LIMIT 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if previous.is_some_and(|(current, dimensions)| {
            current == revision && dimensions == DIMENSIONS as u32
        }) {
            return Ok(());
        }
        let transaction = self.db.transaction()?;
        transaction.execute_batch(
            "UPDATE pages SET embedding=NULL, embedding_failed=0;
             UPDATE page_images SET embedding=NULL, embedding_failed=0;
             DELETE FROM embedding_model;",
        )?;
        transaction.execute(
            "INSERT INTO embedding_model VALUES(?1,?2)",
            (revision, DIMENSIONS as u32),
        )?;
        transaction.commit()
    }

    pub fn pending_count(&self) -> rusqlite::Result<i64> {
        self.db.query_row(
            "SELECT (SELECT count(*) FROM pages WHERE embedding IS NULL AND embedding_failed=0)
            + (SELECT count(*) FROM page_images WHERE embedding IS NULL AND embedding_failed=0)",
            [],
            |row| row.get(0),
        )
    }

    pub fn failed_count(&self) -> rusqlite::Result<i64> {
        self.db.query_row(
            "SELECT (SELECT count(*) FROM pages WHERE embedding_failed=1) +
                    (SELECT count(*) FROM page_images WHERE embedding_failed=1)",
            [],
            |row| row.get(0),
        )
    }

    pub fn next_pending(&self) -> rusqlite::Result<Option<Pending>> {
        if let Some(text) = self.db.query_row(
            "SELECT id,title,body FROM pages WHERE embedding IS NULL AND embedding_failed=0 ORDER BY id LIMIT 1",
            [], |row| Ok(Pending::Text { id: row.get(0)?, title: row.get(1)?, body: row.get(2)? }),
        ).optional()? {
            return Ok(Some(text));
        }
        self.db.query_row(
            "SELECT id,thumbnail FROM page_images WHERE embedding IS NULL AND embedding_failed=0 ORDER BY id LIMIT 1",
            [], |row| {
                let bytes: Vec<u8> = row.get(1)?;
                let encoded = STANDARD.encode(&bytes);
                Ok(Pending::Image { id: row.get(0)?, bytes, encoded })
            },
        ).optional()
    }

    pub fn complete_embedding(
        &self,
        work: &Pending,
        vector: Option<&[f32; DIMENSIONS]>,
    ) -> rusqlite::Result<()> {
        let blob = vector.map(|values| {
            values
                .iter()
                .flat_map(|value| value.to_le_bytes())
                .collect::<Vec<_>>()
        });
        let failed = vector.is_none();
        match work {
            Pending::Text { id, title, body } => self.db.execute(
                "UPDATE pages SET embedding=?1, embedding_failed=?2 WHERE id=?3 AND title=?4 AND body=?5",
                (blob, failed, id, title, body),
            )?,
            Pending::Image { id, bytes, .. } => self.db.execute(
                "UPDATE page_images SET embedding=?1, embedding_failed=?2 WHERE id=?3 AND thumbnail=?4",
                (blob, failed, id, bytes),
            )?,
        };
        Ok(())
    }

    pub fn connection(&self) -> &Connection {
        &self.db
    }

    pub fn writer(&mut self) -> &mut Connection {
        &mut self.db
    }

    pub fn save(
        &mut self,
        url: &str,
        title: &str,
        body: &str,
        profile: &str,
        observation: &Observation,
    ) -> rusqlite::Result<Option<i64>> {
        let (url, title, body) = (url.trim(), title.trim(), body.trim());
        let Some(canonical) =
            normalize_url(url).filter(|_| !body.is_empty() && capture_allowed(url, title, body))
        else {
            return Ok(None);
        };
        let title = if title.is_empty() { url } else { title };
        let transaction = self.db.transaction()?;
        let stored = find_canonical(&transaction, &canonical)?;
        let original = stored
            .as_ref()
            .map(|(_, address)| address.as_str())
            .unwrap_or(url);
        transaction.execute(
            "DELETE FROM deleted_pages WHERE url_digest=?1",
            [digest(&self.key, &canonical)],
        )?;
        let identifier = transaction.query_row(
            "INSERT INTO pages(url, title, body, page_key) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (url) DO UPDATE SET title=excluded.title, body=excluded.body, embedding_failed=0,
             embedding=CASE WHEN pages.title=excluded.title AND pages.body=excluded.body THEN pages.embedding END
             RETURNING id",
            (original, title, body, canonical),
            |row| row.get(0),
        )?;
        record_profile(&transaction, identifier, profile)?;
        if let Some(reading) = &observation.reading {
            let timestamp = Utc::now().to_rfc3339_opts(SecondsFormat::Micros, false);
            transaction.execute(
                "INSERT INTO page_visits(page_id,profile_id,recorded_at,reading) VALUES (?1,?2,?3,?4)",
                (identifier, profile, timestamp, reading.to_string()),
            )?;
        }
        for image in &observation.images {
            transaction.execute(
                "INSERT INTO page_images(page_id,url,alt,thumbnail) VALUES (?1,?2,?3,?4)
                 ON CONFLICT(page_id,url) DO UPDATE SET alt=excluded.alt, thumbnail=excluded.thumbnail,
                 embedding_failed=0, embedding=CASE WHEN page_images.thumbnail=excluded.thumbnail
                 THEN page_images.embedding END",
                (identifier, &image.url, &image.alt, &image.jpeg),
            )?;
        }
        transaction.commit()?;
        Ok(Some(identifier))
    }

    pub fn import_history(
        &mut self,
        pages: &[(String, String)],
        profile: &str,
    ) -> rusqlite::Result<usize> {
        let mut added = 0;
        let transaction = self.db.transaction()?;
        for (url, title) in pages {
            if !capture_allowed(url, title, "") {
                continue;
            }
            let url = url.trim();
            let title = title.trim();
            let Some(canonical) = normalize_url(url) else {
                continue;
            };
            let deleted = transaction
                .query_row(
                    "SELECT 1 FROM deleted_pages WHERE url_digest=?1",
                    [digest(&self.key, &canonical)],
                    |_| Ok(()),
                )
                .optional()?
                .is_some();
            if deleted {
                continue;
            }
            let identifier =
                if let Some((identifier, _)) = find_canonical(&transaction, &canonical)? {
                    identifier
                } else {
                    let title = if title.is_empty() { url } else { title };
                    added += 1;
                    transaction.query_row(
                    "INSERT INTO pages(url,title,body,page_key) VALUES (?1,?2,'',?3) RETURNING id",
                    (url, title, canonical), |row| row.get(0),
                )?
                };
            record_profile(&transaction, identifier, profile)?;
        }
        transaction.commit()?;
        Ok(added)
    }

    pub fn keywords(&self, query: &str) -> rusqlite::Result<Vec<SearchHit>> {
        let expression = keyword_expression(query);
        if expression.is_empty() {
            return Ok(Vec::new());
        }
        let mut statement = self.db.prepare(
            "SELECT p.id, p.url, p.title FROM pages_fts JOIN pages p ON p.id=pages_fts.rowid
             WHERE pages_fts MATCH ?1 ORDER BY bm25(pages_fts), p.id LIMIT 20",
        )?;
        statement.query_map([expression], hit)?.collect()
    }

    fn ranked_ids(
        &self,
        query: &[f32; DIMENSIONS],
        sql: &str,
        args: impl rusqlite::Params,
        minimum: f32,
    ) -> rusqlite::Result<Vec<i64>> {
        let mut statement = self.db.prepare(sql)?;
        let mut rows = statement.query(args)?;
        let mut best = Vec::with_capacity(SEARCH_LIMIT + 1);
        while let Some(row) = rows.next()? {
            let identifier = row.get::<_, i64>(0)?;
            let blob = row.get_ref(1)?.as_blob()?;
            let score = blob
                .as_chunks::<4>()
                .0
                .iter()
                .zip(query)
                .map(|(bytes, query)| f32::from_le_bytes(*bytes) * query)
                .sum::<f32>();
            if !score.is_finite() || score < minimum {
                continue;
            }
            best.push((identifier, score));
            best.sort_by(|(left_id, left_score), (right_id, right_score)| {
                right_score
                    .total_cmp(left_score)
                    .then(left_id.cmp(right_id))
            });
            best.truncate(SEARCH_LIMIT);
        }
        Ok(best.into_iter().map(|(identifier, _)| identifier).collect())
    }

    pub fn meaning(&self, query: &[f32; DIMENSIONS]) -> rusqlite::Result<Vec<SearchHit>> {
        let identifiers = self.ranked_ids(
            query,
            "SELECT id, embedding FROM pages WHERE embedding IS NOT NULL",
            [],
            f32::NEG_INFINITY,
        )?;
        let mut fetch = self
            .db
            .prepare("SELECT id, url, title FROM pages WHERE id=?1")?;
        identifiers
            .into_iter()
            .map(|identifier| fetch.query_row([identifier], hit))
            .collect()
    }

    pub fn related(
        &self,
        page: &str,
        since: &str,
    ) -> rusqlite::Result<Option<(i64, Vec<SearchHit>)>> {
        let Some(canonical) = normalize_url(page) else {
            return Ok(None);
        };
        let source = self.db.query_row(
            "SELECT id, embedding FROM pages WHERE page_key=?1 AND embedding IS NOT NULL ORDER BY id DESC LIMIT 1",
            [&canonical],
            |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Vec<u8>>(1)?)),
        ).optional()?;
        let Some((identifier, bytes)) = source else {
            return Ok(None);
        };
        let mut vector = [0.0; DIMENSIONS];
        for (value, chunk) in vector.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *value = f32::from_le_bytes(*chunk);
        }
        let identifiers = self.ranked_ids(
            &vector,
            "SELECT id,embedding FROM pages WHERE page_key<>?1 AND embedding IS NOT NULL
             AND EXISTS(SELECT 1 FROM page_visits WHERE page_id=pages.id AND recorded_at>=?2)",
            (&canonical, since),
            0.65,
        )?;
        let mut fetch = self
            .db
            .prepare("SELECT id,url,title FROM pages WHERE id=?1")?;
        let hits = identifiers
            .into_iter()
            .map(|id| fetch.query_row([id], hit))
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((!hits.is_empty()).then_some((identifier, hits)))
    }

    pub fn images(&self, query: &[f32; DIMENSIONS]) -> rusqlite::Result<Vec<ImageHit>> {
        let identifiers = self.ranked_ids(
            query,
            "SELECT id, embedding FROM page_images WHERE embedding IS NOT NULL",
            [],
            f32::NEG_INFINITY,
        )?;
        let mut fetch = self.db.prepare(
            "SELECT pages.id, pages.url, pages.title, page_images.alt, page_images.thumbnail
             FROM page_images JOIN pages ON page_images.page_id=pages.id WHERE page_images.id=?1",
        )?;
        identifiers
            .into_iter()
            .map(|identifier| {
                fetch.query_row([identifier], |row| {
                    Ok(ImageHit {
                        page: hit(row)?,
                        alt: row.get(3)?,
                        jpeg: STANDARD.encode(row.get_ref(4)?.as_blob()?),
                    })
                })
            })
            .collect()
    }

    pub fn exists(&self, hit: &SearchHit) -> rusqlite::Result<bool> {
        Ok(self
            .db
            .query_row(
                "SELECT 1 FROM pages WHERE id=?1 AND url=?2",
                (hit.id, &hit.url),
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn delete(&mut self, identifier: i64, url: &str) -> rusqlite::Result<bool> {
        let transaction = self.db.transaction()?;
        let key: Option<String> = transaction
            .query_row(
                "SELECT page_key FROM pages WHERE id=?1 AND url=?2",
                (identifier, url),
                |row| row.get(0),
            )
            .optional()?;
        let Some(key) = key else { return Ok(false) };
        transaction.execute(
            "INSERT OR IGNORE INTO deleted_pages VALUES (?1)",
            [digest(&self.key, &key)],
        )?;
        transaction.execute("DELETE FROM pages WHERE page_key=?1", [key])?;
        transaction.commit()?;
        Ok(true)
    }
}
