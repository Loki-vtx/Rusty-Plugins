//! Name cache from Phoenix's read-only stores and REST history backfill.

use crate::sunbird::plugin::{
    discord,
    host::{
        current_user,
        now,
        sleep,
    },
    json::Value,
    log::{
        write,
        Level,
    },
    stores::{
        self,
        Cell,
    },
    ui::current_place,
};

use crate::{
    model::{
        uint_field,
        LogRecord,
    },
    state::{
        BUSY,
        NAMES,
        UI,
    },
    store,
    Options,
};

fn cell_text(cell: &Cell) -> Option<&str> {
    match cell {
        Cell::Text(text) => Some(text),
        _ => None,
    }
}

fn rows_text(rows: &stores::Rows, key_col: &str, value_col: &str) -> Vec<(String, String)> {
    let Some(key_idx) = rows.columns.iter().position(|c| c == key_col) else {
        return Vec::new();
    };
    let Some(value_idx) = rows.columns.iter().position(|c| c == value_col) else {
        return Vec::new();
    };
    rows.rows
        .iter()
        .filter_map(|row| {
            Some((
                row.get(key_idx).and_then(cell_text)?.to_owned(),
                row.get(value_idx).and_then(cell_text)?.to_owned(),
            ))
        })
        .collect()
}

/// Fills the in-memory name cache from Phoenix's cache database.
pub async fn load_names() {
    if let Ok(rows) = stores::sql(
        "SELECT k, CAST(v AS TEXT) AS v FROM channels LIMIT 10000",
        &[],
    )
    .await
    {
        for (key, value) in rows_text(&rows, "k", "v") {
            let Some((guild, channel)) = key.split_once(':') else {
                continue;
            };
            let Ok(channel_id) = channel.parse::<u64>() else {
                continue;
            };
            let parsed = Value::parse(&value);
            let name = parsed
                .as_ref()
                .and_then(|v| v.get("name"))
                .and_then(|n| n.text())
                .unwrap_or_default()
                .to_owned();
            let kind = parsed
                .as_ref()
                .and_then(|v| uint_field(&v, "type"))
                .unwrap_or(0) as u32;
            NAMES.with_borrow_mut(|names| {
                if !name.is_empty() {
                    names.channels.insert(channel_id, name.clone());
                }
                names.channel_types.insert(channel_id, kind);
                if let Ok(guild_id) = guild.parse::<u64>() {
                    if guild_id != 0 && !name.is_empty() {
                        names.guilds.entry(guild_id).or_insert_with(|| name.clone());
                    }
                }
            });
        }
    }
    if let Ok(rows) = stores::sql("SELECT k, CAST(v AS TEXT) AS v FROM guilds LIMIT 10000", &[])
        .await
    {
        for (key, value) in rows_text(&rows, "k", "v") {
            let Ok(guild_id) = key.parse::<u64>() else {
                continue;
            };
            let parsed = Value::parse(&value);
            let name = parsed
                .as_ref()
                .and_then(|v| {
                    v.get("name")
                        .and_then(|n| n.text())
                        .or_else(|| v.get("properties").and_then(|p| p.get("name")).and_then(|n| n.text()))
                })
                .unwrap_or_default()
                .to_owned();
            if !name.is_empty() {
                NAMES.with_borrow_mut(|names| {
                    names.guilds.insert(guild_id, name);
                });
            }
        }
    }
    if let Ok(rows) = stores::sql("SELECT k, CAST(v AS TEXT) AS v FROM users LIMIT 10000", &[])
        .await
    {
        for (key, value) in rows_text(&rows, "k", "v") {
            let Ok(user_id) = key.parse::<u64>() else {
                continue;
            };
            let parsed = Value::parse(&value);
            let name = parsed
                .as_ref()
                .and_then(|v| {
                    v.get("global_name")
                        .and_then(|n| n.text())
                        .or_else(|| v.get("username").and_then(|n| n.text()))
                })
                .unwrap_or_default()
                .to_owned();
            if !name.is_empty() {
                NAMES.with_borrow_mut(|names| {
                    names.users.insert(user_id, name);
                });
            }
        }
    }
}

/// Applies the bot/self settings to a raw Discord message object.
pub fn allowed(item: &Value, options: &Options) -> bool {
    let author = item.get("author");
    let bot = author
        .as_ref()
        .and_then(|a| a.get("bot"))
        .and_then(|b| b.boolean())
        .unwrap_or(false);
    if bot && !options.log_bots {
        return false;
    }
    if !options.log_self {
        if let (Some(me), Some(id)) = (
            current_user(),
            author.as_ref().and_then(|a| uint_field(a, "id")),
        ) {
            if me == id {
                return false;
            }
        }
    }
    true
}

fn usable_channel(kind: u32) -> bool {
    matches!(kind, 0 | 1 | 3 | 10 | 11 | 12 | 13 | 0xffff_ffff)
}

/// Pulls recent history from Discord for the configured channels.
pub async fn run_backfill(forced: bool) {
    if BUSY.replace(true) {
        return;
    }
    if let Err(err) = do_backfill(forced).await {
        write(Level::Warn, &format!("message-logger: backfill: {err}"));
        UI.with_borrow_mut(|ui| ui.status = format!("Backfill error: {err}"));
        crate::ui::refresh_if_open();
    }
    BUSY.set(false);
}

async fn do_backfill(forced: bool) -> Result<(), String> {
    let options = Options::load();
    if !forced && !options.backfill_on_start {
        UI.with_borrow_mut(|ui| ui.status = "Backfill disabled in settings".to_owned());
        return Ok(());
    }
    let per_channel = options
        .backfill_limit
        .trim()
        .parse::<u32>()
        .unwrap_or(100)
        .clamp(1, 1000);
    let mut channels: Vec<u64> = options
        .backfill_channels
        .split(',')
        .filter_map(|part| part.trim().parse::<u64>().ok())
        .collect();
    if channels.is_empty() {
        let mut discovered: Vec<u64> = NAMES.with_borrow(|names| {
            names
                .channel_types
                .iter()
                .filter(|(id, kind)| usable_channel(**kind) && **id != 0)
                .map(|(id, _)| *id)
                .collect()
        });
        if let Some(current) = current_place().channel {
            if !discovered.contains(&current) {
                discovered.push(current);
            }
        }
        discovered.sort_unstable();
        channels = discovered;
    }
    if channels.is_empty() && !forced {
        // The cache often fills a moment after READY.
        sleep(2_000).await;
        load_names().await;
        channels = NAMES.with_borrow(|names| {
            names
                .channel_types
                .iter()
                .filter(|(id, kind)| usable_channel(**kind) && **id != 0)
                .map(|(id, _)| *id)
                .collect()
        });
        if let Some(current) = current_place().channel {
            if !channels.contains(&current) {
                channels.push(current);
            }
        }
        channels.sort_unstable();
    }
    channels.truncate(250);
    if channels.is_empty() {
        UI.with_borrow_mut(|ui| ui.status = "No known channels to backfill yet".to_owned());
        return Ok(());
    }

    UI.with_borrow_mut(|ui| {
        ui.status = format!("Backfilling up to {per_channel} messages × {} channels…", channels.len())
    });
    crate::ui::refresh_if_open();

    let mut total = 0usize;
    let mut done = 0usize;
    for channel in channels {
        let mut before: Option<u64> = None;
        let mut remaining = per_channel;
        while remaining > 0 {
            let page_size = remaining.min(100);
            let mut path = format!("/channels/{channel}/messages?limit={page_size}");
            if let Some(before_id) = before {
                path.push_str(&format!("&before={before_id}"));
            }
            let response = match discord::get(&path).await {
                Ok(response) => response,
                Err(err) => return Err(format!("GET {path}: {:?}", err.name())),
            };
            if response.status != 200 {
                break;
            }
            let Some(value) = Value::parse(&response.body) else {
                break;
            };
            let items = value.items();
            if items.is_empty() {
                break;
            }
            let mut added = 0usize;
            for item in &items {
                if !allowed(item, &options) {
                    continue;
                }
                let Some(record) = LogRecord::from_value(item, options.save_raw_json, now()) else {
                    continue;
                };
                if store::has_id(record.id) {
                    continue;
                }
                if !record.author_name.is_empty() {
                    NAMES.with_borrow_mut(|names| {
                        names.users.entry(record.author).or_insert_with(|| record.author_name.clone());
                    });
                }
                store::append(record);
                added += 1;
                total += 1;
            }
            let oldest = items.first().and_then(|item| uint_field(item, "id"));
            if added == 0 || items.len() < page_size as usize {
                break;
            }
            let Some(oldest) = oldest else {
                break;
            };
            remaining = remaining.saturating_sub(page_size);
            if remaining == 0 {
                break;
            }
            before = Some(oldest);
            sleep(180).await;
        }
        done += 1;
        if done % 10 == 0 {
            UI.with_borrow_mut(|ui| ui.status = format!("Backfilling… {total} messages, {done} channels"));
            crate::ui::refresh_if_open();
        }
        sleep(120).await;
    }
    store::set_backfill_at(now());
    UI.with_borrow_mut(|ui| {
        ui.status = format!("Backfilled {total} new messages from {done} channels")
    });
    crate::ui::refresh_if_open();
    Ok(())
}
