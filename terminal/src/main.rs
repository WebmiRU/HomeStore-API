mod api;
mod scan;
use api::{Api, Direction, Item, Pending};
use clap::Parser;
use crossterm::{
    event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    execute,
    terminal::{self, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction as Axis, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Row, Table, TableState, Wrap},
    Frame, Terminal,
};
use std::{
    error::Error,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Parser)]
#[command(name = "homestore-terminal", about = "HomeStore Terminal")]
struct Args {
    /// Server address, e.g. http://192.168.1.120:8082
    #[arg(long)]
    server: Option<String>,
    /// Use a separate local settings directory.
    #[arg(long)]
    config_dir: Option<PathBuf>,
    /// Explicitly allow password login over non-loopback HTTP (trusted LAN only).
    #[arg(long)]
    allow_insecure_http: bool,
}

fn config_dir() -> Result<PathBuf, Box<dyn Error>> {
    if cfg!(windows) {
        Ok(PathBuf::from(
            std::env::var_os("APPDATA").ok_or("APPDATA unavailable; use --config-dir")?,
        )
        .join("HomeStore")
        .join("terminal"))
    } else if let Some(p) = std::env::var_os("XDG_CONFIG_HOME").filter(|p| !p.is_empty()) {
        Ok(PathBuf::from(p).join("homestore-terminal"))
    } else {
        Ok(
            PathBuf::from(std::env::var_os("HOME").ok_or("HOME unavailable; use --config-dir")?)
                .join(".config/homestore-terminal"),
        )
    }
}
fn ask_server() -> Result<String, Box<dyn Error>> {
    print!("Адрес HomeStore / Server URL [http://127.0.0.1:8082]: ");
    io::stdout().flush()?;
    let mut s = String::new();
    io::stdin().read_line(&mut s)?;
    Ok(if s.trim().is_empty() {
        "http://127.0.0.1:8082".into()
    } else {
        s.trim().into()
    })
}
struct Guard;
impl Guard {
    fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        if let Err(e) = execute!(io::stdout(), EnterAlternateScreen) {
            let _ = terminal::disable_raw_mode();
            return Err(e);
        }
        Ok(Self)
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), LeaveAlternateScreen, crossterm::cursor::Show);
        let _ = terminal::disable_raw_mode();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Search,
    Replenish,
    Writeoff,
    History,
}
impl Mode {
    const ALL: [Self; 4] = [Self::Search, Self::Replenish, Self::Writeoff, Self::History];
    fn index(self) -> usize {
        Self::ALL.iter().position(|&mode| mode == self).unwrap()
    }
    fn direction(self) -> Option<Direction> {
        match self {
            Self::Replenish => Some(Direction::Replenish),
            Self::Writeoff => Some(Direction::Writeoff),
            _ => None,
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Search => "Поиск",
            Self::Replenish => "Пополнение / возврат",
            Self::Writeoff => "Списание",
            Self::History => "История операций",
        }
    }
}
struct App {
    api: Api,
    pending_path: PathBuf,
    pending: Option<Pending>,
    pending_corrupt: bool,
    mode: Mode,
    menu_focused: bool,
    menu_index: usize,
    input: String,
    quantity: String,
    editing_qty: bool,
    counts: Vec<i64>,
    alternatives: Vec<Item>,
    alternative_selected: usize,
    action: usize,
    batch_direction: Direction,
    rows: Vec<Item>,
    selected: usize,
    chosen: Option<Item>,
    fast: bool,
    status: String,
    error: bool,
    recent: Vec<String>,
    journal: Vec<String>,
    history_page: usize,
    history_last: usize,
    confirm_discard: bool,
    quit: bool,
}
impl App {
    fn new(api: Api, path: PathBuf) -> Self {
        let (pending, pending_corrupt) = match fs::read(&path) {
            Ok(raw) => match serde_json::from_slice(&raw) {
                Ok(p) => (Some(p), false),
                Err(_) => (None, true),
            },
            Err(e) if e.kind() == io::ErrorKind::NotFound => (None, false),
            Err(_) => (None, true),
        };
        let mut a = Self {
            api,
            pending_path: path,
            pending,
            pending_corrupt,
            mode: Mode::Search,
            menu_focused: false,
            menu_index: 0,
            input: String::new(),
            quantity: "1".into(),
            editing_qty: false,
            counts: Vec::new(),
            alternatives: Vec::new(),
            alternative_selected: 0,
            action: 0,
            batch_direction: Direction::Writeoff,
            rows: Vec::new(),
            selected: 0,
            chosen: None,
            fast: false,
            status: String::new(),
            error: false,
            recent: Vec::new(),
            journal: Vec::new(),
            history_page: 1,
            history_last: 1,
            confirm_discard: false,
            quit: false,
        };
        if a.blocked() {
            a.notice("Есть незавершённая операция! F9 — безопасный повтор; F12 — после проверки журнала.",true);
        } else {
            a.notice("Введите название или отсканируйте код.", false);
        }
        a
    }
    fn blocked(&self) -> bool {
        self.pending.is_some() || self.pending_corrupt
    }
    fn notice(&mut self, msg: impl Into<String>, error: bool) {
        self.status = msg.into();
        self.error = error;
    }
    fn clear(&mut self) {
        self.rows.clear();
        self.counts.clear();
        self.alternatives.clear();
        self.editing_qty = false;
        self.chosen = None;
        self.selected = 0;
        self.input.clear();
        self.quantity = "1".into();
    }
    fn switch(&mut self, mode: Mode) {
        self.mode = mode;
        self.menu_focused = false;
        self.menu_index = mode.index();
        self.input.clear();
        self.editing_qty = false;
        self.fast = false;
        self.confirm_discard = false;
        self.action = if mode == Mode::Replenish { 1 } else { 0 };
        self.batch_direction = if self.action == 1 {
            Direction::Replenish
        } else {
            Direction::Writeoff
        };
        self.notice("Введите название или отсканируйте код.", false);
        if mode == Mode::History {
            self.history_page = 1;
            self.load_journal();
        } else if !self.rows.is_empty() {
            self.select_row(self.selected.min(self.rows.len() - 1));
        }
    }
    fn load_journal(&mut self) {
        let page = self.history_page.to_string();
        match self
            .api
            .get("/stock-operation", &[("page", &page), ("per_page", "20")])
        {
            Ok(v) => {
                self.history_last = v["meta"]["last_page"].as_u64().unwrap_or(1) as usize;
                self.journal.clear();
                if let Some(ops) = api::data(&v).as_array() {
                    for op in ops {
                        let stamp = api::txt(&op["created_at"]);
                        let id = op["id"].as_i64().unwrap_or_default();
                        let reversed = if op["is_reversed"] == true {
                            " (отменена)"
                        } else {
                            ""
                        };
                        self.journal.push(format!(
                            "#{id} {stamp} {}{reversed}",
                            api::txt(&op["direction_label"])
                        ));
                        if let Some(rows) = op["rows"].as_array() {
                            for r in rows {
                                self.journal.push(format!(
                                    "  {}: {} → {}",
                                    api::txt(&r["item_title"]),
                                    r["before"],
                                    r["after"]
                                ));
                            }
                        }
                    }
                }
                self.selected = 0;
                self.notice(
                    format!("Страница {}/{}", self.history_page, self.history_last),
                    false,
                );
            }
            Err(e) => self.notice(e.to_string(), true),
        }
    }
    fn search(&mut self, raw: &str, scanner: bool) {
        let q = raw.trim();
        self.input.clear();
        self.editing_qty = false;
        if q.is_empty() {
            return;
        }
        if !self.alternatives.is_empty() {
            self.notice("Сначала выберите найденный вариант или нажмите Esc.", true);
            return;
        }
        let latin = scan::latin_code(q);
        let code = if scanner { latin.as_str() } else { q };
        let found = if (scan::MIN_CODE..=scan::MAX_CODE).contains(&code.len()) {
            match self.api.get("/code/search", &[("q", code)]) {
                Err(e) if e.status == Some(404) && code != q => {
                    self.api.get("/code/search", &[("q", q)])
                }
                Err(e)
                    if e.status == Some(404)
                        && code != latin
                        && !q.contains(char::is_whitespace) =>
                {
                    self.api.get("/code/search", &[("q", &latin)])
                }
                r => r,
            }
        } else if scanner || self.mode.direction().is_some() {
            self.notice("Некорректная длина кода.", true);
            return;
        } else {
            // Short manual names go straight to title search below.
            Err(api::Error {
                status: Some(404),
                message: String::new(),
                committed: false,
            })
        };
        let result = match found {
            Err(e)
                if e.status == Some(404)
                    && self.mode == Mode::Search
                    && (!scanner || q.chars().all(char::is_alphabetic)) =>
            {
                self.api.get("/search", &[("q", q)])
            }
            other => other,
        };
        match result {
            Err(e) => self.notice(
                if e.status == Some(404) {
                    "Код не найден.".into()
                } else {
                    e.to_string()
                },
                true,
            ),
            Ok(v) => {
                let exact = api::data(&v).get("payload").is_some() && !v["matches"].is_array();
                let mut matches = api::matches(&v);
                if matches.is_empty() {
                    self.notice("Товар не найден или код не привязан.", true);
                } else if matches.len() == 1 {
                    self.add_item(matches.remove(0), scanner || exact, self.fast && exact);
                } else {
                    self.alternatives = matches;
                    self.alternative_selected = 0;
                    self.notice(
                        "Выберите нужную карточку: ↑↓, Enter. Esc — отменить.",
                        false,
                    );
                }
            }
        }
    }
    fn select_row(&mut self, index: usize) {
        self.selected = index;
        self.chosen = self.rows.get(index).cloned();
        self.quantity = self.counts.get(index).copied().unwrap_or(1).to_string();
        self.editing_qty = false;
        self.action = if self.mode == Mode::Replenish { 1 } else { 0 };
        if let Some(item) = &self.chosen {
            if self.mode == Mode::Search
                && item.validate(Direction::Writeoff, 1).is_err()
                && item.validate(Direction::Replenish, 1).is_ok()
            {
                self.action = 1;
            }
        }
        self.batch_direction = if self.action == 1 {
            Direction::Replenish
        } else {
            Direction::Writeoff
        };
    }
    fn add_item(&mut self, item: Item, increment: bool, auto: bool) {
        if let Some(i) = self
            .rows
            .iter()
            .position(|old| old.id == item.id && old.store == item.store && old.code == item.code)
        {
            self.rows[i] = item;
            if increment && !auto && !self.rows[i].coded && !self.rows[i].store {
                self.counts[i] = self.counts[i].saturating_add(1);
            }
            self.select_row(i);
        } else {
            self.rows.push(item);
            self.counts.push(1);
            self.select_row(self.rows.len() - 1);
        }
        self.notice(
            format!(
                "В списке: {}. ↑↓ — выбор, F7 — количество, ←→ — действие.",
                self.rows.len()
            ),
            false,
        );
        if auto && !self.blocked() {
            if let Some(direction) = self.mode.direction() {
                self.submit_for(direction, false);
            }
        }
    }
    fn remove_row(&mut self) {
        if self.selected >= self.rows.len() {
            return;
        }
        self.rows.remove(self.selected);
        if self.selected < self.counts.len() {
            self.counts.remove(self.selected);
        }
        self.select_row(self.selected.min(self.rows.len().saturating_sub(1)));
    }
    fn accept_input(&mut self, value: &str, scanner: bool) {
        self.menu_focused = false;
        self.input.clear();
        if self.mode == Mode::History {
            self.switch(Mode::Search);
        }
        if scanner {
            self.editing_qty = false;
            self.search(value, true);
        } else if self.editing_qty {
            match value.trim().parse::<i64>() {
                Ok(q) if q > 0 => {
                    self.quantity = q.to_string();
                    if let Some(count) = self.counts.get_mut(self.selected) {
                        *count = q;
                    }
                    self.editing_qty = false;
                    self.action = if self.batch_direction == Direction::Replenish {
                        1
                    } else {
                        0
                    };
                    self.notice(
                        "Количество сохранено. Выберите действие; Enter — выполнить.",
                        false,
                    );
                }
                _ => self.notice("Введите целое положительное количество.", true),
            }
        } else {
            self.search(value, false);
        }
    }
    fn operation_mode(&mut self, mode: Mode) {
        self.switch(mode);
    }
    fn action_direction(&self) -> Direction {
        self.batch_direction
    }
    fn begin_quantity(&mut self) {
        self.editing_qty = true;
        self.notice(
            "Введите количество, Enter — сохранить (без списания). Esc — отменить.",
            false,
        );
    }
    fn persist_pending(path: &Path, p: &Pending) -> Result<(), Box<dyn Error>> {
        let bytes = serde_json::to_vec(p)?;
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        // Directory fsync is required on Unix before sending the mutation.
        #[cfg(unix)]
        File::open(path.parent().ok_or("Missing parent")?)?.sync_all()?;
        Ok(())
    }
    fn forget_pending(&mut self) -> bool {
        match fs::remove_file(&self.pending_path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => {
                self.notice(format!("Не удалось очистить журнал запроса: {e}"), true);
                return false;
            }
        }
        self.pending = None;
        self.pending_corrupt = false;
        true
    }
    fn submit_for(&mut self, direction: Direction, all: bool) {
        if self.blocked() || !self.alternatives.is_empty() || self.editing_qty {
            self.notice(
                "Сначала завершите выбор, ввод количества или незавершённый запрос.",
                true,
            );
            return;
        }
        let p = if all {
            Pending::batch(
                &self.api,
                direction,
                self.rows.iter().zip(self.counts.iter().copied()),
            )
        } else {
            let Some(item) = &self.chosen else { return };
            let Ok(qty) = self.quantity.parse::<i64>() else {
                self.notice("Введите целое положительное число.", true);
                return;
            };
            Pending::new(&self.api, item, direction, qty)
        };
        let p = match p {
            Ok(p) => p,
            Err(e) => {
                self.notice(e.to_string(), true);
                return;
            }
        };
        if let Err(e) = Self::persist_pending(&self.pending_path, &p) {
            self.pending_corrupt = self.pending_path.exists();
            self.notice(format!("Запрос не отправлен: {e}"), true);
            return;
        }
        self.pending = Some(p);
        self.send_pending(false);
    }
    fn send_pending(&mut self, retry: bool) {
        let Some(p) = &self.pending else {
            self.notice("Нет сохранённого запроса для повтора.", true);
            return;
        };
        if p.actor != self.api.actor || p.server != self.api.base {
            self.notice("Запрос принадлежит другому серверу или пользователю.", true);
            return;
        }
        match self.api.post("/operation",&p.body) {
            Ok(v)=>{
                let result=api::data(&v);
                let Some(applied) = result["rows"].as_array().filter(|r| !r.is_empty()) else {
                    self.notice("Неясный ответ. Проверьте журнал; F9 — повтор того же запроса.",true); return;
                };
                if applied.iter().any(|row| row["before"].as_i64().is_none() || row["after"].as_i64().is_none()) {
                    self.notice("Нет подтверждённых остатков. Проверьте журнал; F9 — безопасный повтор.",true); return;
                }
                let keys: Vec<_> = p.body["payload"].as_array().into_iter().flatten().map(|r| (r["item_id"].as_i64(), r["code"].as_str().map(str::to_owned))).collect();
                let messages: Vec<_> = applied.iter().map(|row| format!("✓ {}: {} → {}", api::txt(&row["title"]), row["before"], row["after"])).collect();
                let msg = if messages.len() == 1 { messages[0].clone() } else { format!("✓ Выполнено позиций: {}", messages.len()) };
                if self.forget_pending() {
                    for message in messages { self.recent.insert(0,message); }
                    self.recent.truncate(100);
                    for i in (0..self.rows.len()).rev() {
                        if keys.iter().any(|(id,code)| *id == Some(self.rows[i].id) && *code == self.rows[i].code) {
                            self.rows.remove(i); self.counts.remove(i);
                        } else if let Some(row) = applied.iter().rev().find(|row| row["item_id"].as_i64()==Some(self.rows[i].id)) {
                            self.rows[i].quantity = row["after"].as_i64();
                        }
                    }
                    self.select_row(self.selected.min(self.rows.len().saturating_sub(1)));
                    self.notice(msg,false);
                }
            }
            Err(e) if e.committed => {
                if self.forget_pending(){self.clear();self.notice(e.to_string(),true);}
            }
            Err(e) if !retry && matches!(e.status,Some(400|401|403|404|422|429)) => {
                if self.forget_pending(){self.clear();self.notice(e.to_string(),true);}
            }
            Err(e)=>self.notice(format!("Итог неизвестен: {e}. F9 — повтор того же запроса. Новые операции заблокированы."),true)
        }
    }
    fn focus_menu(&mut self) {
        self.menu_focused = true;
        self.menu_index = self.mode.index();
    }
    fn has_selectable_rows(&self) -> bool {
        if self.mode == Mode::History {
            !self.journal.is_empty()
        } else {
            !self.rows.is_empty()
        }
    }
    fn key(&mut self, k: KeyEvent) {
        if k.kind == KeyEventKind::Release
            || (k.kind == KeyEventKind::Repeat
                && matches!(k.code, KeyCode::F(_) | KeyCode::Enter | KeyCode::Esc))
        {
            return;
        }
        if k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL) {
            self.quit = true;
            return;
        }
        if self.confirm_discard {
            self.confirm_discard = false;
            if k.code == KeyCode::F(12) && self.forget_pending() {
                self.clear();
                self.notice(
                    "Запись запроса очищена вручную, остатки не менялись.",
                    false,
                );
            }
            return;
        }
        // Arrow navigation on the empty working screen starts in the menu.
        // On populated screens, arrows continue to select rows until the user
        // explicitly moves focus with Tab or Left.
        match k.code {
            KeyCode::Tab | KeyCode::BackTab => {
                if self.menu_focused {
                    self.menu_focused = false;
                } else {
                    self.focus_menu();
                }
                return;
            }
            KeyCode::Left
                if !self.menu_focused
                    && self.input.is_empty()
                    && self.chosen.is_none()
                    && self.alternatives.is_empty() =>
            {
                self.focus_menu();
                return;
            }
            KeyCode::Right if self.menu_focused => {
                self.menu_focused = false;
                return;
            }
            KeyCode::Up | KeyCode::Down
                if !self.menu_focused
                    && self.chosen.is_none()
                    && self.input.is_empty()
                    && self.alternatives.is_empty()
                    && !self.has_selectable_rows() =>
            {
                self.focus_menu();
            }
            _ => {}
        }
        if self.menu_focused {
            match k.code {
                KeyCode::Up => {
                    self.menu_index = (self.menu_index + Mode::ALL.len() - 1) % Mode::ALL.len();
                    return;
                }
                KeyCode::Down => {
                    self.menu_index = (self.menu_index + 1) % Mode::ALL.len();
                    return;
                }
                KeyCode::Enter => {
                    // Menu activation only opens the section; never confirm stock changes.
                    self.switch(Mode::ALL[self.menu_index]);
                    return;
                }
                KeyCode::Esc => {
                    self.menu_focused = false;
                    return;
                }
                KeyCode::F(2) => {
                    self.switch(Mode::Replenish);
                    return;
                }
                KeyCode::F(3) => {
                    self.switch(Mode::Writeoff);
                    return;
                }
                KeyCode::F(_) => self.menu_focused = false,
                KeyCode::Char(c)
                    if !c.is_control()
                        && !k
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    // A scanner may start typing while the menu is focused.
                    self.menu_focused = false;
                }
                _ => return,
            }
        }
        match k.code {
            KeyCode::F(1) => self.switch(Mode::Search),
            KeyCode::F(2) if self.chosen.is_some() && self.mode != Mode::History => {
                self.submit_for(Direction::Replenish, false)
            }
            KeyCode::F(3) if self.chosen.is_some() && self.mode != Mode::History => {
                self.submit_for(Direction::Writeoff, false)
            }
            KeyCode::F(2) => self.operation_mode(Mode::Replenish),
            KeyCode::F(3) => self.operation_mode(Mode::Writeoff),
            KeyCode::F(7) | KeyCode::Char(' ')
                if self.chosen.is_some()
                    && self.mode != Mode::History
                    && self.alternatives.is_empty() =>
            {
                self.begin_quantity();
            }
            KeyCode::F(8) if self.mode != Mode::History => {
                self.submit_for(self.action_direction(), true)
            }
            KeyCode::Delete if self.mode != Mode::History && self.alternatives.is_empty() => {
                self.remove_row()
            }
            KeyCode::F(5) => self.switch(Mode::History),
            KeyCode::F(6) if self.mode.direction().is_some() => {
                // Switching to fast mode never commits the item already displayed.
                if !self.rows.is_empty() || !self.alternatives.is_empty() {
                    self.notice("Сначала завершите или очистите список.", true);
                    return;
                }
                self.fast = !self.fast;
                self.notice(
                    if self.fast {
                        "Быстрый режим: каждый новый однозначный скан изменит остаток на 1."
                    } else {
                        "Обычный режим: Enter подтверждает количество."
                    },
                    false,
                );
            }
            KeyCode::F(9) => self.send_pending(true),
            KeyCode::F(12) if self.blocked() => {
                self.confirm_discard = true;
                self.notice("Сначала проверьте журнал движений! F12 ещё раз — забыть запрос; любая другая клавиша — отменить.",true);
            }
            KeyCode::F(10) => self.quit = true,
            KeyCode::Esc => {
                if self.editing_qty {
                    self.editing_qty = false;
                    self.input.clear();
                } else if !self.alternatives.is_empty() {
                    self.alternatives.clear();
                } else if !self.input.is_empty() {
                    self.input.clear();
                } else if self.mode != Mode::Search {
                    self.switch(Mode::Search);
                } else if !self.rows.is_empty() {
                    self.notice("Del — убрать выбранную строку, F10 — выход.", false);
                } else {
                    self.quit = true;
                }
            }
            KeyCode::Left | KeyCode::Right
                if self.chosen.is_some()
                    && self.mode != Mode::History
                    && self.alternatives.is_empty() =>
            {
                self.action = if k.code == KeyCode::Left {
                    (self.action + 4) % 5
                } else {
                    (self.action + 1) % 5
                };
                if self.action < 2 {
                    self.batch_direction = if self.action == 1 {
                        Direction::Replenish
                    } else {
                        Direction::Writeoff
                    };
                }
                self.editing_qty = false;
            }
            KeyCode::Up | KeyCode::Down if !self.alternatives.is_empty() => {
                self.alternative_selected = if k.code == KeyCode::Up {
                    self.alternative_selected.saturating_sub(1)
                } else {
                    (self.alternative_selected + 1).min(self.alternatives.len() - 1)
                };
            }
            KeyCode::Up | KeyCode::Down if self.mode == Mode::History => {
                self.selected = if k.code == KeyCode::Up {
                    self.selected.saturating_sub(1)
                } else {
                    (self.selected + 1).min(self.journal.len().saturating_sub(1))
                };
            }
            KeyCode::Up | KeyCode::Down if !self.rows.is_empty() => {
                let next = if k.code == KeyCode::Up {
                    self.selected.saturating_sub(1)
                } else {
                    (self.selected + 1).min(self.rows.len() - 1)
                };
                self.select_row(next);
            }
            KeyCode::PageUp if self.mode == Mode::History => {
                self.history_page = self.history_page.saturating_sub(1).max(1);
                self.load_journal();
            }
            KeyCode::PageDown if self.mode == Mode::History => {
                self.history_page = (self.history_page + 1).min(self.history_last);
                self.load_journal();
            }
            KeyCode::PageUp | KeyCode::PageDown
                if self.alternatives.is_empty() && !self.rows.is_empty() =>
            {
                let next = if k.code == KeyCode::PageUp {
                    self.selected.saturating_sub(10)
                } else {
                    (self.selected + 10).min(self.rows.len() - 1)
                };
                self.select_row(next);
            }
            KeyCode::Enter if k.kind == KeyEventKind::Press => {
                if !self.alternatives.is_empty() {
                    let item = self.alternatives[self.alternative_selected].clone();
                    self.alternatives.clear();
                    self.add_item(item, true, false);
                } else if self.editing_qty {
                    self.editing_qty = false;
                } else if self.chosen.is_some() && self.mode != Mode::History {
                    match self.action {
                        2 => self.begin_quantity(),
                        3 => self.submit_for(self.action_direction(), true),
                        4 => self.remove_row(),
                        _ => self.submit_for(self.action_direction(), false),
                    }
                } else if !self.rows.is_empty() && self.mode != Mode::History {
                    self.select_row(self.selected.min(self.rows.len() - 1));
                }
            }
            _ => {}
        }
    }
}

const ACCENT: Color = Color::Green;
fn block(title: &str) -> Block<'_> {
    Block::default().borders(Borders::ALL).title(title)
}
fn chunks(area: Rect, axis: Axis, constraints: Vec<Constraint>) -> Vec<Rect> {
    Layout::default()
        .direction(axis)
        .constraints(constraints)
        .split(area)
        .to_vec()
}
fn draw(frame: &mut Frame, a: &App) {
    let area = frame.area();
    if area.width < 80 || area.height < 24 {
        frame.render_widget(Paragraph::new(format!("HomeStore Terminal\nМинимум / Minimum: 80×24\nСейчас / Current: {}×{}\nF10 / Ctrl+C — выход",area.width,area.height)).wrap(Wrap{trim:false}),area);
        return;
    }
    let sections = chunks(
        area,
        Axis::Vertical,
        vec![
            Constraint::Length(3),
            Constraint::Min(10),
            Constraint::Length(4),
            Constraint::Length(2),
        ],
    );
    let head = if a.menu_focused {
        format!(
            "Раздел: {}  •  ↑↓ выбор / Enter открыть",
            Mode::ALL[a.menu_index].label()
        )
    } else {
        format!("HomeStore Terminal  │  {}  │  {}", a.api.name, a.api.base)
    };
    frame.render_widget(
        Paragraph::new(head)
            .block(block(" HomeStore "))
            .style(Style::default().fg(ACCENT)),
        sections[0],
    );
    let wide = area.width >= 120;
    let (main, recent) = if wide {
        let cols = chunks(
            sections[1],
            Axis::Horizontal,
            vec![
                Constraint::Length(24),
                Constraint::Percentage(63),
                Constraint::Min(28),
            ],
        );
        let nav = vec!["F1  Поиск", "F2  Пополнение", "F3  Списание", "F5  История"];
        let mut state = ListState::default().with_selected(Some(if a.menu_focused {
            a.menu_index
        } else {
            a.mode.index()
        }));
        frame.render_stateful_widget(
            List::new(nav)
                .block(block(if a.menu_focused {
                    " Разделы • ↑↓ "
                } else {
                    " Разделы • Tab "
                }))
                .highlight_style(if a.menu_focused {
                    Style::default().fg(Color::Black).bg(ACCENT)
                } else {
                    Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)
                })
                .highlight_symbol("› "),
            cols[0],
            &mut state,
        );
        (cols[1], Some(cols[2]))
    } else {
        (sections[1], None)
    };
    if let Some(r) = recent {
        frame.render_widget(
            Paragraph::new(a.recent.join("\n"))
                .block(block(" Последние операции "))
                .wrap(Wrap { trim: false }),
            r,
        );
    }
    let status = if a.blocked() {
        format!("! НЕЗАВЕРШЁННЫЙ ЗАПРОС | {}", a.status)
    } else {
        a.status.clone()
    };
    frame.render_widget(
        Paragraph::new(status)
            .block(block(" Состояние "))
            .style(Style::default().fg(if a.error || a.blocked() {
                Color::Red
            } else {
                ACCENT
            }))
            .wrap(Wrap { trim: false }),
        sections[2],
    );
    frame.render_widget(Paragraph::new("F1 Поиск F2 Пополн. F3 Списать F5 История F6 Быстрый\nTab Меню ↑↓ Выбор ←→ Действие F7 Кол-во F9 Повтор F10 Выход").style(Style::default().fg(Color::Gray)),sections[3]);
    if a.mode == Mode::History {
        let mut state = ListState::default().with_selected(Some(a.selected));
        frame.render_stateful_widget(
            List::new(
                a.journal
                    .iter()
                    .cloned()
                    .map(ListItem::new)
                    .collect::<Vec<_>>(),
            )
            .block(block(" История • PgUp/PgDn "))
            .highlight_style(if a.menu_focused {
                Style::default()
            } else {
                Style::default().add_modifier(Modifier::REVERSED)
            }),
            main,
            &mut state,
        );
        return;
    }
    let title = format!(
        "{}{}",
        a.mode.label(),
        if a.fast {
            " • БЫСТРЫЙ ×1"
        } else {
            ""
        }
    );
    let regions = chunks(
        main,
        Axis::Vertical,
        vec![
            Constraint::Length(3),
            Constraint::Min(4),
            Constraint::Length(if a.chosen.is_some() && a.alternatives.is_empty() {
                6
            } else {
                0
            }),
        ],
    );
    let prompt = if a.editing_qty {
        format!(
            "Количество (Enter — сохранить): {}",
            if a.input.is_empty() {
                &a.quantity
            } else {
                &a.input
            }
        )
    } else if a.input.is_empty() {
        "Отсканируйте код или введите название".into()
    } else {
        format!("Поиск: {}", a.input)
    };
    frame.render_widget(Paragraph::new(prompt).block(block(&title)), regions[0]);
    let alternatives = !a.alternatives.is_empty();
    let items = if alternatives {
        &a.alternatives
    } else {
        &a.rows
    };
    let selected = if alternatives {
        a.alternative_selected
    } else {
        a.selected
    };
    let mut table = TableState::default().with_selected(if items.is_empty() {
        None
    } else {
        Some(selected)
    });
    let rows = items.iter().enumerate().map(|(index, i)| {
        Row::new(vec![
            i.title.clone(),
            i.quantity.map(|q| q.to_string()).unwrap_or("—".into()),
            if alternatives {
                "—".into()
            } else {
                a.counts.get(index).copied().unwrap_or(1).to_string()
            },
            i.place.clone(),
        ])
    });
    frame.render_stateful_widget(
        Table::new(
            rows,
            [
                Constraint::Percentage(45),
                Constraint::Length(8),
                Constraint::Length(8),
                Constraint::Min(8),
            ],
        )
        .header(
            Row::new(["Название", "Остаток", "Кол-во", "Хранилище"])
                .style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        )
        .block(block(if alternatives {
            " Выберите карточку • Enter "
        } else {
            " Список товаров • ↑↓ "
        }))
        .row_highlight_style(if a.menu_focused {
            Style::default()
        } else {
            Style::default().add_modifier(Modifier::REVERSED)
        })
        .highlight_symbol("› "),
        regions[1],
        &mut table,
    );
    if let Some(item) = &a.chosen {
        if alternatives {
            return;
        }
        let qty = a.quantity.parse::<i64>().ok();
        let direction = a.action_direction();
        let future = qty
            .and_then(|q| {
                item.quantity.and_then(|n| match direction {
                    Direction::Writeoff => n.checked_sub(q),
                    Direction::Replenish => n.checked_add(q),
                })
            })
            .filter(|n| *n >= 0);
        let action_style = |idx, d| {
            let enabled =
                qty.is_some_and(|q| item.validate(d, q).is_ok()) && !a.blocked() && !a.editing_qty;
            let style = if enabled {
                Style::default().fg(ACCENT)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            if idx == a.action && !a.menu_focused {
                style.add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else {
                style
            }
        };
        let auxiliary_style = |idx| {
            let style = Style::default().fg(ACCENT);
            if idx == a.action && !a.menu_focused {
                style.add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else {
                style
            }
        };
        let buttons = Line::from(vec![
            Span::styled(" [ Списать F3 ] ", action_style(0, Direction::Writeoff)),
            Span::raw(" "),
            Span::styled(" [ Пополнить F2 ] ", action_style(1, Direction::Replenish)),
            Span::raw(" "),
            Span::styled(" [ Кол-во F7 ] ", auxiliary_style(2)),
        ]);
        let batch = if direction == Direction::Writeoff {
            "Списать всё"
        } else {
            "Пополнить всё"
        };
        let detail = Text::from(vec![
            Line::styled(&item.title, Style::default().add_modifier(Modifier::BOLD)),
            Line::from(format!(
                "Количество: {}  |  Остаток: {} → {}",
                a.quantity,
                item.quantity.map(|n| n.to_string()).unwrap_or("—".into()),
                future.map(|n| n.to_string()).unwrap_or("—".into())
            )),
            buttons,
            Line::from(vec![
                Span::styled(format!(" [ {batch} F8 ] "), auxiliary_style(3)),
                Span::styled("  [ Убрать Del ]", auxiliary_style(4)),
            ]),
        ]);
        frame.render_widget(
            Paragraph::new(detail).block(block(" Действия • ←→ Enter ")),
            regions[2],
        );
    }
}
fn run() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    let dir = match args.config_dir {
        Some(p) => p,
        None => config_dir()?,
    };
    fs::create_dir_all(&dir)?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("terminal.lock"))?;
    fs2::FileExt::try_lock_exclusive(&lock)
        .map_err(|_| "Терминал уже запущен с этим каталогом настроек / Terminal already running")?;
    let source = match args.server {
        Some(s) => s,
        None => match fs::read_to_string(dir.join("server.txt")) {
            Ok(s) => s.trim().into(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => ask_server()?,
            Err(e) => return Err(e.into()),
        },
    };
    let mut api = Api::new(&source)?;
    api.connect(args.allow_insecure_http)?;
    fs::write(dir.join("server.txt"), &api.base)?;
    let mut app = App::new(api, dir.join("pending.json"));
    let _guard = Guard::enter()?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut burst = scan::Burst::default();
    let mut dirty = true;
    let mut waiting = false;
    while !app.quit {
        if dirty {
            terminal.draw(|f| draw(f, &app))?;
            dirty = false;
        }
        // No rendering, stdout writes or HTTP calls per character. Give the
        // keyboard wedge an opportunity to deliver the entire frame.
        if waiting && !event::poll(burst.remaining(Instant::now()))? {
            waiting = false;
            if !burst.looks_like_code() {
                app.input = burst.text.clone();
                dirty = true;
            }
            continue;
        }
        match event::read()? {
            Event::Key(k) => {
                let size = terminal.size()?;
                if size.width < 80 || size.height < 24 {
                    if k.code == KeyCode::F(10)
                        || (k.code == KeyCode::Char('c')
                            && k.modifiers.contains(KeyModifiers::CONTROL))
                    {
                        app.key(k);
                    }
                    continue;
                }
                if k.kind == KeyEventKind::Release {
                    continue;
                }
                let printable = match k.code {
                    KeyCode::Char(c)
                        if !c.is_control()
                            && !k
                                .modifiers
                                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                    {
                        Some(c)
                    }
                    _ => None,
                };
                if let Some(c) = printable.filter(|c| {
                    *c != ' ' || burst.pending() || app.chosen.is_none() || app.editing_qty
                }) {
                    if !burst.pending() {
                        app.input.clear();
                    }
                    burst.push(c, Instant::now());
                    waiting = true;
                    continue;
                }
                if burst.pending() {
                    match k.code {
                        KeyCode::Enter | KeyCode::Tab if k.kind == KeyEventKind::Press => {
                            let scanner = burst.looks_like_code();
                            let overflow = burst.overflow;
                            let value = burst.take();
                            app.input.clear();
                            if overflow || (scanner && value.chars().count() > scan::MAX_CODE) {
                                app.notice("Слишком длинный код.", true);
                            } else {
                                app.accept_input(&value, scanner);
                            }
                            waiting = false;
                            dirty = true;
                            continue; // scanner suffix can never confirm an operation
                        }
                        KeyCode::Backspace => {
                            burst.text.pop();
                            app.input = if burst.looks_like_code() {
                                String::new()
                            } else {
                                burst.text.clone()
                            };
                            if burst.text.is_empty() && !burst.overflow {
                                burst.take();
                                waiting = false;
                            }
                            dirty = true;
                            continue;
                        }
                        _ => {
                            // Navigation or cancellation discards incomplete input.
                            burst.take();
                            app.input.clear();
                            waiting = false;
                            if k.code == KeyCode::Esc {
                                app.editing_qty = false;
                                dirty = true;
                                continue;
                            }
                        }
                    }
                }
                app.key(k);
                dirty = true;
            }
            Event::Resize(w, h) => {
                if w < 80 || h < 24 {
                    burst.take();
                    waiting = false;
                    app.input.clear();
                    app.editing_qty = false;
                    app.fast = false;
                }
                dirty = true;
            }
            _ => {}
        }
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("HomeStore Terminal: {e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::TestBackend;
    fn app() -> App {
        let api = Api::new("http://127.0.0.1:8082").unwrap();
        App::new(
            api,
            std::env::temp_dir().join(format!("homestore-test-{}-nonexistent", std::process::id())),
        )
    }
    #[test]
    fn layout_at_console_and_desktop_sizes() {
        let mut a = app();
        a.rows = vec![Item {
            id: 1,
            title: "Транзистор BD140".into(),
            code: Some("12345678".into()),
            quantity: Some(5),
            place: "Ячейка №14".into(),
            partial: false,
            coded: false,
            replenish: true,
            writeoff: true,
            store: false,
        }];
        for (w, h) in [(79, 23), (80, 24), (120, 35), (160, 50)] {
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| draw(f, &a)).unwrap();
            if w >= 80 {
                let b = t.backend().buffer();
                let chars = b.content.iter().map(|c| c.symbol()).collect::<String>();
                assert!(chars.contains("Транзистор BD140"));
                if w >= 120 {
                    assert!(chars.contains("Последние операции"));
                }
            }
        }
    }
    #[test]
    fn arrows_navigate_menu_on_empty_screen() {
        let mut a = app();
        let press = |a: &mut App, code| a.key(KeyEvent::new(code, KeyModifiers::NONE));
        press(&mut a, KeyCode::Down);
        assert!(a.menu_focused);
        assert_eq!(a.menu_index, 1);
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Up);
        press(&mut a, KeyCode::Enter);
        assert!(a.mode == Mode::Replenish);
        assert!(!a.menu_focused);
        assert!(a.chosen.is_none());
        assert!(!a.blocked());
        press(&mut a, KeyCode::Up);
        press(&mut a, KeyCode::Enter);
        assert!(a.mode == Mode::Search);
    }
    #[test]
    fn arrows_select_rows_and_tab_switches_focus() {
        let mut a = app();
        a.rows = (1..=3)
            .map(|id| Item {
                id,
                title: format!("Item {id}"),
                code: None,
                quantity: Some(5),
                place: String::new(),
                partial: false,
                coded: false,
                replenish: true,
                writeoff: true,
                store: false,
            })
            .collect();
        let press = |a: &mut App, code| a.key(KeyEvent::new(code, KeyModifiers::NONE));
        press(&mut a, KeyCode::Down);
        assert_eq!(a.selected, 1);
        press(&mut a, KeyCode::Tab);
        press(&mut a, KeyCode::Down);
        assert!(a.menu_focused);
        assert_eq!(a.menu_index, 1);
        assert_eq!(a.selected, 1);
        press(&mut a, KeyCode::Right);
        press(&mut a, KeyCode::Down);
        assert_eq!(a.selected, 2);
        press(&mut a, KeyCode::Left);
        press(&mut a, KeyCode::Right);
        assert!(!a.menu_focused);
    }
    #[test]
    fn explicit_quantity_edit_replaces_default_without_submitting() {
        let mut a = app();
        a.mode = Mode::Writeoff;
        a.chosen = Some(Item {
            id: 1,
            title: "x".into(),
            code: Some("12345678".into()),
            quantity: Some(100),
            place: String::new(),
            partial: false,
            coded: false,
            replenish: true,
            writeoff: true,
            store: false,
        });
        a.editing_qty = true;
        a.accept_input("12", false);
        assert_eq!(a.quantity, "12");
    }
    #[test]
    fn persisted_request_cannot_be_overwritten() {
        let mut a = app();
        let unique = std::env::temp_dir().join(format!(
            "homestore-terminal-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&unique).unwrap();
        let path = unique.join("pending.json");
        a.api.actor = 1;
        let item = Item {
            id: 1,
            title: "x".into(),
            code: Some("12345678".into()),
            quantity: Some(100),
            place: String::new(),
            partial: false,
            coded: false,
            replenish: true,
            writeoff: true,
            store: false,
        };
        let p = Pending::new(&a.api, &item, Direction::Writeoff, 1).unwrap();
        App::persist_pending(&path, &p).unwrap();
        assert!(App::persist_pending(&path, &p).is_err());
        let again: Pending = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(p.body, again.body);
        fs::remove_dir_all(unique).unwrap();
    }
}
