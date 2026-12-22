mod api;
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
    text::{Line, Text},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph, Row, Table, TableState, Wrap},
    Frame, Terminal,
};
use std::{
    error::Error,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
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
    Favorites,
    History,
}
impl Mode {
    const ALL: [Self; 5] = [
        Self::Search,
        Self::Replenish,
        Self::Writeoff,
        Self::Favorites,
        Self::History,
    ];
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
            Self::Favorites => "Избранное",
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
    quantity_fresh: bool,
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
            quantity_fresh: true,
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
        self.chosen = None;
        self.selected = 0;
        self.input.clear();
        self.quantity = "1".into();
        self.quantity_fresh = true;
    }
    fn switch(&mut self, mode: Mode) {
        self.mode = mode;
        self.menu_focused = false;
        self.menu_index = mode.index();
        self.clear();
        self.fast = false;
        self.confirm_discard = false;
        self.notice("Введите код или название.", false);
        if mode == Mode::Favorites {
            match self.api.get("/favorites", &[]) {
                Ok(v) => {
                    self.rows = api::matches(&v);
                    self.notice(format!("Избранное: {}", self.rows.len()), false);
                }
                Err(e) => self.notice(e.to_string(), true),
            }
        }
        if mode == Mode::History {
            self.history_page = 1;
            self.load_journal();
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
    fn search(&mut self) {
        let q = self.input.trim().to_owned();
        if q.is_empty() {
            return;
        }
        self.input.clear();
        self.rows.clear();
        self.chosen = None;
        self.selected = 0;
        let result = if (8..=256).contains(&q.len()) {
            match self.api.get("/code/search", &[("q", &q)]) {
                Err(e) if e.status == Some(404) && self.mode == Mode::Search => {
                    self.api.get("/search", &[("q", &q)])
                }
                r => r,
            }
        } else if self.mode == Mode::Search {
            self.api.get("/search", &[("q", &q)])
        } else {
            self.notice("Некорректная длина кода.", true);
            return;
        };
        match result {
            Err(e) => self.notice(e.to_string(), true),
            Ok(v) => {
                let exact = api::data(&v).get("payload").is_some() && !v["matches"].is_array();
                self.rows = api::matches(&v);
                if self.rows.is_empty() {
                    self.notice("Товар не найден или код не привязан.", true);
                } else if self.rows.len() == 1 && (self.mode.direction().is_some() || exact) {
                    self.choose(self.rows[0].clone(), self.fast && exact);
                } else {
                    self.notice(
                        format!("Найдено: {}. ↑↓ — выбор, Enter — открыть.", self.rows.len()),
                        false,
                    );
                }
            }
        }
    }
    fn choose(&mut self, mut item: Item, auto: bool) {
        // Fetch the current item resource for the full storage chain.
        if !item.store {
            if let Ok(v) = self.api.get(&format!("/item/{}", item.id), &[]) {
                let d = api::data(&v);
                if let Some(stores) = d["store"].as_array() {
                    let chain = stores
                        .iter()
                        .rev()
                        .map(|s| api::txt(&s["title"]))
                        .collect::<Vec<_>>()
                        .join(" → ");
                    if !chain.is_empty() {
                        item.place = chain;
                    }
                }
            }
        }
        self.quantity = "1".into();
        self.quantity_fresh = true;
        self.chosen = Some(item);
        if let Some(direction) = self.mode.direction() {
            if let Err(e) = self.chosen.as_ref().unwrap().validate(direction, 1) {
                self.notice(e, true);
                return;
            }
            if auto {
                self.submit();
            } else {
                self.notice("Введите количество и нажмите Enter.", false);
            }
        } else {
            self.notice("F2 — пополнить, F3 — списать, Esc — назад.", false);
        }
    }
    fn operation_mode(&mut self, mode: Mode) {
        // When changing from a read-only result, re-resolve the code, keeping
        // the explicitly chosen item id even if that code is shared.
        let candidate = if self.mode == Mode::Search || self.mode == Mode::Favorites {
            self.chosen.clone().or_else(|| {
                if self.input.is_empty() {
                    self.rows.get(self.selected).cloned()
                } else {
                    None
                }
            })
        } else {
            None
        };
        self.switch(mode);
        if let Some(item) = candidate {
            if let Some(code) = item.code {
                match self.api.get("/code/search", &[("q", &code)]) {
                    Ok(v) => match api::matches(&v)
                        .into_iter()
                        .find(|r| !r.store && r.id == item.id)
                    {
                        Some(r) => self.choose(r, false),
                        None => self.notice("Код больше не принадлежит выбранному товару.", true),
                    },
                    Err(e) => self.notice(e.to_string(), true),
                }
            } else {
                self.notice("У товара нет кода.", true);
            }
        }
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
    fn submit(&mut self) {
        if self.blocked() {
            self.notice(
                "Сначала разрешите незавершённую операцию: F9 или F12.",
                true,
            );
            return;
        }
        let Some(direction) = self.mode.direction() else {
            return;
        };
        let Some(item) = &self.chosen else { return };
        let Ok(qty) = self.quantity.parse::<i64>() else {
            self.notice("Введите целое положительное число.", true);
            return;
        };
        let p = match Pending::new(&self.api, item, direction, qty) {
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
                let Some(row)=result["rows"].as_array().and_then(|a|a.first()) else {
                    self.notice("Неясный ответ. Проверьте журнал; F9 — повтор того же запроса.",true);return;
                };
                let (Some(before),Some(after))=(row["before"].as_i64(),row["after"].as_i64()) else {
                    self.notice("Нет подтверждённых остатков. Проверьте журнал; F9 — безопасный повтор.",true);return;
                };
                let title=api::txt(&row["title"]);
                let msg=format!("✓ {title}: {before} → {after}");
                self.recent.insert(0,msg.clone());self.recent.truncate(100);
                if self.forget_pending(){self.clear();self.notice(msg,false);}
            }
            Err(e) if e.committed => {
                if self.forget_pending(){self.clear();self.notice(e.to_string(),false);}
            }
            Err(e) if !retry && matches!(e.status,Some(400|401|403|404|422|429)) => {
                if self.forget_pending(){self.notice(e.to_string(),true);}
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
                if !self.menu_focused && self.input.is_empty() && self.chosen.is_none() =>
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
            KeyCode::F(2) => self.operation_mode(Mode::Replenish),
            KeyCode::F(3) => self.operation_mode(Mode::Writeoff),
            KeyCode::F(4) => self.switch(Mode::Favorites),
            KeyCode::F(5) => self.switch(Mode::History),
            KeyCode::F(6) if self.mode.direction().is_some() => {
                // Switching to fast mode never commits the item already displayed.
                self.fast = !self.fast;
                self.clear();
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
                if self.chosen.is_some() {
                    self.chosen = None;
                    self.quantity = "1".into();
                    self.quantity_fresh = true;
                    self.notice("Выбор отменён.", false);
                } else if !self.input.is_empty() {
                    self.input.clear();
                } else if self.mode != Mode::Search {
                    self.switch(Mode::Search);
                } else {
                    self.quit = true;
                }
            }
            KeyCode::Up if self.chosen.is_none() => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down if self.chosen.is_none() => {
                let len = if self.mode == Mode::History {
                    self.journal.len()
                } else {
                    self.rows.len()
                };
                self.selected = (self.selected + 1).min(len.saturating_sub(1));
            }
            KeyCode::PageUp if self.mode == Mode::History => {
                self.history_page = self.history_page.saturating_sub(1).max(1);
                self.load_journal();
            }
            KeyCode::PageDown if self.mode == Mode::History => {
                self.history_page = (self.history_page + 1).min(self.history_last);
                self.load_journal();
            }
            KeyCode::PageUp if self.chosen.is_none() => {
                self.selected = self.selected.saturating_sub(10)
            }
            KeyCode::PageDown if self.chosen.is_none() => {
                self.selected = (self.selected + 10).min(self.rows.len().saturating_sub(1))
            }
            KeyCode::Enter if k.kind == KeyEventKind::Press => {
                if self.chosen.is_some() && self.mode.direction().is_some() {
                    self.submit();
                } else if !self.input.is_empty() {
                    self.search();
                } else if self.chosen.is_none() && self.mode != Mode::History {
                    if let Some(item) = self.rows.get(self.selected).cloned() {
                        self.choose(item, false);
                    }
                }
            }
            KeyCode::Backspace => {
                if self.chosen.is_some() && self.mode.direction().is_some() {
                    self.quantity_fresh = false;
                    self.quantity.pop();
                } else if matches!(self.mode, Mode::Search | Mode::Replenish | Mode::Writeoff) {
                    self.input.pop();
                }
            }
            KeyCode::Char(c)
                if !c.is_control()
                    && !k
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                if self.chosen.is_some() && self.mode.direction().is_some() {
                    if c.is_ascii_digit() && self.quantity.len() < 19 {
                        // First digit replaces default 1, remaining digits append.
                        if self.quantity_fresh {
                            self.quantity.clear();
                            self.quantity_fresh = false;
                        }
                        self.quantity.push(c);
                    }
                } else if self.chosen.is_none()
                    && matches!(self.mode, Mode::Search | Mode::Replenish | Mode::Writeoff)
                    && self.input.chars().count() < 1000
                {
                    self.input.push(c);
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
        let nav = vec![
            "F1  Поиск",
            "F2  Пополнение",
            "F3  Списание",
            "F4  Избранное",
            "F5  История",
        ];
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
    frame.render_widget(Paragraph::new("F1 Поиск F2 + F3 − F4 Избр. F5 Ист. F6 Быстрый\nTab Меню ↑↓ Выбор Enter OK Esc Назад F9 Повтор F12 Сброс F10 Выход").style(Style::default().fg(Color::Gray)),sections[3]);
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
    if let Some(item) = &a.chosen {
        let qty = a.quantity.parse::<i64>().ok();
        let future = qty
            .and_then(|q| {
                item.quantity.and_then(|n| match a.mode.direction() {
                    Some(Direction::Writeoff) => n.checked_sub(q),
                    Some(Direction::Replenish) => n.checked_add(q),
                    None => None,
                })
            })
            .filter(|n| *n >= 0);
        let mut lines = vec![
            Line::styled(&item.title, Style::default().add_modifier(Modifier::BOLD)),
            Line::from(""),
            Line::from(format!(
                "Хранилище: {}",
                if item.place.is_empty() {
                    "—"
                } else {
                    &item.place
                }
            )),
            Line::from(format!("Код: {}", item.code.as_deref().unwrap_or("—"))),
            Line::from(format!(
                "Остаток: {}",
                item.quantity.map(|n| n.to_string()).unwrap_or("—".into())
            )),
        ];
        if a.mode.direction().is_some() {
            lines.extend([
                Line::from(""),
                Line::styled(
                    format!("Количество: [{}█]", a.quantity),
                    Style::default().fg(ACCENT),
                ),
                Line::from(format!(
                    "Будущий остаток: {}",
                    future.map(|n| n.to_string()).unwrap_or("—".into())
                )),
                Line::from("Enter — подтвердить  /  Esc — отменить"),
            ]);
        } else {
            lines.push(Line::from("F2 — пополнить  /  F3 — списать"));
        }
        frame.render_widget(
            Paragraph::new(Text::from(lines))
                .block(block(a.mode.label()))
                .wrap(Wrap { trim: false }),
            main,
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
        vec![Constraint::Length(3), Constraint::Min(4)],
    );
    frame.render_widget(
        Paragraph::new(if a.mode == Mode::Favorites {
            "↑↓ Выберите товар".into()
        } else if a.mode.direction().is_some() {
            format!("Код: {}█", a.input)
        } else {
            format!("Код / название: {}█", a.input)
        })
        .block(block(&title)),
        regions[0],
    );
    let mut table = TableState::default().with_selected(if a.rows.is_empty() {
        None
    } else {
        Some(a.selected)
    });
    let rows = a.rows.iter().map(|i| {
        Row::new(vec![
            i.title.clone(),
            i.quantity.map(|q| q.to_string()).unwrap_or("—".into()),
            i.place.clone(),
        ])
    });
    frame.render_stateful_widget(
        Table::new(
            rows,
            [
                Constraint::Percentage(52),
                Constraint::Length(9),
                Constraint::Min(8),
            ],
        )
        .header(
            Row::new(["Название", "Остаток", "Хранилище"])
                .style(Style::default().fg(ACCENT).add_modifier(Modifier::BOLD)),
        )
        .block(block(" Товары • ↑↓ PgUp/PgDn "))
        .row_highlight_style(if a.menu_focused {
            Style::default()
        } else {
            Style::default().add_modifier(Modifier::REVERSED)
        })
        .highlight_symbol("› "),
        regions[1],
        &mut table,
    );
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
    while !app.quit {
        terminal.draw(|f| draw(f, &app))?;
        match event::read()? {
            Event::Key(k) => {
                let size = terminal.size()?;
                if (size.width >= 80 && size.height >= 24)
                    || k.code == KeyCode::F(10)
                    || (k.code == KeyCode::Char('c') && k.modifiers.contains(KeyModifiers::CONTROL))
                {
                    app.key(k);
                }
            }
            Event::Resize(w, h) if w < 80 || h < 24 => {
                // Do not allow a scan or confirmation while its form is invisible.
                app.clear();
                app.fast = false;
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
        press(&mut a, KeyCode::Char('x'));
        assert!(!a.menu_focused);
        assert_eq!(a.input, "x");
    }
    #[test]
    fn quantity_first_digit_only_replaces_default() {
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
        a.key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        a.key(KeyEvent::new(KeyCode::Char('2'), KeyModifiers::NONE));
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
