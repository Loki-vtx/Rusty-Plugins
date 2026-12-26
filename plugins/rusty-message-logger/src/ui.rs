//! The search page and message detail page, built from Discord's own components.

use crate::exports::sunbird::plugin::ui_handler::Event;
use crate::sunbird::plugin::{
    design::{
        self,
        ButtonSize,
        ButtonSpec,
        ButtonVariant,
        TableRow,
        Trailing,
    },
    host::{
        local_offset,
        now,
        defer,
    },
    ui::{
        self,
        Align,
        Choice,
        Component,
        Image,
        Input,
        InputStyle,
        Node,
        Scroll,
        Select,
        SelectEntry,
        Space,
        Stack,
        Text,
        TextStyle,
    },
    types::Place,
};

use crate::{
    model::{
        is_audio,
        is_image,
        records_to_json,
        LogRecord,
    },
    state::{
        detail_tag,
        DetailPage,
        MainPage,
        BUSY,
        HANDLES,
        NAMES,
        UI,
        DETAIL_BACK,
        DETAIL_COPY_ATTACHMENT,
        DETAIL_COPY_CONTENT,
        DETAIL_COPY_ID,
        DETAIL_COPY_LINK,
        DETAIL_DELETE,
        DETAIL_OPEN_ATTACHMENT,
        DETAIL_OPEN_LINK,
        DETAIL_TOGGLE_RAW,
        TAG_BACKFILL,
        TAG_CATEGORY,
        TAG_CLEAR,
        TAG_CMD_LOGGER,
        TAG_DEFER_BACKFILL,
        TAG_DETAIL_BASE,
        TAG_DETAIL_PAGE,
        TAG_EXPORT,
        TAG_HEADER_BTN,
        TAG_MAIN_PAGE,
        TAG_MORE,
        TAG_REFRESH,
        TAG_RESULT_BASE,
        TAG_SCOPE,
        TAG_SEARCH,
        TAG_SORT,
        TAG_STAT_BASE,
    },
    store,
    Options,
};

const CATEGORIES: &[(&str, &str)] = &[
    ("all", "All types"),
    ("deleted", "Deleted"),
    ("edited", "Edited"),
    ("images", "Images"),
    ("voice", "Voice messages"),
    ("files", "Files"),
    ("stickers", "Stickers"),
    ("links", "Links"),
    ("embeds", "Embeds"),
    ("replies", "Replies"),
];

fn ui_err(err: ui::UiError) -> String {
    err.name().to_owned()
}

/// Howard Hinnant's civil-from-days, so no date crate is needed.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

pub fn format_ts(ms: u64) -> String {
    let offset = local_offset(ms).unwrap_or(0) as i64;
    let local = (ms as i64 / 1000).saturating_add(offset);
    let days = local.div_euclid(86_400);
    let secs = local.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        secs / 3600,
        (secs % 3600) / 60,
        secs % 60
    )
}

fn short_ts(ms: u64) -> String {
    let ago = now().saturating_sub(ms) / 1000;
    match ago {
        0..=59 => "just now".to_owned(),
        60..=3599 => format!("{}m ago", ago / 60),
        3600..=86_399 => format!("{}h ago", ago / 3600),
        _ => format!("{}d ago", ago / 86_400),
    }
}

fn first_line(text: &str, max: usize) -> String {
    let line = text.lines().next().unwrap_or("").trim();
    let chars: String = line.chars().take(max).collect();
    if line.chars().count() > max {
        format!("{chars}…")
    } else {
        chars
    }
}

fn channel_name(id: u64) -> String {
    NAMES.with_borrow(|names| {
        names
            .channels
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("channel {id}"))
    })
}

fn guild_name(id: u64) -> String {
    NAMES.with_borrow(|names| {
        names
            .guilds
            .get(&id)
            .cloned()
            .unwrap_or_else(|| format!("server {id}"))
    })
}

fn author_name(record: &LogRecord) -> String {
    if !record.author_name.is_empty() {
        return record.author_name.clone();
    }
    NAMES.with_borrow(|names| {
        names
            .users
            .get(&record.author)
            .cloned()
            .unwrap_or_else(|| {
                if record.author == 0 {
                    "unknown".to_owned()
                } else {
                    format!("user {}", record.author)
                }
            })
    })
}

fn channel_label(record: &LogRecord) -> String {
    let name = channel_name(record.channel);
    match record.guild {
        Some(guild) => format!("#{name} · {}", guild_name(guild)),
        None => format!("DM · {name}"),
    }
}

fn tag_summary(record: &LogRecord) -> String {
    let mut tags = Vec::new();
    if record.deleted {
        tags.push("DELETED");
    }
    if record.edited {
        tags.push("EDITED");
    }
    if record.voice {
        tags.push("VOICE");
    }
    if record.has_image() {
        tags.push("IMAGE");
    }
    if record.has_files() {
        tags.push("FILE");
    }
    if !record.stickers.is_empty() {
        tags.push("STICKER");
    }
    if !record.embeds.is_empty() {
        tags.push("EMBED");
    }
    if record.reply_to.is_some() {
        tags.push("REPLY");
    }
    if record.pinned {
        tags.push("PINNED");
    }
    tags.join(" · ")
}

fn select_from(entries: &[(&str, &str)], selected: &str) -> Select {
    Select {
        entries: entries
            .iter()
            .map(|(value, label)| SelectEntry {
                value: (*value).to_owned(),
                label: (*label).to_owned(),
            })
            .collect(),
        selected: Some(selected.to_owned()),
    }
}

fn category_select() -> Select {
    let selected = UI.with_borrow(|state| state.category.clone());
    select_from(CATEGORIES, &selected)
}

fn sort_select() -> Select {
    let selected = UI.with_borrow(|state| state.sort.clone());
    select_from(&[("newest", "Newest first"), ("oldest", "Oldest first")], &selected)
}

fn scope_select() -> Select {
    let selected = UI.with_borrow(|state| state.channel_scope.clone());
    let mut entries = vec![
        ("all", "All channels".to_owned()),
        ("current", "Current channel".to_owned()),
    ];
    let mut known: Vec<(u64, String)> = NAMES.with_borrow(|names| {
        names
            .channels
            .iter()
            .map(|(id, name)| (*id, format!("#{name}")))
            .collect()
    });
    known.sort_by(|a, b| a.1.to_ascii_lowercase().cmp(&b.1.to_ascii_lowercase()));
    let dynamic: Vec<(String, String)> = known
        .into_iter()
        .take(20)
        .map(|(id, label)| (id.to_string(), label))
        .collect();
    for (value, label) in &dynamic {
        entries.push((value.as_str(), label.clone()));
    }
    let entries: Vec<SelectEntry> = entries
        .into_iter()
        .map(|(value, label)| SelectEntry {
            value: value.to_owned(),
            label,
        })
        .collect();
    Select {
        entries,
        selected: Some(selected),
    }
}

fn column() -> Component {
    Component::Column(Stack {
        gap:   Space::Md,
        align: Align::Stretch,
        wrap:  false,
    })
}

fn row_stack() -> Component {
    Component::Row(Stack {
        gap:   Space::Sm,
        align: Align::Center,
        wrap:  true,
    })
}

fn design_button(tag: u32, text: &str, variant: ButtonVariant, grow: bool) -> Result<Node, String> {
    design::button(
        tag,
        &ButtonSpec {
            text:     text.to_owned(),
            icon:     None,
            variant,
            size:     ButtonSize::Sm,
            disabled: false,
            grow,
        },
    )
    .map_err(ui_err)
}

fn make_card(tag: u32, record: &LogRecord, thumbnails: bool) -> Option<Node> {
    let label = if record.content.trim().is_empty() {
        "(no text content)".to_owned()
    } else {
        first_line(&record.content, 100)
    };
    let tags = tag_summary(record);
    let sub = format!(
        "{} · {} · {}{}",
        short_ts(record.created_at),
        author_name(record),
        channel_name(record.channel),
        if tags.is_empty() {
            String::new()
        } else {
            format!(" · {tags}")
        }
    );
    let row = design::row(
        tag,
        &TableRow {
            label,
            sub_label: Some(first_line(&sub, 140)),
            icon: None,
            trailing: Trailing::Arrow,
            danger: record.deleted,
            disabled: false,
        },
    )
    .ok()?;
    if !thumbnails {
        return Some(row);
    }
    let Some(url) = record.first_image_url() else {
        return Some(row);
    };
    let container = Node::create(0, &row_stack()).ok()?;
    let image = Node::create(
        0,
        &Component::Image(Image {
            url:    url.to_owned(),
            width:  72,
            height: 72,
        }),
    )
    .ok();
    container.insert(&row, None);
    if let Some(image) = image {
        container.insert(&image, None);
    }
    Some(container)
}

/// Opens (or brings to the front) the searchable logger page.
pub fn open_logger() {
    let root = match Node::create(TAG_MAIN_PAGE, &column()) {
        Ok(node) => node,
        Err(err) => {
            ui::toast(&format!("Couldn't open logger: {}", err.name()));
            return;
        }
    };
    let stats = match design::group(TAG_STAT_BASE - 1, Some("Message Logger"), Some("Everything Rusty has seen")) {
        Ok(node) => node,
        Err(err) => {
            ui::toast(&format!("Couldn't build logger: {}", err.name()));
            return;
        }
    };
    let status = match Node::create(
        TAG_MAIN_PAGE + 1,
        &Component::Text(Text {
            value: format!("{} · {}", UI.with_borrow(|s| s.status.clone()), format_ts(now())),
            style: TextStyle::Muted,
            color: None,
        }),
    ) {
        Ok(node) => node,
        Err(_) => return,
    };
    let search = match Node::create(
        TAG_SEARCH,
        &Component::Input(Input {
            initial:     UI.with_borrow(|state| state.query.clone()),
            placeholder: "Search content, authors, filenames, IDs…".to_owned(),
            style:       InputStyle::Search,
            multiline:   false,
        }),
    ) {
        Ok(node) => node,
        Err(_) => return,
    };
    let category = match Node::create_select(TAG_CATEGORY, &category_select()) {
        Ok(node) => node,
        Err(_) => return,
    };
    let scope = match Node::create_select(TAG_SCOPE, &scope_select()) {
        Ok(node) => node,
        Err(_) => return,
    };
    let sort = match Node::create_select(TAG_SORT, &sort_select()) {
        Ok(node) => node,
        Err(_) => return,
    };
    let button_row = match Node::create(TAG_MAIN_PAGE + 3, &row_stack()) {
        Ok(node) => node,
        Err(_) => return,
    };
    for (tag, text, variant) in [
        (TAG_REFRESH, "Refresh", ButtonVariant::Secondary),
        (TAG_BACKFILL, "Backfill", ButtonVariant::Secondary),
        (TAG_EXPORT, "Export", ButtonVariant::Secondary),
        (TAG_CLEAR, "Clear log", ButtonVariant::Destructive),
    ] {
        if let Ok(button) = design_button(tag, text, variant, false) {
            button_row.insert(&button, None);
        }
    }
    let divider = Node::create(TAG_MAIN_PAGE + 4, &Component::Divider).ok();
    let results = match Node::create(
        TAG_MAIN_PAGE + 2,
        &Component::Scroll(Scroll {
            max_height: None,
            columns:    1,
        }),
    ) {
        Ok(node) => node,
        Err(_) => return,
    };

    root.insert(&stats, None);
    root.insert(&status, None);
    root.insert(&search, None);
    root.insert(&category, None);
    root.insert(&scope, None);
    root.insert(&sort, None);
    root.insert(&button_row, None);
    if let Some(divider) = divider {
        root.insert(&divider, None);
    }
    root.insert(&results, None);

    let mounted = match ui::open_page("Message Logger", &root) {
        Ok(mounted) => mounted,
        Err(err) => {
            ui::toast(&format!("Couldn't open logger: {}", err.name()));
            return;
        }
    };
    HANDLES.with_borrow_mut(|handles| {
        handles.main = Some(MainPage {
            mounted,
            root,
            stats,
            stats_rows: Vec::new(),
            status,
            search,
            category,
            scope,
            sort,
            results,
            cards: Vec::new(),
            more: None,
        });
    });
    redraw();
}

fn current_scope() -> Option<u64> {
    match UI.with_borrow(|state| state.channel_scope.clone()).as_str() {
        "all" => None,
        "current" => ui::current_place().channel,
        other => other.parse().ok(),
    }
}

/// Rebuilds the stats rows and the visible result cards without touching the search box.
pub fn redraw() {
    HANDLES.with_borrow_mut(|handles| {
        let Some(page) = &mut handles.main else {
            return;
        };
        for row in &page.stats_rows {
            page.stats.remove(row);
        }
        page.stats_rows.clear();
        for card in &page.cards {
            page.results.remove(card);
        }
        page.cards.clear();
        if let Some(more) = page.more.take() {
            page.results.remove(&more);
        }

        let stats = store::stats();
        let counts = [
            ("Total logged", stats.total, false),
            ("Deleted", stats.deleted, true),
            ("Edited", stats.edited, false),
            ("Images", stats.images, false),
            ("Voice messages", stats.voice, false),
            ("Files", stats.files, false),
        ];
        for (index, (label, count, danger)) in counts.iter().enumerate() {
            if let Ok(row) = design::row(
                TAG_STAT_BASE + index as u32,
                &TableRow {
                    label:     (*label).to_owned(),
                    sub_label: None,
                    icon:      None,
                    trailing:  Trailing::Value(count.to_string()),
                    danger:    *danger,
                    disabled:  false,
                },
            ) {
                page.stats.insert(&row, None);
                page.stats_rows.push(row);
            }
        }

        let status = UI.with_borrow(|state| state.status.clone());
        let _ = page.status.update(&Component::Text(Text {
            value: format!("{status} · {}", format_ts(now())),
            style: TextStyle::Muted,
            color: None,
        }));
        let _ = page.scope.update_select(&scope_select());

        let (query, category, sort, limit) = UI.with_borrow(|state| {
            (
                state.query.clone(),
                state.category.clone(),
                state.sort.clone(),
                state.limit,
            )
        });
        let (records, total) = store::query(&query, &category, current_scope(), &sort, 0, limit);
        UI.with_borrow_mut(|state| {
            state.matches = records.iter().map(|record| record.id).collect();
        });
        let thumbnails = Options::load().show_thumbnails;
        for (index, record) in records.iter().enumerate() {
            if let Some(card) = make_card(TAG_RESULT_BASE + index as u32, record, thumbnails) {
                page.results.insert(&card, None);
                page.cards.push(card);
            }
        }
        if total > limit {
            if let Ok(button) = design_button(
                TAG_MORE,
                &format!("Load more ({limit} of {total})"),
                ButtonVariant::Secondary,
                true,
            ) {
                page.results.insert(&button, None);
                page.more = Some(button);
            }
        }
    });
}

pub fn refresh_if_open() {
    if HANDLES.with_borrow(|handles| handles.main.is_some()) {
        redraw();
    }
}

/// Renders the selected message: content, edit history, media, stickers, raw JSON and actions.
pub fn render_detail(id: u64) {
    let Some(record) = store::find(id) else {
        return;
    };
    let show_raw = UI.with_borrow(|state| state.show_raw);
    HANDLES.with_borrow_mut(|handles| {
        let Some(page) = &mut handles.detail else {
            return;
        };
        for child in &page.children {
            page.root.remove(child);
        }
        page.children.clear();
        let mut add = |child: Node| {
            page.root.insert(&child, None);
            page.children.push(child);
        };

        let status = if record.deleted {
            format!("DELETED · {}", format_ts(record.deleted_at.unwrap_or(0)))
        } else if record.edited {
            "Edited".to_owned()
        } else {
            "Intact".to_owned()
        };
        if let Ok(group) = design::group(0, Some("Message"), Some(&status)) {
            let rows = [
                ("ID".to_owned(), record.id.to_string()),
                ("Author".to_owned(), author_name(&record)),
                ("Channel".to_owned(), channel_label(&record)),
                ("Created".to_owned(), format_ts(record.created_at)),
                ("Edited".to_owned(), record.edited_at.map(format_ts).unwrap_or_default()),
                ("Status".to_owned(), status.clone()),
            ];
            for (label, value) in &rows {
                if value.is_empty() {
                    continue;
                }
                if let Ok(row) = design::row(
                    0,
                    &TableRow {
                        label:     label.clone(),
                        sub_label: None,
                        icon:      None,
                        trailing:  Trailing::Value(value.clone()),
                        danger:    record.deleted && label == "Status",
                        disabled:  false,
                    },
                ) {
                    group.insert(&row, None);
                }
            }
            add(group);
        }

        if let Ok(group) = design::group(0, Some("Content"), None) {
            add(group);
        }
        let body = if record.content.trim().is_empty() {
            "(no text content)".to_owned()
        } else {
            record.content.clone()
        };
        if let Ok(text) = Node::create(
            0,
            &Component::Text(Text {
                value: body,
                style: TextStyle::Body,
                color: None,
            }),
        ) {
            add(text);
        }

        if !record.history.is_empty() {
            if let Ok(group) =
                design::group(0, Some("Edit history"), Some("Every content version captured"))
            {
                for (index, snapshot) in record.history.iter().enumerate() {
                    if let Ok(row) = design::row(
                        0,
                        &TableRow {
                            label:     first_line(&snapshot.content, 120),
                            sub_label: Some(format_ts(snapshot.at)),
                            icon:      None,
                            trailing:  Trailing::Value(format!("v{}", index + 1)),
                            danger:    false,
                            disabled:  false,
                        },
                    ) {
                        group.insert(&row, None);
                    }
                }
                add(group);
            }
        }

        if !record.attachments.is_empty() {
            let title = format!("Attachments ({})", record.attachments.len());
            if let Ok(group) = design::group(0, Some(&title), None) {
                for (index, attachment) in record.attachments.iter().enumerate() {
                    let kind = if is_image(attachment) {
                        "image"
                    } else if is_audio(attachment) {
                        "voice / audio"
                    } else {
                        "file"
                    };
                    let sub = format!(
                        "{kind} · {} · {} bytes{}",
                        attachment.content_type,
                        attachment.size,
                        if attachment.duration_secs > 0 {
                            format!(" · {}s", attachment.duration_secs)
                        } else {
                            String::new()
                        }
                    );
                    if let Ok(row) = design::row(
                        detail_tag(DETAIL_COPY_ATTACHMENT, index),
                        &TableRow {
                            label:     if attachment.filename.is_empty() {
                                format!("attachment {}", index + 1)
                            } else {
                                attachment.filename.clone()
                            },
                            sub_label: Some(sub),
                            icon:      None,
                            trailing:  Trailing::Arrow,
                            danger:    attachment.spoiler,
                            disabled:  false,
                        },
                    ) {
                        group.insert(&row, None);
                    }
                    if !attachment.url.is_empty() {
                        if is_image(attachment) {
                            let width = if attachment.width > 0 {
                                attachment.width.min(320)
                            } else {
                                320
                            };
                            let height = if attachment.height > 0 {
                                attachment.height.min(320)
                            } else {
                                240
                            };
                            if let Ok(image) = Node::create(
                                0,
                                &Component::Image(Image {
                                    url: attachment.url.clone(),
                                    width,
                                    height,
                                }),
                            ) {
                                group.insert(&image, None);
                            }
                        }
                        if let Ok(button) = design_button(
                            detail_tag(DETAIL_OPEN_ATTACHMENT, index),
                            "Open attachment",
                            ButtonVariant::Tertiary,
                            false,
                        ) {
                            group.insert(&button, None);
                        }
                    }
                }
                add(group);
            }
        }

        if !record.embeds.is_empty() {
            if let Ok(group) =
                design::group(0, Some(&format!("Embeds ({})", record.embeds.len())), None)
            {
                for (index, embed) in record.embeds.iter().enumerate() {
                    if let Ok(row) = design::row(
                        detail_tag(DETAIL_COPY_ATTACHMENT, index),
                        &TableRow {
                            label:     if embed.title.is_empty() {
                                format!("{} embed", embed.kind)
                            } else {
                                embed.title.clone()
                            },
                            sub_label: if embed.url.is_empty() {
                                None
                            } else {
                                Some(first_line(&embed.url, 120))
                            },
                            icon:      None,
                            trailing:  Trailing::Arrow,
                            danger:    false,
                            disabled:  false,
                        },
                    ) {
                        group.insert(&row, None);
                    }
                }
                add(group);
            }
        }

        if !record.stickers.is_empty() {
            if let Ok(group) = design::group(0, Some("Stickers"), None) {
                for sticker in &record.stickers {
                    if let Ok(row) = design::row(
                        0,
                        &TableRow {
                            label:     sticker.name.clone(),
                            sub_label: Some(format!("id {} · format {}", sticker.id, sticker.format)),
                            icon:      None,
                            trailing:  Trailing::None,
                            danger:    false,
                            disabled:  false,
                        },
                    ) {
                        group.insert(&row, None);
                    }
                }
                add(group);
            }
        }

        if let Ok(row) = design::row(
            detail_tag(DETAIL_TOGGLE_RAW, 0),
            &TableRow {
                label:     "Raw message JSON".to_owned(),
                sub_label: None,
                icon:      None,
                trailing:  Trailing::Value(if show_raw { "Shown" } else { "Hidden" }.to_owned()),
                danger:    false,
                disabled:  false,
            },
        ) {
            add(row);
        }
        if show_raw {
            if let Some(raw) = &record.raw_json {
                let text: String = raw.chars().take(6_000).collect();
                if let Ok(node) = Node::create(
                    0,
                    &Component::Text(Text {
                        value: text,
                        style: TextStyle::Code,
                        color: None,
                    }),
                ) {
                    let _ = node.set_code_highlight(true);
                    add(node);
                }
            }
        }

        if let Ok(buttons) = Node::create(
            0,
            &row_stack(),
        ) {
            for (tag, text, variant) in [
                (detail_tag(DETAIL_COPY_CONTENT, 0), "Copy content", ButtonVariant::Secondary),
                (detail_tag(DETAIL_COPY_ID, 0), "Copy ID", ButtonVariant::Secondary),
                (detail_tag(DETAIL_COPY_LINK, 0), "Copy link", ButtonVariant::Secondary),
                (detail_tag(DETAIL_OPEN_LINK, 0), "Open in Discord", ButtonVariant::Primary),
                (detail_tag(DETAIL_TOGGLE_RAW, 0), "Raw JSON", ButtonVariant::Secondary),
                (detail_tag(DETAIL_DELETE, 0), "Delete from log", ButtonVariant::Destructive),
                (detail_tag(DETAIL_BACK, 0), "Back", ButtonVariant::Tertiary),
            ] {
                if let Ok(button) = design_button(tag, text, variant, false) {
                    buttons.insert(&button, None);
                }
            }
            add(buttons);
        }
    });
}

pub fn open_detail(id: u64) {
    if store::find(id).is_none() {
        ui::toast("That message is not in the log");
        return;
    }
    if let Some(old) = HANDLES.with_borrow_mut(|handles| handles.detail.take()) {
        drop(old.mounted);
    }
    UI.with_borrow_mut(|state| {
        state.viewing = Some(id);
        state.show_raw = false;
    });
    let root = match Node::create(TAG_DETAIL_PAGE, &column()) {
        Ok(node) => node,
        Err(err) => {
            ui::toast(&format!("Couldn't open detail: {}", err.name()));
            return;
        }
    };
    let mounted = match ui::open_page(&format!("Message {id}"), &root) {
        Ok(mounted) => mounted,
        Err(err) => {
            ui::toast(&format!("Couldn't open detail: {}", err.name()));
            return;
        }
    };
    HANDLES.with_borrow_mut(|handles| {
        handles.detail = Some(DetailPage {
            mounted,
            root,
            children: Vec::new(),
        });
    });
    render_detail(id);
}

fn close_detail() {
    HANDLES.with_borrow_mut(|handles| {
        handles.detail = None;
    });
    UI.with_borrow_mut(|state| {
        state.viewing = None;
    });
}

fn message_link(record: &LogRecord) -> String {
    let guild = record
        .guild
        .map_or_else(|| "@me".to_owned(), |id| id.to_string());
    format!("https://discord.com/channels/{guild}/{}/{id}", record.channel, id = record.id)
}

async fn handle_press(tag: u32, _place: Place) {
    match tag {
        TAG_HEADER_BTN | TAG_CMD_LOGGER => open_logger(),
        TAG_REFRESH => {
            store::init();
            UI.with_borrow_mut(|state| state.status = "Reloaded from disk".to_owned());
            redraw();
            ui::toast("Log refreshed");
        }
        TAG_BACKFILL => {
            if BUSY.get() {
                ui::toast("Backfill already running");
                return;
            }
            UI.with_borrow_mut(|state| state.status = "Backfill queued…".to_owned());
            redraw();
            defer(TAG_DEFER_BACKFILL, 0);
        }
        TAG_EXPORT => {
            let (query, category, sort) = UI.with_borrow(|state| {
                (state.query.clone(), state.category.clone(), state.sort.clone())
            });
            let (records, total) = store::query(&query, &category, current_scope(), &sort, 0, 500);
            let json = records_to_json(&records);
            ui::copy(&json);
            ui::toast(&format!(
                "Copied {} of {total} matching messages as JSON",
                records.len()
            ));
        }
        TAG_CLEAR => {
            let choice = ui::choose(
                Some("Clear message log"),
                Some("Delete every logged message? This cannot be undone."),
                &[
                    Choice {
                        label:  "Cancel".to_owned(),
                        icon:   None,
                        danger: false,
                    },
                    Choice {
                        label:  "Clear everything".to_owned(),
                        icon:   None,
                        danger: true,
                    },
                ],
            )
            .await;
            if choice == Some(1) {
                close_detail();
                store::clear_all();
                UI.with_borrow_mut(|state| {
                    state.status = "Log cleared".to_owned();
                    state.matches.clear();
                });
                redraw();
                ui::toast("Message log cleared");
            }
        }
        TAG_MORE => {
            UI.with_borrow_mut(|state| state.limit += 40);
            redraw();
        }
        tag if (TAG_RESULT_BASE..TAG_RESULT_BASE + 5_000).contains(&tag) => {
            let index = (tag - TAG_RESULT_BASE) as usize;
            if let Some(id) = UI.with_borrow(|state| state.matches.get(index).copied()) {
                open_detail(id);
            }
        }
        tag if tag >= TAG_DETAIL_BASE => {
            let delta = tag - TAG_DETAIL_BASE;
            let action = delta / 1_000;
            let index = (delta % 1_000) as usize;
            let Some(id) = UI.with_borrow(|state| state.viewing) else {
                return;
            };
            let Some(record) = store::find(id) else {
                return;
            };
            match action {
                DETAIL_COPY_CONTENT => {
                    ui::copy(&record.content);
                    ui::toast("Content copied");
                }
                DETAIL_COPY_ID => {
                    ui::copy(&id.to_string());
                    ui::toast("Message ID copied");
                }
                DETAIL_COPY_LINK => {
                    ui::copy(&message_link(&record));
                    ui::toast("Message link copied");
                }
                DETAIL_OPEN_LINK => {
                    let link = message_link(&record);
                    if let Err(err) = ui::open_url(&link) {
                        ui::toast(&format!("Couldn't open link: {}", err.name()));
                    }
                }
                DETAIL_COPY_ATTACHMENT => {
                    let url = record
                        .attachments
                        .get(index)
                        .map(|a| a.url.as_str())
                        .or_else(|| record.embeds.get(index).and_then(|e| {
                            if e.url.is_empty() { None } else { Some(e.url.as_str()) }
                        }));
                    if let Some(url) = url {
                        ui::copy(url);
                        ui::toast("Attachment link copied");
                    }
                }
                DETAIL_OPEN_ATTACHMENT => {
                    let url = record.attachments.get(index).map(|a| a.url.as_str());
                    if let Some(url) = url {
                        if let Err(err) = ui::open_url(url) {
                            ui::toast(&format!("Couldn't open attachment: {}", err.name()));
                        }
                    }
                }
                DETAIL_TOGGLE_RAW => {
                    UI.with_borrow_mut(|state| state.show_raw = !state.show_raw);
                    render_detail(id);
                }
                DETAIL_DELETE => {
                    let choice = ui::choose(
                        Some("Remove from log"),
                        Some("Delete this message from the logger?"),
                        &[
                            Choice {
                                label:  "Cancel".to_owned(),
                                icon:   None,
                                danger: false,
                            },
                            Choice {
                                label:  "Remove".to_owned(),
                                icon:   None,
                                danger: true,
                            },
                        ],
                    )
                    .await;
                    if choice == Some(1) {
                        close_detail();
                        store::delete_by_id(id);
                        redraw();
                        ui::toast("Removed from log");
                    }
                }
                DETAIL_BACK => close_detail(),
                _ => {}
            }
        }
        _ => {}
    }
}

fn handle_input(tag: u32, value: String) {
    match tag {
        TAG_SEARCH => {
            UI.with_borrow_mut(|state| state.query = value);
            redraw();
        }
        TAG_CATEGORY | TAG_SCOPE | TAG_SORT => {
            UI.with_borrow_mut(|state| {
                match tag {
                    TAG_CATEGORY => state.category = value,
                    TAG_SCOPE => state.channel_scope = value,
                    TAG_SORT => state.sort = value,
                    _ => {}
                }
                state.limit = 40;
            });
            HANDLES.with_borrow(|handles| {
                if let Some(page) = &handles.main {
                    match tag {
                        TAG_CATEGORY => {
                            let _ = page.category.update_select(&category_select());
                        }
                        TAG_SCOPE => {
                            let _ = page.scope.update_select(&scope_select());
                        }
                        TAG_SORT => {
                            let _ = page.sort.update_select(&sort_select());
                        }
                        _ => {}
                    }
                }
            });
            redraw();
        }
        _ => {}
    }
}

pub async fn on_event(tag: u32, event: Event, place: Place) {
    match event {
        Event::Press => handle_press(tag, place).await,
        Event::Input(value) => handle_input(tag, value),
        Event::Submit(value) => {
            if tag == TAG_SEARCH {
                UI.with_borrow_mut(|state| state.query = value);
                redraw();
            }
        }
        Event::Dismissed => {
            if tag == TAG_MAIN_PAGE {
                HANDLES.with_borrow_mut(|handles| {
                    handles.main = None;
                });
            } else if tag == TAG_DETAIL_PAGE {
                close_detail();
            }
        }
        Event::Toggled(_) | Event::Opened(_) => {}
    }
}
