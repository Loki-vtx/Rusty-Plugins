//! All plugin state lives in thread locals, as in Rusty's own component plugins.

use std::{
    cell::{
        Cell,
        RefCell,
    },
    collections::HashMap,
};

use crate::sunbird::plugin::{
    commands::Command,
    gateway::Subscription,
    ui::{
        Action,
        Mounted,
        Node,
    },
};

// Raw u32 tags keep dynamic lists (result rows, attachment buttons) simple.
pub const TAG_HEADER_BTN: u32 = 1;
pub const TAG_MESSAGE_MENU: u32 = 2;
pub const TAG_CMD_LOGGER: u32 = 3;
pub const TAG_DEFER_BACKFILL: u32 = 4;

pub const TAG_MAIN_PAGE: u32 = 10;
pub const TAG_SEARCH: u32 = 11;
pub const TAG_CATEGORY: u32 = 12;
pub const TAG_SCOPE: u32 = 13;
pub const TAG_SORT: u32 = 14;
pub const TAG_REFRESH: u32 = 15;
pub const TAG_BACKFILL: u32 = 16;
pub const TAG_EXPORT: u32 = 17;
pub const TAG_CLEAR: u32 = 18;
pub const TAG_MORE: u32 = 19;
pub const TAG_STAT_BASE: u32 = 100;
pub const TAG_RESULT_BASE: u32 = 1_000;

pub const TAG_DETAIL_PAGE: u32 = 20;
pub const DETAIL_COPY_CONTENT: u32 = 1;
pub const DETAIL_COPY_ID: u32 = 2;
pub const DETAIL_COPY_LINK: u32 = 3;
pub const DETAIL_OPEN_LINK: u32 = 4;
pub const DETAIL_TOGGLE_RAW: u32 = 5;
pub const DETAIL_DELETE: u32 = 6;
pub const DETAIL_BACK: u32 = 7;
pub const DETAIL_COPY_ATTACHMENT: u32 = 10;
pub const DETAIL_OPEN_ATTACHMENT: u32 = 11;
pub const TAG_DETAIL_BASE: u32 = 100_000;

pub fn detail_tag(action: u32, index: usize) -> u32 {
    TAG_DETAIL_BASE + action * 1_000 + index as u32
}

pub struct UiState {
    pub query:       String,
    pub category:    String,
    pub channel_scope: String,
    pub sort:        String,
    pub limit:       usize,
    /// Message ids currently shown, in display order.
    pub matches:     Vec<u64>,
    pub viewing:     Option<u64>,
    pub show_raw:    bool,
    pub status:      String,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            query:         String::new(),
            category:      "all".to_owned(),
            channel_scope: "all".to_owned(),
            sort:          "newest".to_owned(),
            limit:         40,
            matches:       Vec::new(),
            viewing:       None,
            show_raw:      false,
            status:        "Ready".to_owned(),
        }
    }
}

#[derive(Default)]
pub struct Names {
    pub channels:      HashMap<u64, String>,
    pub channel_types: HashMap<u64, u32>,
    pub guilds:        HashMap<u64, String>,
    pub users:         HashMap<u64, String>,
}

pub struct MainPage {
    pub mounted:    Mounted,
    pub root:       Node,
    pub stats:      Node,
    pub stats_rows: Vec<Node>,
    pub status:     Node,
    pub search:     Node,
    pub category:   Node,
    pub scope:      Node,
    pub sort:       Node,
    pub results:    Node,
    pub cards:      Vec<Node>,
    pub more:       Option<Node>,
}

pub struct DetailPage {
    pub mounted: Mounted,
    pub root:    Node,
    pub children: Vec<Node>,
}

#[derive(Default)]
pub struct Handles {
    pub subs:       Vec<Subscription>,
    pub header:     Option<(Node, Mounted)>,
    pub action:     Option<Action>,
    pub logger_cmd: Option<Command>,
    pub main:       Option<MainPage>,
    pub detail:     Option<DetailPage>,
}

thread_local! {
    pub static UI: RefCell<UiState> = RefCell::new(UiState::default());
    pub static NAMES: RefCell<Names> = RefCell::new(Names::default());
    pub static HANDLES: RefCell<Handles> = RefCell::new(Handles::default());
    pub static BUSY: Cell<bool> = const { Cell::new(false) };
}
