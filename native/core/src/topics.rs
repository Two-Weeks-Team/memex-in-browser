use crate::store::DIMENSIONS;
use rusqlite::Connection;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    pub page_id: i64,
    pub title: String,
    pub url: String,
}

#[derive(Default, Debug, PartialEq, Eq, Serialize)]
pub struct Topic {
    pub key: String,
    pub title: String,
    pub readings: u32,
    pub sources: Vec<Source>,
    pub visits_by_day: BTreeMap<String, u32>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct ProfileReadings {
    pub name: String,
    pub count: u32,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Projection {
    pub topics: Vec<Topic>,
    pub readings_by_profile: BTreeMap<String, ProfileReadings>,
}

struct Group {
    topic: Topic,
    centroid_seed: Option<[f32; DIMENSIONS]>,
}

const BANDS: usize = 8;
const BAND_WIDTH: usize = 6;
const EXEMPLARS_PER_BAND: usize = 8;

fn signature(vector: &[f32; DIMENSIONS], band: usize) -> (usize, u8) {
    let mut bits = 0;
    for bit in 0..BAND_WIDTH {
        let coordinate = (band * BAND_WIDTH + bit) * 5;
        bits |= u8::from(vector[coordinate].is_sign_positive()) << bit;
    }
    (band, bits)
}

#[derive(Default)]
struct Seeds(BTreeMap<(usize, u8), VecDeque<usize>>);

impl Seeds {
    fn close_to(&self, vector: &[f32; DIMENSIONS]) -> BTreeSet<usize> {
        (0..BANDS)
            .filter_map(|band| self.0.get(&signature(vector, band)))
            .flatten()
            .copied()
            .collect()
    }

    fn remember(&mut self, index: usize, vector: &[f32; DIMENSIONS]) {
        for band in 0..BANDS {
            let entries = self.0.entry(signature(vector, band)).or_default();
            if entries.len() == EXEMPLARS_PER_BAND {
                entries.pop_front();
            }
            entries.push_back(index);
        }
    }
}

fn vector(raw: &[u8]) -> Option<[f32; DIMENSIONS]> {
    if raw.len() != 4 * DIMENSIONS {
        return None;
    }
    let mut result = [0.0f32; DIMENSIONS];
    for (entry, bytes) in result.iter_mut().zip(raw.as_chunks::<4>().0) {
        *entry = f32::from_le_bytes(*bytes);
    }
    result
        .iter()
        .all(|value| value.is_finite())
        .then_some(result)
}

fn similarity(left: &[f32; DIMENSIONS], right: &[f32; DIMENSIONS]) -> f32 {
    left.iter()
        .zip(right)
        .map(|(left, right)| left * right)
        .sum()
}

pub fn build(db: &Connection) -> rusqlite::Result<Projection> {
    build_for(db, |_| true)
}

pub(crate) fn build_for(
    db: &Connection,
    include: impl Fn(&Source) -> bool,
) -> rusqlite::Result<Projection> {
    const GROUP_SIMILARITY: f32 = 0.72;
    let mut groups = Vec::<Group>::new();
    // A fixed set of recent exemplars per band bounds scoring even if every
    // stored page has a different embedding. Page IDs determine replay order.
    let mut seeds = Seeds::default();
    let mut profiles = BTreeMap::new();
    let mut pages = db.prepare(
        "SELECT p.id,p.title,p.url,p.embedding FROM pages p
         WHERE EXISTS (SELECT 1 FROM page_visits WHERE page_id=p.id) ORDER BY p.id",
    )?;
    let mut visits = db.prepare(
        "SELECT substr(recorded_at,1,10), page_visits.profile_id,
                COALESCE(profiles.name,page_visits.profile_id)
         FROM page_visits LEFT JOIN profiles ON page_visits.profile_id=profiles.profile_id
         WHERE page_id=?1 ORDER BY page_visits.id",
    )?;
    let rows = pages.query_map([], |row| {
        Ok((
            Source {
                page_id: row.get(0)?,
                title: row.get(1)?,
                url: row.get(2)?,
            },
            row.get::<_, Option<Vec<u8>>>(3)?
                .as_deref()
                .and_then(vector),
        ))
    })?;
    for row in rows {
        let (source, vector) = row?;
        if !include(&source) {
            continue;
        }
        let nearest = vector.as_ref().and_then(|vector| {
            seeds
                .close_to(vector)
                .into_iter()
                .filter_map(|index| {
                    let similarity = similarity(vector, groups[index].centroid_seed.as_ref()?);
                    (similarity >= GROUP_SIMILARITY).then_some((index, similarity))
                })
                .max_by(|(left_id, left), (right_id, right)| {
                    left.total_cmp(right).then(right_id.cmp(left_id))
                })
                .map(|(index, _)| index)
        });
        let index = nearest.unwrap_or_else(|| {
            let index = groups.len();
            if let Some(vector) = &vector {
                seeds.remember(index, vector);
            }
            groups.push(Group {
                centroid_seed: vector,
                topic: Topic {
                    key: format!("page:{}", source.page_id),
                    title: source.title.clone(),
                    ..Topic::default()
                },
            });
            index
        });
        let topic = &mut groups[index].topic;
        for visit in visits.query_map([source.page_id], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })? {
            let (day, profile, name) = visit?;
            profiles
                .entry(profile)
                .or_insert_with(|| ProfileReadings { name, count: 0 })
                .count += 1;
            *topic.visits_by_day.entry(day).or_default() += 1;
            topic.readings += 1;
        }
        topic.sources.push(source);
    }
    let mut topics = groups
        .into_iter()
        .map(|group| group.topic)
        .collect::<Vec<_>>();
    topics.sort_by(|left, right| {
        right
            .readings
            .cmp(&left.readings)
            .then(left.key.cmp(&right.key))
    });
    Ok(Projection {
        topics,
        readings_by_profile: profiles,
    })
}
