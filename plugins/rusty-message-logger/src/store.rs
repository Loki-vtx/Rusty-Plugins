//! Sharded JSON storage: one key per 250 records, plus a small id -> shard index.
//!
//! All reads/writes happen without `.await` between `storage::get` and
//! `storage::set`, so concurrent gateway events cannot interleave a shard write.

use std::cell::{
    Cell,
    RefCell,
};

use crate::sunbird::plugin::{
    json::Value,
    storage,
};

use crate::model::{
    uint_field,
    LogRecord,
};

const PREFIX: &str = "ml:rec:";
const META_KEY: &str = "ml:meta";
const INDEX_KEY: &str = "ml:index";
const SHARD_SIZE: u64 = 250;
const INDEX_FLUSH_EVERY: usize = 64;

#[derive(Clone, Copy)]
pub struct IndexEntry {
    pub id:    u64,
    pub shard: u32,
}

#[derive(Default)]
pub struct Stats {
    pub total:   usize,
    pub deleted: usize,
    pub edited:  usize,
    pub images:  usize,
    pub voice:   usize,
    pub files:   usize,
}

thread_local! {
    static CACHE: RefCell<Vec<LogRecord>> = const { RefCell::new(Vec::new()) };
    static INDEX: RefCell<Vec<IndexEntry>> = const { RefCell::new(Vec::new()) };
    static SEQ: Cell<u64> = const { Cell::new(1) };
}

fn shard_key(shard: u32) -> String {
    format!("{PREFIX}{shard:06}")
}

fn shard_of(key: &str) -> Option<u32> {
    key.strip_prefix(PREFIX)?.parse().ok()
}

fn load_shard(shard: u32) -> Vec<LogRecord> {
    let Some(text) = storage::get(&shard_key(shard)) else {
        return Vec::new();
    };
    let Some(value) = Value::parse(&text) else {
        return Vec::new();
    };
    let Some(records) = value.get("records") else {
        return Vec::new();
    };
    records
        .items()
        .iter()
        .filter_map(|item| LogRecord::parse(&item.to_text()))
        .collect()
}

fn save_shard(shard: u32, records: &[LogRecord]) {
    let body = records
        .iter()
        .map(LogRecord::to_json)
        .collect::<Vec<_>>()
        .join(",");
    let json = format!("{{\"records\":[{body}]}}");
    if let Err(err) = storage::set(&shard_key(shard), &json) {
        crate::sunbird::plugin::log::write(
            crate::sunbird::plugin::log::Level::Warn,
            &format!("message-logger: saving shard {shard} failed: {}", err.name()),
        );
    }
}

fn flush_index(index: &[IndexEntry]) {
    let entries = index
        .iter()
        .map(|entry| format!("[{},{}]", entry.id, entry.shard))
        .collect::<Vec<_>>()
        .join(",");
    let _ = storage::set(INDEX_KEY, &format!("{{\"entries\":[{entries}]}}"));
}

fn load_index(all: &[LogRecord]) -> Vec<IndexEntry> {
    let stored = storage::get(INDEX_KEY)
        .and_then(|text| Value::parse(&text))
        .and_then(|value| value.get("entries"))
        .map(|entries| {
            let as_u64 = |value: &Value| {
                value
                    .unsigned()
                    .or_else(|| value.integer().and_then(|n| u64::try_from(n).ok()))
                    .or_else(|| value.text().and_then(|s| s.parse().ok()))
            };
            entries
                .items()
                .iter()
                .filter_map(|item| {
                    let fields = item.items();
                    let id = as_u64(fields.first()?)?;
                    let shard = as_u64(fields.get(1)?)?;
                    Some(IndexEntry { id, shard: shard as u32 })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if stored.len() == all.len() && !all.is_empty() {
        return stored;
    }
    let mut rebuilt: Vec<IndexEntry> = all
        .iter()
        .map(|record| IndexEntry {
            id:    record.id,
            shard: (record.seq / SHARD_SIZE) as u32,
        })
        .collect();
    rebuilt.sort_by_key(|entry| entry.id);
    rebuilt.dedup_by_key(|entry| entry.id);
    flush_index(&rebuilt);
    rebuilt
}

fn read_meta() -> Value {
    storage::get(META_KEY)
        .and_then(|text| Value::parse(&text))
        .unwrap_or_else(|| Value::parse("{}").unwrap_or_else(|| unreachable!()))
}

fn save_meta(next_seq: u64, backfill_at: u64) {
    let _ = storage::set(
        META_KEY,
        &format!("{{\"next_seq\":{next_seq},\"backfill_at\":{backfill_at}}}"),
    );
}

/// Called once from `init()`; loads the cached log and its id index.
pub fn init() {
    let mut keys = storage::keys();
    keys.sort();
    let mut all = Vec::new();
    for key in keys {
        if let Some(shard) = shard_of(&key) {
            all.extend(load_shard(shard));
        }
    }
    let index = load_index(&all);
    let meta = read_meta();
    let next_seq = uint_field(&meta, "next_seq")
        .unwrap_or(0)
        .max(all.iter().map(|record| record.seq).max().unwrap_or(0) + 1);
    SEQ.set(next_seq);
    INDEX.set(index);
    CACHE.set(all);
}

pub fn with_records<R>(f: impl FnOnce(&[LogRecord]) -> R) -> R {
    CACHE.with_borrow(|records| f(records))
}

pub fn has_id(id: u64) -> bool {
    INDEX.with_borrow(|index| index.binary_search_by_key(&id, |entry| entry.id).is_ok())
}

pub fn find(id: u64) -> Option<LogRecord> {
    let shard = INDEX.with_borrow(|index| {
        index
            .binary_search_by_key(&id, |entry| entry.id)
            .ok()
            .map(|pos| index[pos].shard)
    })?;
    load_shard(shard).into_iter().find(|record| record.id == id)
}

/// Appends a new record, assigns a monotonic sequence number and updates the index.
pub fn append(mut record: LogRecord) -> u64 {
    let seq = SEQ.with(|slot| {
        let current = slot.get();
        slot.set(current + 1);
        current
    });
    let meta = read_meta();
    save_meta(seq, uint_field(&meta, "backfill_at").unwrap_or(0));
    record.seq = seq;
    let shard = (seq / SHARD_SIZE) as u32;
    let mut records = load_shard(shard);
    records.push(record.clone());
    save_shard(shard, &records);
    INDEX.with_borrow_mut(|index| {
        let pos = index.partition_point(|entry| entry.id < record.id);
        if index.get(pos).map(|entry| entry.id) != Some(record.id) {
            index.insert(pos, IndexEntry { id: record.id, shard });
        }
        if index.len() % INDEX_FLUSH_EVERY == 0 {
            flush_index(index);
        }
    });
    CACHE.with_borrow_mut(|cache| cache.push(record));
    seq
}

/// Mutates a stored record in place. `change` must be safe to call twice.
pub fn update(id: u64, change: &impl Fn(&mut LogRecord) -> bool) -> Option<LogRecord> {
    let shard = INDEX.with_borrow(|index| {
        index
            .binary_search_by_key(&id, |entry| entry.id)
            .ok()
            .map(|pos| index[pos].shard)
    })?;
    let mut records = load_shard(shard);
    let mut updated = None;
    for record in &mut records {
        if record.id == id && change(record) {
            updated = Some(record.clone());
            break;
        }
    }
    let Some(updated) = updated else {
        return None;
    };
    save_shard(shard, &records);
    CACHE.with_borrow_mut(|cache| {
        if let Some(cached) = cache.iter_mut().find(|record| record.id == id) {
            change(cached);
        }
    });
    Some(updated)
}

/// Marks a message deleted; when it was never captured, stores a stub by id.
pub fn mark_deleted(id: u64, channel: u64, guild: Option<u64>, now: u64) {
    let changed = update(id, &|record| {
        if record.deleted {
            false
        } else {
            record.deleted = true;
            record.deleted_at = Some(now);
            true
        }
    });
    if changed.is_none() {
        append(LogRecord::deleted_stub(id, channel, guild, now));
    }
}

pub fn stats() -> Stats {
    with_records(|records| {
        let mut stats = Stats::default();
        for record in records {
            stats.total += 1;
            if record.deleted {
                stats.deleted += 1;
            }
            if record.edited || !record.history.is_empty() {
                stats.edited += 1;
            }
            if record.has_image() {
                stats.images += 1;
            }
            if record.voice {
                stats.voice += 1;
            }
            if record.has_files() {
                stats.files += 1;
            }
        }
        stats
    })
}

/// Returns up to `limit` matching records after `offset`, plus the total match count.
pub fn query(
    query_text: &str,
    category: &str,
    channel_scope: Option<u64>,
    sort: &str,
    offset: usize,
    limit: usize,
) -> (Vec<LogRecord>, usize) {
    with_records(|records| {
        let mut matches: Vec<&LogRecord> = records
            .iter()
            .filter(|record| record.matches(query_text, category, channel_scope))
            .collect();
        if sort == "oldest" {
            matches.sort_by_key(|record| (record.created_at, record.seq));
        } else {
            matches.sort_by(|a, b| (b.created_at, b.seq).cmp(&(a.created_at, a.seq)));
        }
        let total = matches.len();
        let page = matches
            .into_iter()
            .skip(offset)
            .take(limit)
            .cloned()
            .collect();
        (page, total)
    })
}

pub fn delete_by_id(id: u64) -> bool {
    let shard = INDEX.with_borrow(|index| {
        index
            .binary_search_by_key(&id, |entry| entry.id)
            .ok()
            .map(|pos| index[pos].shard)
    });
    let Some(shard) = shard else {
        return false;
    };
    let mut records = load_shard(shard);
    let before = records.len();
    records.retain(|record| record.id != id);
    if records.len() == before {
        return false;
    }
    save_shard(shard, &records);
    INDEX.with_borrow_mut(|index| {
        if let Ok(pos) = index.binary_search_by_key(&id, |entry| entry.id) {
            index.remove(pos);
        }
        flush_index(index);
    });
    CACHE.with_borrow_mut(|cache| cache.retain(|record| record.id != id));
    true
}

pub fn clear_all() {
    for key in storage::keys() {
        if key.starts_with("ml:") {
            storage::delete(&key);
        }
    }
    CACHE.with_borrow_mut(|cache| cache.clear());
    INDEX.with_borrow_mut(|index| index.clear());
    SEQ.set(1);
    save_meta(1, 0);
}

pub fn set_backfill_at(now: u64) {
    let meta = read_meta();
    save_meta(uint_field(&meta, "next_seq").unwrap_or(1), now);
}

pub fn backfill_at() -> u64 {
    uint_field(&read_meta(), "backfill_at").unwrap_or(0)
}
