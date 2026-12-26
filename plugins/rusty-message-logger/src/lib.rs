//! Message Logger for Rusty — a Rust component plugin.
//!
//! Captures gateway messages, edits and deletes into sharded JSON storage,
//! backfills recent history over Discord's REST API, and offers a searchable
//! Discord-native UI.

mod backfill;
mod model;
mod state;
mod store;
mod ui;

use exports::sunbird::plugin::ui_handler::Event;
use sunbird::plugin::{
    commands::{
        register,
        Outcome,
    },
    entities::Message,
    gateway::{
        Filter,
        Payload,
        subscribe,
    },
    host::now,
    http,
    log::{
        write,
        Level,
    },
    ui::{
        add_message_action,
        mount,
        Button,
        ButtonStyle,
        Choice,
        Component,
        MessageAction,
        Node,
    },
    types::{
        Icon,
        Place,
    },
};
use sunbird_sdk::{
    Event as GatewayEvent,
    Slot,
};

use crate::state::{
    HANDLES,
    NAMES,
    TAG_CMD_LOGGER,
    TAG_DEFER_BACKFILL,
    TAG_HEADER_BTN,
    TAG_MESSAGE_MENU,
};

#[derive(sunbird_sdk::Settings)]
pub struct Options {
    #[setting(
        key = "backfillOnStart",
        title = "Backfill history on connect",
        description = "Fetch recent messages from known channels",
        default = true
    )]
    pub backfill_on_start: bool,

    #[setting(
        key = "backfillLimit",
        title = "Messages per channel",
        description = "1 to 1000 recent messages per channel",
        default = "100"
    )]
    pub backfill_limit: String,

    #[setting(
        key = "backfillChannels",
        title = "Channels to backfill",
        description = "Comma-separated channel IDs; empty means all cached channels",
        default = ""
    )]
    pub backfill_channels: String,

    #[setting(
        key = "saveRawJson",
        title = "Save full raw JSON",
        description = "Keep the original Discord JSON for every captured message",
        default = true
    )]
    pub save_raw_json: bool,

    #[setting(
        key = "showThumbnails",
        title = "Show thumbnails in search",
        default = true
    )]
    pub show_thumbnails: bool,

    #[setting(key = "logBots", title = "Log bot messages", default = true)]
    pub log_bots: bool,

    #[setting(key = "logSelf", title = "Log your own messages", default = true)]
    pub log_self: bool,
}

fn filter() -> Filter {
    Filter {
        channel: None,
        guild:   None,
        author:  None,
    }
}

struct MessageLogger;

#[sunbird_sdk::plugin(
    grants: [gateway, discord_read, http],
    settings: Options,
    description: "Logs messages, edits, deletes and media with a searchable Discord-native UI",
    version: "0.1.0",
    author: "You"
)]
impl Plugin for MessageLogger {
    async fn init() -> Result<(), String> {
        store::init();
        // Keep the http grant in the component's imports for CDN images and links.
        http::require_grant();

        let mut subs = Vec::new();
        for (tag, event) in [
            (1, GatewayEvent::MessageCreate.name()),
            (2, GatewayEvent::MessageUpdate.name()),
            (3, GatewayEvent::MessageDelete.name()),
            (4, GatewayEvent::MessageDeleteBulk.name()),
            (5, GatewayEvent::Ready.name()),
            (6, GatewayEvent::GuildCreate.name()),
        ] {
            match subscribe(tag, event, filter()) {
                Ok(subscription) => subs.push(subscription),
                Err(err) => write(
                    Level::Warn,
                    &format!("message-logger: cannot subscribe to {event}: {}", err.name()),
                ),
            }
        }

        let header = Node::create(
            TAG_HEADER_BTN,
            &Component::Button(Button {
                label:    "Logger".to_owned(),
                icon:     Some(Icon::Mana("PuzzlePiecePlus".to_owned())),
                style:    ButtonStyle::Secondary,
                active:   false,
                disabled: false,
            }),
        )
        .ok()
        .and_then(|node| {
            mount(Slot::HeaderActions.name(), &node)
                .ok()
                .map(|mounted| (node, mounted))
        });
        let action = add_message_action(
            TAG_MESSAGE_MENU,
            &MessageAction {
                row:         Choice {
                    label:  "View in Logger".to_owned(),
                    icon:   None,
                    danger: false,
                },
                priority:    0,
                conditional: true,
                children:    Vec::new(),
            },
        )
        .ok();
        let logger_cmd = register(
            TAG_CMD_LOGGER,
            "logger",
            "Open the message logger",
            None,
        )
        .ok();

        HANDLES.with_borrow_mut(|handles| {
            handles.subs = subs;
            handles.header = header;
            handles.action = action;
            handles.logger_cmd = logger_cmd;
        });
        Ok(())
    }

    async fn deferred(tag: u32, _id: u64) {
        if tag == TAG_DEFER_BACKFILL {
            backfill::run_backfill(true).await;
            ui::redraw();
        }
    }

    async fn gateway_event(_tag: u32, payload: &Payload) {
        let event = payload.event();
        let json = payload.json();

        if event == GatewayEvent::Ready.name() {
            backfill::load_names().await;
            backfill::run_backfill(false).await;
            ui::refresh_if_open();
            return;
        }
        if event == GatewayEvent::GuildCreate.name() {
            if let Some(channels) = json.get("channels") {
                for channel in channels.items() {
                    let Some(id) = model::uint_field(&channel, "id") else {
                        continue;
                    };
                    if let Some(name) = channel.get("name").and_then(|n| n.text()) {
                        if !name.is_empty() {
                            NAMES.with_borrow_mut(|names| {
                                names.channels.insert(id, name.clone());
                                if let Some(guild_id) = model::uint_field(&json, "id") {
                                    names.guilds.entry(guild_id).or_insert(name);
                                }
                            });
                        }
                    }
                    if let Some(kind) = model::uint_field(&channel, "type") {
                        NAMES.with_borrow_mut(|names| {
                            names.channel_types.insert(id, kind as u32);
                        });
                    }
                }
            }
            return;
        }

        let now_ms = now();
        let options = Options::load();

        if event == GatewayEvent::MessageCreate.name() {
            if !backfill::allowed(&json, &options) {
                return;
            }
            let Some(record) = model::LogRecord::from_value(&json, options.save_raw_json, now_ms)
            else {
                return;
            };
            if store::has_id(record.id) {
                return;
            }
            if !record.author_name.is_empty() {
                NAMES.with_borrow_mut(|names| {
                    names
                        .users
                        .entry(record.author)
                        .or_insert_with(|| record.author_name.clone());
                });
            }
            store::append(record);
            ui::refresh_if_open();
            return;
        }

        if event == GatewayEvent::MessageUpdate.name() {
            let Some(id) = model::uint_field(&json, "id") else {
                return;
            };
            let updated = store::update(id, &|record| {
                record.merge(&json, options.save_raw_json, now_ms);
                true
            });
            if updated.is_none() && backfill::allowed(&json, &options) {
                if let Some(mut record) =
                    model::LogRecord::from_value(&json, options.save_raw_json, now_ms)
                {
                    record.edited = true;
                    record.edited_at = Some(now_ms);
                    if !record.history.is_empty() {
                        record.history[0].at = now_ms;
                    }
                    store::append(record);
                }
            }
            ui::refresh_if_open();
            return;
        }

        if event == GatewayEvent::MessageDelete.name() {
            let Some(id) = model::uint_field(&json, "id") else {
                return;
            };
            let channel = model::uint_field(&json, "channel_id").unwrap_or(0);
            let guild = model::uint_field(&json, "guild_id");
            store::mark_deleted(id, channel, guild, now_ms);
            ui::refresh_if_open();
            return;
        }

        if event == GatewayEvent::MessageDeleteBulk.name() {
            let channel = model::uint_field(&json, "channel_id").unwrap_or(0);
            let guild = model::uint_field(&json, "guild_id");
            if let Some(ids) = json.get("ids") {
                for item in ids.items() {
                    if let Some(id) = model::value_id(&item) {
                        store::mark_deleted(id, channel, guild, now_ms);
                    }
                }
                ui::refresh_if_open();
            }
        }
    }

    async fn ui_event(tag: u32, event: Event, place: Place) {
        ui::on_event(tag, event, place).await;
    }

    async fn command(tag: u32, _args: String, _place: Place) -> Outcome {
        if tag == TAG_CMD_LOGGER {
            ui::open_logger();
        }
        Outcome::None
    }

    fn action_visible(_tag: u32, message: &Message) -> bool {
        store::has_id(message.id().unwrap_or(0))
    }

    async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
        if let Some(id) = message.id() {
            ui::open_detail(id);
        }
    }
}
