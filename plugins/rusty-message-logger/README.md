# Message Logger for Rusty (Rust component plugin)

Captures Discord messages as they arrive, remembers edits and deletions, backfills recent history from Discord's REST API, and provides a searchable Discord-native UI. Written in Rust against the `sunbird:plugin@0.1.0` WIT interfaces; no external crates, no `serde`, no JS.

## What it logs

- **Messages** (`MESSAGE_CREATE`): content, author, channel, guild, flags, pinned state, reply target, embeds, stickers, full attachment metadata and (by default) the raw Discord JSON.
- **Edits** (`MESSAGE_UPDATE`): partial payloads are merged into the existing record; each distinct content version is kept in edit history, plus the edit time.
- **Deletions** (`MESSAGE_DELETE`, `MESSAGE_DELETE_BULK`): marks the cached record as deleted with a delete timestamp. If the message was never captured, stores a stub by ID so the deletion is still discoverable.
- **Images, voice messages, files**: attachments and embeds are recorded with filename, content type, size, URL, spoiler flag, and (for voice messages) duration and dimensions; voice detection uses Discord's `IS_VOICE_MESSAGE` flag plus audio attachments.
- **History backfill** (`discord_read`): on connect (or on demand), pulls up to `backfillLimit` recent messages per known channel, paging backwards in batches of 100. Channel and user names are hydrated from Phoenix's read-only cache (`stores.sql`).

### Why caching matters

`MESSAGE_DELETE` only carries `{id, channel_id, guild_id}` — Discord never sends the deleted content. A deleted message's text and attachments can only be recovered if the plugin saw `MESSAGE_CREATE` (or the backfill) before the deletion. Similarly, `MESSAGE_UPDATE` may only contain changed fields, so updates are merged into the cached record.

## Grants

`grants: [gateway, discord_read, http]`

| Grant | Used for |
| --- | --- |
| `gateway` | `subscribe` + `stores.sql` (name cache and channel discovery) |
| `discord_read` | `discord::get` for REST history backfill |
| `http` | Image thumbnails/previews in the UI and `ui::open_url` for Discord CDN links |

## Settings

| Key | Title | Default |
| --- | --- | --- |
| `backfillOnStart` | Backfill history on connect | `true` |
| `backfillLimit` | Messages per channel (1–1000) | `100` |
| `backfillChannels` | Comma-separated channel IDs (empty = all cached channels) | `""` |
| `saveRawJson` | Save full raw JSON per message | `true` |
| `showThumbnails` | Show thumbnails in search results | `true` |
| `logBots` | Log bot messages | `true` |
| `logSelf` | Log your own messages | `true` |

## UI

- **Header button** ("Logger"), **`/logger`** slash command, and a **"View in Logger"** message long-press action (shown for messages in the log).
- **Dashboard**: counts of total, deleted, edited, images, voice messages, files.
- **Filter bar**: search box (content, old edit versions, authors, filenames, IDs, raw JSON), type filter (All / Deleted / Edited / Images / Voice / Files / Stickers / Links / Embeds / Replies), channel scope (All / Current / pick from known channels), sort (Newest / Oldest).
- **Results**: Discord table rows with a danger-red label for deleted messages, type badges, optional image thumbnails, and "Load more".
- **Detail page**: metadata, full content, edit history (each version), attachment rows with image previews and open/copy buttons, embeds, stickers, toggleable raw JSON, and actions to copy content/ID/link, open in Discord, or remove the message from the log.
- **Toolbar**: Refresh (reload from disk), Backfill (manual run), Export (copies up to 500 matching messages as JSON), Clear log (with confirmation).

## Storage

Keys under `ml:rec:000000`, `ml:index`, `ml:meta` in the plugin's JSON storage. Records are sharded at 250 per key and indexed by message ID for fast updates and deletes; there is **no retention cap** — the log grows until you clear it. With `saveRawJson` on, storage grows considerably faster.

## Build and install

This crate uses Rusty's workspace inheritance (`edition.workspace`, `publish.workspace`, `sunbird-sdk = { workspace = true }`), so it builds inside a Rusty checkout:

1. Copy this folder to `<Rusty>/plugins/message-logger`.
2. Add `"message-logger"` to `members` in `<Rusty>/plugins/Cargo.toml`.
3. Run:

   ```sh
   rustup target add wasm32-unknown-unknown
   node web/tools/bundle-plugins.ts --out dist message-logger
   ```

4. Install `dist/message-logger.wasm` in Rusty via **Settings > Rusty > Plugins > Advanced > Install from file**, then enable it.

## Limitations

- Not tested on a device; the crate was type-checked against stubs matching the WIT interfaces, not compiled against `sunbird-sdk` or run inside Rusty.
- Backfill can only reach what Discord's REST history endpoint returns for each channel, and is rate-limited (180 ms between pages, 120 ms between channels, capped at 250 channels per run).
- Discord channel types usable for message history: guild text (0), DM (1), group DM (3), news (10), threads (11, 12, 13); voice/category/forum channels are skipped.
- Timestamps for `edited_at` and `deleted_at` use the plugin's clock (`host::now`) rather than parsing Discord's ISO-8601 strings; creation time comes from the message snowflake.
- If the log grows very large, in-memory search in WASM can become slow; clear old entries or restrict backfill channels.
