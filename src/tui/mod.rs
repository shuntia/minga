//! Terminal UI for the Minga API.

mod fuzzy;
mod screens;
mod state;

use std::io;
use std::time::Duration;

use crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use crossterm::terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::ExecutableCommand;
use tracing::info;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, List, ListItem, Paragraph, Tabs, Wrap};
use ratatui::{Frame, Terminal};
use arboard::Clipboard;
use chrono::Datelike;

use crate::MingaClient;
use state::AppState;

/// Build a ratatui `Line` from `text`, highlighting the characters at
/// `positions` with `match_style`.  The rest uses `base_style`.
fn highlight_line<'a>(
    text: String,
    positions: &[usize],
    base_style: Style,
    match_style: Style,
) -> Line<'a> {
    if positions.is_empty() {
        return Line::from(Span::styled(text, base_style));
    }
    let pos_set: std::collections::HashSet<usize> = positions.iter().copied().collect();
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut buf = String::new();
    let mut in_match = false;
    for (i, c) in text.chars().enumerate() {
        let m = pos_set.contains(&i);
        if m != in_match {
            if !buf.is_empty() {
                let sty = if in_match { match_style } else { base_style };
                spans.push(Span::styled(buf.clone(), sty));
                buf.clear();
            }
            in_match = m;
        }
        buf.push(c);
    }
    if !buf.is_empty() {
        spans.push(Span::styled(buf, if in_match { match_style } else { base_style }));
    }
    Line::from(spans)
}

const TOKEN_SCRIPT: &str = concat!(
    "(()=>{",
      "let k=Object.keys(localStorage).find(k=>k.startsWith('firebase:authUser'));",
      "if(k){",
        "let t=JSON.parse(localStorage[k])?.stsTokenManager?.refreshToken;",
        "if(t){try{copy(t)}catch(_){}console.log('%cRefresh token (copy if needed):','color:lime',t);return}",
      "}",
      "(async()=>{",
        "try{",
          "let db=await new Promise((s,f)=>{let r=indexedDB.open('firebaseLocalStorageDb');r.onsuccess=e=>s(e.target.result);r.onerror=f});",
          "let rows=await new Promise((s,f)=>{let r=db.transaction('firebaseLocalStorage').objectStore('firebaseLocalStorage').getAll();r.onsuccess=e=>s(e.target.result);r.onerror=f});",
          "let t=rows.find(x=>x?.value?.stsTokenManager?.refreshToken)?.value?.stsTokenManager?.refreshToken;",
          "if(t){try{copy(t)}catch(_){}console.log('%cRefresh token (copy if needed):','color:lime',t)}",
          "else{console.log('No token found in localStorage or IndexedDB')}",
        "}catch(e){console.error('Token extraction failed:',e)}",
      "})()",
    "})()"
);

// 0=Login  1=Home  2=Schedule  3=FlexTime  4=HallPass  5=Notifications
const TABS: &[&str] = &["Login", "Home", "Schedule", "FlexTime", "HallPass", "Notifs"];

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    enable_raw_mode()?;
    io::stdout().execute(EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut app = App::new();
    app.try_restore_session();
    let res = app.run(&mut terminal);
    disable_raw_mode()?;
    io::stdout().execute(LeaveAlternateScreen)?;
    res
}

struct App {
    state: AppState,
    client: Option<MingaClient>,
    clipboard: Option<Clipboard>,
    should_quit: bool,
    active_tab: usize,
    input_mode: bool,
    input_buffer: String,
    status_message: String,
}

impl App {
    fn new() -> Self {
        Self {
            state: AppState::new(),
            client: None,
            clipboard: Clipboard::new().ok(),
            should_quit: false,
            active_tab: 0,
            input_mode: false,
            input_buffer: String::new(),
            status_message: "Not connected. Enter refresh token on Login tab → Ctrl+L.".into(),
        }
    }

    // ── Main loop ───────────────────────────────────────────────────

    fn run(&mut self, terminal: &mut Terminal<CrosstermBackend<io::Stdout>>) -> Result<(), Box<dyn std::error::Error>> {
        info!("TUI event loop started");
        while !self.should_quit {
            terminal.draw(|f| self.render(f))?;
            self.handle_events()?;
        }
        Ok(())
    }

    // ── Layout ──────────────────────────────────────────────────────

    fn render(&mut self, f: &mut Frame) {
        let area = f.area();
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(3), Constraint::Min(1), Constraint::Length(3)])
            .split(area);
        self.render_tabs(f, chunks[0]);
        match self.active_tab {
            0 => self.render_login(f, chunks[1]),
            1 => self.render_home(f, chunks[1]),
            2 => self.render_schedule(f, chunks[1]),
            3 => self.render_flextime(f, chunks[1]),
            4 => self.render_hall_pass(f, chunks[1]),
            5 => self.render_notifications(f, chunks[1]),
            _ => {}
        }
        self.render_status(f, chunks[2]);
    }

    fn render_tabs(&self, f: &mut Frame, area: Rect) {
        let titles: Vec<Line> = TABS.iter().enumerate().map(|(i, t)| {
            let style = if i == self.active_tab {
                Style::default().add_modifier(Modifier::BOLD).fg(Color::Yellow)
            } else {
                Style::default().fg(Color::White)
            };
            Line::from(Span::styled(*t, style))
        }).collect();
        f.render_widget(
            Tabs::new(titles).block(Block::default().borders(Borders::ALL).title("Minga")),
            area);
    }

    fn render_status(&self, f: &mut Frame, area: Rect) {
        f.render_widget(
            Paragraph::new(self.status_message.as_str())
                .block(Block::default().borders(Borders::ALL)),
            area);
    }

    // ════════════════════════════════════════════════════════════════
    //  Login tab
    // ════════════════════════════════════════════════════════════════

    fn render_login(&mut self, f: &mut Frame, area: Rect) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(3), Constraint::Length(3), Constraint::Length(3), Constraint::Min(3)])
            .margin(2)
            .split(area);

        let fields = [
            ("Refresh Token", {
                let t = &self.state.refresh_token;
                if t.is_empty() { String::new() }
                else { format!("{}…{}", &t[..8.min(t.len())], &t[t.len().saturating_sub(4)..]) }
            }),
            ("API URL", self.state.api_url.clone()),
            ("Cookies Path", self.state.cookie_path.clone().unwrap_or_default()),
        ];

        for (i, (title, val)) in fields.iter().enumerate() {
            let is_active = self.input_mode && self.state.input_field == i;
            let (style, block_style) = if is_active {
                if self.state.field_edit_mode {
                    (Style::default().fg(Color::Cyan), Style::default().fg(Color::Cyan))
                } else {
                    (Style::default().fg(Color::Yellow), Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD))
                }
            } else {
                (Style::default(), Style::default())
            };
            let display = if is_active && self.state.field_edit_mode { self.input_buffer.clone() } else { val.clone() };
            f.render_widget(
                Paragraph::new(display.as_str())
                    .block(Block::default().title(title.to_string()).borders(Borders::ALL).border_style(block_style))
                    .style(style),
                chunks[i]);
        }

        let hint = if self.state.field_edit_mode {
            "Type value  |  Ctrl+V: paste  |  Enter: confirm  |  Esc: cancel".into()
        } else if self.input_mode {
            "Enter: edit field  |  ↑↓: switch field  |  Esc: cancel".into()
        } else {
            let mut lines: Vec<String> = Vec::new();
            if let Some(ref s) = self.state.login_status {
                if s.contains("failed") || s.contains("error") {
                    lines.push(format!("Error: {}", s));
                    lines.push(self.status_message.clone());
                } else {
                    lines.push(s.clone());
                }
            }
            if lines.is_empty() {
                lines.push(if self.client.is_some() {
                    "Enter: select field  |  Ctrl+L: (re)login".into()
                } else {
                    "Enter: select field  |  Ctrl+L: login".into()
                });
            }
            lines.join("\n")
        };
        let style = if self.state.login_status.as_ref().map_or(false, |s| s.contains("failed") || s.contains("error")) {
            Style::default().fg(Color::Red)
        } else if self.state.login_status.as_ref().map_or(false, |s| s.contains("success")) {
            Style::default().fg(Color::Green)
        } else {
            Style::default().fg(Color::Yellow)
        };
        f.render_widget(Paragraph::new(hint).style(style).wrap(Wrap { trim: false }), chunks[3]);
    }

    // ════════════════════════════════════════════════════════════════
    //  Home tab
    // ════════════════════════════════════════════════════════════════

    fn render_home(&self, f: &mut Frame, area: Rect) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(1), Constraint::Length(3)])
            .split(area);

        if self.state.user_hash.is_empty() {
            f.render_widget(
                Paragraph::new("Not connected.\n\nGo to Login tab and press Ctrl+L.")
                    .block(Block::default().title("Home").borders(Borders::ALL)),
                chunks[0]);
            return;
        }

        // Split into left (profile) and right (quick info)
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
            .split(chunks[0]);

        let profile = format!(
            "Name:   {}\nGrade:  {}\nRole:   {}\nColor:  {}\n\nHash:\n{}",
            self.state.user_name,
            self.state.user_grade,
            self.state.user_role,
            self.state.user_color,
            self.state.user_hash,
        );
        f.render_widget(
            Paragraph::new(profile)
                .block(Block::default().title("Profile").borders(Borders::ALL)),
            cols[0]);

        // Find today's registration if any
        let today_reg = if !self.state.flex_periods.is_empty() && self.state.registration_count > 0 {
            format!("FlexTime reg: {} period(s)", self.state.registration_count)
        } else if self.state.registration_count > 0 {
            format!("FlexTime reg: {} period(s)", self.state.registration_count)
        } else {
            "FlexTime: no registration".into()
        };

        // Find next class today
        let now_time = chrono::Local::now().format("%H:%M:%S").to_string();
        let next_class = self.state.schedule_items.iter()
            .find(|s| s.end_time.as_str() >= now_time.as_str())
            .map(|s| format!("{}\n{} {} – {}", s.class_name, s.period, s.start_time, s.end_time))
            .unwrap_or_else(|| "No upcoming classes today".into());

        let info = format!(
            "Minga:  {}\nStat:   {}\nNotifs: {}\n\n{}\n\nNext class:\n{}",
            self.state.minga_name,
            self.state.student_stat,
            self.state.notifications.len(),
            today_reg,
            next_class,
        );
        f.render_widget(
            Paragraph::new(info)
                .block(Block::default().title("Info").borders(Borders::ALL)),
            cols[1]);

        f.render_widget(
            Paragraph::new("Enter: refresh stats  |  r: reload registrations")
                .style(Style::default().fg(Color::DarkGray)),
            chunks[1]);
    }

    // ════════════════════════════════════════════════════════════════
    //  Schedule tab
    // ════════════════════════════════════════════════════════════════

    fn render_schedule(&self, f: &mut Frame, area: Rect) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(1), Constraint::Length(3)])
            .split(area);

        let title = format!("Schedule — {}", self.state.schedule_date.format("%a %b %-d, %Y"));

        if self.state.schedule_items.is_empty() {
            f.render_widget(
                Paragraph::new("No classes loaded.\n\nPress r to load today's schedule.")
                    .block(Block::default().title(title).borders(Borders::ALL)),
                chunks[0]);
        } else {
            // Sort by start time
            let mut items: Vec<&crate::pb::student_schedule::ScheduleItem> =
                self.state.schedule_items.iter().collect();
            items.sort_by(|a, b| a.start_time.cmp(&b.start_time));

            let now_time = chrono::Local::now().format("%H:%M:%S").to_string();
            let list: Vec<ListItem> = items.iter().enumerate().map(|(i, s)| {
                let is_current = s.start_time.as_str() <= now_time.as_str()
                    && s.end_time.as_str() >= now_time.as_str();
                let prefix = if i == self.state.selected_index { "▸ " }
                             else if is_current { "► " }
                             else { "  " };
                let style = if i == self.state.selected_index {
                    Style::default().fg(Color::Yellow)
                } else if is_current {
                    Style::default().fg(Color::Green).add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                };
                ListItem::new(format!(
                    "{}{}–{}  {:20}  {}  {}",
                    prefix, s.start_time, s.end_time, s.class_name, s.period, s.teacher
                )).style(style)
            }).collect();
            f.render_widget(
                List::new(list).block(Block::default().title(title).borders(Borders::ALL)),
                chunks[0]);
        }
        f.render_widget(
            Paragraph::new("r: today  |  ←/→: prev/next day  |  ↑↓/j/k: scroll  |  Tab/Shift+Tab: switch tabs")
                .style(Style::default().fg(Color::DarkGray)),
            chunks[1]);
    }

    // ════════════════════════════════════════════════════════════════
    //  FlexTime tab
    // ════════════════════════════════════════════════════════════════

    fn render_flextime(&mut self, f: &mut Frame, area: Rect) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(1), Constraint::Length(3)])
            .split(area);

        if !self.state.flex_activities.is_empty() {
            self.render_flex_activities(f, chunks[0]);
            f.render_widget(
                Paragraph::new("↑↓: select  |  Enter/u: sign up  |  Esc: back to periods  |  r: refresh")
                    .style(Style::default().fg(Color::DarkGray)),
                chunks[1]);
        } else {
            self.render_flex_periods(f, chunks[0]);
            f.render_widget(
                Paragraph::new("↑↓: select  |  Enter: load activities  |  r: load periods")
                    .style(Style::default().fg(Color::DarkGray)),
                chunks[1]);
        }
    }

    fn render_flex_periods(&self, f: &mut Frame, area: Rect) {
        let title = self.filter_title("FlexTime — Periods");
        if self.state.flex_periods.is_empty() {
            f.render_widget(
                Paragraph::new("No flex periods loaded.\n\nPress r to load, / to filter.")
                    .block(Block::default().title(title).borders(Borders::ALL)),
                area);
            return;
        }
        let matches = fuzzy::filter(
            &self.state.flex_periods,
            &self.state.filter,
            |p| p.name.as_str(),
        );
        let items: Vec<ListItem> = matches.iter().enumerate().map(|(vi, (_, pos, oi))| {
            let p = &self.state.flex_periods[*oi];
            let selected = vi == self.state.selected_index;
            let base = if selected { Style::default().fg(Color::Yellow) } else { Style::default() };
            let hi   = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
            let date = p.date.as_ref().map(|d| format!("{}-{:02}-{:02}", d.year, d.month, d.day)).unwrap_or_default();
            let prefix = if selected { "▸ " } else { "  " };
            let suffix = format!(" | {} | {}–{}", date, p.start_time, p.end_time);
            // Highlight in the name, then append suffix unstyled
            let mut line = highlight_line(format!("{}{}", prefix, p.name), pos, base, hi);
            line.spans.push(Span::styled(suffix, base));
            ListItem::new(line)
        }).collect();
        f.render_widget(
            List::new(items).block(Block::default().title(title).borders(Borders::ALL)),
            area);
    }

    fn render_flex_activities(&self, f: &mut Frame, area: Rect) {
        let period_name = self.state.flex_periods.iter()
            .find(|p| Some(p.id) == self.state.flex_period_id)
            .map(|p| p.name.as_str()).unwrap_or("?");
        let base_title = format!("FlexTime — {} Activities", period_name);
        let title = self.filter_title(&base_title);

        // Build search text per activity: "name room description"
        let clean = |s: &str| -> String {
            s.chars().map(|c| if c.is_control() { ' ' } else { c })
             .collect::<String>()
             .split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let search_texts: Vec<String> = self.state.flex_activities.iter().map(|inst| {
            let act = inst.activity.as_ref();
            let name = clean(act.map(|a| a.name.as_str()).unwrap_or(""));
            let room = clean(act.map(|a| a.room.as_str()).unwrap_or(""));
            let desc = clean(act.map(|a| a.description.as_str()).unwrap_or(""));
            if room.is_empty() { format!("{} {}", name, desc) } else { format!("{} {} {}", name, room, desc) }
        }).collect();

        let matches = fuzzy::filter(
            &search_texts,
            &self.state.filter,
            |s| s.as_str(),
        );

        let items: Vec<ListItem> = matches.iter().enumerate().map(|(vi, (_, pos, oi))| {
            let inst = &self.state.flex_activities[*oi];
            let selected = vi == self.state.selected_index;
            let base = if selected { Style::default().fg(Color::Yellow) } else { Style::default() };
            let hi   = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
            let act  = inst.activity.as_ref();
            let name = clean(act.map(|a| a.name.as_str()).unwrap_or("?"));
            let room = clean(act.map(|a| a.room.as_str()).unwrap_or(""));
            let cap  = act.map(|a| a.capacity).unwrap_or(0);
            let reg  = act.map(|a| a.registered_count).unwrap_or(0);
            let desc = clean(act.map(|a| a.description.as_str()).unwrap_or(""));
            let prefix = if selected { "▸ " } else { "  " };
            // Highlight matches in the search text, but render the clean display text
            let display = if room.is_empty() {
                format!("{}{} ({}/{})", prefix, name, reg, cap)
            } else {
                format!("{}{} [{}] ({}/{}) {}", prefix, name, room, reg, cap,
                    desc.chars().take(50).collect::<String>())
            };
            // Re-compute match positions against the display string for highlighting
            let display_pos: Vec<usize> = {
                let display_lc: Vec<char> = display.to_lowercase().chars().collect();
                let query_chars: Vec<char> = self.state.filter.to_lowercase().chars().collect();
                let mut qi = 0;
                let mut out = Vec::new();
                for (i, c) in display_lc.iter().enumerate() {
                    if qi < query_chars.len() && *c == query_chars[qi] { out.push(i); qi += 1; }
                }
                let _ = pos; // original positions were on search_text, not display
                out
            };
            ListItem::new(highlight_line(display, &display_pos, base, hi))
        }).collect();

        f.render_widget(
            List::new(items).block(Block::default().title(title).borders(Borders::ALL)),
            area);
    }

    // ════════════════════════════════════════════════════════════════
    //  HallPass tab
    // ════════════════════════════════════════════════════════════════

    fn render_hall_pass(&mut self, f: &mut Frame, area: Rect) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(1), Constraint::Length(3)])
            .split(area);

        if self.state.hall_pass_selecting_grantor {
            let type_name = self.state.hall_pass_selected_type.as_ref().map(|t| t.name.as_str()).unwrap_or("?");
            {
                let base_title = format!("HallPass — {} — Pick Teacher", type_name);
                let title = self.filter_title(&base_title);
                if self.state.hall_pass_grantors.is_empty() {
                    f.render_widget(
                        Paragraph::new("Loading teachers…")
                            .block(Block::default().title(title).borders(Borders::ALL)),
                        chunks[0]);
                } else {
                    let full_names: Vec<String> = self.state.hall_pass_grantors.iter()
                        .map(|g| format!("{} {}", g.first_name, g.last_name))
                        .collect();
                    let matches = fuzzy::filter(&full_names, &self.state.filter, |s| s.as_str());
                    let items: Vec<ListItem> = matches.iter().enumerate().map(|(vi, (_, pos, oi))| {
                        let selected = vi == self.state.selected_index;
                        let base = if selected { Style::default().fg(Color::Yellow) } else { Style::default() };
                        let hi   = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
                        let prefix = if selected { "▸ " } else { "  " };
                        ListItem::new(highlight_line(format!("{}{}", prefix, &full_names[*oi]), pos, base, hi))
                    }).collect();
                    f.render_widget(List::new(items).block(Block::default().title(title).borders(Borders::ALL)), chunks[0]);
                }
            }
            f.render_widget(
                Paragraph::new("↑↓: select  |  Enter: create pass  |  Esc: back")
                    .style(Style::default().fg(Color::DarkGray)),
                chunks[1]);
        } else {
            let inner = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(55), Constraint::Percentage(45)])
                .split(chunks[0]);

            {
                let title = self.filter_title("HallPass — Types");
                if self.state.hall_pass_types.is_empty() {
                    f.render_widget(
                        Paragraph::new("No pass types.\n\nPress r to load, / to filter.")
                            .block(Block::default().title(title).borders(Borders::ALL)),
                        inner[0]);
                } else {
                    let matches = fuzzy::filter(&self.state.hall_pass_types, &self.state.filter, |t| t.name.as_str());
                    let items: Vec<ListItem> = matches.iter().enumerate().map(|(vi, (_, pos, oi))| {
                        let t = &self.state.hall_pass_types[*oi];
                        let selected = vi == self.state.selected_index;
                        let base = if selected { Style::default().fg(Color::Yellow) } else { Style::default() };
                        let hi   = Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD);
                        let prefix = if selected { "▸ " } else { "  " };
                        let suffix = format!(" ({}min)", t.duration_minutes);
                        let mut line = highlight_line(format!("{}{}", prefix, t.name), pos, base, hi);
                        line.spans.push(Span::styled(suffix, base));
                        ListItem::new(line)
                    }).collect();
                    f.render_widget(List::new(items).block(Block::default().title(title).borders(Borders::ALL)), inner[0]);
                }
            }

            if self.state.hall_pass_active.is_empty() {
                f.render_widget(
                    Paragraph::new("No active passes.\n\nPress a to check.")
                        .block(Block::default().title("Active Passes").borders(Borders::ALL)),
                    inner[1]);
            } else {
                let items: Vec<ListItem> = self.state.hall_pass_active.iter().map(|p| {
                    ListItem::new(format!("{} | {}–{}", p.type_name, p.start_time, p.end_time))
                }).collect();
                f.render_widget(
                    List::new(items).block(Block::default().title("Active Passes").borders(Borders::ALL)),
                    inner[1]);
            }

            f.render_widget(
                Paragraph::new("↑↓: select  |  Enter: create pass  |  r: reload types  |  a: active passes")
                    .style(Style::default().fg(Color::DarkGray)),
                chunks[1]);
        }
    }

    // ════════════════════════════════════════════════════════════════
    //  Notifications tab
    // ════════════════════════════════════════════════════════════════

    fn render_notifications(&self, f: &mut Frame, area: Rect) {
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Min(1), Constraint::Length(3)])
            .split(area);

        let notif_title = self.filter_title("Notifications");
        if self.state.notifications.is_empty() {
            f.render_widget(
                Paragraph::new("No notifications.\n\nPress r to load, / to filter.")
                    .block(Block::default().title(notif_title).borders(Borders::ALL)),
                chunks[0]);
        } else {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(40), Constraint::Percentage(60)])
                .split(chunks[0]);

            let matches = fuzzy::filter(
                &self.state.notifications,
                &self.state.filter,
                |n| n.title.as_str(),
            );
            let items: Vec<ListItem> = matches.iter().enumerate().map(|(vi, (_, pos, oi))| {
                let n = &self.state.notifications[*oi];
                let selected = vi == self.state.selected_index;
                let (base, hi) = if n.viewed == 0 {
                    (Style::default().fg(Color::Cyan).add_modifier(Modifier::BOLD),
                     Style::default().fg(Color::Yellow).add_modifier(Modifier::BOLD))
                } else if selected {
                    (Style::default().fg(Color::Yellow), Style::default().fg(Color::Cyan))
                } else {
                    (Style::default().fg(Color::DarkGray), Style::default().fg(Color::Cyan))
                };
                let dot    = if n.viewed == 0 { "● " } else { "  " };
                let prefix = if selected { "▸ " } else { "  " };
                ListItem::new(highlight_line(format!("{}{}{}", prefix, dot, n.title), pos, base, hi))
            }).collect();
            f.render_widget(
                List::new(items).block(Block::default().title(notif_title).borders(Borders::ALL)),
                cols[0]);

            // Show detail for the selected item in the filtered list
            let selected_orig = matches.get(self.state.selected_index).map(|(_, _, oi)| *oi);
            if let Some(n) = selected_orig.and_then(|oi| self.state.notifications.get(oi)) {
                let ts = if n.created_ms > 0 {
                    let secs = n.created_ms / 1000;
                    chrono::DateTime::from_timestamp(secs, 0)
                        .map(|dt: chrono::DateTime<chrono::Utc>| {
                            dt.with_timezone(&chrono::Local).format("%b %-d %H:%M").to_string()
                        })
                        .unwrap_or_default()
                } else { String::new() };
                let detail = format!("{}\n\n{}\n\n{}", n.title, ts, n.body);
                f.render_widget(
                    Paragraph::new(detail)
                        .wrap(Wrap { trim: false })
                        .block(Block::default().title("Detail").borders(Borders::ALL)),
                    cols[1]);
            }
        }
        f.render_widget(
            Paragraph::new("↑↓: select  |  r: refresh  |  m: mark all viewed")
                .style(Style::default().fg(Color::DarkGray)),
            chunks[1]);
    }

    // ════════════════════════════════════════════════════════════════
    //  Event handling
    // ════════════════════════════════════════════════════════════════

    fn handle_events(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        if event::poll(Duration::from_millis(250))? {
            if let Event::Key(key) = event::read()? {
                if key.kind != KeyEventKind::Press { return Ok(()); }

                let is_ctrl = key.modifiers.contains(KeyModifiers::CONTROL);

                match key.code {
                    // ── Fuzzy filter mode ──────────────────────────────────────
                    // Active on list tabs (2–5) when filter_active is true.
                    // Esc clears the filter and exits filter mode.
                    KeyCode::Esc if self.state.filter_active => {
                        self.state.filter.clear();
                        self.state.filter_active = false;
                        self.state.selected_index = 0;
                    }
                    KeyCode::Backspace if self.state.filter_active => {
                        self.state.filter.pop();
                        self.state.selected_index = 0;
                    }
                    KeyCode::Char(c) if self.state.filter_active && !is_ctrl => {
                        self.state.filter.push(c);
                        self.state.selected_index = 0;
                    }
                    // Enter in filter mode delegates to normal action (sign-up, etc.)
                    KeyCode::Enter if self.state.filter_active => {
                        self.handle_tab_enter();
                    }
                    // Up/Down in filter mode navigate the filtered list
                    KeyCode::Up | KeyCode::Char('k') if self.state.filter_active => {
                        if self.state.selected_index > 0 { self.state.selected_index -= 1; }
                    }
                    KeyCode::Down | KeyCode::Char('j') if self.state.filter_active => {
                        self.state.selected_index += 1; // renderer clamps to visible count
                    }

                    // ── Normal mode ────────────────────────────────────────────
                    KeyCode::Char('q') if !self.input_mode => self.should_quit = true,

                    KeyCode::Esc | KeyCode::Char('q') if self.input_mode => {
                        self.input_mode = false;
                        self.state.field_edit_mode = false;
                        self.input_buffer.clear();
                    }

                    // HallPass grantor sub-view: Esc goes back to type list
                    KeyCode::Esc if self.active_tab == 4 && self.state.hall_pass_selecting_grantor => {
                        self.state.hall_pass_selecting_grantor = false;
                        self.state.hall_pass_selected_type = None;
                        self.state.selected_index = 0;
                    }

                    // FlexTime activity sub-view: Esc goes back to period list
                    KeyCode::Esc if self.active_tab == 3 && !self.state.flex_activities.is_empty() => {
                        self.state.flex_activities.clear();
                        self.state.selected_index = 0;
                    }

                    // '/' activates fuzzy filter on list tabs
                    KeyCode::Char('/') if !self.input_mode && self.active_tab >= 2 => {
                        self.state.filter.clear();
                        self.state.filter_active = true;
                        self.state.selected_index = 0;
                    }

                    // Tab / Shift+Tab always cycle through tabs.
                    // Left / Right are reserved for per-tab navigation (e.g. schedule
                    // date) on tabs that use them; they only switch tabs on tabs that
                    // don't bind them.
                    KeyCode::Tab if !self.input_mode => {
                        self.active_tab = (self.active_tab + 1) % TABS.len();
                        self.clear_filter();
                    }
                    KeyCode::BackTab if !self.input_mode => {
                        self.active_tab = (self.active_tab + TABS.len() - 1) % TABS.len();
                        self.clear_filter();
                    }
                    KeyCode::Right if !self.input_mode && self.active_tab != 2 => {
                        self.active_tab = (self.active_tab + 1) % TABS.len();
                        self.clear_filter();
                    }
                    KeyCode::Left if !self.input_mode && self.active_tab != 2 => {
                        self.active_tab = (self.active_tab + TABS.len() - 1) % TABS.len();
                        self.clear_filter();
                    }

                    // Ctrl+V paste in edit mode
                    KeyCode::Char('v') if is_ctrl && self.input_mode && self.state.field_edit_mode => {
                        self.paste_from_clipboard();
                    }
                    KeyCode::Char(c) if self.input_mode && self.state.field_edit_mode => self.input_buffer.push(c),
                    KeyCode::Backspace if self.input_mode && self.state.field_edit_mode => { self.input_buffer.pop(); }

                    // Login field navigation
                    KeyCode::Up if self.input_mode && !self.state.field_edit_mode && self.active_tab == 0 => {
                        self.state.input_field = if self.state.input_field == 0 { 2 } else { self.state.input_field - 1 };
                    }
                    KeyCode::Down if self.input_mode && !self.state.field_edit_mode && self.active_tab == 0 => {
                        self.state.input_field = (self.state.input_field + 1) % 3;
                    }

                    KeyCode::Char('l') | KeyCode::Char('L') if is_ctrl => self.perform_login(),

                    KeyCode::Enter => {
                        if self.input_mode && self.state.field_edit_mode {
                            self.commit_login_field();
                        } else if self.input_mode {
                            self.handle_tab_enter();
                        } else {
                            self.handle_tab_enter();
                        }
                    }

                    _ if !self.input_mode => self.handle_tab_key(key.code),
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn handle_tab_enter(&mut self) {
        match self.active_tab {
            0 => {
                if self.state.field_edit_mode { /* already editing */ }
                else if self.input_mode {
                    self.state.field_edit_mode = true;
                    self.input_buffer = match self.state.input_field {
                        0 => self.state.refresh_token.clone(),
                        1 => self.state.api_url.clone(),
                        _ => self.state.cookie_path.clone().unwrap_or_default(),
                    };
                } else {
                    self.input_mode = true;
                    self.state.field_edit_mode = false;
                    self.state.input_field = 0;
                }
            }
            1 => self.refresh_home_stats(),
            2 => {} // schedule: Enter does nothing (read-only)
            3 => {
                if self.state.flex_activities.is_empty() {
                    // Resolve selected period through filter
                    let real_idx = self.filtered_real_index_periods();
                    if let Some(idx) = real_idx {
                        self.state.selected_index = idx; // point at real item before loading
                        self.load_flex_activities();
                    } else {
                        self.load_flex_activities();
                    }
                } else {
                    self.register_for_activity();
                }
            }
            4 => {
                if self.state.hall_pass_selecting_grantor {
                    self.create_hall_pass_with_grantor();
                } else {
                    // Resolve selected type through filter
                    let real_idx = self.filtered_real_index_hp_types();
                    if let Some(idx) = real_idx {
                        if let Some(t) = self.state.hall_pass_types.get(idx).cloned() {
                            self.state.hall_pass_selected_type = Some(t);
                            self.state.hall_pass_selecting_grantor = true;
                            self.clear_filter();
                            if self.state.hall_pass_grantors.is_empty() {
                                self.load_hall_pass_grantors();
                            }
                        }
                    }
                }
            }
            5 => {} // notifications: Enter does nothing (read-only detail)
            _ => {}
        }
    }

    fn handle_tab_key(&mut self, key: KeyCode) {
        match self.active_tab {
            0 => match key {
                KeyCode::Up   => { self.state.input_field = if self.state.input_field == 0 { 2 } else { self.state.input_field - 1 }; }
                KeyCode::Down => { self.state.input_field = (self.state.input_field + 1) % 3; }
                _ => {}
            },
            1 => match key {
                KeyCode::Char('r') => self.load_my_registrations(),
                _ => {}
            },
            2 => {
                let n = self.state.schedule_items.len();
                match key {
                    KeyCode::Up | KeyCode::Char('k') => { if self.state.selected_index > 0 { self.state.selected_index -= 1; } }
                    KeyCode::Down | KeyCode::Char('j') => { if self.state.selected_index + 1 < n { self.state.selected_index += 1; } }
                    KeyCode::Char('r') => {
                        self.state.schedule_date = chrono::Local::now().date_naive();
                        self.load_schedule();
                    }
                    KeyCode::Left | KeyCode::Char('h') => {
                        self.state.schedule_date -= chrono::Duration::days(1);
                        self.load_schedule();
                    }
                    KeyCode::Right | KeyCode::Char('l') => {
                        self.state.schedule_date += chrono::Duration::days(1);
                        self.load_schedule();
                    }
                    _ => {}
                }
            },
            3 => {
                let n = if self.state.flex_activities.is_empty() { self.state.flex_periods.len() } else { self.state.flex_activities.len() };
                match key {
                    KeyCode::Up | KeyCode::Char('k')   => { if self.state.selected_index > 0 { self.state.selected_index -= 1; } }
                    KeyCode::Down | KeyCode::Char('j') => { if self.state.selected_index + 1 < n { self.state.selected_index += 1; } }
                    KeyCode::Char('r') => {
                        if self.state.flex_activities.is_empty() { self.load_flex_periods(); }
                        else { self.load_flex_activities(); }
                    }
                    KeyCode::Char('u') => self.register_for_activity(),
                    _ => {}
                }
            },
            4 => {
                let in_grantor = self.state.hall_pass_selecting_grantor;
                let n = if in_grantor { self.state.hall_pass_grantors.len() } else { self.state.hall_pass_types.len() };
                match key {
                    KeyCode::Up | KeyCode::Char('k')   => { if self.state.selected_index > 0 { self.state.selected_index -= 1; } }
                    KeyCode::Down | KeyCode::Char('j') => { if self.state.selected_index + 1 < n { self.state.selected_index += 1; } }
                    KeyCode::Char('r') if !in_grantor  => self.load_hall_pass_types(),
                    KeyCode::Char('a') if !in_grantor  => self.load_active_hall_passes(),
                    _ => {}
                }
            },
            5 => {
                let n = self.state.notifications.len();
                match key {
                    KeyCode::Up | KeyCode::Char('k')   => { if self.state.selected_index > 0 { self.state.selected_index -= 1; } }
                    KeyCode::Down | KeyCode::Char('j') => { if self.state.selected_index + 1 < n { self.state.selected_index += 1; } }
                    KeyCode::Char('r') => self.load_notifications(),
                    KeyCode::Char('m') => self.mark_notifications_viewed(),
                    _ => {}
                }
            },
            _ => {}
        }
    }

    // ════════════════════════════════════════════════════════════════
    //  Input helpers
    // ════════════════════════════════════════════════════════════════

    fn filter_title(&self, base: &str) -> String {
        if self.state.filter.is_empty() {
            format!("{} — /: filter", base)
        } else {
            format!("{} — filter: \"{}\" (Esc: clear)", base, self.state.filter)
        }
    }

    fn clear_filter(&mut self) {
        self.state.filter.clear();
        self.state.filter_active = false;
        self.state.selected_index = 0;
    }

    /// Resolve `selected_index` in the filtered flex-period list → real index.
    fn filtered_real_index_periods(&self) -> Option<usize> {
        let matches = fuzzy::filter(&self.state.flex_periods, &self.state.filter, |p| p.name.as_str());
        matches.get(self.state.selected_index).map(|(_, _, oi)| *oi)
    }

    /// Resolve `selected_index` in the filtered activities list → real index.
    fn filtered_real_index_activities(&self) -> Option<usize> {
        let search_texts: Vec<String> = self.state.flex_activities.iter().map(|inst| {
            let clean = |s: &str| s.chars().map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
            let act = inst.activity.as_ref();
            let n = clean(act.map(|a| a.name.as_str()).unwrap_or(""));
            let r = clean(act.map(|a| a.room.as_str()).unwrap_or(""));
            let d = clean(act.map(|a| a.description.as_str()).unwrap_or(""));
            format!("{} {} {}", n, r, d)
        }).collect();
        let matches = fuzzy::filter(&search_texts, &self.state.filter, |s| s.as_str());
        matches.get(self.state.selected_index).map(|(_, _, oi)| *oi)
    }

    /// Resolve `selected_index` in the filtered hall-pass types list → real index.
    fn filtered_real_index_hp_types(&self) -> Option<usize> {
        let matches = fuzzy::filter(&self.state.hall_pass_types, &self.state.filter, |t| t.name.as_str());
        matches.get(self.state.selected_index).map(|(_, _, oi)| *oi)
    }

    /// Resolve `selected_index` in the filtered grantors list → real index.
    fn filtered_real_index_grantors(&self) -> Option<usize> {
        let full_names: Vec<String> = self.state.hall_pass_grantors.iter()
            .map(|g| format!("{} {}", g.first_name, g.last_name)).collect();
        let matches = fuzzy::filter(&full_names, &self.state.filter, |s| s.as_str());
        matches.get(self.state.selected_index).map(|(_, _, oi)| *oi)
    }

    fn commit_login_field(&mut self) {
        let val = self.input_buffer.trim().to_string();
        self.input_buffer.clear();
        self.input_mode = false;
        self.state.field_edit_mode = false;
        match self.state.input_field {
            0 => self.state.refresh_token = val,
            1 => self.state.api_url = if val.is_empty() { "https://api.us.minga.io".into() } else { val },
            2 => self.state.cookie_path = if val.is_empty() { None } else { Some(val) },
            _ => {}
        }
    }

    fn paste_from_clipboard(&mut self) {
        if self.clipboard.is_none() { self.clipboard = Clipboard::new().ok(); }
        match self.clipboard.as_mut() {
            Some(clip) => match clip.get_text() {
                Ok(text) => {
                    let filtered: String = text.chars().filter(|c| !c.is_control()).collect();
                    self.input_buffer.push_str(&filtered);
                }
                Err(e) => self.status_message = format!("Paste failed: {}", e),
            },
            None => self.status_message = "Clipboard unavailable".into(),
        }
    }

    fn copy_script_to_clipboard(&mut self) {
        if self.clipboard.is_none() { self.clipboard = Clipboard::new().ok(); }
        match self.clipboard.as_mut() {
            Some(clip) => {
                if clip.set_text(TOKEN_SCRIPT).is_ok() {
                    self.status_message = "Script copied to clipboard! Paste into Inspect > Console on app.minga.io".into();
                } else {
                    self.status_message = "Clipboard write failed".into();
                }
            }
            None => self.status_message = "Clipboard unavailable — paste script manually into console".into(),
        }
    }

    // ════════════════════════════════════════════════════════════════
    //  Session persistence
    // ════════════════════════════════════════════════════════════════

    fn save_session(&self) {
        let session = crate::session::Session {
            refresh_token: self.state.refresh_token.clone(),
            id_token: String::new(),
            expires_at: None,
            person_hash: self.state.user_hash.clone(),
            person_name: self.state.user_name.clone(),
            minga_hash: self.state.minga_hash.clone(),
            minga_name: self.state.minga_name.clone(),
            api_url: self.state.api_url.clone(),
        };
        if let Err(e) = session.save() {
            tracing::warn!("Failed to save session: {}", e);
        }
    }

    fn try_restore_session(&mut self) {
        let session = match crate::session::Session::load() {
            Some(s) if s.has_refresh_token() => s,
            _ => return,
        };
        self.state.refresh_token = session.refresh_token.clone();
        self.state.api_url = if session.api_url.is_empty() {
            "https://api.us.minga.io".into()
        } else {
            session.api_url.clone()
        };
        if !session.person_hash.is_empty() {
            self.state.user_name = session.person_name.clone();
            self.state.minga_hash = session.minga_hash.clone();
            self.state.minga_name = session.minga_name.clone();
            self.status_message = format!("Resuming session for {}…", session.person_name);
            // Re-authenticate immediately so the client is ready
            self.perform_login();
        }
    }

    // ════════════════════════════════════════════════════════════════
    //  Login
    // ════════════════════════════════════════════════════════════════

    fn perform_login(&mut self) {
        info!("TUI login");
        let mut cfg = crate::MingaConfig::new(&self.state.api_url);
        if let Some(ref p) = self.state.cookie_path { cfg = cfg.with_cookies(p.clone()); }
        let client = crate::MingaClient::from_config(&cfg);
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(async {
            let fb = client.login_with_refresh_token(&self.state.refresh_token).await?;
            let v  = client.validate().await?;
            Ok::<_, crate::Error>((fb, v))
        }) {
            Ok((_fb, v)) => {
                self.state.user_hash = v.custom_auth_token.clone();
                self.state.user_name = v.person_info.as_ref().map(|p| p.name.clone()).unwrap_or_default();
                self.state.login_status = Some("Login successful!".into());
                self.status_message = format!("Logged in as {}", self.state.user_name);
                self.client = Some(client);
                self.reload_minga();
                self.load_person_profile();
                self.load_my_registrations();
                self.load_schedule();
                self.load_notifications();
                self.save_session();
                self.active_tab = 1;
            }
            Err(e) => {
                self.state.login_status = Some(format!("Login failed: {}", e));
                self.status_message = format!("Login failed: {}", e);
                self.copy_script_to_clipboard();
            }
        }
    }

    // ════════════════════════════════════════════════════════════════
    //  Data loading helpers
    // ════════════════════════════════════════════════════════════════

    fn reload_minga(&mut self) {
        let client = match &self.client { Some(c) => c, None => return };
        let rt = tokio::runtime::Runtime::new().unwrap();
        if let Ok(resp) = rt.block_on(client.on_startup()) {
            if let Some(minga) = resp.minga_list.and_then(|ml| ml.items.into_iter().next()) {
                self.state.minga_hash = minga.hash;
                self.state.minga_name = minga.name;
            }
        }
    }

    fn load_person_profile(&mut self) {
        let uid = self.state.user_hash.clone();
        if uid.is_empty() { return; }
        let client = match &self.client { Some(c) => c, None => return };
        let rt = tokio::runtime::Runtime::new().unwrap();
        if let Ok(resp) = rt.block_on(client.read_person_detail(&uid)) {
            if let Some(p) = resp.person {
                self.state.user_role  = p.account_role_type;
                self.state.user_color = p.color;
                if let Some(v) = p.view {
                    self.state.user_grade = v.grade;
                }
            }
        }
    }

    fn load_schedule(&mut self) {
        let uid = self.state.user_hash.clone();
        if uid.is_empty() { return; }
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let d = self.state.schedule_date;
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.get_student_schedule(&uid, d.year(), d.month() as i32, d.day() as i32)) {
            Ok(resp) => {
                self.state.schedule_items = resp.items;
                self.state.selected_index = 0;
                self.status_message = format!("Schedule: {} classes on {}", self.state.schedule_items.len(), d);
            }
            Err(e) => self.status_message = format!("Schedule error: {}", e),
        }
    }

    fn load_notifications(&mut self) {
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.get_notifications(25)) {
            Ok(resp) => {
                self.state.notifications = resp.items.into_iter()
                    .filter_map(|env| env.notification)
                    .collect();
                self.state.selected_index = 0;
                self.status_message = format!("Loaded {} notifications", self.state.notifications.len());
            }
            Err(e) => self.status_message = format!("Notifications error: {}", e),
        }
    }

    fn mark_notifications_viewed(&mut self) {
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.mark_all_viewed()) {
            Ok(resp) => {
                for n in &mut self.state.notifications { n.viewed = 1; }
                self.status_message = format!("Marked {} notifications viewed", resp.count);
            }
            Err(e) => self.status_message = format!("Mark viewed error: {}", e),
        }
    }

    fn refresh_home_stats(&mut self) {
        let uid = self.state.user_hash.clone();
        if uid.is_empty() { self.status_message = "Not logged in".into(); return; }
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let rt = tokio::runtime::Runtime::new().unwrap();
        // GetStatsForStudent — parse field 1 varint from raw response
        match rt.block_on(client.call("MingaManager", "GetStatsForStudent", &{
            use prost::Message;
            crate::pb::ReadPersonDetailRequest { person_hash: uid, include_details: 0 }.encode_to_vec()
        })) {
            Ok(data) => {
                if data.len() >= 2 && data[0] == 0x08 {
                    let mut val = 0i64; let mut shift = 0;
                    for b in &data[1..] {
                        val |= ((b & 0x7F) as i64) << shift; shift += 7;
                        if b & 0x80 == 0 { break; }
                    }
                    self.state.student_stat = val;
                }
                self.status_message = format!("Stats refreshed ({})", self.state.student_stat);
            }
            Err(e) => self.status_message = format!("Stats error: {}", e),
        }
    }

    fn load_my_registrations(&mut self) {
        let uid = self.state.user_hash.clone();
        if uid.is_empty() { return; }
        let client = match &self.client { Some(c) => c, None => return };
        let now = chrono::Local::now();
        let secs = (now.format("%H").to_string().parse::<i32>().unwrap_or(0) * 3600
            + now.format("%M").to_string().parse::<i32>().unwrap_or(0) * 60
            + now.format("%S").to_string().parse::<i32>().unwrap_or(0)) as i32;
        let ts = crate::pb::flex_time::FlexTimestamp {
            year: now.format("%Y").to_string().parse().unwrap_or(2026),
            month: now.format("%m").to_string().parse().unwrap_or(1),
            day: now.format("%d").to_string().parse().unwrap_or(1),
            extra: secs,
        };
        let rt = tokio::runtime::Runtime::new().unwrap();
        if let Ok(data) = rt.block_on(client.get_my_registrations(ts, &uid)) {
            self.state.registration_count = data.iter().filter(|&&b| b == 0x0a).count();
        }
    }

    fn load_flex_periods(&mut self) {
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let now = chrono::Local::now();
        let mk_ts = |d: chrono::DateTime<chrono::Local>| crate::pb::flex_time::FlexTimestamp {
            year: d.format("%Y").to_string().parse().unwrap_or(2026),
            month: d.format("%m").to_string().parse().unwrap_or(1),
            day: d.format("%d").to_string().parse().unwrap_or(1),
            extra: 1,
        };
        let start = mk_ts(now);
        let end   = mk_ts(now + chrono::Duration::days(60));
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.list_minimal_flex_periods(start, end)) {
            Ok(resp) => {
                self.state.flex_periods = resp.periods;
                self.state.selected_index = 0;
                self.state.flex_activities.clear();
                self.status_message = format!("Loaded {} FlexTime periods", self.state.flex_periods.len());
            }
            Err(e) => self.status_message = format!("FlexTime error: {}", e),
        }
    }

    fn load_flex_activities(&mut self) {
        let period = match self.state.flex_periods.get(self.state.selected_index).cloned() {
            Some(p) => p,
            None => { self.status_message = "No period selected".into(); return; }
        };
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.list_flex_activity_instances(period.id)) {
            Ok(resp) => {
                self.state.flex_activities = resp.instances;
                self.state.flex_period_id = Some(period.id);
                self.state.selected_index = 0;
                self.status_message = format!("Loaded {} activities for \"{}\"", self.state.flex_activities.len(), period.name);
            }
            Err(e) => self.status_message = format!("FlexTime error: {}", e),
        }
    }

    fn register_for_activity(&mut self) {
        let real_idx = self.filtered_real_index_activities();
        let inst = match real_idx.and_then(|i| self.state.flex_activities.get(i)).cloned() {
            Some(i) => i,
            None => { self.status_message = "No activity selected".into(); return; }
        };
        let person_hash = self.state.user_hash.clone();
        if person_hash.is_empty() { self.status_message = "Not logged in".into(); return; }
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let req = crate::pb::RegisterRequest { person_hash, program_hash: inst.id.to_string() };
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.register(&req)) {
            Ok(_) => {
                let name = inst.activity.as_ref().map(|a| a.name.as_str()).unwrap_or("?");
                self.status_message = format!("Signed up for \"{}\"!", name);
            }
            Err(e) => self.status_message = format!("Sign-up failed: {}", e),
        }
    }

    fn load_hall_pass_types(&mut self) {
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.get_hall_pass_types(true)) {
            Ok(resp) => {
                self.state.hall_pass_types = resp.types;
                self.state.selected_index = 0;
                self.status_message = format!("Loaded {} pass types", self.state.hall_pass_types.len());
            }
            Err(e) => self.status_message = format!("HallPass error: {}", e),
        }
    }

    fn load_hall_pass_grantors(&mut self) {
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.get_hall_pass_grantors()) {
            Ok(resp) => {
                self.state.hall_pass_grantors = resp.persons;
                self.status_message = format!("Loaded {} grantors", self.state.hall_pass_grantors.len());
            }
            Err(e) => self.status_message = format!("Grantors error: {}", e),
        }
    }

    fn load_active_hall_passes(&mut self) {
        let uid = self.state.user_hash.clone();
        if uid.is_empty() { self.status_message = "Not logged in".into(); return; }
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.get_hall_passes_for_recipient(&uid)) {
            Ok(resp) => {
                self.state.hall_pass_active = resp.passes;
                self.status_message = format!("Loaded {} active passes", self.state.hall_pass_active.len());
            }
            Err(e) => self.status_message = format!("Active passes error: {}", e),
        }
    }

    fn create_hall_pass_with_grantor(&mut self) {
        // Resolve selected grantor through filter (even though we don't send the
        // grantor hash yet — future: pass it in the CreateHallPass request).
        let _grantor_idx = self.filtered_real_index_grantors();
        let type_id = match &self.state.hall_pass_selected_type {
            Some(t) => t.id,
            None => { self.status_message = "No pass type selected".into(); return; }
        };
        let student_hash = self.state.user_hash.clone();
        if student_hash.is_empty() { self.status_message = "Not logged in".into(); return; }
        let client = match &self.client { Some(c) => c, None => { self.status_message = "Not authenticated".into(); return; } };
        let rt = tokio::runtime::Runtime::new().unwrap();
        match rt.block_on(client.create_hall_pass(type_id, &student_hash)) {
            Ok(resp) => {
                let type_name = self.state.hall_pass_selected_type.as_ref().map(|t| t.name.as_str()).unwrap_or("?");
                self.status_message = format!("Hall pass created! id={} ({})", resp.id, type_name);
                self.state.hall_pass_selecting_grantor = false;
                self.state.hall_pass_selected_type = None;
                self.state.selected_index = 0;
                self.load_active_hall_passes();
            }
            Err(e) => self.status_message = format!("Create hall pass failed: {}", e),
        }
    }
}
