//! Log record shape, JSON serialization and search predicates.
//!
//! Everything is hand-encoded through `sunbird::plugin::json::Value` so the
//! crate needs no JSON dependency and no assumptions about derive macros.

use crate::sunbird::plugin::json::Value;

/// Discord's `IS_VOICE_MESSAGE` message flag (1 << 33).
const VOICE_FLAG: u64 = 1 << 33;
/// Discord epoch in milliseconds, for turning a snowflake into a timestamp.
const DISCORD_EPOCH_MS: u64 = 1_420_070_400_000;

#[derive(Clone)]
pub struct EditSnapshot {
    pub content: String,
    pub at: u64,
}

#[derive(Clone)]
pub struct AttachmentRec {
    pub filename: String,
    pub content_type: String,
    pub url: String,
    pub size: u64,
    pub spoiler: bool,
    pub duration_secs: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone)]
pub struct EmbedRec {
    pub kind: String,
    pub title: String,
    pub url: String,
    pub image_url: String,
    pub video_url: String,
}

#[derive(Clone)]
pub struct StickerRec {
    pub id: u64,
    pub name: String,
    pub format: u32,
}

#[derive(Clone)]
pub struct LogRecord {
    pub id: u64,
    pub seq: u64,
    pub channel: u64,
    pub guild: Option<u64>,
    pub author: u64,
    pub author_name: String,
    pub content: String,
    /// Milliseconds since Unix epoch, derived from the message snowflake.
    pub created_at: u64,
    pub edited_at: Option<u64>,
    pub deleted_at: Option<u64>,
    pub edited: bool,
    pub deleted: bool,
    pub voice: bool,
    pub pinned: bool,
    pub reply_to: Option<u64>,
    pub flags: u64,
    pub history: Vec<EditSnapshot>,
    pub attachments: Vec<AttachmentRec>,
    pub embeds: Vec<EmbedRec>,
    pub stickers: Vec<StickerRec>,
    /// Full Discord JSON of the original CREATE / backfill message, when saved.
    pub raw_json: Option<String>,
}

/// Escape a string for JSON without a JSON crate.
pub fn jstr(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn obj(pairs: &[(&str, String)]) -> String {
    let inner = pairs
        .iter()
        .map(|(key, value)| format!("{}:{}", jstr(key), value))
        .collect::<Vec<_>>()
        .join(",");
    format!("{{{inner}}}")
}

fn opt_u64_json(value: Option<u64>) -> String {
    match value {
        Some(n) => n.to_string(),
        None => "null".to_owned(),
    }
}

fn opt_str_json(value: Option<&str>) -> String {
    match value {
        Some(s) => jstr(s),
        None => "null".to_owned(),
    }
}

fn bool_json(value: bool) -> String {
    if value { "true".to_owned() } else { "false".to_owned() }
}

/// Reads a snowflake from either a JSON number or a JSON string.
pub fn value_id(value: &Value) -> Option<u64> {
    value
        .unsigned()
        .or_else(|| value.integer().and_then(|n| u64::try_from(n).ok()))
        .or_else(|| value.text().and_then(|s| s.parse::<u64>().ok()))
}

pub fn uint_field(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(|field| value_id(&field))
}

fn text_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(|field| field.text())
}

fn str_field(value: &Value, key: &str) -> String {
    text_field(value, key).unwrap_or_default()
}

fn bool_field(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .and_then(|field| field.boolean())
        .unwrap_or(false)
}

/// Approximate creation time straight from the Discord snowflake.
pub fn discord_ts(id: u64) -> u64 {
    (id >> 22) + DISCORD_EPOCH_MS
}

pub fn is_image(attachment: &AttachmentRec) -> bool {
    let mime = attachment.content_type.to_ascii_lowercase();
    if mime.starts_with("image/") {
        return true;
    }
    let name = attachment.filename.to_ascii_lowercase();
    [".png", ".jpg", ".jpeg", ".gif", ".webp", ".avif", ".bmp"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

pub fn is_audio(attachment: &AttachmentRec) -> bool {
    attachment.content_type.to_ascii_lowercase().starts_with("audio/")
        || attachment.duration_secs > 0
}

pub fn is_other_file(attachment: &AttachmentRec) -> bool {
    !is_image(attachment) && !is_audio(attachment)
}

fn parse_attachment(value: &Value) -> AttachmentRec {
    let duration = value
        .get("duration_secs")
        .and_then(|field| field.number())
        .unwrap_or(0.0)
        .round()
        .max(0.0) as u32;
    AttachmentRec {
        filename: str_field(value, "filename"),
        content_type: str_field(value, "content_type"),
        url: str_field(value, "url"),
        size: uint_field(value, "size").unwrap_or(0),
        spoiler: bool_field(value, "is_spoiler") || bool_field(value, "spoiler"),
        duration_secs: duration,
        width: uint_field(value, "width").unwrap_or(0) as u32,
        height: uint_field(value, "height").unwrap_or(0) as u32,
    }
}

fn parse_embed(value: &Value) -> EmbedRec {
    let image_url = value
        .get("image")
        .and_then(|image| image.get("url"))
        .and_then(|url| url.text())
        .unwrap_or_default();
    let video_url = value
        .get("video")
        .and_then(|video| video.get("url"))
        .and_then(|url| url.text())
        .unwrap_or_default();
    EmbedRec {
        kind: str_field(value, "type"),
        title: str_field(value, "title"),
        url: str_field(value, "url"),
        image_url,
        video_url,
    }
}

fn parse_sticker(value: &Value) -> StickerRec {
    StickerRec {
        id: uint_field(value, "id").unwrap_or(0),
        name: str_field(value, "name"),
        format: uint_field(value, "format").unwrap_or(0) as u32,
    }
}

fn attachment_to_json(a: &AttachmentRec) -> String {
    obj(&[
        ("filename", jstr(&a.filename)),
        ("content_type", jstr(&a.content_type)),
        ("url", jstr(&a.url)),
        ("size", a.size.to_string()),
        ("spoiler", bool_json(a.spoiler)),
        ("duration_secs", a.duration_secs.to_string()),
        ("width", a.width.to_string()),
        ("height", a.height.to_string()),
    ])
}

fn embed_to_json(e: &EmbedRec) -> String {
    obj(&[
        ("kind", jstr(&e.kind)),
        ("title", jstr(&e.title)),
        ("url", jstr(&e.url)),
        ("image_url", jstr(&e.image_url)),
        ("video_url", jstr(&e.video_url)),
    ])
}

fn sticker_to_json(s: &StickerRec) -> String {
    obj(&[
        ("id", s.id.to_string()),
        ("name", jstr(&s.name)),
        ("format", s.format.to_string()),
    ])
}

fn snapshot_to_json(s: &EditSnapshot) -> String {
    obj(&[("content", jstr(&s.content)), ("at", s.at.to_string())])
}

impl LogRecord {
    /// A stub for a deleted message whose content was never captured.
    pub fn deleted_stub(id: u64, channel: u64, guild: Option<u64>, now: u64) -> Self {
        Self {
            id,
            seq: 0,
            channel,
            guild,
            author: 0,
            author_name: String::new(),
            content: "(deleted before it was logged)".to_owned(),
            created_at: discord_ts(id),
            edited_at: None,
            deleted_at: Some(now),
            edited: false,
            deleted: true,
            voice: false,
            pinned: false,
            reply_to: None,
            flags: 0,
            history: Vec::new(),
            attachments: Vec::new(),
            embeds: Vec::new(),
            stickers: Vec::new(),
            raw_json: None,
        }
    }

    /// Build a record from a full message object (gateway CREATE or REST history).
    pub fn from_value(value: &Value, save_raw: bool, now: u64) -> Option<Self> {
        let id = uint_field(value, "id")?;
        let channel = uint_field(value, "channel_id").unwrap_or(0);
        let author_value = value.get("author");
        let author = author_value
            .as_ref()
            .and_then(|author| uint_field(author, "id"))
            .unwrap_or(0);
        let author_name = author_value
            .as_ref()
            .and_then(|author| text_field(author, "global_name").or_else(|| text_field(author, "username")))
            .unwrap_or_default();
        let flags = uint_field(value, "flags").unwrap_or(0);
        let attachments: Vec<AttachmentRec> = value
            .get("attachments")
            .map(|items| items.items().iter().map(parse_attachment).collect())
            .unwrap_or_default();
        let embeds = value
            .get("embeds")
            .map(|items| items.items().iter().map(parse_embed).collect())
            .unwrap_or_default();
        let stickers = value
            .get("sticker_items")
            .map(|items| items.items().iter().map(parse_sticker).collect())
            .unwrap_or_default();
        let content = str_field(value, "content");
        let created_at = discord_ts(id);
        let voice = (flags & VOICE_FLAG) != 0 || attachments.iter().any(is_audio);
        let reply_to = value
            .get("message_reference")
            .and_then(|reference| uint_field(&reference, "message_id"));
        let edited_at = text_field(value, "edited_timestamp").map(|_| now);
        let mut history = Vec::new();
        if edited_at.is_some() {
            history.push(EditSnapshot {
                content: content.clone(),
                at: now,
            });
        }
        Some(Self {
            id,
            seq: 0,
            channel,
            guild: uint_field(value, "guild_id"),
            author,
            author_name,
            content,
            created_at,
            edited_at,
            deleted_at: None,
            edited: edited_at.is_some(),
            deleted: false,
            voice,
            pinned: bool_field(value, "pinned"),
            reply_to,
            flags,
            history,
            attachments,
            embeds,
            stickers,
            raw_json: if save_raw { Some(value.to_text()) } else { None },
        })
    }

    /// Merge a partial `MESSAGE_UPDATE` payload into this record.
    pub fn merge(&mut self, value: &Value, save_raw: bool, now: u64) {
        if let Some(content) = text_field(value, "content") {
            if content != self.content {
                self.history.push(EditSnapshot {
                    content: self.content.clone(),
                    at: now,
                });
                self.content = content;
            }
        }
        if let Some(channel) = uint_field(value, "channel_id") {
            self.channel = channel;
        }
        if uint_field(value, "guild_id").is_some() {
            self.guild = uint_field(value, "guild_id");
        }
        if let Some(attachments) = value.get("attachments") {
            self.attachments = attachments.items().iter().map(parse_attachment).collect();
        }
        if let Some(embeds) = value.get("embeds") {
            self.embeds = embeds.items().iter().map(parse_embed).collect();
        }
        if let Some(stickers) = value.get("sticker_items") {
            self.stickers = stickers.items().iter().map(parse_sticker).collect();
        }
        if let Some(flags) = uint_field(value, "flags") {
            self.flags = flags;
        }
        if let Some(pinned) = value.get("pinned").and_then(|field| field.boolean()) {
            self.pinned = pinned;
        }
        if self.raw_json.is_none() && save_raw {
            self.raw_json = Some(value.to_text());
        }
        self.voice = (self.flags & VOICE_FLAG) != 0 || self.attachments.iter().any(is_audio);
        self.edited = true;
        self.edited_at = Some(now);
    }

    pub fn has_image(&self) -> bool {
        self.attachments.iter().any(is_image)
            || self
                .embeds
                .iter()
                .any(|embed| !embed.image_url.is_empty() || !embed.video_url.is_empty())
    }

    pub fn has_files(&self) -> bool {
        self.attachments.iter().any(is_other_file)
    }

    pub fn has_links(&self) -> bool {
        self.content.contains("http://") || self.content.contains("https://")
    }

    pub fn first_image_url(&self) -> Option<&str> {
        self.attachments
            .iter()
            .find(|a| is_image(a) && !a.url.is_empty())
            .map(|a| a.url.as_str())
            .or_else(|| {
                self.embeds
                    .iter()
                    .find(|e| !e.image_url.is_empty())
                    .map(|e| e.image_url.as_str())
            })
    }

    pub fn matches(&self, query: &str, category: &str, channel_scope: Option<u64>) -> bool {
        if let Some(channel) = channel_scope {
            if self.channel != channel {
                return false;
            }
        }
        match category {
            "deleted" if !self.deleted => return false,
            "edited" if !self.edited && self.history.is_empty() => return false,
            "images" if !self.has_image() => return false,
            "voice" if !self.voice => return false,
            "files" if !self.has_files() => return false,
            "stickers" if self.stickers.is_empty() => return false,
            "links" if !self.has_links() => return false,
            "embeds" if self.embeds.is_empty() => return false,
            "replies" if self.reply_to.is_none() => return false,
            _ => {}
        }
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return true;
        }
        if self.content.to_ascii_lowercase().contains(&query)
            || self.author_name.to_ascii_lowercase().contains(&query)
            || self.id.to_string().contains(&query)
            || self.channel.to_string().contains(&query)
            || self.author.to_string().contains(&query)
        {
            return true;
        }
        if self
            .history
            .iter()
            .any(|snap| snap.content.to_ascii_lowercase().contains(&query))
        {
            return true;
        }
        if self
            .attachments
            .iter()
            .any(|a| a.filename.to_ascii_lowercase().contains(&query))
        {
            return true;
        }
        if self
            .embeds
            .iter()
            .any(|e| e.title.to_ascii_lowercase().contains(&query))
        {
            return true;
        }
        if let Some(raw) = &self.raw_json {
            if raw.to_ascii_lowercase().contains(&query) {
                return true;
            }
        }
        false
    }

    pub fn to_json(&self) -> String {
        let history = self
            .history
            .iter()
            .map(snapshot_to_json)
            .collect::<Vec<_>>()
            .join(",");
        let attachments = self
            .attachments
            .iter()
            .map(attachment_to_json)
            .collect::<Vec<_>>()
            .join(",");
        let embeds = self
            .embeds
            .iter()
            .map(embed_to_json)
            .collect::<Vec<_>>()
            .join(",");
        let stickers = self
            .stickers
            .iter()
            .map(sticker_to_json)
            .collect::<Vec<_>>()
            .join(",");
        obj(&[
            ("id", self.id.to_string()),
            ("seq", self.seq.to_string()),
            ("channel", self.channel.to_string()),
            ("guild", opt_u64_json(self.guild)),
            ("author", self.author.to_string()),
            ("author_name", jstr(&self.author_name)),
            ("content", jstr(&self.content)),
            ("created_at", self.created_at.to_string()),
            ("edited_at", opt_u64_json(self.edited_at)),
            ("deleted_at", opt_u64_json(self.deleted_at)),
            ("edited", bool_json(self.edited)),
            ("deleted", bool_json(self.deleted)),
            ("voice", bool_json(self.voice)),
            ("pinned", bool_json(self.pinned)),
            ("reply_to", opt_u64_json(self.reply_to)),
            ("flags", self.flags.to_string()),
            ("history", format!("[{history}]")),
            ("attachments", format!("[{attachments}]")),
            ("embeds", format!("[{embeds}]")),
            ("stickers", format!("[{stickers}]")),
            ("raw_json", opt_str_json(self.raw_json.as_deref())),
        ])
    }

    pub fn parse(json: &str) -> Option<Self> {
        let value = Value::parse(json)?;
        let history = value
            .get("history")
            .map(|items| {
                items
                    .items()
                    .iter()
                    .map(|item| EditSnapshot {
                        content: str_field(item, "content"),
                        at: uint_field(item, "at").unwrap_or(0),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let attachments = value
            .get("attachments")
            .map(|items| {
                items
                    .items()
                    .iter()
                    .map(|item| AttachmentRec {
                        filename: str_field(item, "filename"),
                        content_type: str_field(item, "content_type"),
                        url: str_field(item, "url"),
                        size: uint_field(item, "size").unwrap_or(0),
                        spoiler: bool_field(item, "spoiler"),
                        duration_secs: uint_field(item, "duration_secs").unwrap_or(0) as u32,
                        width: uint_field(item, "width").unwrap_or(0) as u32,
                        height: uint_field(item, "height").unwrap_or(0) as u32,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let embeds = value
            .get("embeds")
            .map(|items| {
                items
                    .items()
                    .iter()
                    .map(|item| EmbedRec {
                        kind: str_field(item, "kind"),
                        title: str_field(item, "title"),
                        url: str_field(item, "url"),
                        image_url: str_field(item, "image_url"),
                        video_url: str_field(item, "video_url"),
                    })
                    .collect()
            })
            .unwrap_or_default();
        let stickers = value
            .get("stickers")
            .map(|items| {
                items
                    .items()
                    .iter()
                    .map(|item| StickerRec {
                        id: uint_field(item, "id").unwrap_or(0),
                        name: str_field(item, "name"),
                        format: uint_field(item, "format").unwrap_or(0) as u32,
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            id: uint_field(&value, "id")?,
            seq: uint_field(&value, "seq").unwrap_or(0),
            channel: uint_field(&value, "channel").unwrap_or(0),
            guild: uint_field(&value, "guild"),
            author: uint_field(&value, "author").unwrap_or(0),
            author_name: str_field(&value, "author_name"),
            content: str_field(&value, "content"),
            created_at: uint_field(&value, "created_at").unwrap_or(0),
            edited_at: uint_field(&value, "edited_at"),
            deleted_at: uint_field(&value, "deleted_at"),
            edited: bool_field(&value, "edited"),
            deleted: bool_field(&value, "deleted"),
            voice: bool_field(&value, "voice"),
            pinned: bool_field(&value, "pinned"),
            reply_to: uint_field(&value, "reply_to"),
            flags: uint_field(&value, "flags").unwrap_or(0),
            history,
            attachments,
            embeds,
            stickers,
            raw_json: text_field(&value, "raw_json"),
        })
    }
}

/// JSON array of the given records, for export.
pub fn records_to_json(records: &[LogRecord]) -> String {
    format!(
        "[{}]",
        records
            .iter()
            .map(LogRecord::to_json)
            .collect::<Vec<_>>()
            .join(",")
    )
}
