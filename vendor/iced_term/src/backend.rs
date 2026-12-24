use crate::actions::Action;
use crate::settings::BackendSettings;
use alacritty_terminal::event::{
    Event, EventListener, Notify, OnResize, WindowSize,
};
use alacritty_terminal::event_loop::{EventLoop, Msg, Notifier};
use alacritty_terminal::grid::{Dimensions, Indexed, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::search::{Match, RegexIter, RegexSearch};
use alacritty_terminal::term::{
    self, cell::Cell, test::TermSize, viewport_to_point, Term, TermMode,
};
use alacritty_terminal::tty;
use iced::keyboard::Modifiers;
use iced_core::Size;
use std::borrow::Cow;
use std::cmp::min;
use std::io::Result;
use std::ops::{Index, RangeInclusive};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

const URL_REGEX: &str = r#"(ipfs:|ipns:|magnet:|mailto:|gemini://|gopher://|https://|http://|news:|file://|git://|ssh:|ftp://)[^\u{0000}-\u{001F}\u{007F}-\u{009F}<>"\s{-}\^⟨⟩`]+"#;

#[derive(Debug, Clone)]
pub enum Command {
    Write(Vec<u8>),
    Scroll(i32),
    Resize(Option<Size<f32>>, Option<Size<f32>>),
    SelectStart(SelectionType, (f32, f32)),
    SelectUpdate((f32, f32)),
    ProcessLink(LinkAction, Point),
    MouseReport(MouseButton, Modifiers, Point, bool),
    ProcessAlacrittyEvent(Event),
    /// Efface l'écran ET l'historique, puis demande au shell de réafficher
    /// son invite (Ctrl+L). Ajout Lucarne.
    ClearAll,
    /// Colle du texte en respectant le mode « bracketed paste ». Ajout Lucarne.
    Paste(String),
    /// Place la vue à `n` lignes au-dessus du bas (barre de défilement). Ajout Lucarne.
    ScrollTo(usize),
}

/// Déplacement dans les résultats d'une recherche. Ajout Lucarne.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SearchStep {
    /// Texte cherché modifié : on reste au même endroit si possible.
    Stay,
    Older,
    Newer,
}

#[derive(Debug, Clone)]
pub enum MouseMode {
    Sgr,
    Normal(bool),
}

impl From<TermMode> for MouseMode {
    fn from(term_mode: TermMode) -> Self {
        if term_mode.contains(TermMode::SGR_MOUSE) {
            MouseMode::Sgr
        } else if term_mode.contains(TermMode::UTF8_MOUSE) {
            MouseMode::Normal(true)
        } else {
            MouseMode::Normal(false)
        }
    }
}

#[derive(Debug, Clone)]
pub enum MouseButton {
    LeftButton = 0,
    MiddleButton = 1,
    RightButton = 2,
    LeftMove = 32,
    MiddleMove = 33,
    RightMove = 34,
    NoneMove = 35,
    ScrollUp = 64,
    ScrollDown = 65,
    Other = 99,
}

#[derive(Debug, Clone)]
pub enum LinkAction {
    Clear,
    Hover,
    Open,
}

#[derive(Clone, Copy, Debug)]
pub struct TerminalSize {
    pub cell_width: u16,
    pub cell_height: u16,
    num_cols: u16,
    num_lines: u16,
    layout_width: f32,
    layout_height: f32,
}

impl Default for TerminalSize {
    fn default() -> Self {
        Self {
            cell_width: 1,
            cell_height: 1,
            num_cols: 80,
            num_lines: 50,
            layout_width: 80.0,
            layout_height: 50.0,
        }
    }
}

impl Dimensions for TerminalSize {
    fn total_lines(&self) -> usize {
        self.screen_lines()
    }

    fn columns(&self) -> usize {
        self.num_cols as usize
    }

    fn last_column(&self) -> Column {
        Column(self.num_cols as usize - 1)
    }

    fn bottommost_line(&self) -> Line {
        Line(self.num_lines as i32 - 1)
    }

    fn screen_lines(&self) -> usize {
        self.num_lines as usize
    }
}

impl From<TerminalSize> for WindowSize {
    fn from(size: TerminalSize) -> Self {
        Self {
            num_lines: size.num_lines,
            num_cols: size.num_cols,
            cell_width: size.cell_width,
            cell_height: size.cell_height,
        }
    }
}

/// Entrées envoyées vers un terminal distant (ajout Lucarne).
#[derive(Debug, Clone)]
pub enum RemoteInput {
    Data(Vec<u8>),
    Resize { cols: u16, rows: u16 },
}

/// Destination des frappes : un PTY local ou un canal distant.
enum Sink {
    Pty(Notifier),
    Remote(mpsc::UnboundedSender<RemoteInput>),
}

impl Sink {
    fn notify<B: Into<Cow<'static, [u8]>>>(&self, bytes: B) {
        match self {
            Sink::Pty(n) => n.notify(bytes),
            Sink::Remote(tx) => {
                let _ = tx.send(RemoteInput::Data(bytes.into().into_owned()));
            },
        }
    }

    fn on_resize(&mut self, size: WindowSize) {
        match self {
            Sink::Pty(n) => n.on_resize(size),
            Sink::Remote(tx) => {
                let _ = tx.send(RemoteInput::Resize {
                    cols: size.num_cols,
                    rows: size.num_lines,
                });
            },
        }
    }
}

pub struct Backend {
    term: Arc<FairMutex<Term<EventProxy>>>,
    size: TerminalSize,
    notifier: Sink,
    last_content: RenderableContent,
    pub(crate) url_regex: RegexSearch,
    /// Recherche en cours dans l'écran et l'historique. Ajout Lucarne.
    search: Option<RegexSearch>,
    /// Voir `EventProxy`.
    waking: Arc<AtomicBool>,
    /// Dernière taille (lignes, colonnes) annoncée au programme. Ajout Lucarne.
    announced: Option<(u16, u16)>,
}

impl Backend {
    pub fn new(
        id: u64,
        pty_event_proxy_sender: mpsc::UnboundedSender<Event>,
        settings: BackendSettings,
    ) -> Result<Self> {
        let pty_config = tty::Options {
            shell: Some(tty::Shell::new(settings.program, settings.args)),
            working_directory: settings.working_directory,
            env: settings.env,
            ..tty::Options::default()
        };

        let config = term::Config::default();
        let terminal_size = TerminalSize::default();
        let pty = tty::new(&pty_config, terminal_size.into(), id)?;

        let event_proxy = EventProxy::new(pty_event_proxy_sender);
        let waking = event_proxy.waking.clone();

        let mut term = Term::new(config, &terminal_size, event_proxy.clone());

        let cursor = term.grid_mut().cursor_cell().clone();

        let initial_content = RenderableContent {
            terminal_mode: *term.mode(),
            terminal_size,
            cursor: cursor.clone(),
            ..Default::default()
        };

        let term = Arc::new(FairMutex::new(term));

        let pty_event_loop =
            EventLoop::new(term.clone(), event_proxy, pty, false, false)?;

        let notifier = Sink::Pty(Notifier(pty_event_loop.channel()));

        let _ = pty_event_loop.spawn();

        Ok(Self {
            term: term.clone(),
            size: terminal_size,
            notifier,
            last_content: initial_content,
            url_regex: RegexSearch::new(URL_REGEX).expect("invalid url regexp"),
            search: None,
            waking,
            announced: None,
        })
    }

    /// Terminal alimenté par un flux d'octets distant (canal SSH par ex.).
    /// `output` : octets reçus de la cible ; `input` : frappes et
    /// redimensionnements à envoyer. Quand `output` se ferme, le terminal
    /// émet `Event::Exit`.
    pub fn new_remote(
        pty_event_proxy_sender: mpsc::UnboundedSender<Event>,
        input: mpsc::UnboundedSender<RemoteInput>,
        mut output: mpsc::UnboundedReceiver<Vec<u8>>,
    ) -> Self {
        let config = term::Config::default();
        let terminal_size = TerminalSize::default();
        let event_proxy = EventProxy::new(pty_event_proxy_sender);
        let waking = event_proxy.waking.clone();
        let mut term = Term::new(config, &terminal_size, event_proxy.clone());
        let cursor = term.grid_mut().cursor_cell().clone();
        let initial_content = RenderableContent {
            terminal_mode: *term.mode(),
            terminal_size,
            cursor: cursor.clone(),
            ..Default::default()
        };
        let term = Arc::new(FairMutex::new(term));

        let reader_term = term.clone();
        std::thread::Builder::new()
            .name("remote-term-reader".into())
            .spawn(move || {
                let mut parser: alacritty_terminal::vte::ansi::Processor =
                    alacritty_terminal::vte::ansi::Processor::new();
                while let Some(bytes) = output.blocking_recv() {
                    {
                        let mut t = reader_term.lock();
                        parser.advance(&mut *t, &bytes);
                    }
                    event_proxy.send_event(Event::Wakeup);
                }
                event_proxy.send_event(Event::Exit);
            })
            .expect("thread lecteur du terminal");

        Self {
            term,
            size: terminal_size,
            notifier: Sink::Remote(input),
            last_content: initial_content,
            url_regex: RegexSearch::new(URL_REGEX).expect("invalid url regexp"),
            search: None,
            waking,
            announced: None,
        }
    }

    /// Texte actuellement sélectionné (ajout Lucarne).
    /// (lignes remontées, lignes d'historique disponibles). Ajout Lucarne.
    pub fn scroll_state(&self) -> (usize, usize) {
        let term = self.term.lock();
        (term.grid().display_offset(), term.grid().history_size())
    }

    pub fn selection_text(&self) -> Option<String> {
        self.term.lock().selection_to_string().filter(|s| !s.is_empty())
    }

    pub fn handle(&mut self, cmd: Command) -> Action {
        let mut action = Action::default();
        // Avant le verrou : ce qui arrive ensuite préviendra de nouveau.
        if let Command::ProcessAlacrittyEvent(Event::Wakeup) = cmd {
            self.waking.store(false, Ordering::SeqCst);
        }
        let term = self.term.clone();
        let mut term = term.lock();
        match cmd {
            Command::ProcessAlacrittyEvent(event) => {
                match event {
                    Event::Exit => {
                        action = Action::Shutdown;
                    },
                    Event::Title(title) => {
                        action = Action::ChangeTitle(title);
                    },
                    Event::PtyWrite(pty) => {
                        self.notifier.notify(pty.into_bytes())
                    },
                    _ => {},
                };
            },
            Command::Paste(text) => {
                let text = text.replace("\r\n", "\r").replace('\n', "\r");
                let bytes = if term.mode().contains(TermMode::BRACKETED_PASTE) {
                    format!("\x1b[200~{}\x1b[201~", text.replace('\x1b', ""))
                } else {
                    text
                };
                self.notifier.notify(bytes.into_bytes());
                term.scroll_display(Scroll::Bottom);
            },
            Command::ScrollTo(n) => {
                let cur = term.grid().display_offset() as i32;
                let n = n.min(term.grid().history_size()) as i32;
                term.scroll_display(Scroll::Delta(n - cur));
            },
            Command::ClearAll => {
                use alacritty_terminal::vte::ansi::{ClearMode, Handler};
                // L'ordre compte : effacer l'écran pousse son contenu dans
                // l'historique, qu'on vide donc ensuite.
                term.clear_screen(ClearMode::All);
                term.clear_screen(ClearMode::Saved);
                term.goto(0, 0);
                term.scroll_display(Scroll::Bottom);
                self.write(vec![0x0c]);
            },
            Command::Write(input) => {
                self.write(input);
                term.scroll_display(Scroll::Bottom);
            },
            Command::Scroll(delta) => {
                self.scroll(&mut term, delta);
            },
            Command::Resize(layout_size, font_measure) => {
                self.resize(&mut term, layout_size, font_measure);
            },
            Command::SelectStart(selection_type, (x, y)) => {
                self.start_selection(&mut term, selection_type, x, y);
            },
            Command::SelectUpdate((x, y)) => {
                self.update_selection(&mut term, x, y);
            },
            Command::ProcessLink(link_action, point) => {
                self.process_link_action(&term, link_action, point);
            },
            Command::MouseReport(button, modifiers, point, pressed) => {
                self.process_mouse_report(button, modifiers, point, pressed);
            },
        };

        action
    }

    fn process_link_action(
        &mut self,
        terminal: &Term<EventProxy>,
        link_action: LinkAction,
        point: Point,
    ) {
        match link_action {
            LinkAction::Hover => {
                self.last_content.hovered_hyperlink = self.regex_match_at(
                    terminal,
                    point,
                    &mut self.url_regex.clone(),
                );
            },
            LinkAction::Clear => {
                self.last_content.hovered_hyperlink = None;
            },
            LinkAction::Open => {
                self.open_link(terminal);
            },
        };
    }

    fn open_link(&self, terminal: &Term<EventProxy>) {
        if let Some(range) = &self.last_content.hovered_hyperlink {
            let start = range.start();
            let end = range.end();

            let mut url = String::from(terminal.grid().index(*start).c);
            for indexed in terminal.grid().iter_from(*start) {
                url.push(indexed.c);
                if indexed.point == *end {
                    break;
                }
            }

            // Ajout Lucarne : le texte vient de la cible. `file://` ou `ssh:`
            // lancerait un programme ou enverrait des identifiants Windows ;
            // et un échec ne doit pas fermer l'appli.
            if url.starts_with("https://") || url.starts_with("http://") || url.starts_with("mailto:") {
                let _ = open::that(url);
            }
        }
    }

    fn process_mouse_report(
        &self,
        button: MouseButton,
        modifiers: Modifiers,
        point: Point,
        pressed: bool,
    ) {
        let mut mods = 0;
        if modifiers.contains(Modifiers::SHIFT) {
            mods += 4;
        }
        if modifiers.contains(Modifiers::ALT) {
            mods += 8;
        }
        if modifiers.contains(Modifiers::COMMAND) {
            mods += 16;
        }

        match MouseMode::from(self.last_content.terminal_mode) {
            MouseMode::Sgr => {
                self.sgr_mouse_report(point, button as u8 + mods, pressed)
            },
            MouseMode::Normal(is_utf8) => {
                if pressed {
                    self.normal_mouse_report(
                        point,
                        button as u8 + mods,
                        is_utf8,
                    )
                } else {
                    self.normal_mouse_report(point, 3 + mods, is_utf8)
                }
            },
        }
    }

    fn sgr_mouse_report(&self, point: Point, button: u8, pressed: bool) {
        let c = if pressed { 'M' } else { 'm' };

        let msg = format!(
            "\x1b[<{};{};{}{}",
            button,
            point.column + 1,
            point.line + 1,
            c
        );

        self.notifier.notify(msg.as_bytes().to_vec());
    }

    fn normal_mouse_report(&self, point: Point, button: u8, is_utf8: bool) {
        let Point { line, column } = point;
        let max_point = if is_utf8 { 2015 } else { 223 };

        if line >= max_point || column >= max_point {
            return;
        }

        let mut msg = vec![b'\x1b', b'[', b'M', 32 + button];

        let mouse_pos_encode = |pos: usize| -> Vec<u8> {
            let pos = 32 + 1 + pos;
            let first = 0xC0 + pos / 64;
            let second = 0x80 + (pos & 63);
            vec![first as u8, second as u8]
        };

        if is_utf8 && column >= Column(95) {
            msg.append(&mut mouse_pos_encode(column.0));
        } else {
            msg.push(32 + 1 + column.0 as u8);
        }

        if is_utf8 && line >= 95 {
            msg.append(&mut mouse_pos_encode(line.0 as usize));
        } else {
            msg.push(32 + 1 + line.0 as u8);
        }

        self.notifier.notify(msg);
    }

    fn start_selection(
        &mut self,
        terminal: &mut Term<EventProxy>,
        selection_type: SelectionType,
        x: f32,
        y: f32,
    ) {
        let location = Self::selection_point(
            x,
            y,
            &self.size,
            terminal.grid().display_offset(),
        );
        terminal.selection = Some(Selection::new(
            selection_type,
            location,
            self.selection_side(x),
        ));
    }

    fn update_selection(
        &mut self,
        terminal: &mut Term<EventProxy>,
        x: f32,
        y: f32,
    ) {
        let display_offset = terminal.grid().display_offset();
        if let Some(ref mut selection) = terminal.selection {
            let location =
                Self::selection_point(x, y, &self.size, display_offset);
            selection.update(location, self.selection_side(x));
        }
    }

    pub fn selection_point(
        x: f32,
        y: f32,
        terminal_size: &TerminalSize,
        display_offset: usize,
    ) -> Point {
        let col = (x as usize) / (terminal_size.cell_width as usize);
        let col = min(Column(col), Column(terminal_size.num_cols as usize - 1));

        let line = (y as usize) / (terminal_size.cell_height as usize);
        let line = min(line, terminal_size.num_lines as usize - 1);

        viewport_to_point(display_offset, Point::new(line, col))
    }

    fn selection_side(&self, x: f32) -> Side {
        let cell_x = x as usize % self.size.cell_width as usize;
        let half_cell_width = (self.size.cell_width as f32 / 2.0) as usize;

        if cell_x > half_cell_width {
            Side::Right
        } else {
            Side::Left
        }
    }

    fn resize(
        &mut self,
        terminal: &mut Term<EventProxy>,
        layout_size: Option<Size<f32>>,
        font_measure: Option<Size<f32>>,
    ) {
        if let Some(size) = layout_size {
            self.size.layout_height = size.height;
            self.size.layout_width = size.width;
        };

        if let Some(size) = font_measure {
            self.size.cell_height = size.height as u16;
            self.size.cell_width = size.width as u16;
        }

        let lines = (self.size.layout_height / self.size.cell_height as f32)
            .floor() as u16;
        let cols = (self.size.layout_width / self.size.cell_width as f32)
            .floor() as u16;
        if lines > 0 && cols > 0 {
            self.size.num_lines = lines;
            self.size.num_cols = cols;
            // Appelée à chaque évènement : on n'annonce que les changements.
            if self.announced.replace((lines, cols)) != Some((lines, cols)) {
                self.notifier.on_resize(self.size.into());
            }
            terminal.resize(TermSize::new(
                self.size.num_cols as usize,
                self.size.num_lines as usize,
            ));
        }
    }

    fn write<I: Into<Cow<'static, [u8]>>>(&self, input: I) {
        self.notifier.notify(input);
    }

    fn scroll(&mut self, terminal: &mut Term<EventProxy>, delta_value: i32) {
        if delta_value != 0 {
            let scroll = Scroll::Delta(delta_value);
            if terminal
                .mode()
                .contains(TermMode::ALTERNATE_SCROLL | TermMode::ALT_SCREEN)
            {
                let line_cmd = if delta_value > 0 { b'A' } else { b'B' };
                let mut content = vec![];

                for _ in 0..delta_value.abs() {
                    content.push(0x1b);
                    content.push(b'O');
                    content.push(line_cmd);
                }

                self.notifier.notify(content);
            } else {
                terminal.grid_mut().scroll_display(scroll);
            }
        }
    }

    pub fn sync(&mut self) {
        let term = self.term.clone();
        let mut term = term.lock();
        self.internal_sync(&mut term);
    }

    fn internal_sync(&mut self, terminal: &mut Term<EventProxy>) {
        let selectable_range = match &terminal.selection {
            Some(s) => s.to_range(terminal),
            None => None,
        };

        let cursor = terminal.grid_mut().cursor_cell().clone();
        // Les seules cases visibles : recopier tout l'historique à chaque
        // évènement prendrait 10 ms pour 10 000 lignes.
        let grid = terminal.grid();
        self.last_content.cells.clear();
        self.last_content.cells.extend(grid.display_iter().map(|c| Indexed { point: c.point, cell: c.cell.clone() }));
        self.last_content.display_offset = grid.display_offset();
        self.last_content.cursor_point = grid.cursor.point;
        self.last_content.selectable_range = selectable_range;
        self.last_content.cursor = cursor.clone();
        self.last_content.terminal_mode = *terminal.mode();
        self.last_content.terminal_size = self.size;
        self.last_content.found = match &mut self.search {
            Some(regex) => visible_regex_match_iter(terminal, regex).collect(),
            None => vec![],
        };
    }

    /// Cherche un texte dans l'écran et l'historique, sans tenir compte de la
    /// casse sauf s'il contient une majuscule. Le résultat courant devient la
    /// sélection : le terminal la décale tout seul quand il défile. Renvoie
    /// (rang, total), (0, 0) si rien. Un texte vide arrête la recherche.
    /// Ajout Lucarne.
    pub fn search(&mut self, text: &str, step: SearchStep) -> (usize, usize) {
        let term = self.term.clone();
        let mut term = term.lock();
        self.search = if text.is_empty() { None } else { RegexSearch::new(&escape(text)).ok() };
        let Some(regex) = &mut self.search else { return (0, 0) };
        let first = Point::new(term.topmost_line(), Column(0));
        let last = Point::new(term.bottommost_line(), term.last_column());
        let all: Vec<Match> = RegexIter::new(first, last, Direction::Right, &term, regex).collect();
        if all.is_empty() {
            return (0, 0);
        }
        let here = term.selection.as_ref().and_then(|s| s.to_range(&term)).map(|r| r.start);
        let i = match (here, step) {
            // Rien encore : le plus récent, en bas.
            (None, _) => all.len() - 1,
            (Some(p), SearchStep::Stay) => all.iter().rposition(|m| *m.start() <= p).unwrap_or(0),
            (Some(p), SearchStep::Older) => all.iter().rposition(|m| *m.start() < p).unwrap_or(all.len() - 1),
            (Some(p), SearchStep::Newer) => all.iter().position(|m| *m.start() > p).unwrap_or(0),
        };
        let (start, end) = (*all[i].start(), *all[i].end());
        let mut selection = Selection::new(SelectionType::Simple, start, Side::Left);
        selection.update(end, Side::Right);
        term.selection = Some(selection);
        let offset = term.grid().display_offset() as i32;
        let lines = term.screen_lines() as i32;
        if !(0..lines).contains(&(start.line.0 + offset)) {
            let want = (lines / 2 - start.line.0).clamp(0, term.grid().history_size() as i32);
            term.scroll_display(Scroll::Delta(want - offset));
        }
        (i + 1, all.len())
    }

    pub fn renderable_content(&self) -> &RenderableContent {
        &self.last_content
    }

    /// Based on alacritty/src/display/hint.rs > regex_match_at
    /// Retrieve the match, if the specified point is inside the content matching the regex.
    fn regex_match_at(
        &self,
        terminal: &Term<EventProxy>,
        point: Point,
        regex: &mut RegexSearch,
    ) -> Option<Match> {
        let x = visible_regex_match_iter(terminal, regex)
            .find(|rm| rm.contains(&point));
        x
    }
}

/// Texte cherché tel quel, sans sens particulier pour l'expression régulière.
fn escape(text: &str) -> String {
    text.chars().fold(String::new(), |mut out, c| {
        // Pas toute la ponctuation : « \< » veut dire « début de mot ».
        if r"\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
        out
    })
}

/// Copied from alacritty/src/display/hint.rs:
/// Iterate over all visible regex matches.
fn visible_regex_match_iter<'a>(
    term: &'a Term<EventProxy>,
    regex: &'a mut RegexSearch,
) -> impl Iterator<Item = Match> + 'a {
    let viewport_start = Line(-(term.grid().display_offset() as i32));
    let viewport_end = viewport_start + term.bottommost_line();
    let mut start =
        term.line_search_left(Point::new(viewport_start, Column(0)));
    let mut end = term.line_search_right(Point::new(viewport_end, Column(0)));
    start.line = start.line.max(viewport_start - 100);
    end.line = end.line.min(viewport_end + 100);

    RegexIter::new(start, end, Direction::Right, term, regex)
        .skip_while(move |rm| rm.end().line < viewport_start)
        .take_while(move |rm| rm.start().line <= viewport_end)
}

#[derive(Default)]
pub struct RenderableContent {
    /// Cases visibles, de haut en bas. Ajout Lucarne (au lieu de la grille).
    pub cells: Vec<Indexed<Cell>>,
    pub display_offset: usize,
    pub cursor_point: Point,
    pub hovered_hyperlink: Option<RangeInclusive<Point>>,
    /// Résultats de recherche visibles. Ajout Lucarne.
    pub found: Vec<Match>,
    pub selectable_range: Option<SelectionRange>,
    pub cursor: Cell,
    pub terminal_mode: TermMode,
    pub terminal_size: TerminalSize,
}

impl Drop for Backend {
    fn drop(&mut self) {
        if let Sink::Pty(n) = &self.notifier {
            let _ = n.0.send(Msg::Shutdown);
        }
    }
}

/// Évènements du terminal vers l'interface. Le lecteur les envoie en tenant
/// le verrou du terminal, et l'affichage, seul à vider la file, attend ce
/// même verrou : une file bornée figerait toute l'appli. Ajout Lucarne.
#[derive(Clone)]
pub struct EventProxy {
    events: mpsc::UnboundedSender<Event>,
    /// Un `Wakeup` attend déjà : l'affichage relira tout d'un coup.
    waking: Arc<AtomicBool>,
}

impl EventProxy {
    fn new(events: mpsc::UnboundedSender<Event>) -> Self {
        Self { events, waking: Default::default() }
    }
}

impl EventListener for EventProxy {
    fn send_event(&self, event: Event) {
        let useful = match event {
            Event::Wakeup => !self.waking.swap(true, Ordering::SeqCst),
            // Le reste ne sert pas, et un binaire affiché par erreur contient
            // des milliers de sonneries.
            _ => matches!(event, Event::Exit | Event::Title(_) | Event::PtyWrite(_)),
        };
        if useful {
            let _ = self.events.send(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cat` d'un binaire : des milliers de sonneries, que personne n'a encore
    /// lues. Le lecteur ne doit pas rester bloqué en tenant le verrou.
    #[test]
    fn un_flot_de_sonneries_ne_fige_rien() {
        let (events, mut rx) = mpsc::unbounded_channel();
        let (input, _keep) = mpsc::unbounded_channel();
        let (tx, output) = mpsc::unbounded_channel();
        let mut b = Backend::new_remote(events, input, output);
        for _ in 0..50 {
            tx.send(b"\x07\r\n".repeat(10_000)).unwrap();
        }
        tx.send(b"fin".to_vec()).unwrap();
        drop(tx);
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        let mut got = vec![];
        while !matches!(got.last(), Some(Event::Exit)) {
            match rx.try_recv() {
                Ok(e) => got.push(e),
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(5)),
            }
            assert!(std::time::Instant::now() < end, "le lecteur est bloqué");
        }
        // Un seul réaffichage en attente, quel que soit le nombre de paquets.
        assert!(matches!(got[..], [Event::Wakeup, Event::Exit]), "{got:?}");
        b.handle(Command::ProcessAlacrittyEvent(Event::Wakeup));
        b.sync();
        let text: String = b.last_content.cells.iter().map(|c| c.c).collect();
        assert!(text.contains("fin"));
        // Le réaffichage traité, le suivant est de nouveau annoncé.
        assert!(!b.waking.load(Ordering::SeqCst));
    }

    /// L'affichage ne garde que les cases visibles, même historique plein.
    #[test]
    fn seules_les_cases_visibles_sont_recopiees() {
        let mut b = backend(&"ligne\r\n".repeat(12_000));
        b.sync();
        let visible = { let t = b.term.lock(); t.columns() * t.screen_lines() };
        assert_eq!(b.last_content.cells.len(), visible);
        assert_eq!(b.scroll_state(), (0, 10_000));
    }

    /// Terminal de 80×24 qui a affiché `text`.
    fn backend(text: &str) -> Backend {
        let (events, rx) = mpsc::unbounded_channel();
        std::mem::forget(rx);
        let (input, _) = mpsc::unbounded_channel();
        let (tx, output) = mpsc::unbounded_channel();
        let mut b = Backend::new_remote(events, input, output);
        drop(tx);
        b.handle(Command::Resize(Some(Size::new(80.0, 24.0)), Some(Size::new(1.0, 1.0))));
        let mut parser: alacritty_terminal::vte::ansi::Processor = alacritty_terminal::vte::ansi::Processor::new();
        parser.advance(&mut *b.term.lock(), text.as_bytes());
        b
    }

    #[test]
    fn recherche_dans_l_historique() {
        let mut log: String = (0..200).map(|i| format!("ligne {i}\r\n")).collect();
        log.insert_str(0, "Error: premiere\r\n");
        log.push_str("error: derniere\r\n");
        let mut b = backend(&log);
        assert_eq!(b.search("error", SearchStep::Stay), (2, 2), "le plus récent d'abord");
        assert_eq!(b.scroll_state().0, 0, "déjà visible : la vue ne bouge pas");
        b.sync();
        assert_eq!(b.last_content.found.len(), 1, "surligné : seulement ce qui est visible");
        assert_eq!(b.search("error", SearchStep::Older), (1, 2));
        assert_eq!(b.selection_text().as_deref(), Some("Error"));
        assert_eq!(b.scroll_state().0, b.scroll_state().1, "remonté tout en haut");
        assert_eq!(b.search("error", SearchStep::Older), (2, 2), "on boucle");
        assert_eq!(b.search("error", SearchStep::Newer), (1, 2));
        assert_eq!(b.search("Error", SearchStep::Stay), (1, 1), "majuscule : casse respectée");
        assert_eq!(b.search("absent", SearchStep::Stay), (0, 0));
        assert_eq!(b.search("", SearchStep::Stay), (0, 0));
        b.sync();
        assert!(b.last_content.found.is_empty());
    }

    #[test]
    fn recherche_de_texte_brut_et_sur_deux_lignes() {
        let mut b = backend(&format!("a.b* [x] (1+1) C:\\tmp a_b <v>\r\naxb\r\n{}FIN", "-".repeat(79)));
        for q in ["a.b*", "<v>", "[x]", "(1+1)", "C:\\tmp", "a_b", "-fin"] {
            assert_eq!(b.search(q, SearchStep::Stay), (1, 1), "{q}");
        }
    }
}
