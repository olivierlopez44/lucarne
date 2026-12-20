#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

//! Lucarne — terminal SSH + explorateur de fichiers par glisser-déposer,
//! pour des cibles embarquées qui n'ont ni FTP ni SFTP.
//!
//! Une seule connexion SSH (russh) par onglet :
//! - un canal shell avec PTY pour le terminal (widget iced_term) ;
//! - des canaux « exec » invisibles pour l'explorateur de fichiers.

mod fit;
mod style;

use iced::keyboard::Modifiers;
use lucarne::{history, local, log as tlog, remote, session};

use iced::{Event, Point, Size, Subscription, Task, event, window};
use remote::{Auth, ConnectError, ConnectParams, Denied, Entry, OpError, Remote, RemoteInput, Sudo, Transfer};
use session::{AuthMethod, Session, Store};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

fn main() -> iced::Result {
    let icon = iced::window::icon::from_file_data(include_bytes!("../assets/icon.png"), None).ok();
    iced::application(App::new, App::update, App::view)
        .title("Lucarne")
        .window(window::Settings { size: Size::new(1400.0, 820.0), icon, ..Default::default() })
        .scale_factor(|a: &App| a.store.prefs.ui_scale)
        .subscription(App::subscription)
        .theme(|_: &App| style::theme())
        .font(style::INTER_BYTES)
        .font(style::MONO_BYTES)
        .font(style::ICONS_BYTES)
        .default_font(style::UI)
        .run()
}

// ---------------------------------------------------------------------------
// État

struct App {
    store: Store,
    editor: Option<Session>,
    confirm_delete_session: Option<u64>,
    hovered_session: Option<u64>,
    search: String,
    tabs: Vec<Tab>,
    active: Option<usize>,
    next_id: u64,
    hovering_file: bool,
    drag: Option<Split>,
    window_size: Size,
    /// Glisser interne d'une ligne (PC ↔ cible) en cours.
    dnd: Option<Dnd>,
    /// Panneau survolé (pour savoir où l'on dépose).
    hover_pane: Option<Pane>,
    /// Touches Ctrl / Maj enfoncées (sélection multiple).
    modifiers: iced::keyboard::Modifiers,
    /// Fiche « Préférences » ouverte.
    prefs_open: bool,
    /// Écran « À propos ».
    about_open: bool,
    /// Notifications affichées en bas à droite.
    toasts: Vec<Toast>,
    /// Historique des transferts (le plus récent d'abord).
    history: Vec<history::Item>,
    history_open: bool,
    history_query: String,
    history_confirm_clear: bool,
    /// Menu clic droit sur un fichier.
    file_menu: Option<FileMenu>,
    /// Position de la souris dans chaque liste (pour placer le menu).
    cursor: Point,
    /// Vue détaillée des performances (à la place du terminal).
    mon_open: bool,
    /// Écran « Commandes favorites ».
    snippets_open: bool,
    snippet_form: Option<SnippetForm>,
    /// Commande en attente de confirmation : (id, caractères tapés à effacer).
    snippet_confirm: Option<(u64, usize)>,
    cursor_remote: Point,
    cursor_local: Point,
    /// Dernier panneau cliqué (cible des raccourcis F2, Suppr, Ctrl+A).
    last_pane: Pane,
    /// Saisie diffusée à plusieurs onglets.
    broadcast: bool,
    broadcast_line: String,
    /// Assistant « créer et installer une clé ».
    key_assist: KeyAssist,
}

#[derive(Debug, Clone)]
struct Toast {
    id: u64,
    text: String,
    error: bool,
    at: Instant,
}

#[derive(Debug, Clone, Copy)]
struct FileMenu {
    pane: Pane,
    at: Point,
}

#[derive(Debug, Default)]
struct KeyAssist {
    password: String,
    busy: bool,
    result: Option<Result<String, String>>,
}

/// Fiche d'une commande favorite en cours de modification.
struct SnippetForm {
    s: lucarne::snippets::Snippet,
    content: iced::widget::text_editor::Content,
    error: Option<String>,
    /// « Appuie sur la touche voulue… »
    capturing: bool,
    confirm_delete: bool,
}

impl SnippetForm {
    fn new(s: lucarne::snippets::Snippet) -> Self {
        let content = iced::widget::text_editor::Content::with_text(&s.command);
        Self { s, content, error: None, capturing: false, confirm_delete: false }
    }
}

#[derive(Debug, Clone)]
enum SnippetEd {
    Name(String),
    Command(iced::widget::text_editor::Action),
    Abbrev(String),
    Capture,
    ClearKey,
    Scope(lucarne::snippets::Scope),
    Enter(bool),
    Confirm(bool),
    Save,
    Delete,
}

const F_KEYS: [iced::keyboard::key::Named; 12] = {
    use iced::keyboard::key::Named::*;
    [F1, F2, F3, F4, F5, F6, F7, F8, F9, F10, F11, F12]
};

fn snippet_name_id() -> iced::widget::Id {
    iced::widget::Id::new("snippet-name")
}

/// Raccourci tel que le décrit une commande favorite, à partir d'une touche.
fn key_spec(key: &iced::keyboard::Key, m: Modifiers) -> Option<lucarne::snippets::KeySpec> {
    use iced::keyboard::Key;
    use lucarne::snippets::{KeyName, KeySpec};
    let k = match key {
        Key::Named(n) => KeyName::F(F_KEYS.iter().position(|x| x == n)? as u8 + 1),
        Key::Character(c) => {
            let mut it = c.chars();
            match (it.next(), it.next()) {
                (Some(ch), None) if ch.is_ascii_alphanumeric() => KeyName::Char(ch.to_ascii_lowercase()),
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(KeySpec { key: k, ctrl: m.control(), alt: m.alt(), shift: m.shift() })
}

/// Touches que le terminal doit laisser à l'appli pour cette session.
fn pass_keys(all: &[lucarne::snippets::Snippet], s: &Session) -> Vec<(iced_term::bindings::InputKind, Modifiers)> {
    use iced_term::bindings::InputKind;
    use lucarne::snippets::{KeyName, KeySpec};
    lucarne::snippets::for_session(all, s)
        .into_iter()
        .filter_map(|x| KeySpec::parse(&x.key).ok())
        .map(|k| {
            let mut m = Modifiers::empty();
            if k.ctrl {
                m |= Modifiers::CTRL;
            }
            if k.alt {
                m |= Modifiers::ALT;
            }
            if k.shift {
                m |= Modifiers::SHIFT;
            }
            let kind = match k.key {
                KeyName::F(n) => InputKind::KeyCode(F_KEYS[n as usize - 1]),
                KeyName::Char(c) => InputKind::Char(c.to_string()),
            };
            (kind, m)
        })
        .collect()
}

/// Raccourcis clavier.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Shortcut {
    NewSession,
    LocalTerminal,
    CloseTab,
    NextTab,
    PrevTab,
    Search,
    Rename,
    Delete,
    Refresh,
    SelectAll,
    Escape,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    /// Tab / Maj+Tab : champ suivant / précédent (fiche, préférences…).
    FocusNext,
    FocusPrev,
}

/// Associe une touche à un raccourci. `captured` : la touche a déjà été
/// prise par un widget (terminal ou champ de saisie qui a le focus). Dans ce
/// cas seules les combinaisons avec Ctrl+Maj (ou Ctrl+Tab, zoom) comptent,
/// pour ne pas voler Ctrl+W, Suppr… au shell ou au champ.
fn shortcut(key: &iced::keyboard::Key, m: iced::keyboard::Modifiers, captured: bool) -> Option<Shortcut> {
    use iced::keyboard::Key;
    use iced::keyboard::key::Named;
    let ctrl = m.command();
    let shift = m.shift();
    let ch = match key {
        Key::Character(c) => Some(c.to_lowercase()),
        _ => None,
    };
    let ch = ch.as_deref();
    // Toujours actifs.
    match (key, ch) {
        (_, Some("t")) if ctrl && shift => return Some(Shortcut::NewSession),
        (_, Some("l")) if ctrl && shift => return Some(Shortcut::LocalTerminal),
        (_, Some("w")) if ctrl && shift => return Some(Shortcut::CloseTab),
        (_, Some("f")) if ctrl && shift => return Some(Shortcut::Search),
        (Key::Named(Named::Tab), _) if ctrl => return Some(if shift { Shortcut::PrevTab } else { Shortcut::NextTab }),
        (_, Some("=" | "+")) if ctrl => return Some(Shortcut::ZoomIn),
        (_, Some("-")) if ctrl => return Some(Shortcut::ZoomOut),
        (_, Some("0" | "à")) if ctrl => return Some(Shortcut::ZoomReset),
        _ => {}
    }
    if captured {
        return None;
    }
    match (key, ch) {
        (_, Some("t")) if ctrl => Some(Shortcut::NewSession),
        (_, Some("w")) if ctrl => Some(Shortcut::CloseTab),
        (_, Some("f")) if ctrl => Some(Shortcut::Search),
        (_, Some("a")) if ctrl => Some(Shortcut::SelectAll),
        (Key::Named(Named::F2), _) => Some(Shortcut::Rename),
        (Key::Named(Named::F5), _) => Some(Shortcut::Refresh),
        (Key::Named(Named::Delete), _) => Some(Shortcut::Delete),
        (Key::Named(Named::Escape), _) => Some(Shortcut::Escape),
        (Key::Named(Named::Tab), _) if !ctrl => Some(if shift { Shortcut::FocusPrev } else { Shortcut::FocusNext }),
        _ => None,
    }
}

/// Champ de recherche des sessions (pour Ctrl+F).
fn search_id() -> iced::widget::Id {
    iced::widget::Id::new("recherche-sessions")
}

type SharedLog = Arc<Mutex<Option<tlog::LogWriter<std::io::BufWriter<std::fs::File>>>>>;

fn now_text() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pane {
    Remote,
    Local,
}

struct Dnd {
    tab: u64,
    src: Pane,
    /// Éléments glissés (toute la sélection).
    names: Vec<String>,
    /// Clic simple sur un élément déjà sélectionné parmi plusieurs : au
    /// relâchement sans glisser, on ne garde que lui (comme l'Explorateur).
    collapse_to: Option<String>,
    origin: Option<Point>,
    pos: Point,
    active: bool,
}

/// Largeur de la barre latérale en mode compact.
const COMPACT_WIDTH: f32 = 60.0;
/// Délai entre deux tentatives de reconnexion.
const RETRY_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Split {
    Sidebar,
    Files,
    Local,
}

struct Tab {
    id: u64,
    session: Session,
    /// Terminal local (shell du PC) : pas de connexion, pas de cible.
    local: bool,
    /// Terminal affiché (gardé même après une coupure, pour l'historique).
    term: Option<iced_term::Terminal>,
    /// Le shell s'est terminé (exit) alors que la connexion est toujours là.
    shell_ended: bool,
    /// Mot de passe / phrase de passe gardé en mémoire (jamais sur disque)
    /// pour pouvoir se reconnecter tout seul.
    secret_mem: String,
    /// Position de la souris dans le terminal et menu contextuel ouvert.
    term_cursor: Point,
    menu: Option<TermMenu>,
    files: Files,
    /// sudo accepté pour cette connexion (sans l'enregistrer dans la session).
    sudo_now: bool,
    /// Mot de passe sudo saisi (mémoire seulement).
    sudo_pw: Option<String>,
    /// Inclus dans la saisie diffusée.
    broadcast_on: bool,
    /// Journal de session en cours (partagé avec le fil qui lit le shell).
    log: SharedLog,
    log_path: Option<PathBuf>,
    /// Suivi des performances de la cible.
    mon: lucarne::monitor::Monitor,
    /// Ligne tapée dans le terminal (abréviations).
    line: lucarne::snippets::LineTracker,
}

/// Action d'écriture à rejouer après un refus (via sudo).
#[derive(Debug, Clone)]
enum Pending {
    Upload(Vec<PathBuf>),
    Mkdir(String),
    Rename(String, String),
    Remove(Vec<String>),
    Edit(PathBuf),
    Download(Vec<PendingDownload>),
    /// Ouverture pour édition : (nom dans le dossier courant).
    EditOpen(String),
    Chmod(Vec<String>, String),
}

#[derive(Debug, Clone, Copy)]
struct TermMenu {
    at: Point,
    has_selection: bool,
}

#[derive(Default)]
enum Conn {
    #[default]
    NeedSecret,
    Connecting,
    Failed(ConnectError),
    Ready(Arc<Remote>),
    /// Connexion perdue : on retente toutes les `RETRY_EVERY`.
    Lost {
        attempts: u32,
        last_try: Instant,
        in_flight: bool,
        last_error: String,
    },
}

#[derive(Default)]
struct Files {
    conn: Conn,
    secret: String,
    cwd: String,
    path_input: String,
    entries: Vec<Entry>,
    selected: Vec<String>,
    anchor: Option<String>,
    hovered: Option<String>,
    new_dir: Option<String>,
    rename: Option<String>,
    confirm_delete: bool,
    queue: VecDeque<PathBuf>,
    transfer: Option<(String, f32)>,
    /// Débit du transfert en cours (vitesse, temps restant).
    rate: Option<lucarne::rate::Rate>,
    status: String,
    // Panneau PC
    local_dir: PathBuf,
    local_input: String,
    local_entries: Vec<Entry>,
    local_selected: Vec<String>,
    local_anchor: Option<String>,
    local_hovered: Option<String>,
    /// Récupération en attente : des fichiers existent déjà sur le PC.
    overwrite: Option<Overwrite>,
    /// Fichiers distants ouverts dans un éditeur du PC.
    edits: Vec<RemoteEdit>,
    /// Fichier en cours d'envoi (pour le rejouer en cas de refus).
    current_upload: Option<PathBuf>,
    /// Récupération en cours (idem).
    current_download: Option<Pending>,
    /// Écriture refusée : diagnostic + action à rejouer.
    denied: Option<(Denied, Pending)>,
    /// sudo attend un mot de passe pour cette action.
    sudo_ask: Option<Pending>,
    sudo_input: String,
    /// Boîte « Droits… » ouverte (valeur saisie).
    chmod: Option<String>,
    /// MD5 du dernier envoi (pour l'historique).
    last_md5: Option<String>,
    /// Glisser vers l'explorateur en préparation (fichier en cours de copie locale).
    drag_out: Option<DragOut>,
}

#[derive(Debug, Clone)]
struct PendingDownload {
    name: String,
    size: u64,
    local: PathBuf,
    /// Dossier entier (récupéré récursivement).
    is_dir: bool,
}

struct Overwrite {
    all: Vec<PendingDownload>,
    conflicts: Vec<String>,
}

/// Fichier distant en cours d'édition sur le PC : renvoyé dès qu'il change.
struct RemoteEdit {
    remote_path: String,
    local: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    uploading: bool,
    saves: u32,
}

/// Clic dans une liste : simple, Ctrl (ajoute/retire) ou Maj (plage).
fn click_select(
    sel: &mut Vec<String>,
    anchor: &mut Option<String>,
    entries: &[Entry],
    name: &str,
    m: iced::keyboard::Modifiers,
) {
    if m.command() {
        if let Some(i) = sel.iter().position(|s| s == name) {
            sel.remove(i);
        } else {
            sel.push(name.to_string());
        }
        *anchor = Some(name.to_string());
    } else if m.shift() {
        let pos = |n: &str| entries.iter().position(|e| e.name == n);
        let (Some(a), Some(b)) = (anchor.as_deref().and_then(pos), pos(name)) else {
            *sel = vec![name.to_string()];
            *anchor = Some(name.to_string());
            return;
        };
        let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
        *sel = entries[lo..=hi].iter().map(|e| e.name.clone()).collect();
    } else {
        *sel = vec![name.to_string()];
        *anchor = Some(name.to_string());
    }
}

struct DragOut {
    count: usize,
    released: bool,
}

impl Files {
    fn remote(&self) -> Option<Arc<Remote>> {
        match &self.conn {
            Conn::Ready(r) => Some(r.clone()),
            _ => None,
        }
    }
    /// L'entrée sélectionnée, s'il y en a exactement une.
    fn selected_entry(&self) -> Option<&Entry> {
        match self.selected.as_slice() {
            [s] => self.entries.iter().find(|e| &e.name == s),
            _ => None,
        }
    }
}

/// Entrée/sortie d'un shell distant, transportée dans un message (qui doit
/// être `Clone`) : le premier qui la prend la garde.
#[derive(Clone)]
struct ShellIo(Arc<Mutex<Option<(tokio::sync::mpsc::UnboundedSender<RemoteInput>, tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>)>>>);

impl std::fmt::Debug for ShellIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ShellIo")
    }
}

// ---------------------------------------------------------------------------
// Messages

#[derive(Debug, Clone)]
enum Ed {
    Name(String),
    Host(String),
    Port(String),
    User(String),
    Group(String),
    Auth(AuthMethod),
    KeyPath(String),
    BrowseKey,
    KeyPicked(Option<PathBuf>),
    StartDir(String),
    LocalDir(String),
    BrowseLocalDir,
    LocalDirPicked(Option<PathBuf>),
    Remember(bool),
    UseSudo(bool),
    Favorite(bool),
    Save,
    Cancel,
}

#[derive(Debug, Clone)]
enum Msg {
    // Sessions
    NewSession,
    EditSession(u64),
    DeleteSession(u64),
    ToggleFavorite(u64),
    HoverSession(Option<u64>),
    Connect(u64),
    Editor(Ed),
    Search(String),
    ToggleGroup(String),
    // Onglets
    SelectTab(usize),
    CloseTab(usize),
    Terminal(iced_term::Event),
    RestartShell,
    ShellOpened(u64, Result<ShellIo, String>),
    // Menu contextuel du terminal
    TermCursor(Point),
    TermMenuOpen,
    TermMenuClose,
    TermCopy,
    TermPaste,
    TermPasteText(u64, Option<String>),
    TermClear,
    // Disposition
    DragStart(Split),
    DragMove(Point),
    DragEnd,
    ToggleCompact,
    // Connexion
    Secret(String),
    ConnectFiles,
    Connected(u64, Result<Arc<Remote>, ConnectError>),
    TrustHost,
    ReplaceHostKey,
    Tick,
    ReconnectNow,
    StopReconnect,
    // Navigation
    Listed(u64, Result<(String, Vec<Entry>), String>),
    HoverFile(Option<String>),
    Open(String),
    Up,
    Refresh,
    PathInput(String),
    PathSubmit,
    // Glisser-déposer et transferts
    FileHovered,
    HoverLeft,
    FileDropped(PathBuf),
    UploadPick,
    UploadPicked(Vec<PathBuf>),
    Download,
    DownloadTo(Option<PathBuf>),
    /// Récupérer la sélection (dossiers compris) dans un dossier choisi du PC.
    DownloadToDir(Option<PathBuf>),
    Transfer(u64, Transfer),
    RowPress(Pane, String),
    PressMove(Point),
    /// Toute touche pressée (raccourcis des commandes, puis raccourcis de l'appli).
    Key(iced::keyboard::Key, Modifiers, bool),
    OpenSnippets(Option<u64>),
    NewSnippet,
    SnippetEdit(SnippetEd),
    RunSnippet(u64),
    SnippetConfirm(bool),
    /// Relevé périodique des performances (onglet actif).
    MonTick,
    MonSample(u64, Result<String, String>),
    MonOpen(bool),
    MonSort(lucarne::monitor::ProcSort),
    /// Ouvre un onglet de plus, même si la session est déjà ouverte.
    ConnectNew(u64),
    /// Ouvre un onglet avec le shell du PC (PowerShell…).
    OpenLocalTerm,
    /// Ouvre la fiche d'une copie de la session.
    DuplicateSession(u64),
    /// Barre de défilement du terminal : n lignes au-dessus du bas.
    TermScrollTo(usize),
    /// Position de la souris dans la fenêtre (pour placer les menus).
    Cursor(Point),
    MouseUp,
    CursorLeft,
    HoverPane(Option<Pane>),
    WindowResized(Size),
    // Panneau PC
    ToggleLocal,
    LocalListed(u64, Result<(PathBuf, Vec<Entry>), String>),
    LocalOpen(String),
    LocalHover(Option<String>),
    LocalUp,
    LocalRefresh,
    LocalInput(String),
    LocalSubmit,
    LocalBrowse,
    LocalBrowsed(Option<PathBuf>),
    DownloadInto(Vec<String>),
    OverwriteAll,
    OverwriteSkip,
    OverwriteCancel,
    Modifiers(iced::keyboard::Modifiers),
    Noop,
    // Modifier un fichier distant
    EditRemote,
    EditReady(u64, String, PathBuf, Result<(), String>),
    EditOpened(Result<(), String>),
    EditTransfer(u64, PathBuf, Transfer),
    PrivDone(u64, Pending, Result<String, OpError>),
    SudoOnce,
    SudoAlways,
    DeniedCancel,
    SudoInput(String),
    SudoSubmit,
    SudoCancel,
    EditStop(PathBuf),
    // Graphisme
    ToggleTheme,
    PrefScale(f32),
    PrefTermFont(f32),
    OpenAbout,
    CloseAbout,
    OpenConfigDir,
    // Raccourcis, notifications
    Shortcut(Shortcut),
    ToastClose(u64),
    ToastTick,
    // Menu clic droit sur les fichiers
    ListCursor(Pane, Point),
    FileMenuOpen(Pane, String),
    CopyPath(String),
    LocalOpenSystem(String),
    LocalReveal(String),
    ChmodStart,
    ChmodInput(String),
    ChmodOk,
    SortBy(Pane, remote::SortKey),
    // Historique
    OpenHistory,
    CloseHistory,
    HistoryQuery(String),
    HistoryClear,
    // Assistant clé SSH
    KeyAssistPw(String),
    KeyAssistRun,
    KeyAssistDone(Result<String, String>),
    // Plusieurs cibles
    OpenGroup(String),
    ToggleBroadcast,
    BroadcastInclude(u64),
    BroadcastLine(String),
    BroadcastSend,
    // Journal de session
    ToggleLog,
    OpenLogDir,
    PrefLogAuto(bool),
    PrefMonitor(bool),
    PrefLogDir(String),
    PrefBrowseLogDir,
    PrefLogDirPicked(Option<PathBuf>),
    // Préférences
    OpenPrefs,
    ClosePrefs,
    PrefEditor(String),
    PrefLocalShell(String),
    PrefBrowseShell,
    PrefShellPicked(Option<PathBuf>),
    PrefBrowseEditor,
    PrefEditorPicked(Option<PathBuf>),
    DragOutReady(u64, Result<Vec<PathBuf>, String>),
    DragOutDone(Result<(), String>),
    // Opérations
    NewDirStart,
    NewDirName(String),
    NewDirOk,
    RenameStart,
    RenameName(String),
    RenameOk,
    DeleteAsk,
    DeleteConfirm,
    CancelInline,
}

// ---------------------------------------------------------------------------

impl App {
    fn new() -> (Self, Task<Msg>) {
        let mut a = Self::with_store(Store::load());
        a.history = history::load(500);
        (a, Task::none())
    }

    /// État initial avec un jeu de sessions donné (utilisé aussi par les tests).
    fn with_store(store: Store) -> Self {
        style::set_light(store.prefs.light);
        Self {
                store,
                editor: None,
                confirm_delete_session: None,
                hovered_session: None,
                search: String::new(),
                tabs: vec![],
                active: None,
                next_id: 1,
                hovering_file: false,
                drag: None,
                window_size: Size::new(1400.0, 820.0),
                dnd: None,
                hover_pane: None,
                modifiers: iced::keyboard::Modifiers::default(),
                prefs_open: false,
                about_open: false,
                toasts: vec![],
                history: vec![],
                history_open: false,
                history_query: String::new(),
                history_confirm_clear: false,
                file_menu: None,
                cursor: Point::ORIGIN,
                mon_open: false,
                snippets_open: false,
                snippet_form: None,
                snippet_confirm: None,
                cursor_remote: Point::ORIGIN,
                cursor_local: Point::ORIGIN,
                last_pane: Pane::Remote,
                broadcast: false,
                broadcast_line: String::new(),
                key_assist: KeyAssist::default(),
        }
    }

    fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    fn tab_index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Onglet propriétaire d'un terminal (les terminaux ont leur propre id).
    fn tab_of_term(&self, term_id: u64) -> Option<usize> {
        self.tabs
            .iter()
            .position(|t| t.term.as_ref().is_some_and(|x| x.id == term_id))
    }

    fn active_tab(&mut self) -> Option<&mut Tab> {
        self.active.and_then(|i| self.tabs.get_mut(i))
    }

    /// Mémorise les derniers dossiers de la session (si elle le demande).
    fn remember(&mut self, session_id: u64, remote: Option<String>, local: Option<String>) {
        let Some(s) = self.store.sessions.iter_mut().find(|s| s.id == session_id) else { return };
        if !s.remember_dirs {
            return;
        }
        let mut changed = false;
        if let Some(r) = remote.filter(|r| *r != s.last_dir) {
            s.last_dir = r;
            changed = true;
        }
        if let Some(l) = local.filter(|l| *l != s.last_local_dir) {
            s.last_local_dir = l;
            changed = true;
        }
        if changed {
            self.save_store();
        }
    }

    fn save_store(&mut self) {
        if let Err(e) = self.store.save() {
            if let Some(t) = self.active_tab() {
                t.files.status = format!("Sauvegarde des sessions impossible : {e}");
            }
        }
    }

    /// Point d'entrée : traite le message, puis transforme les nouveaux
    /// messages d'état des onglets en notifications.
    fn update(&mut self, msg: Msg) -> Task<Msg> {
        let keeps_menu = matches!(
            msg,
            Msg::ListCursor(..)
                | Msg::Cursor(_)
                | Msg::FileMenuOpen(..)
                | Msg::HoverFile(_)
                | Msg::LocalHover(_)
                | Msg::HoverPane(_)
                | Msg::Tick
                | Msg::ToastTick
                | Msg::Terminal(_)
                | Msg::Modifiers(_)
                | Msg::PressMove(_)
                | Msg::Transfer(..)
                | Msg::Noop
        );
        if !keeps_menu {
            self.file_menu = None;
        }
        let before: Vec<(u64, String)> = self.tabs.iter().map(|t| (t.id, t.files.status.clone())).collect();
        let task = self.update_inner(msg);
        let changed: Vec<String> = self
            .tabs
            .iter()
            .filter(|t| {
                let old = before.iter().find(|(id, _)| *id == t.id).map(|(_, s)| s.as_str());
                !t.files.status.is_empty() && old != Some(t.files.status.as_str())
            })
            .map(|t| t.files.status.clone())
            .collect();
        for text in changed {
            self.notify(text);
        }
        task
    }

    /// Recalcule, pour chaque terminal, les touches réservées aux commandes.
    fn refresh_pass_keys(&mut self) {
        for t in self.tabs.iter_mut() {
            let keys = pass_keys(&self.store.snippets, &t.session);
            if let Some(term) = t.term.as_mut() {
                term.handle(iced_term::Command::SetPassKeys(keys));
            }
        }
    }

    /// Envoie une commande favorite au terminal actif (et, en diffusion, aux
    /// onglets cochés), après avoir effacé `erase` caractères déjà tapés.
    fn send_snippet(&mut self, id: u64, erase: usize) -> Task<Msg> {
        let Some(sn) = self.store.snippets.iter().find(|x| x.id == id).cloned() else { return Task::none() };
        let Some(a) = self.active else { return Task::none() };
        let mut bytes = vec![0x7f; erase];
        bytes.extend(sn.payload());
        let mut targets = vec![a];
        if self.broadcast && self.tabs[a].broadcast_on {
            for (i, t) in self.tabs.iter().enumerate() {
                if i != a && t.broadcast_on && matches!(t.files.conn, Conn::Ready(_)) {
                    targets.push(i);
                }
            }
        }
        let mut sent = 0;
        for i in targets {
            let t = &mut self.tabs[i];
            if let Some(term) = t.term.as_mut() {
                term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Write(bytes.clone())));
                t.line.reset();
                sent += 1;
            }
        }
        if sent == 0 {
            self.notify("Erreur : pas de terminal ouvert pour envoyer la commande".into());
        } else if sent > 1 {
            self.notify(format!("« {} » envoyé à {sent} cibles", sn.label()));
        }
        Task::none()
    }

    /// Ajoute une notification (sans doublon immédiat).
    fn notify(&mut self, text: String) {
        if self.toasts.last().is_some_and(|x| x.text == text && x.at.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let error = text.starts_with("Erreur");
        let id = self.new_id();
        self.toasts.push(Toast { id, text, error, at: Instant::now() });
        if self.toasts.len() > 4 {
            self.toasts.remove(0);
        }
    }

    /// Ferme les écrans plein panneau (fiche, préférences, historique, à propos).
    fn close_screens(&mut self) {
        self.snippets_open = false;
        self.snippet_form = None;
        self.editor = None;
        self.prefs_open = false;
        self.history_open = false;
        self.about_open = false;
    }

    fn on_shortcut(&mut self, sc: Shortcut) -> Task<Msg> {
        let n = self.tabs.len();
        match sc {
            Shortcut::NewSession => return self.update(Msg::NewSession),
            Shortcut::LocalTerminal => return self.update(Msg::OpenLocalTerm),
            Shortcut::CloseTab => {
                if let Some(i) = self.active {
                    return self.update(Msg::CloseTab(i));
                }
            }
            Shortcut::NextTab | Shortcut::PrevTab if n > 0 => {
                let i = self.active.unwrap_or(0);
                let j = if sc == Shortcut::NextTab { (i + 1) % n } else { (i + n - 1) % n };
                return self.update(Msg::SelectTab(j));
            }
            Shortcut::Search => {
                self.store.layout.compact = false;
                return iced::widget::operation::focus(search_id());
            }
            Shortcut::Rename => return self.update(Msg::RenameStart),
            Shortcut::Delete => return self.update(Msg::DeleteAsk),
            Shortcut::Refresh => return Task::batch([self.update(Msg::Refresh), self.update(Msg::LocalRefresh)]),
            Shortcut::SelectAll => {
                let pane = self.last_pane;
                if let Some(t) = self.active_tab() {
                    let f = &mut t.files;
                    match pane {
                        Pane::Remote => f.selected = f.entries.iter().map(|e| e.name.clone()).collect(),
                        Pane::Local => f.local_selected = f.local_entries.iter().map(|e| e.name.clone()).collect(),
                    }
                }
            }
            Shortcut::FocusNext => return iced::widget::operation::focus_next(),
            Shortcut::FocusPrev => return iced::widget::operation::focus_previous(),
            Shortcut::Escape => {
                self.file_menu = None;
                self.dnd = None;
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                    t.files.chmod = None;
                    t.files.new_dir = None;
                    t.files.rename = None;
                    t.files.confirm_delete = false;
                }
                self.close_screens();
            }
            Shortcut::ZoomIn => return self.update(Msg::PrefScale(0.1)),
            Shortcut::ZoomOut => return self.update(Msg::PrefScale(-0.1)),
            Shortcut::ZoomReset => return self.update(Msg::PrefScale(0.0)),
            _ => {}
        }
        Task::none()
    }

    #[allow(dead_code)]
    fn record(&mut self, items: Vec<history::Item>) {
        for it in items {
            let _ = history::append(&it);
            self.history.insert(0, it);
        }
        self.history.truncate(500);
    }

    fn apply_sorts(&mut self) {
        let l = &self.store.layout;
        for t in &mut self.tabs {
            remote::sort_entries(&mut t.files.entries, l.remote_sort, l.remote_desc);
            remote::sort_entries(&mut t.files.local_entries, l.local_sort, l.local_desc);
        }
    }

    fn update_inner(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            // ---------------- Sessions
            Msg::NewSession => {
                self.close_screens();
                self.editor = Some(Session::new(self.store.next_id()));
            }
            Msg::DuplicateSession(id) => {
                // Copie modifiable : rien n'est enregistré avant « Enregistrer ».
                if let Some(src) = self.store.sessions.iter().find(|s| s.id == id).cloned() {
                    self.close_screens();
                    self.key_assist = KeyAssist::default();
                    let mut copy = src;
                    copy.id = self.store.next_id();
                    copy.name = format!("{} (copie)", copy.label());
                    copy.favorite = false;
                    copy.last_dir.clear();
                    copy.last_local_dir.clear();
                    self.editor = Some(copy);
                }
            }
            Msg::EditSession(id) => {
                self.close_screens();
                self.key_assist = KeyAssist::default();
                self.editor = self.store.sessions.iter().find(|s| s.id == id).cloned();
            }
            Msg::DeleteSession(id) => {
                if self.confirm_delete_session == Some(id) {
                    self.store.sessions.retain(|s| s.id != id);
                    self.confirm_delete_session = None;
                    self.save_store();
                } else {
                    self.confirm_delete_session = Some(id);
                }
            }
            Msg::HoverSession(h) => {
                self.hovered_session = h;
                if self.confirm_delete_session != h {
                    self.confirm_delete_session = None;
                }
            }
            Msg::ToggleFavorite(id) => {
                if let Some(s) = self.store.sessions.iter_mut().find(|s| s.id == id) {
                    s.favorite = !s.favorite;
                }
                self.save_store();
            }
            Msg::Search(q) => self.search = q,
            Msg::ToggleGroup(g) => {
                let c = &mut self.store.layout.collapsed_groups;
                if let Some(i) = c.iter().position(|x| x == &g) {
                    c.remove(i);
                } else {
                    c.push(g);
                }
                self.save_store();
            }
            Msg::Editor(ed) => return self.update_editor(ed),
            Msg::Connect(id) | Msg::ConnectNew(id) => {
                self.close_screens();
                // Session déjà ouverte : on y retourne, sauf si on demande un
                // onglet de plus (bouton ⊕, Ctrl+clic ou clic molette).
                let force = matches!(msg, Msg::ConnectNew(_)) || self.modifiers.control();
                if !force {
                    if let Some(i) = self.tabs.iter().position(|t| t.session.id == id) {
                        return self.update(Msg::SelectTab(i));
                    }
                }
                let Some(session) = self.store.sessions.iter().find(|s| s.id == id).cloned()
                else {
                    return Task::none();
                };
                let tab_id = self.new_id();
                let mut tab = Tab {
                    id: tab_id,
                    term: None,
                    shell_ended: false,
                    secret_mem: String::new(),
                    term_cursor: Point::ORIGIN,
                    menu: None,
                    sudo_now: false,
                    sudo_pw: None,
                    broadcast_on: true,
                    log: Arc::new(Mutex::new(None)),
                    log_path: None,
                    mon: Default::default(),
                    line: Default::default(),
                    local: false,
                    files: Files {
                        path_input: session.initial_remote_dir(),
                        local_dir: session.initial_local_dir(),
                        ..Default::default()
                    },
                    session,
                };
                let connect = if tab.session.auth == AuthMethod::Key {
                    begin_connect(&mut tab)
                } else {
                    Task::none()
                };
                let task = Task::batch([connect, list_local(&tab, tab.files.local_dir.clone())]);
                self.tabs.push(tab);
                self.active = Some(self.tabs.len() - 1);
                return task;
            }

            Msg::OpenLocalTerm => {
                self.close_screens();
                let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("."));
                let mut session = Session::new(0);
                session.name = "Ce PC".into();
                let mut tab = Tab {
                    id: self.new_id(),
                    term: None,
                    shell_ended: false,
                    secret_mem: String::new(),
                    term_cursor: Point::ORIGIN,
                    menu: None,
                    sudo_now: false,
                    sudo_pw: None,
                    broadcast_on: false,
                    log: Arc::new(Mutex::new(None)),
                    log_path: None,
                    mon: Default::default(),
                    line: Default::default(),
                    local: true,
                    files: Files { local_dir: home, ..Default::default() },
                    session,
                };
                let term_id = self.new_id();
                let focus = start_local_shell(&mut tab, term_id, &self.store.prefs, &self.store.snippets);
                let task = Task::batch([focus, list_local(&tab, tab.files.local_dir.clone())]);
                self.tabs.push(tab);
                self.active = Some(self.tabs.len() - 1);
                return task;
            }

            // ---------------- Onglets et terminal
            Msg::SelectTab(i) => {
                self.close_screens();
                self.active = Some(i);
                self.editor = None;
                if let Some(term) = self.tabs.get(i).and_then(|t| t.term.as_ref()) {
                    return iced_term::TerminalView::focus(term.widget_id().clone());
                }
            }
            Msg::CloseTab(i) => {
                if i < self.tabs.len() {
                    let tab = self.tabs.remove(i);
                    stop_log(&tab);
                    if let Some(r) = tab.files.remote() {
                        tokio::spawn(async move { r.close().await });
                    }
                    self.active = if self.tabs.is_empty() { None } else { Some(i.min(self.tabs.len() - 1)) };
                }
            }
            Msg::Terminal(iced_term::Event::BackendCall(term_id, cmd)) => {
                // Abréviations : « toto » + Entrée → la commande favorite.
                if let iced_term::BackendCommand::Write(bytes) = &cmd {
                    if let Some(i) = self.tab_of_term(term_id) {
                        let tab = &mut self.tabs[i];
                        let alt = tab.term.as_ref().is_some_and(|t| t.is_alt_screen());
                        if bytes.as_slice() == b"\r" && !alt {
                            let hit = tab
                                .line
                                .line()
                                .and_then(|l| lucarne::snippets::find_abbrev(&self.store.snippets, &tab.session, l).map(|s| (s.id, l.chars().count(), s.needs_confirm())));
                            if let Some((id, erase, confirm)) = hit {
                                tab.line.reset();
                                if Some(i) == self.active {
                                    if confirm {
                                        self.snippet_confirm = Some((id, erase));
                                        return Task::none();
                                    }
                                    return self.send_snippet(id, erase);
                                }
                            }
                        }
                        self.tabs[i].line.feed(bytes);
                    }
                }
                // Saisie diffusée : les frappes du terminal actif partent aussi vers les autres onglets cochés.
                if self.broadcast {
                    if let iced_term::BackendCommand::Write(bytes) = &cmd {
                        let from_active =
                            self.active.and_then(|a| self.tabs.get(a)).is_some_and(|t| t.broadcast_on && t.term.as_ref().is_some_and(|x| x.id == term_id));
                        if from_active {
                            for t in self.tabs.iter_mut() {
                                if t.broadcast_on && matches!(t.files.conn, Conn::Ready(_)) {
                                    if let Some(x) = t.term.as_mut().filter(|x| x.id != term_id) {
                                        x.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Write(bytes.clone())));
                                    }
                                }
                            }
                        }
                    }
                }
                if let Some(i) = self.tab_of_term(term_id) {
                    let tab = &mut self.tabs[i];
                    let term = tab.term.as_mut().unwrap();
                    if term.handle(iced_term::Command::ProxyToBackend(cmd))
                        == iced_term::actions::Action::Shutdown
                    {
                        // Shell fermé. Connexion perdue → reconnexion ; sinon « exit ».
                        match tab.files.remote() {
                            Some(r) if r.is_closed() => mark_lost(tab, "connexion interrompue"),
                            Some(_) => tab.shell_ended = true,
                            None if tab.local => tab.shell_ended = true,
                            None => {}
                        }
                    }
                }
            }
            Msg::RestartShell => {
                let term_id = self.new_id();
                let Some(i) = self.active else { return Task::none() };
                let Some(tab) = self.tabs.get_mut(i) else { return Task::none() };
                if tab.local {
                    return start_local_shell(tab, term_id, &self.store.prefs, &self.store.snippets);
                }
                return open_shell(tab);
            }
            Msg::ShellOpened(tab_id, res) => {
                let term_id = self.new_id();
                let Some(i) = self.tab_index(tab_id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                match res.map(|io| io.0.lock().unwrap().take()) {
                    Ok(Some((input, output))) => {
                        // Le journal (s'il est actif) lit au passage tout ce que la cible affiche.
                        let (tx, rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
                        let log = tab.log.clone();
                        std::thread::spawn(move || {
                            let mut output = output;
                            while let Some(b) = output.blocking_recv() {
                                if let Some(w) = log.lock().unwrap().as_mut() {
                                    let _ = w.feed(&b, &now_text());
                                }
                                if tx.send(b).is_err() {
                                    break;
                                }
                            }
                        });
                        if let Some(w) = tab.log.lock().unwrap().as_mut() {
                            let _ = w.note(&now_text(), "nouveau shell (reconnexion)");
                        }
                        let auto = self.store.prefs.log_auto && tab.log_path.is_none();
                        let font = self.store.prefs.term_font;
                        let mut term = iced_term::Terminal::new_remote(term_id, term_settings(font), input, rx);
                        term.handle(iced_term::Command::SetPassKeys(pass_keys(&self.store.snippets, &tab.session)));
                        tab.line.reset();
                        let focus = iced_term::TerminalView::focus(term.widget_id().clone());
                        tab.term = Some(term);
                        tab.shell_ended = false;
                        if auto {
                            let folder = self.store.prefs.log_folder();
                            start_log(tab, &folder);
                        }
                        return focus;
                    }
                    Ok(None) => {}
                    Err(e) => tab.files.status = format!("Erreur : ouverture du shell : {e}"),
                }
            }

            // ---------------- Menu contextuel du terminal
            Msg::TermCursor(p) => {
                if let Some(t) = self.active_tab() {
                    t.term_cursor = p;
                }
            }
            Msg::TermMenuOpen => {
                if let Some(t) = self.active_tab() {
                    let has_selection = t.term.as_ref().and_then(|x| x.selection_text()).is_some();
                    t.menu = Some(TermMenu { at: t.term_cursor, has_selection });
                }
            }
            Msg::TermMenuClose => {
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                }
            }
            Msg::TermCopy => {
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                    if let Some(txt) = t.term.as_ref().and_then(|x| x.selection_text()) {
                        return iced::clipboard::write(txt);
                    }
                }
            }
            Msg::TermPaste => {
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                    let id = t.id;
                    return iced::clipboard::read().map(move |txt| Msg::TermPasteText(id, txt));
                }
            }
            Msg::TermPasteText(id, Some(txt)) => {
                if self.broadcast && self.active.and_then(|a| self.tabs.get(a)).is_some_and(|t| t.id == id && t.broadcast_on) {
                    for t in self.tabs.iter_mut().filter(|t| t.id != id && t.broadcast_on) {
                        if let Some(x) = t.term.as_mut() {
                            x.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Paste(txt.clone())));
                        }
                    }
                }
                if let Some(term) = self.tab_index(id).and_then(|i| self.tabs[i].term.as_mut()) {
                    term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Paste(txt)));
                    return iced_term::TerminalView::focus(term.widget_id().clone());
                }
            }
            Msg::TermPasteText(_, None) => {}
            Msg::Key(key, mods, captured) => {
                // 1. Fiche d'une commande : on enregistre la touche pressée.
                if let Some(f) = self.snippet_form.as_mut().filter(|f| f.capturing) {
                    use iced::keyboard::{Key, key::Named};
                    if matches!(key, Key::Named(Named::Escape)) {
                        f.capturing = false;
                        return Task::none();
                    }
                    if let Some(k) = key_spec(&key, mods) {
                        match lucarne::snippets::KeySpec::parse(&k.to_string()) {
                            Ok(k) => {
                                f.s.key = k.to_string();
                                f.error = None;
                                f.capturing = false;
                            }
                            Err(e) => f.error = Some(e),
                        }
                    }
                    return Task::none();
                }
                // 2. Raccourci d'une commande favorite de la session affichée.
                if !self.snippets_open && self.editor.is_none() {
                    if let (Some(k), Some(t)) = (key_spec(&key, mods), self.active.and_then(|a| self.tabs.get(a))) {
                        let hit = lucarne::snippets::for_session(&self.store.snippets, &t.session)
                            .into_iter()
                            .find(|x| lucarne::snippets::KeySpec::parse(&x.key).ok() == Some(k))
                            .map(|x| x.id);
                        if let Some(id) = hit {
                            return self.update(Msg::RunSnippet(id));
                        }
                    }
                }
                // 3. Raccourcis de l'appli.
                if let Some(sc) = shortcut(&key, mods, captured) {
                    return self.on_shortcut(sc);
                }
            }
            Msg::OpenSnippets(edit) => {
                self.close_screens();
                self.snippets_open = true;
                let pick = edit.and_then(|id| self.store.snippets.iter().find(|x| x.id == id)).or(self.store.snippets.first()).cloned();
                self.snippet_form = pick.map(SnippetForm::new);
            }
            Msg::NewSnippet => {
                // Pour toutes les sessions par défaut ; modifiable dans la fiche.
                let scope = lucarne::snippets::Scope::Toutes;
                if !self.snippets_open {
                    self.close_screens();
                    self.snippets_open = true;
                }
                let s = lucarne::snippets::Snippet { id: self.store.next_snippet_id(), scope, ..Default::default() };
                self.snippet_form = Some(SnippetForm::new(s));
                return iced::widget::operation::focus(snippet_name_id());
            }
            Msg::SnippetEdit(ed) => {
                let Some(f) = self.snippet_form.as_mut() else { return Task::none() };
                if !matches!(ed, SnippetEd::Delete) {
                    f.confirm_delete = false;
                }
                match ed {
                    SnippetEd::Name(v) => f.s.name = v,
                    SnippetEd::Command(a) => f.content.perform(a),
                    SnippetEd::Abbrev(v) => f.s.abbrev = v.trim().to_string(),
                    SnippetEd::Capture => {
                        f.capturing = !f.capturing;
                        f.error = None;
                    }
                    SnippetEd::ClearKey => {
                        f.s.key.clear();
                        f.capturing = false;
                    }
                    SnippetEd::Scope(sc) => f.s.scope = sc,
                    SnippetEd::Enter(v) => f.s.enter = v,
                    SnippetEd::Confirm(v) => f.s.confirm = v,
                    SnippetEd::Save => {
                        let mut s = f.s.clone();
                        s.command = f.content.text().trim_end_matches('\n').to_string();
                        if let Ok(k) = lucarne::snippets::KeySpec::parse(&s.key) {
                            s.key = k.to_string();
                        }
                        match s.validate(&self.store.snippets) {
                            Err(e) => f.error = Some(e),
                            Ok(()) => {
                                f.error = None;
                                f.s = s.clone();
                                match self.store.snippets.iter_mut().find(|x| x.id == s.id) {
                                    Some(x) => *x = s.clone(),
                                    None => self.store.snippets.push(s.clone()),
                                }
                                self.save_store();
                                self.refresh_pass_keys();
                                self.notify(format!("Commande « {} » enregistrée", s.label()));
                            }
                        }
                    }
                    SnippetEd::Delete => {
                        if !f.confirm_delete {
                            f.confirm_delete = true;
                        } else {
                            let id = f.s.id;
                            self.store.snippets.retain(|x| x.id != id);
                            self.save_store();
                            self.refresh_pass_keys();
                            self.snippet_form = self.store.snippets.first().cloned().map(SnippetForm::new);
                        }
                    }
                }
            }
            Msg::RunSnippet(id) => {
                let Some(sn) = self.store.snippets.iter().find(|x| x.id == id) else { return Task::none() };
                if sn.needs_confirm() {
                    self.snippet_confirm = Some((id, 0));
                    return Task::none();
                }
                return self.send_snippet(id, 0);
            }
            Msg::SnippetConfirm(ok) => {
                if let Some((id, erase)) = self.snippet_confirm.take() {
                    if ok {
                        return self.send_snippet(id, erase);
                    }
                    // Annulé : on efface l'abréviation tapée pour ne rien laisser sur la ligne.
                    if erase > 0 {
                        if let Some(t) = self.active_tab().and_then(|t| t.term.as_mut()) {
                            t.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Write(vec![0x7f; erase])));
                        }
                    }
                }
            }
            Msg::MonTick => {
                let detail = self.mon_open;
                if !self.store.prefs.monitor {
                    return Task::none();
                }
                if let Some(t) = self.active_tab() {
                    if let (Conn::Ready(r), false) = (&t.files.conn, t.mon.busy) {
                        let r = r.clone();
                        let id = t.id;
                        t.mon.busy = true;
                        return Task::perform(
                            async move {
                                match tokio::time::timeout(Duration::from_secs(8), r.exec_text(&lucarne::monitor::script(detail))).await {
                                    Ok(Ok((_, out, _))) => Ok(out),
                                    Ok(Err(e)) => Err(e),
                                    Err(_) => Err("pas de réponse".into()),
                                }
                            },
                            move |res| Msg::MonSample(id, res),
                        );
                    }
                }
            }
            Msg::MonSample(id, res) => {
                if let Some(i) = self.tab_index(id) {
                    match res {
                        Ok(out) => self.tabs[i].mon.feed(&out),
                        Err(e) => self.tabs[i].mon.fail(e),
                    }
                }
            }
            Msg::MonOpen(open) => {
                self.mon_open = open;
                // Relevé immédiat pour remplir la liste des processus.
                if open {
                    return self.update(Msg::MonTick);
                }
            }
            Msg::MonSort(by) => {
                if let Some(t) = self.active_tab() {
                    t.mon.set_sort(by);
                }
            }
            Msg::TermScrollTo(n) => {
                if let Some(term) = self.active_tab().and_then(|t| t.term.as_mut()) {
                    term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::ScrollTo(n)));
                }
            }
            Msg::TermClear => {
                if let Some(t) = self.active_tab() {
                    t.menu = None;
                    if let Some(term) = t.term.as_mut() {
                        term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::ClearAll));
                        return iced_term::TerminalView::focus(term.widget_id().clone());
                    }
                }
            }

            // ---------------- Disposition
            Msg::DragStart(split) => self.drag = Some(split),
            Msg::DragMove(p) => {
                let l = &mut self.store.layout;
                match self.drag {
                    Some(Split::Sidebar) => l.sidebar_width = p.x.clamp(200.0, 480.0),
                    Some(Split::Files) => {
                        let left = if l.compact { COMPACT_WIDTH } else { l.sidebar_width };
                        l.files_width = (p.x - left - 1.0).clamp(260.0, 1000.0);
                    }
                    Some(Split::Local) => {
                        let h = self.window_size.height;
                        l.local_height = (h - p.y - 4.0).clamp(140.0, (h - 300.0).max(140.0));
                    }
                    None => {}
                }
            }
            Msg::DragEnd => {
                if self.drag.take().is_some() {
                    self.save_store();
                }
            }
            Msg::ToggleCompact => {
                self.store.layout.compact = !self.store.layout.compact;
                self.save_store();
            }

            // ---------------- Connexion
            Msg::Secret(s) => {
                if let Some(t) = self.active_tab() {
                    t.files.secret = s;
                }
            }
            Msg::ConnectFiles => {
                if let Some(t) = self.active_tab() {
                    if !t.files.secret.is_empty() {
                        t.secret_mem = t.files.secret.clone();
                    }
                    return begin_connect(t);
                }
            }
            Msg::Connected(id, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                tab.files.secret.clear();
                match res {
                    Ok(r) => {
                        let was_lost = matches!(tab.files.conn, Conn::Lost { .. });
                        tab.files.conn = Conn::Ready(r);
                        tab.mon.reset();
                        if was_lost {
                            tab.files.status = "Reconnecté".into();
                        }
                        let dir = if tab.files.cwd.is_empty() {
                            tab.files.path_input.clone()
                        } else {
                            tab.files.cwd.clone()
                        };
                        return Task::batch([open_shell(tab), list(tab, dir)]);
                    }
                    Err(e) => {
                        let host_key_issue = !matches!(e, ConnectError::Other(_));
                        match &mut tab.files.conn {
                            // Pendant une reconnexion, on continue d'essayer,
                            // sauf si la clé d'hôte a changé (reflash) : on demande.
                            Conn::Lost { in_flight, last_error, .. } if !host_key_issue => {
                                *in_flight = false;
                                *last_error = e.message();
                            }
                            _ => tab.files.conn = Conn::Failed(e),
                        }
                    }
                }
            }
            Msg::TrustHost | Msg::ReplaceHostKey => {
                if let Some(t) = self.active_tab() {
                    let res = match &t.files.conn {
                        Conn::Failed(ConnectError::UnknownHost { key, .. }) => {
                            remote::trust_host(t.session.host.trim(), t.session.port, key)
                        }
                        Conn::Failed(ConnectError::KeyChanged { key, line, .. }) => {
                            remote::replace_host_key(t.session.host.trim(), t.session.port, key, *line)
                        }
                        _ => return Task::none(),
                    };
                    match res {
                        Ok(()) => return begin_connect(t),
                        Err(e) => t.files.status = format!("Erreur : known_hosts : {e}"),
                    }
                }
            }
            Msg::Tick => {
                let mut tasks = vec![];
                for tab in &mut self.tabs {
                    // Coupure détectée par le keepalive (cible qui redémarre…).
                    if tab.files.remote().is_some_and(|r| r.is_closed()) {
                        mark_lost(tab, "connexion interrompue");
                    }
                    // Fichiers en édition : renvoi dès qu'ils changent sur le PC.
                    if let Some(r) = tab.files.remote() {
                        for ed in &mut tab.files.edits {
                            let now = file_stamp(&ed.local);
                            if !ed.uploading && now.is_some() && now != ed.stamp {
                                ed.stamp = now;
                                ed.uploading = true;
                                let (id, local) = (tab.id, ed.local.clone());
                                let sudo = sudo_for_parts(&tab.session, tab.sudo_now, &tab.sudo_pw, &tab.secret_mem);
                                tasks.push(Task::run(
                                    remote::upload(r.clone(), ed.local.clone(), remote::parent(&ed.remote_path), sudo),
                                    move |x| match x {
                                        Transfer::Progress { .. } => Msg::Noop,
                                        other => Msg::EditTransfer(id, local.clone(), other),
                                    },
                                ));
                            }
                        }
                    }
                    if let Conn::Lost { attempts, last_try, in_flight, .. } = &mut tab.files.conn {
                        if !*in_flight && last_try.elapsed() >= RETRY_EVERY {
                            *attempts += 1;
                            *last_try = Instant::now();
                            *in_flight = true;
                            tasks.push(reconnect(tab));
                        }
                    }
                }
                return Task::batch(tasks);
            }
            Msg::ReconnectNow => {
                if let Some(t) = self.active_tab() {
                    if let Conn::Lost { last_try, .. } = &mut t.files.conn {
                        *last_try = Instant::now() - RETRY_EVERY;
                    }
                }
                return self.update(Msg::Tick);
            }
            Msg::StopReconnect => {
                if let Some(t) = self.active_tab() {
                    t.files.conn = Conn::Failed(ConnectError::Other("Reconnexion arrêtée".into()));
                }
            }

            // ---------------- Navigation
            Msg::Listed(id, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                match res {
                    Ok((cwd, entries)) => {
                        f.path_input = cwd.clone();
                        f.cwd = cwd.clone();
                        f.entries = entries;
                        remote::sort_entries(&mut f.entries, self.store.layout.remote_sort, self.store.layout.remote_desc);
                        f.selected.clear();
                        let sid = self.tabs[i].session.id;
                        self.remember(sid, Some(cwd), None);
                    }
                    Err(e) => {
                        f.path_input = f.cwd.clone();
                        f.status = format!("Erreur : {e}");
                    }
                }
            }
            Msg::HoverFile(h) => {
                if let Some(t) = self.active_tab() {
                    t.files.hovered = h;
                }
            }
            Msg::Open(name) => {
                self.dnd = None;
                if let Some(t) = self.active_tab() {
                    let is_dir = t.files.entries.iter().any(|e| e.name == name && e.is_dir);
                    if is_dir {
                        let dir = remote::join(&t.files.cwd, &name);
                        return list(t, dir);
                    }
                    t.files.selected = vec![name.clone()];
                    if self.store.layout.show_local {
                        return self.update(Msg::DownloadInto(vec![name]));
                    }
                    return self.update(Msg::Download);
                }
            }
            Msg::Up => {
                if let Some(t) = self.active_tab() {
                    let dir = remote::parent(&t.files.cwd);
                    return list(t, dir);
                }
            }
            Msg::Refresh => {
                if let Some(t) = self.active_tab() {
                    let dir = t.files.cwd.clone();
                    return list(t, dir);
                }
            }
            Msg::PathInput(p) => {
                if let Some(t) = self.active_tab() {
                    t.files.path_input = p;
                }
            }
            Msg::PathSubmit => {
                if let Some(t) = self.active_tab() {
                    let dir = t.files.path_input.clone();
                    return list(t, dir);
                }
            }

            // ---------------- Glisser depuis Windows et envois
            Msg::FileHovered => self.hovering_file = true,
            Msg::HoverLeft => self.hovering_file = false,
            Msg::FileDropped(path) => {
                self.hovering_file = false;
                return self.update(Msg::UploadPicked(vec![path]));
            }
            Msg::UploadPick => {
                return Task::perform(
                    async {
                        rfd::AsyncFileDialog::new()
                            .set_title("Fichiers à envoyer sur la cible")
                            .pick_files()
                            .await
                            .map(|v| v.iter().map(|h| h.path().to_path_buf()).collect())
                            .unwrap_or_default()
                    },
                    Msg::UploadPicked,
                );
            }
            Msg::UploadPicked(paths) => {
                if let Some(t) = self.active_tab() {
                    if t.files.remote().is_none() {
                        t.files.status = "Erreur : pas connecté".into();
                        return Task::none();
                    }
                    t.files.queue.extend(paths);
                    return next_upload(t);
                }
            }
            Msg::Download => {
                if let Some(t) = self.active_tab() {
                    match t.files.selected_entry() {
                        Some(e) if !e.is_dir => {
                            let name = e.name.clone();
                            return Task::perform(
                                async move {
                                    rfd::AsyncFileDialog::new()
                                        .set_title("Enregistrer sur le PC")
                                        .set_file_name(name)
                                        .save_file()
                                        .await
                                        .map(|h| h.path().to_path_buf())
                                },
                                Msg::DownloadTo,
                            );
                        }
                        _ if t.files.selected.is_empty() => t.files.status = "Sélectionne un fichier ou un dossier".into(),
                        // Dossier(s) ou plusieurs éléments : on choisit où les ranger.
                        _ => {
                            return Task::perform(
                                async {
                                    rfd::AsyncFileDialog::new()
                                        .set_title("Dossier du PC où récupérer")
                                        .pick_folder()
                                        .await
                                        .map(|h| h.path().to_path_buf())
                                },
                                Msg::DownloadToDir,
                            );
                        }
                    }
                }
            }
            Msg::DownloadTo(Some(local)) => {
                if let Some(t) = self.active_tab() {
                    let Some(e) = t.files.selected_entry().cloned() else { return Task::none() };
                    return start_downloads(t, vec![PendingDownload { name: e.name, size: e.size, local, is_dir: false }]);
                }
            }
            Msg::DownloadToDir(Some(dir)) => {
                if let Some(t) = self.active_tab() {
                    let names = t.files.selected.clone();
                    return download_into(t, names, dir);
                }
            }
            Msg::DownloadToDir(None) => {}
            Msg::DownloadTo(None) => {}
            Msg::Transfer(id, tr) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                match tr {
                    Transfer::Progress { done, total } => {
                        if let Some((label, p)) = tab.files.transfer.as_mut() {
                            *p = if total == 0 { 1.0 } else { done as f32 / total as f32 };
                            let now = Instant::now();
                            let same = tab.files.rate.as_mut().is_some_and(|r| r.label == *label && r.feed(done, total, now));
                            if !same {
                                let mut r = lucarne::rate::Rate::new(label, now);
                                r.feed(done, total, now);
                                tab.files.rate = Some(r);
                            }
                        }
                    }
                    Transfer::Denied(d) => {
                        tab.files.drag_out = None;
                        let p = failed_pending(tab);
                        tab.files.denied = p.map(|p| (d, p));
                    }
                    Transfer::SudoPassword => {
                        tab.sudo_pw = None;
                        tab.files.sudo_ask = failed_pending(tab);
                    }
                    Transfer::Hashed(h) => tab.files.last_md5 = Some(h),
                    Transfer::Finished(res) => {
                        // Vitesse moyenne ajoutée au message (et à l'historique).
                        let avg = tab.files.rate.take().and_then(|r| r.average(Instant::now()));
                        let res = match (res, avg) {
                            (Ok(m), Some(v)) => Ok(format!("{m} · {}", lucarne::rate::fmt_speed(v))),
                            (r, _) => r,
                        };
                        let was_upload = tab.files.transfer.as_ref().is_some_and(|(l, _)| l.starts_with('↑'));
                        let was_download = tab.files.transfer.as_ref().is_some_and(|(l, _)| l.starts_with('↓'));
                        // Historique : envoi (avec MD5) ou récupération.
                        let (ok, detail) = match &res {
                            Ok(m) => (true, m.clone()),
                            Err(e) => (false, e.clone()),
                        };
                        let mut items = vec![];
                        let base = |kind: &str, name: String, size: u64, md5: Option<String>| history::Item {
                            when: chrono::Local::now().timestamp(),
                            session: tab.session.label(),
                            host: tab.session.host.clone(),
                            kind: kind.into(),
                            remote_path: remote::join(&tab.files.cwd, &name),
                            name,
                            size,
                            md5,
                            ok,
                            detail: detail.clone(),
                        };
                        if was_upload {
                            if let Some(p) = &tab.files.current_upload {
                                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                let size = std::fs::metadata(p).map(|m| if m.is_dir() { 0 } else { m.len() }).unwrap_or(0);
                                items.push(base("envoi", name, size, tab.files.last_md5.take()));
                            }
                        }
                        if let (true, Some(Pending::Download(list))) = (was_download, &tab.files.current_download) {
                            for d in list {
                                items.push(base("récupération", d.name.clone(), d.size, None));
                            }
                        }
                        tab.files.current_upload = None;
                        tab.files.current_download = None;
                        tab.files.last_md5 = None;
                        for it in items {
                            let _ = history::append(&it);
                            self.history.insert(0, it);
                        }
                        tab.files.transfer = None;
                        tab.files.status = match res {
                            Ok(m) => m,
                            Err(e) => format!("Erreur : {e}"),
                        };
                        if was_download {
                            let dir = tab.files.local_dir.clone();
                            return list_local(tab, dir);
                        }
                        if was_upload {
                            if tab.files.queue.is_empty() {
                                let dir = tab.files.cwd.clone();
                                return list(tab, dir);
                            }
                            return next_upload(tab);
                        }
                    }
                }
            }

            // ---------------- Glisser vers Windows
            Msg::RowPress(pane, name) => {
                self.last_pane = pane;
                let m = self.modifiers;
                let Some(t) = self.active_tab() else { return Task::none() };
                let f = &mut t.files;
                let (sel, anchor, entries) = match pane {
                    Pane::Remote => {
                        f.confirm_delete = false;
                        (&mut f.selected, &mut f.anchor, &f.entries)
                    }
                    Pane::Local => (&mut f.local_selected, &mut f.local_anchor, &f.local_entries),
                };
                let mut collapse_to = None;
                if !m.command() && !m.shift() && sel.len() > 1 && sel.contains(&name) {
                    // On garde la sélection pour pouvoir la glisser.
                    collapse_to = Some(name.clone());
                } else {
                    click_select(sel, anchor, entries, &name, m);
                }
                if !sel.contains(&name) {
                    self.dnd = None; // Ctrl+clic qui retire l'élément : rien à glisser
                    return Task::none();
                }
                let names = sel.clone();
                let tab = t.id;
                self.dnd = Some(Dnd { tab, src: pane, names, collapse_to, origin: None, pos: Point::ORIGIN, active: false });
            }
            Msg::PressMove(p) => {
                let size = self.window_size;
                let Some(d) = self.dnd.as_mut() else { return Task::none() };
                d.pos = p;
                match d.origin {
                    None => d.origin = Some(p),
                    // Au-delà de quelques pixels avec le bouton enfoncé : c'est un glisser.
                    Some(o) if !d.active && (o.x - p.x).abs() + (o.y - p.y).abs() > 6.0 => d.active = true,
                    _ => {}
                }
                // Un fichier de la cible qui sort de la fenêtre : glisser vers l'explorateur.
                let outside = p.x <= 0.0 || p.y <= 0.0 || p.x >= size.width - 1.0 || p.y >= size.height - 1.0;
                if d.active && d.src == Pane::Remote && outside {
                    return self.update(Msg::CursorLeft);
                }
            }
            Msg::CursorLeft => {
                if let Some(d) = self.dnd.take() {
                    if d.active && d.src == Pane::Remote {
                        if let Some(i) = self.tab_index(d.tab) {
                            return start_drag_out(&mut self.tabs[i], d.names);
                        }
                    }
                }
            }
            Msg::HoverPane(p) => self.hover_pane = p,
            Msg::WindowResized(s) => self.window_size = s,
            Msg::MouseUp => {
                for t in &mut self.tabs {
                    if let Some(d) = t.files.drag_out.as_mut() {
                        d.released = true;
                    }
                }
                let Some(d) = self.dnd.take() else { return Task::none() };
                let Some(i) = self.tab_index(d.tab) else { return Task::none() };
                if !d.active {
                    if let Some(only) = d.collapse_to {
                        let f = &mut self.tabs[i].files;
                        match d.src {
                            Pane::Remote => f.selected = vec![only],
                            Pane::Local => f.local_selected = vec![only],
                        }
                    }
                    return Task::none();
                }
                match (d.src, self.hover_pane) {
                    (Pane::Remote, Some(Pane::Local)) => return self.update(Msg::DownloadInto(d.names)),
                    (Pane::Local, Some(Pane::Remote)) => {
                        let dir = self.tabs[i].files.local_dir.clone();
                        return self.update(Msg::UploadPicked(d.names.iter().map(|n| dir.join(n)).collect()));
                    }
                    _ => {}
                }
            }

            // ---------------- Panneau PC
            Msg::ToggleLocal => {
                self.store.layout.show_local = !self.store.layout.show_local;
                self.save_store();
            }
            Msg::LocalListed(id, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                match res {
                    Ok((dir, entries)) => {
                        f.local_input = dir.display().to_string();
                        f.local_dir = dir.clone();
                        f.local_entries = entries;
                        remote::sort_entries(&mut f.local_entries, self.store.layout.local_sort, self.store.layout.local_desc);
                        f.local_selected.clear();
                        let sid = self.tabs[i].session.id;
                        self.remember(sid, None, Some(dir.display().to_string()));
                    }
                    Err(e) => {
                        f.local_input = f.local_dir.display().to_string();
                        f.status = format!("Erreur : {e}");
                    }
                }
            }
            Msg::LocalOpen(name) => {
                self.dnd = None;
                if let Some(t) = self.active_tab() {
                    let path = t.files.local_dir.join(&name);
                    if path.is_dir() {
                        return list_local(t, path);
                    }
                    if t.local {
                        return open_path(path);
                    }
                    // Double-clic sur un fichier du PC : envoi dans le dossier courant de la cible.
                    return self.update(Msg::UploadPicked(vec![path]));
                }
            }
            Msg::LocalHover(h) => {
                if let Some(t) = self.active_tab() {
                    t.files.local_hovered = h;
                }
            }
            Msg::LocalUp => {
                if let Some(t) = self.active_tab() {
                    if let Some(parent) = t.files.local_dir.parent().map(|p| p.to_path_buf()) {
                        return list_local(t, parent);
                    }
                }
            }
            Msg::LocalRefresh => {
                if let Some(t) = self.active_tab() {
                    let dir = t.files.local_dir.clone();
                    return list_local(t, dir);
                }
            }
            Msg::LocalInput(v) => {
                if let Some(t) = self.active_tab() {
                    t.files.local_input = v;
                }
            }
            Msg::LocalSubmit => {
                if let Some(t) = self.active_tab() {
                    let dir = PathBuf::from(t.files.local_input.trim());
                    return list_local(t, dir);
                }
            }
            Msg::LocalBrowse => {
                let start = self.active.and_then(|i| self.tabs.get(i)).map(|t| t.files.local_dir.clone());
                return Task::perform(
                    async move {
                        let mut d = rfd::AsyncFileDialog::new().set_title("Dossier du PC");
                        if let Some(s) = start {
                            d = d.set_directory(s);
                        }
                        d.pick_folder().await.map(|h| h.path().to_path_buf())
                    },
                    Msg::LocalBrowsed,
                );
            }
            Msg::LocalBrowsed(Some(p)) => {
                if let Some(t) = self.active_tab() {
                    return list_local(t, p);
                }
            }
            Msg::LocalBrowsed(None) => {}
            Msg::DownloadInto(names) => {
                if let Some(t) = self.active_tab() {
                    let dir = t.files.local_dir.clone();
                    return download_into(t, names, dir);
                }
            }
            Msg::OverwriteAll => {
                if let Some(t) = self.active_tab() {
                    if let Some(o) = t.files.overwrite.take() {
                        return start_downloads(t, o.all);
                    }
                }
            }
            Msg::OverwriteSkip => {
                if let Some(t) = self.active_tab() {
                    if let Some(o) = t.files.overwrite.take() {
                        let rest: Vec<PendingDownload> =
                            o.all.into_iter().filter(|p| !o.conflicts.contains(&p.name)).collect();
                        if rest.is_empty() {
                            t.files.status = "Rien à récupérer".into();
                            return Task::none();
                        }
                        return start_downloads(t, rest);
                    }
                }
            }
            Msg::OverwriteCancel => {
                if let Some(t) = self.active_tab() {
                    t.files.overwrite = None;
                }
            }
            Msg::Modifiers(m) => self.modifiers = m,

            // ---------------- Graphisme
            Msg::ToggleTheme => {
                self.store.prefs.light = !self.store.prefs.light;
                style::set_light(self.store.prefs.light);
                for t in &mut self.tabs {
                    if let Some(term) = t.term.as_mut() {
                        term.handle(iced_term::Command::ChangeTheme(Box::new(style::terminal_palette())));
                    }
                }
                self.save_store();
            }
            Msg::PrefScale(delta) => {
                let p = &mut self.store.prefs;
                p.ui_scale = if delta == 0.0 { 1.0 } else { ((p.ui_scale + delta) * 10.0).round() / 10.0 };
                p.ui_scale = p.ui_scale.clamp(0.7, 1.8);
                self.save_store();
            }
            Msg::PrefTermFont(delta) => {
                let p = &mut self.store.prefs;
                p.term_font = if delta == 0.0 { 13.0 } else { (p.term_font + delta).clamp(9.0, 24.0) };
                let font = iced_term::settings::FontSettings { size: p.term_font, font_type: style::MONO, ..Default::default() };
                for t in &mut self.tabs {
                    if let Some(term) = t.term.as_mut() {
                        term.handle(iced_term::Command::ChangeFont(font.clone()));
                    }
                }
                self.save_store();
            }
            Msg::OpenAbout => {
                self.close_screens();
                self.about_open = true;
            }
            Msg::CloseAbout => self.about_open = false,
            Msg::OpenConfigDir => {
                if let Some(dir) = Store::path().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
                    let _ = std::fs::create_dir_all(&dir);
                    return open_path(dir);
                }
            }

            // ---------------- Raccourcis et notifications
            Msg::Shortcut(sc) => return self.on_shortcut(sc),
            Msg::ToastClose(id) => self.toasts.retain(|t| t.id != id),
            Msg::ToastTick => {
                self.toasts.retain(|t| t.at.elapsed() < if t.error { Duration::from_secs(9) } else { Duration::from_secs(4) });
            }

            // ---------------- Menu clic droit, droits, tri
            Msg::Cursor(p) => self.cursor = p,
            Msg::ListCursor(pane, p) => match pane {
                Pane::Remote => self.cursor_remote = p,
                Pane::Local => self.cursor_local = p,
            },
            Msg::FileMenuOpen(pane, name) => {
                self.last_pane = pane;
                // Position dans la fenêtre ; le menu est dessiné par-dessus tout.
                let at = if self.cursor != Point::ORIGIN {
                    self.cursor
                } else {
                    match pane {
                        Pane::Remote => self.cursor_remote,
                        Pane::Local => self.cursor_local,
                    }
                };
                if let Some(t) = self.active_tab() {
                    let f = &mut t.files;
                    let sel = match pane {
                        Pane::Remote => &mut f.selected,
                        Pane::Local => &mut f.local_selected,
                    };
                    if !sel.contains(&name) {
                        *sel = vec![name];
                    }
                    self.file_menu = Some(FileMenu { pane, at });
                }
            }
            Msg::CopyPath(p) => {
                self.notify(format!("Chemin copié : {p}"));
                return iced::clipboard::write(p);
            }
            Msg::LocalOpenSystem(name) => {
                if let Some(t) = self.active_tab() {
                    return open_path(t.files.local_dir.join(name));
                }
            }
            Msg::LocalReveal(name) => {
                if let Some(t) = self.active_tab() {
                    let p = t.files.local_dir.join(name);
                    return Task::perform(
                        async move { tokio::task::spawn_blocking(move || opener::reveal(&p).map_err(|e| e.to_string())).await.map_err(|e| e.to_string())? },
                        |r: Result<(), String>| match r {
                            Ok(()) => Msg::Noop,
                            Err(e) => Msg::EditOpened(Err(e)),
                        },
                    );
                }
            }
            Msg::ChmodStart => {
                if let Some(t) = self.active_tab() {
                    let first = t.files.entries.iter().find(|e| t.files.selected.contains(&e.name));
                    let mode = first.and_then(|e| e.mode).map(|m| format!("{:o}", m & 0o7777)).unwrap_or_else(|| "755".into());
                    t.files.chmod = Some(mode);
                }
            }
            Msg::ChmodInput(v) => {
                if let Some(t) = self.active_tab() {
                    t.files.chmod = Some(v);
                }
            }
            Msg::ChmodOk => {
                if let Some(t) = self.active_tab() {
                    let Some(mode) = t.files.chmod.clone() else { return Task::none() };
                    if !remote::valid_mode(&mode) {
                        t.files.status = format!("Erreur : droits invalides « {mode} » (ex. 755, u+x, go-w)");
                        return Task::none();
                    }
                    t.files.chmod = None;
                    let paths: Vec<String> = t.files.selected.iter().map(|n| remote::join(&t.files.cwd, n)).collect();
                    if paths.is_empty() {
                        return Task::none();
                    }
                    return run_pending(t, Pending::Chmod(paths, mode.trim().to_string()));
                }
            }
            Msg::SortBy(pane, key) => {
                let l = &mut self.store.layout;
                let (k, d) = match pane {
                    Pane::Remote => (&mut l.remote_sort, &mut l.remote_desc),
                    Pane::Local => (&mut l.local_sort, &mut l.local_desc),
                };
                if *k == key {
                    *d = !*d;
                } else {
                    *k = key;
                    // Taille et date : du plus grand / récent au plus petit / ancien d'abord.
                    *d = key != remote::SortKey::Name;
                }
                self.apply_sorts();
                self.save_store();
            }

            // ---------------- Historique
            Msg::OpenHistory => {
                self.close_screens();
                self.history_open = true;
            }
            Msg::CloseHistory => self.history_open = false,
            Msg::HistoryQuery(q) => self.history_query = q,
            Msg::HistoryClear => {
                if self.history_confirm_clear {
                    let _ = history::clear();
                    self.history.clear();
                    self.history_confirm_clear = false;
                } else {
                    self.history_confirm_clear = true;
                }
            }

            // ---------------- Assistant clé SSH
            Msg::KeyAssistPw(v) => self.key_assist.password = v,
            Msg::KeyAssistRun => {
                let Some(s) = self.editor.as_ref() else { return Task::none() };
                if s.host.trim().is_empty() || self.key_assist.password.is_empty() {
                    return Task::none();
                }
                let key = if s.key_path.trim().is_empty() {
                    directories::UserDirs::new()
                        .map(|d| d.home_dir().join(".ssh").join("lucarne_ed25519"))
                        .unwrap_or_else(|| PathBuf::from("lucarne_ed25519"))
                } else {
                    PathBuf::from(remote::expand_home(s.key_path.trim()))
                };
                let (host, port, user) = (s.host.trim().to_string(), s.port, s.user.trim().to_string());
                let pw = std::mem::take(&mut self.key_assist.password);
                self.key_assist.busy = true;
                self.key_assist.result = None;
                return Task::perform(
                    async move { remote::install_key(&host, port, &user, &pw, &key).await.map(|_| key.display().to_string()) },
                    Msg::KeyAssistDone,
                );
            }
            Msg::KeyAssistDone(res) => {
                self.key_assist.busy = false;
                if let (Ok(path), Some(s)) = (&res, self.editor.as_mut()) {
                    s.key_path = path.clone();
                    s.auth = AuthMethod::Key;
                }
                self.key_assist.result = Some(res);
            }

            // ---------------- Plusieurs cibles
            Msg::OpenGroup(g) => {
                let ids: Vec<u64> = self.store.sorted().iter().filter(|s| s.group.trim() == g).map(|s| s.id).collect();
                let tasks: Vec<Task<Msg>> = ids.into_iter().map(|id| self.update(Msg::Connect(id))).collect();
                return Task::batch(tasks);
            }
            Msg::ToggleBroadcast => self.broadcast = !self.broadcast,
            Msg::BroadcastInclude(id) => {
                if let Some(i) = self.tab_index(id) {
                    self.tabs[i].broadcast_on = !self.tabs[i].broadcast_on;
                }
            }
            Msg::BroadcastLine(v) => self.broadcast_line = v,
            Msg::BroadcastSend => {
                let line = std::mem::take(&mut self.broadcast_line);
                let mut n = 0;
                for t in self.tabs.iter_mut().filter(|t| t.broadcast_on && matches!(t.files.conn, Conn::Ready(_))) {
                    if let Some(term) = t.term.as_mut() {
                        let bytes = format!("{line}\r").into_bytes();
                        term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::Write(bytes)));
                        n += 1;
                    }
                }
                self.notify(format!("Commande envoyée à {n} cible(s)"));
            }

            // ---------------- Journal de session
            Msg::ToggleLog => {
                let folder = self.store.prefs.log_folder();
                if let Some(t) = self.active_tab() {
                    if t.local {
                        return Task::none();
                    }
                    match stop_log(t) {
                        Some(p) => {
                            t.log_path = None;
                            t.files.status = format!("Journal enregistré : {}", p.display());
                        }
                        None => start_log(t, &folder),
                    }
                }
            }
            Msg::OpenLogDir => {
                let dir = self.store.prefs.log_folder();
                let _ = std::fs::create_dir_all(&dir);
                return open_path(dir);
            }
            Msg::PrefLogAuto(v) => {
                self.store.prefs.log_auto = v;
                self.save_store();
            }
            Msg::PrefMonitor(v) => {
                self.store.prefs.monitor = v;
                if !v {
                    self.mon_open = false;
                }
                self.save_store();
            }
            Msg::PrefLogDir(v) => self.store.prefs.log_dir = v,
            Msg::PrefBrowseLogDir => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Dossier des journaux").pick_folder().await.map(|h| h.path().to_path_buf()) },
                    Msg::PrefLogDirPicked,
                );
            }
            Msg::PrefLogDirPicked(p) => {
                if let Some(p) = p {
                    self.store.prefs.log_dir = p.display().to_string();
                }
            }
            Msg::Noop => {}

            // ---------------- Modifier un fichier distant
            Msg::EditRemote => {
                if let Some(t) = self.active_tab() {
                    let Some(r) = t.files.remote() else { return Task::none() };
                    let Some(e) = t.files.selected_entry().cloned() else {
                        t.files.status = "Sélectionne un seul fichier à modifier".into();
                        return Task::none();
                    };
                    if e.is_dir {
                        return Task::none();
                    }
                    if e.size > 20 * 1024 * 1024 {
                        t.files.status = "Erreur : fichier trop gros pour être modifié (> 20 Mo)".into();
                        return Task::none();
                    }
                    let remote_path = remote::join(&t.files.cwd, &e.name);
                    if let Some(ed) = t.files.edits.iter().find(|x| x.remote_path == remote_path) {
                        // Déjà en édition : on rouvre simplement l'éditeur.
                        let local = ed.local.clone();
                        let editor = self.store.prefs.editor.clone();
                        return Task::perform(open_in_editor(local, editor), Msg::EditOpened);
                    }
                    let n = t.files.edits.len() + 1;
                    let dir = std::env::temp_dir().join("lucarne").join("edit").join(t.id.to_string()).join(n.to_string());
                    if let Err(err) = std::fs::create_dir_all(&dir) {
                        t.files.status = format!("Erreur : {err}");
                        return Task::none();
                    }
                    let local = dir.join(&e.name);
                    let id = t.id;
                    t.files.transfer = Some((format!("✎ {}", e.name), 0.0));
                    t.files.current_download = Some(Pending::EditOpen(e.name.clone()));
                    let (rp, lp) = (remote_path.clone(), local.clone());
                    let sudo = sudo_for(t);
                    return Task::run(remote::download(r, remote_path, e.size, local, sudo), move |x| match x {
                        Transfer::Finished(res) => Msg::EditReady(id, rp.clone(), lp.clone(), res.map(|_| ())),
                        p => Msg::Transfer(id, p),
                    });
                }
            }
            Msg::EditReady(id, remote_path, local, res) => {
                let editor = self.store.prefs.editor.clone();
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                f.transfer = None;
                f.current_download = None;
                if let Err(e) = res {
                    f.status = format!("Erreur : {e}");
                    return Task::none();
                }
                let stamp = file_stamp(&local);
                f.edits.push(RemoteEdit { remote_path, local: local.clone(), stamp, uploading: false, saves: 0 });
                f.status = "Ouvert dans l'éditeur : chaque enregistrement est renvoyé sur la cible".into();
                return Task::perform(open_in_editor(local, editor), Msg::EditOpened);
            }
            Msg::EditOpened(res) => {
                if let Err(e) = res {
                    self.notify(format!("Erreur : impossible d'ouvrir : {e}"));
                }
            }
            Msg::EditTransfer(id, local, x) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                let Some(ed) = tab.files.edits.iter_mut().find(|e| e.local == local) else { return Task::none() };
                ed.uploading = false;
                let name = ed.remote_path.rsplit('/').next().unwrap_or_default().to_string();
                let remote_path = ed.remote_path.clone();
                let size = std::fs::metadata(&local).map(|m| m.len()).unwrap_or(0);
                match x {
                    Transfer::Hashed(h) => {
                        ed.uploading = true; // le Finished arrive juste après
                        tab.files.last_md5 = Some(h);
                    }
                    Transfer::Finished(res) => {
                        if res.is_ok() {
                            ed.saves += 1;
                        }
                        let it = history::Item {
                            when: chrono::Local::now().timestamp(),
                            session: tab.session.label(),
                            host: tab.session.host.clone(),
                            kind: "édition".into(),
                            name: name.clone(),
                            remote_path,
                            size,
                            md5: tab.files.last_md5.take(),
                            ok: res.is_ok(),
                            detail: res.clone().unwrap_or_else(|e| e),
                        };
                        let _ = history::append(&it);
                        self.history.insert(0, it);
                        tab.files.status = match res {
                            Ok(m) if m.contains('✓') => format!("{name} enregistré sur la cible · MD5 vérifié ✓"),
                            Ok(_) => format!("{name} enregistré sur la cible"),
                            Err(e) => format!("Erreur : {name} non enregistré : {e}"),
                        };
                        let dir = tab.files.cwd.clone();
                        return list(tab, dir);
                    }
                    Transfer::Denied(d) => tab.files.denied = Some((d, Pending::Edit(local))),
                    Transfer::SudoPassword => {
                        tab.sudo_pw = None;
                        tab.files.sudo_ask = Some(Pending::Edit(local));
                    }
                    Transfer::Progress { .. } => {}
                }
            }
            Msg::PrivDone(id, pending, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                match res {
                    Ok(m) => tab.files.status = m,
                    Err(OpError::Denied(d)) => {
                        tab.files.denied = Some((d, pending));
                        return Task::none();
                    }
                    Err(OpError::SudoPassword) => {
                        tab.sudo_pw = None;
                        tab.files.sudo_ask = Some(pending);
                        return Task::none();
                    }
                    Err(OpError::Msg(e)) => tab.files.status = format!("Erreur : {e}"),
                }
                let dir = tab.files.cwd.clone();
                return list(tab, dir);
            }
            Msg::SudoOnce | Msg::SudoAlways => {
                let always = matches!(msg, Msg::SudoAlways);
                let Some(i) = self.active else { return Task::none() };
                let Some((_, pending)) = self.tabs[i].files.denied.take() else { return Task::none() };
                if always {
                    let sid = self.tabs[i].session.id;
                    self.tabs[i].session.use_sudo = true;
                    if let Some(s) = self.store.sessions.iter_mut().find(|s| s.id == sid) {
                        s.use_sudo = true;
                    }
                    self.save_store();
                } else {
                    self.tabs[i].sudo_now = true;
                }
                return run_pending(&mut self.tabs[i], pending);
            }
            Msg::DeniedCancel => {
                if let Some(t) = self.active_tab() {
                    t.files.denied = None;
                    t.files.status = "Écriture annulée".into();
                }
            }
            Msg::SudoInput(v) => {
                if let Some(t) = self.active_tab() {
                    t.files.sudo_input = v;
                }
            }
            Msg::SudoSubmit => {
                if let Some(t) = self.active_tab() {
                    let Some(pending) = t.files.sudo_ask.take() else { return Task::none() };
                    t.sudo_pw = Some(std::mem::take(&mut t.files.sudo_input));
                    return run_pending(t, pending);
                }
            }
            Msg::SudoCancel => {
                if let Some(t) = self.active_tab() {
                    t.files.sudo_ask = None;
                    t.files.sudo_input.clear();
                    t.files.status = "Écriture annulée".into();
                }
            }
            Msg::EditStop(local) => {
                if let Some(t) = self.active_tab() {
                    t.files.edits.retain(|e| e.local != local);
                    let _ = std::fs::remove_file(&local);
                }
            }

            // ---------------- Préférences
            Msg::OpenPrefs => {
                self.close_screens();
                self.prefs_open = true;
            }
            Msg::ClosePrefs => {
                self.prefs_open = false;
                self.save_store();
            }
            Msg::PrefEditor(v) => self.store.prefs.editor = v,
            Msg::PrefLocalShell(v) => self.store.prefs.local_shell = v,
            Msg::PrefBrowseShell => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Shell du terminal local").pick_file().await.map(|h| h.path().to_path_buf()) },
                    Msg::PrefShellPicked,
                );
            }
            Msg::PrefShellPicked(p) => {
                if let Some(p) = p {
                    self.store.prefs.local_shell = p.display().to_string();
                }
            }
            Msg::PrefBrowseEditor => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Éditeur de texte").pick_file().await.map(|h| h.path().to_path_buf()) },
                    Msg::PrefEditorPicked,
                );
            }
            Msg::PrefEditorPicked(p) => {
                if let Some(p) = p {
                    self.store.prefs.editor = p.display().to_string();
                }
            }
            Msg::DragOutReady(id, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let f = &mut self.tabs[i].files;
                let Some(d) = f.drag_out.take() else { return Task::none() };
                f.transfer = None;
                match res {
                    Ok(paths) if !d.released => return os_drag(paths),
                    Ok(paths) => {
                        f.status = format!(
                            "{} fichier(s) prêt(s), mais le bouton a été relâché trop tôt. Copie dans {}",
                            d.count,
                            paths.first().and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_default()
                        )
                    }
                    Err(e) => f.status = format!("Erreur : {e}"),
                }
            }
            Msg::DragOutDone(res) => {
                if let Some(t) = self.active_tab() {
                    t.files.status = match res {
                        Ok(()) => "Glisser terminé".into(),
                        Err(e) => format!("Erreur : glisser : {e}"),
                    };
                }
            }

            // ---------------- Opérations
            Msg::NewDirStart => {
                if let Some(t) = self.active_tab() {
                    t.files.new_dir = Some(String::new());
                    t.files.rename = None;
                }
            }
            Msg::NewDirName(n) => {
                if let Some(t) = self.active_tab() {
                    t.files.new_dir = Some(n);
                }
            }
            Msg::NewDirOk => {
                if let Some(t) = self.active_tab() {
                    let (Some(r), Some(name)) = (t.files.remote(), t.files.new_dir.take()) else {
                        return Task::none();
                    };
                    if name.trim().is_empty() {
                        return Task::none();
                    }
                    let _ = r;
                    let path = remote::join(&t.files.cwd, name.trim());
                    return run_pending(t, Pending::Mkdir(path));
                }
            }
            Msg::RenameStart => {
                if let Some(t) = self.active_tab() {
                    t.files.rename = t.files.selected_entry().map(|e| e.name.clone());
                    t.files.new_dir = None;
                }
            }
            Msg::RenameName(n) => {
                if let Some(t) = self.active_tab() {
                    t.files.rename = Some(n);
                }
            }
            Msg::RenameOk => {
                if let Some(t) = self.active_tab() {
                    let (Some(r), Some(old), Some(new)) =
                        (t.files.remote(), t.files.selected_entry().map(|e| e.name.clone()), t.files.rename.take())
                    else {
                        return Task::none();
                    };
                    if new.trim().is_empty() || new == old {
                        return Task::none();
                    }
                    let _ = r;
                    let from = remote::join(&t.files.cwd, &old);
                    let to = remote::join(&t.files.cwd, new.trim());
                    return run_pending(t, Pending::Rename(from, to));
                }
            }
            Msg::DeleteAsk => {
                if let Some(t) = self.active_tab() {
                    t.files.confirm_delete = !t.files.selected.is_empty();
                }
            }
            Msg::DeleteConfirm => {
                if let Some(t) = self.active_tab() {
                    t.files.confirm_delete = false;
                    let Some(r) = t.files.remote() else { return Task::none() };
                    let names = std::mem::take(&mut t.files.selected);
                    if names.is_empty() {
                        return Task::none();
                    }
                    let _ = r;
                    let paths: Vec<String> = names.iter().map(|n| remote::join(&t.files.cwd, n)).collect();
                    return run_pending(t, Pending::Remove(paths));
                }
            }
            Msg::CancelInline => {
                if let Some(t) = self.active_tab() {
                    t.files.new_dir = None;
                    t.files.rename = None;
                    t.files.confirm_delete = false;
                }
            }
        }
        Task::none()
    }

    fn update_editor(&mut self, ed: Ed) -> Task<Msg> {
        let Some(s) = self.editor.as_mut() else { return Task::none() };
        match ed {
            Ed::Name(v) => s.name = v,
            Ed::Host(v) => s.host = v,
            Ed::Port(v) => {
                if v.is_empty() {
                    s.port = 0;
                } else if let Ok(p) = v.parse() {
                    s.port = p;
                }
            }
            Ed::User(v) => s.user = v,
            Ed::Group(v) => s.group = v,
            Ed::Auth(a) => s.auth = a,
            Ed::KeyPath(v) => s.key_path = v,
            Ed::BrowseKey => {
                let start = directories::UserDirs::new().map(|d| d.home_dir().join(".ssh"));
                return Task::perform(
                    async move {
                        let mut d = rfd::AsyncFileDialog::new().set_title("Clé privée SSH");
                        if let Some(dir) = start {
                            d = d.set_directory(dir);
                        }
                        d.pick_file().await.map(|h| h.path().to_path_buf())
                    },
                    |p| Msg::Editor(Ed::KeyPicked(p)),
                );
            }
            Ed::KeyPicked(p) => {
                if let Some(p) = p {
                    s.key_path = p.display().to_string();
                }
            }
            Ed::StartDir(v) => s.start_dir = v,
            Ed::LocalDir(v) => s.local_dir = v,
            Ed::BrowseLocalDir => {
                return Task::perform(
                    async { rfd::AsyncFileDialog::new().set_title("Dossier du PC").pick_folder().await.map(|h| h.path().to_path_buf()) },
                    |p| Msg::Editor(Ed::LocalDirPicked(p)),
                );
            }
            Ed::LocalDirPicked(p) => {
                if let Some(p) = p {
                    s.local_dir = p.display().to_string();
                }
            }
            Ed::Remember(v) => s.remember_dirs = v,
            Ed::UseSudo(v) => s.use_sudo = v,
            Ed::Favorite(v) => s.favorite = v,
            Ed::Cancel => self.editor = None,
            Ed::Save => {
                if s.host.trim().is_empty() || s.port == 0 {
                    return Task::none();
                }
                let mut s = self.editor.take().unwrap();
                s.group = s.group.trim().to_string();
                match self.store.sessions.iter_mut().find(|x| x.id == s.id) {
                    Some(existing) => *existing = s,
                    None => self.store.sessions.push(s),
                }
                self.save_store();
            }
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Msg> {
        let terms = self.tabs.iter().filter_map(|t| t.term.as_ref().map(|term| term.subscription()));
        let drops = event::listen_with(|e, _, _| match e {
            Event::Window(window::Event::FileDropped(p)) => Some(Msg::FileDropped(p)),
            Event::Window(window::Event::FileHovered(_)) => Some(Msg::FileHovered),
            Event::Window(window::Event::FilesHoveredLeft) => Some(Msg::HoverLeft),
            Event::Window(window::Event::Resized(s)) => Some(Msg::WindowResized(s)),
            Event::Keyboard(iced::keyboard::Event::ModifiersChanged(m)) => Some(Msg::Modifiers(m)),
            _ => None,
        });
        // Position de la souris, utile seulement pour placer un menu clic droit.
        let cursor = event::listen_with(|e, _, _| match e {
            Event::Mouse(iced::mouse::Event::CursorMoved { position }) => Some(Msg::Cursor(position)),
            _ => None,
        });
        // Pendant le redimensionnement d'un panneau, on suit la souris partout.
        let drag = if self.drag.is_some() {
            event::listen_with(|e, _, _| match e {
                Event::Mouse(iced::mouse::Event::CursorMoved { position }) => Some(Msg::DragMove(position)),
                Event::Mouse(iced::mouse::Event::ButtonReleased(_)) => Some(Msg::DragEnd),
                _ => None,
            })
        } else {
            Subscription::none()
        };
        // Bouton relâché n'importe où : fin d'un éventuel glisser de fichier.
        let pressing = self.dnd.is_some() || self.tabs.iter().any(|t| t.files.drag_out.is_some());
        let release = if pressing {
            event::listen_with(|e, _, _| match e {
                Event::Mouse(iced::mouse::Event::ButtonReleased(iced::mouse::Button::Left)) => Some(Msg::MouseUp),
                Event::Mouse(iced::mouse::Event::CursorMoved { position }) => Some(Msg::PressMove(position)),
                Event::Mouse(iced::mouse::Event::CursorLeft) => Some(Msg::CursorLeft),
                _ => None,
            })
        } else {
            Subscription::none()
        };
        // Surveillance des connexions (coupure, reconnexion).
        let watch = if self.tabs.iter().any(|t| matches!(t.files.conn, Conn::Ready(_) | Conn::Lost { .. })) {
            iced::time::every(Duration::from_secs(1)).map(|_| Msg::Tick)
        } else {
            Subscription::none()
        };
        // Performances : un relevé toutes les 2 s sur l'onglet actif seulement,
        // pour ne pas charger une petite cible.
        let mon = if self.store.prefs.monitor
            && self.active.and_then(|i| self.tabs.get(i)).is_some_and(|t| matches!(t.files.conn, Conn::Ready(_)))
        {
            iced::time::every(Duration::from_secs(2)).map(|_| Msg::MonTick)
        } else {
            Subscription::none()
        };
        let keys = event::listen_with(|e, status, _| match e {
            Event::Keyboard(iced::keyboard::Event::KeyPressed { key, modifiers, .. }) => {
                Some(Msg::Key(key, modifiers, status == event::Status::Captured))
            }
            _ => None,
        });
        let toasts = if self.toasts.is_empty() {
            Subscription::none()
        } else {
            iced::time::every(Duration::from_millis(500)).map(|_| Msg::ToastTick)
        };
        Subscription::batch([Subscription::batch(terms).map(Msg::Terminal), drops, cursor, drag, release, watch, mon, keys, toasts])
    }
}

// ---------------------------------------------------------------------------
// Actions asynchrones

fn term_settings(size: f32) -> iced_term::settings::Settings {
    iced_term::settings::Settings {
        font: iced_term::settings::FontSettings { size, font_type: style::MONO, ..Default::default() },
        theme: iced_term::settings::ThemeSettings::new(Box::new(style::terminal_palette())),
        ..Default::default()
    }
}

fn params(tab: &Tab) -> ConnectParams {
    let s = &tab.session;
    let secret = if tab.files.secret.is_empty() { tab.secret_mem.clone() } else { tab.files.secret.clone() };
    let auth = match s.auth {
        AuthMethod::Password => Auth::Password(secret),
        AuthMethod::Key => Auth::Key {
            path: s.key_path.trim().to_string(),
            passphrase: (!secret.is_empty()).then_some(secret),
        },
    };
    ConnectParams { host: s.host.trim().to_string(), port: s.port, user: s.user.trim().to_string(), auth }
}

fn begin_connect(tab: &mut Tab) -> Task<Msg> {
    if tab.session.auth == AuthMethod::Key && tab.session.key_path.trim().is_empty() {
        tab.files.conn = Conn::Failed("Aucune clé privée dans la session".to_string().into());
        return Task::none();
    }
    tab.files.conn = Conn::Connecting;
    let id = tab.id;
    Task::perform(remote::connect(params(tab)), move |r| Msg::Connected(id, r))
}

fn reconnect(tab: &Tab) -> Task<Msg> {
    let id = tab.id;
    Task::perform(remote::connect(params(tab)), move |r| Msg::Connected(id, r))
}

fn mark_lost(tab: &mut Tab, why: &str) {
    if matches!(tab.files.conn, Conn::Ready(_)) {
        tab.files.conn = Conn::Lost {
            attempts: 0,
            last_try: Instant::now() - RETRY_EVERY,
            in_flight: false,
            last_error: why.to_string(),
        };
        tab.files.transfer = None;
        tab.files.queue.clear();
        tab.menu = None;
    }
}

fn open_shell(tab: &mut Tab) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    let id = tab.id;
    Task::perform(
        async move { r.open_shell().await.map(|io| ShellIo(Arc::new(Mutex::new(Some(io))))) },
        move |res| Msg::ShellOpened(id, res),
    )
}

/// Lance le shell du PC dans l'onglet (PTY local : ConPTY sous Windows).
fn start_local_shell(tab: &mut Tab, term_id: u64, prefs: &session::Prefs, snippets: &[lucarne::snippets::Snippet]) -> Task<Msg> {
    let (program, args) = local::shell_command(&prefs.local_shell);
    let mut settings = term_settings(prefs.term_font);
    settings.backend = iced_term::settings::BackendSettings {
        program: program.clone(),
        args,
        env: [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")].into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
        working_directory: Some(tab.files.local_dir.clone()),
    };
    match iced_term::Terminal::new(term_id, settings) {
        Ok(mut term) => {
            term.handle(iced_term::Command::SetPassKeys(pass_keys(snippets, &tab.session)));
            let focus = iced_term::TerminalView::focus(term.widget_id().clone());
            // Onglet local : `host` porte le nom du shell (affiché au-dessus du terminal).
            tab.session.host = local::shell_name(&program);
            tab.term = Some(term);
            tab.shell_ended = false;
            tab.line.reset();
            focus
        }
        Err(e) => {
            tab.files.status = format!("Erreur : impossible de lancer {program} : {e}");
            Task::none()
        }
    }
}

fn list(tab: &mut Tab, dir: String) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    let id = tab.id;
    Task::perform(async move { r.list(&dir).await }, move |res| Msg::Listed(id, res))
}

fn list_local(tab: &Tab, dir: PathBuf) -> Task<Msg> {
    let id = tab.id;
    Task::perform(local::list(dir), move |r| Msg::LocalListed(id, r))
}

/// Récupère des éléments du dossier courant de la cible vers `dir` sur le
/// PC (dossiers compris), en demandant avant d'écraser.
fn download_into(tab: &mut Tab, names: Vec<String>, dir: PathBuf) -> Task<Msg> {
    let all: Vec<PendingDownload> = tab
        .files
        .entries
        .iter()
        .filter(|e| names.contains(&e.name))
        .map(|e| PendingDownload { local: dir.join(&e.name), name: e.name.clone(), size: e.size, is_dir: e.is_dir })
        .collect();
    if all.is_empty() {
        tab.files.status = "Rien à récupérer".into();
        return Task::none();
    }
    let conflicts: Vec<String> = all.iter().filter(|p| p.local.exists()).map(|p| p.name.clone()).collect();
    if !conflicts.is_empty() {
        tab.files.overwrite = Some(Overwrite { all, conflicts });
        return Task::none();
    }
    start_downloads(tab, all)
}

fn start_downloads(tab: &mut Tab, items: Vec<PendingDownload>) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    if tab.files.transfer.is_some() {
        tab.files.status = "Un transfert est déjà en cours".into();
        return Task::none();
    }
    let id = tab.id;
    let label = match items.as_slice() {
        [one] if one.is_dir => format!("↓ {}/", one.name),
        [one] => format!("↓ {}", one.name),
        _ => format!("↓ {} éléments", items.len()),
    };
    tab.files.transfer = Some((label, 0.0));
    tab.files.current_download = Some(Pending::Download(items.clone()));
    let list: Vec<remote::Fetch> = items
        .into_iter()
        .map(|p| remote::Fetch { remote: remote::join(&tab.files.cwd, &p.name), local: p.local, size: p.size, is_dir: p.is_dir })
        .collect();
    let sudo = sudo_for(tab);
    Task::run(remote::download_items(r, list, sudo), move |x| Msg::Transfer(id, x))
}

/// Date de modification + taille, pour détecter un enregistrement.
fn file_stamp(p: &std::path::Path) -> Option<(SystemTime, u64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// Ouvre un fichier dans l'éditeur choisi, sinon avec le programme par
/// défaut du système (Bloc-notes sous Windows si aucune association).
async fn open_in_editor(path: PathBuf, editor: String) -> Result<(), String> {
    tokio::task::spawn_blocking(move || {
        let editor = editor.trim();
        if !editor.is_empty() {
            return std::process::Command::new(editor).arg(&path).spawn().map(|_| ()).map_err(|e| format!("{editor} : {e}"));
        }
        match opener::open(&path) {
            Ok(()) => Ok(()),
            #[cfg(windows)]
            Err(_) => std::process::Command::new("notepad.exe").arg(&path).spawn().map(|_| ()).map_err(|e| e.to_string()),
            #[cfg(not(windows))]
            Err(e) => Err(e.to_string()),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

fn next_upload(tab: &mut Tab) -> Task<Msg> {
    if tab.files.transfer.is_some() {
        return Task::none(); // un transfert à la fois, la file attend
    }
    let (Some(r), Some(path)) = (tab.files.remote(), tab.files.queue.pop_front()) else {
        return Task::none();
    };
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    tab.files.transfer = Some((format!("↑ {name}"), 0.0));
    tab.files.current_upload = Some(path.clone());
    let id = tab.id;
    let sudo = sudo_for(tab);
    Task::run(remote::upload(r, path, tab.files.cwd.clone(), sudo), move |x| Msg::Transfer(id, x))
}

/// Mode d'écriture de l'onglet. Avec une session à mot de passe, on tente
/// d'abord ce mot de passe pour sudo (cas courant d'un compte admin).
fn sudo_for(tab: &Tab) -> Sudo {
    sudo_for_parts(&tab.session, tab.sudo_now, &tab.sudo_pw, &tab.secret_mem)
}

fn sudo_for_parts(s: &Session, now: bool, pw: &Option<String>, login: &str) -> Sudo {
    let password = pw
        .clone()
        .or_else(|| (s.auth == AuthMethod::Password && !login.is_empty()).then(|| login.to_string()));
    Sudo { enabled: s.use_sudo || now, password }
}

/// Action à rejouer quand le transfert en cours vient d'être refusé.
fn failed_pending(tab: &mut Tab) -> Option<Pending> {
    tab.files.transfer = None;
    if let Some(p) = tab.files.current_download.take() {
        return Some(p);
    }
    let mut paths: Vec<PathBuf> = tab.files.current_upload.take().into_iter().collect();
    paths.extend(tab.files.queue.drain(..));
    (!paths.is_empty()).then_some(Pending::Upload(paths))
}

/// Lance (ou relance) une action d'écriture avec le mode d'écriture courant.
fn run_pending(tab: &mut Tab, p: Pending) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    let id = tab.id;
    let sudo = sudo_for(tab);
    match p {
        Pending::Upload(paths) => {
            let mut q: VecDeque<PathBuf> = paths.into();
            q.extend(tab.files.queue.drain(..));
            tab.files.queue = q;
            next_upload(tab)
        }
        Pending::Edit(local) => {
            // Le prochain tick renverra le fichier (avec le nouveau mode).
            if let Some(ed) = tab.files.edits.iter_mut().find(|e| e.local == local) {
                ed.stamp = None;
                ed.uploading = false;
            }
            Task::none()
        }
        Pending::Download(items) => start_downloads(tab, items),
        Pending::EditOpen(name) => {
            tab.files.selected = vec![name];
            Task::done(Msg::EditRemote)
        }
        Pending::Mkdir(path) => {
            let p = Pending::Mkdir(path.clone());
            Task::perform(
                async move { r.mkdir(&path, &sudo).await.map(|_| format!("Dossier {path} créé")) },
                move |res| Msg::PrivDone(id, p.clone(), res),
            )
        }
        Pending::Rename(from, to) => {
            let p = Pending::Rename(from.clone(), to.clone());
            Task::perform(
                async move { r.rename(&from, &to, &sudo).await.map(|_| "Renommé".to_string()) },
                move |res| Msg::PrivDone(id, p.clone(), res),
            )
        }
        Pending::Chmod(paths, mode) => {
            let p = Pending::Chmod(paths.clone(), mode.clone());
            let label = format!("Droits {mode} appliqués ({} élément(s))", paths.len());
            Task::perform(
                async move { r.chmod(&paths, &mode, &sudo).await.map(|_| label) },
                move |res| Msg::PrivDone(id, p.clone(), res),
            )
        }
        Pending::Remove(paths) => {
            let p = Pending::Remove(paths.clone());
            let label = match paths.as_slice() {
                [one] => format!("{} supprimé", one.rsplit('/').next().unwrap_or(one)),
                _ => format!("{} éléments supprimés", paths.len()),
            };
            Task::perform(
                async move { r.remove_many(&paths, &sudo).await.map(|_| label) },
                move |res| Msg::PrivDone(id, p.clone(), res),
            )
        }
    }
}

/// Glisser un fichier de la cible vers l'explorateur : copie locale
/// temporaire, puis glisser natif du système.
fn start_drag_out(tab: &mut Tab, names: Vec<String>) -> Task<Msg> {
    let Some(r) = tab.files.remote() else { return Task::none() };
    let picked: Vec<Entry> = tab.files.entries.iter().filter(|e| names.contains(&e.name)).cloned().collect();
    if picked.is_empty() {
        return Task::none();
    }
    let dir = std::env::temp_dir().join("lucarne").join(tab.id.to_string());
    if let Err(err) = std::fs::create_dir_all(&dir) {
        tab.files.status = format!("Erreur : dossier temporaire : {err}");
        return Task::none();
    }
    let items: Vec<remote::Fetch> = picked
        .iter()
        .map(|e| {
            let local = dir.join(&e.name);
            // Copie d'un glisser précédent : on repart d'un dossier vide.
            if e.is_dir {
                let _ = std::fs::remove_dir_all(&local);
            }
            remote::Fetch { remote: remote::join(&tab.files.cwd, &e.name), local, size: e.size, is_dir: e.is_dir }
        })
        .collect();
    let targets: Vec<PathBuf> = items.iter().map(|i| i.local.clone()).collect();
    tab.files.drag_out = Some(DragOut { count: picked.len(), released: false });
    tab.files.transfer = Some((format!("⇢ {} élément(s)", picked.len()), 0.0));
    let id = tab.id;
    let sudo = sudo_for(tab);
    Task::run(remote::download_items(r, items, sudo), move |x| match x {
        Transfer::Finished(Ok(_)) => Msg::DragOutReady(id, Ok(targets.clone())),
        Transfer::Finished(Err(err)) => Msg::DragOutReady(id, Err(err)),
        progress => Msg::Transfer(id, progress),
    })
}

#[cfg(any(windows, target_os = "macos"))]
fn os_drag(paths: Vec<PathBuf>) -> Task<Msg> {
    use iced::window::raw_window_handle::HasWindowHandle;
    const ICON: &[u8] = include_bytes!("../assets/drag.png");
    window::latest()
        .and_then(move |id| {
            let paths = paths.clone();
            window::run(id, move |w| match w.window_handle() {
                Ok(h) => drag::start_drag(
                    &h,
                    drag::DragItem::Files(paths),
                    drag::Image::Raw(ICON.to_vec()),
                    |_, _| {},
                    drag::Options::default(),
                )
                .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            })
        })
        .map(Msg::DragOutDone)
}

#[cfg(not(any(windows, target_os = "macos")))]
fn os_drag(paths: Vec<PathBuf>) -> Task<Msg> {
    Task::done(Msg::DragOutDone(Err(format!(
        "glisser vers le bureau disponible sous Windows et macOS ; {} fichier(s) copié(s) dans {}",
        paths.len(),
        paths.first().and_then(|p| p.parent()).map(|p| p.display().to_string()).unwrap_or_default()
    ))))
}

/// Ouvre un fichier ou un dossier avec le programme par défaut du système.
fn open_path(p: PathBuf) -> Task<Msg> {
    Task::perform(
        async move { tokio::task::spawn_blocking(move || opener::open(&p).map_err(|e| e.to_string())).await.map_err(|e| e.to_string())? },
        |r: Result<(), String>| match r {
            Ok(()) => Msg::Noop,
            Err(e) => Msg::EditOpened(Err(e)),
        },
    )
}

/// Démarre le journal de l'onglet dans `folder/<session>/<date>.log`.
fn start_log(tab: &mut Tab, folder: &std::path::Path) {
    let dir = folder.join(tlog::safe_name(&tab.session.label()));
    let path = dir.join(format!("{}.log", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
    let res = std::fs::create_dir_all(&dir).and_then(|_| std::fs::File::create(&path));
    match res {
        Ok(f) => {
            let mut w = tlog::LogWriter::new(std::io::BufWriter::new(f));
            let s = &tab.session;
            let _ = w.note(&now_text(), &format!("début du journal — {}@{}:{}", s.user, s.host, s.port));
            *tab.log.lock().unwrap() = Some(w);
            tab.files.status = format!("Journal : {}", path.display());
            tab.log_path = Some(path);
        }
        Err(e) => tab.files.status = format!("Erreur : journal impossible : {e}"),
    }
}

/// Arrête le journal ; renvoie son chemin.
fn stop_log(tab: &Tab) -> Option<PathBuf> {
    let mut g = tab.log.lock().unwrap();
    let mut w = g.take()?;
    let _ = w.note(&now_text(), "fin du journal");
    let _ = w.finish(&now_text());
    tab.log_path.clone()
}

mod view;

// ---------------------------------------------------------------------------
// Tests de la logique de l'interface (sans fenêtre ni réseau).

#[cfg(test)]
mod tests {
    use super::*;
    use iced::keyboard::Modifiers;

    /// Isole la configuration dans un dossier temporaire (jamais celle de l'utilisateur).
    fn app() -> App {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let d = std::env::temp_dir().join(format!("lucarne-ui-{}", std::process::id()));
            // Sûr : fait une seule fois, avant toute lecture.
            unsafe { std::env::set_var("LUCARNE_CONFIG_DIR", d) };
        });
        App::with_store(Store::default())
    }

    fn entries(names: &[&str]) -> Vec<Entry> {
        names.iter().map(|n| Entry { name: n.to_string(), size: 1, ..Default::default() }).collect()
    }

    fn add_session(a: &mut App, auth: AuthMethod, key: &str) -> u64 {
        let id = a.store.next_id();
        let mut s = Session::new(id);
        s.host = "10.0.0.1".into();
        s.auth = auth;
        s.key_path = key.into();
        a.store.sessions.push(s);
        id
    }

    // ------------------------------------------------------------ sélection

    #[test]
    fn selection_clic_ctrl_maj() {
        let e = entries(&["a", "b", "c", "d", "e"]);
        let (mut sel, mut anchor) = (vec![], None);
        click_select(&mut sel, &mut anchor, &e, "b", Modifiers::empty());
        assert_eq!(sel, ["b"]);
        click_select(&mut sel, &mut anchor, &e, "d", Modifiers::CTRL);
        assert_eq!(sel, ["b", "d"], "Ctrl ajoute");
        click_select(&mut sel, &mut anchor, &e, "b", Modifiers::CTRL);
        assert_eq!(sel, ["d"], "Ctrl retire");
        // Comme l'Explorateur : le Ctrl+clic place l'ancre sur « b », même en le retirant.
        click_select(&mut sel, &mut anchor, &e, "a", Modifiers::SHIFT);
        assert_eq!(sel, ["a", "b"], "Maj : plage vers le haut depuis l'ancre");
        click_select(&mut sel, &mut anchor, &e, "e", Modifiers::SHIFT);
        assert_eq!(sel, ["b", "c", "d", "e"], "l'ancre ne bouge pas avec Maj");
        click_select(&mut sel, &mut anchor, &e, "c", Modifiers::empty());
        assert_eq!(sel, ["c"], "clic simple : un seul");
    }

    #[test]
    fn selection_maj_sans_ancre() {
        let e = entries(&["a", "b"]);
        let (mut sel, mut anchor) = (vec![], None);
        click_select(&mut sel, &mut anchor, &e, "b", Modifiers::SHIFT);
        assert_eq!(sel, ["b"]);
    }

    #[test]
    fn sudo_mot_de_passe_de_connexion_essaye_d_abord() {
        let mut s = Session::new(1);
        s.auth = AuthMethod::Password;
        let x = sudo_for_parts(&s, false, &None, "pw");
        assert!(!x.enabled);
        assert_eq!(x.password.as_deref(), Some("pw"));
        let x = sudo_for_parts(&s, true, &Some("autre".into()), "pw");
        assert!(x.enabled);
        assert_eq!(x.password.as_deref(), Some("autre"), "mot de passe sudo saisi prioritaire");
        s.auth = AuthMethod::Key;
        assert_eq!(sudo_for_parts(&s, false, &None, "").password, None, "clé : rien à essayer");
        s.use_sudo = true;
        assert!(sudo_for_parts(&s, false, &None, "").enabled, "option de session");
    }

    // ------------------------------------------------------------ fiche session

    #[test]
    fn creer_une_session() {
        let mut a = app();
        let _ = a.update(Msg::NewSession);
        let _ = a.update(Msg::Editor(Ed::Host("192.168.1.9".into())));
        let _ = a.update(Msg::Editor(Ed::Port("abc".into())));
        assert_eq!(a.editor.as_ref().unwrap().port, 22, "port non numérique ignoré");
        let _ = a.update(Msg::Editor(Ed::Port("".into())));
        let _ = a.update(Msg::Editor(Ed::Save));
        assert!(a.editor.is_some() && a.store.sessions.is_empty(), "port vide : pas d'enregistrement");
        let _ = a.update(Msg::Editor(Ed::Port("2200".into())));
        let _ = a.update(Msg::Editor(Ed::Group("  Labo  ".into())));
        let _ = a.update(Msg::Editor(Ed::UseSudo(true)));
        let _ = a.update(Msg::Editor(Ed::Save));
        assert!(a.editor.is_none());
        let s = &a.store.sessions[0];
        assert_eq!((s.port, s.group.as_str(), s.use_sudo), (2200, "Labo", true));
    }

    #[test]
    fn modifier_puis_annuler() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::EditSession(id));
        let _ = a.update(Msg::Editor(Ed::Host("autre".into())));
        let _ = a.update(Msg::Editor(Ed::Cancel));
        assert_eq!(a.store.sessions[0].host, "10.0.0.1", "Annuler ne modifie rien");
    }

    #[test]
    fn suppression_en_deux_clics_et_annulee_en_quittant() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::DeleteSession(id));
        assert_eq!(a.store.sessions.len(), 1, "premier clic : confirmation");
        let _ = a.update(Msg::HoverSession(None));
        assert_eq!(a.confirm_delete_session, None, "quitter la ligne annule");
        let _ = a.update(Msg::DeleteSession(id));
        let _ = a.update(Msg::DeleteSession(id));
        assert!(a.store.sessions.is_empty());
    }

    #[test]
    fn favoris_groupes_compact() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::ToggleFavorite(id));
        assert!(a.store.sessions[0].favorite);
        let _ = a.update(Msg::ToggleGroup("Labo".into()));
        assert_eq!(a.store.layout.collapsed_groups, ["Labo"]);
        let _ = a.update(Msg::ToggleGroup("Labo".into()));
        assert!(a.store.layout.collapsed_groups.is_empty());
        let _ = a.update(Msg::ToggleCompact);
        assert!(a.store.layout.compact);
    }

    // ------------------------------------------------------------ onglets et connexion

    #[test]
    fn ouvrir_une_session() {
        let mut a = app();
        let sans_cle = add_session(&mut a, AuthMethod::Key, "");
        let pwd = add_session(&mut a, AuthMethod::Password, "");
        let _ = a.update(Msg::Connect(sans_cle));
        assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)), "clé non renseignée : erreur claire");
        let _ = a.update(Msg::Connect(pwd));
        assert!(matches!(a.tabs[1].files.conn, Conn::NeedSecret), "mot de passe : on le demande");
        assert_eq!(a.active, Some(1));
        let _ = a.update(Msg::Connect(sans_cle));
        assert_eq!(a.tabs.len(), 2, "session déjà ouverte : pas de doublon");
        assert_eq!(a.active, Some(0), "… on revient sur son onglet");
        let _ = a.update(Msg::CloseTab(0));
        assert_eq!((a.tabs.len(), a.active), (1, Some(0)));
        let _ = a.update(Msg::CloseTab(0));
        assert_eq!((a.tabs.len(), a.active), (0, None));
    }

    #[test]
    fn reconnexion_echec_reseau_continue_mais_cle_changee_arrete() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        let tab = a.tabs[0].id;
        a.tabs[0].files.conn = Conn::Lost { attempts: 2, last_try: Instant::now(), in_flight: true, last_error: String::new() };
        let _ = a.update(Msg::Connected(tab, Err("Connexion refusée".to_string().into())));
        assert!(matches!(a.tabs[0].files.conn, Conn::Lost { in_flight: false, .. }), "on réessaiera");
        let kp = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[9; 32]);
        let key = russh::keys::PrivateKey::from(kp).public_key().clone();
        let _ = a.update(Msg::Connected(tab, Err(ConnectError::KeyChanged { fingerprint: "SHA256:x".into(), key, line: 1 })));
        assert!(matches!(a.tabs[0].files.conn, Conn::Failed(ConnectError::KeyChanged { .. })), "reflash : on demande");
    }

    #[test]
    fn selection_multiple_et_clic_sur_un_element_deja_selectionne() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        a.tabs[0].files.entries = entries(&["a", "b", "c"]);
        let _ = a.update(Msg::RowPress(Pane::Remote, "a".into()));
        let _ = a.update(Msg::MouseUp);
        let _ = a.update(Msg::Modifiers(Modifiers::SHIFT));
        let _ = a.update(Msg::RowPress(Pane::Remote, "c".into()));
        let _ = a.update(Msg::MouseUp);
        let _ = a.update(Msg::Modifiers(Modifiers::empty()));
        assert_eq!(a.tabs[0].files.selected, ["a", "b", "c"]);
        // Appui sur « b » : la sélection reste (pour pouvoir la glisser)…
        let _ = a.update(Msg::RowPress(Pane::Remote, "b".into()));
        assert_eq!(a.tabs[0].files.selected.len(), 3);
        assert_eq!(a.dnd.as_ref().unwrap().names, ["a", "b", "c"], "on glisserait les trois");
        // … et un simple clic sans glisser ne garde que lui.
        let _ = a.update(Msg::MouseUp);
        assert_eq!(a.tabs[0].files.selected, ["b"]);
    }

    #[test]
    fn glisser_demarre_apres_quelques_pixels() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        a.tabs[0].files.entries = entries(&["a"]);
        let _ = a.update(Msg::RowPress(Pane::Remote, "a".into()));
        let _ = a.update(Msg::PressMove(Point::new(100.0, 100.0)));
        let _ = a.update(Msg::PressMove(Point::new(103.0, 101.0)));
        assert!(!a.dnd.as_ref().unwrap().active, "4 px : pas encore un glisser");
        let _ = a.update(Msg::PressMove(Point::new(110.0, 104.0)));
        assert!(a.dnd.as_ref().unwrap().active);
        let _ = a.update(Msg::HoverPane(Some(Pane::Remote)));
        let _ = a.update(Msg::MouseUp);
        assert!(a.dnd.is_none(), "déposé sur son propre panneau : rien");
    }

    #[test]
    fn panneaux_bornes() {
        let mut a = app();
        let _ = a.update(Msg::DragStart(Split::Sidebar));
        let _ = a.update(Msg::DragMove(Point::new(5.0, 0.0)));
        assert_eq!(a.store.layout.sidebar_width, 200.0);
        let _ = a.update(Msg::DragMove(Point::new(9000.0, 0.0)));
        assert_eq!(a.store.layout.sidebar_width, 480.0);
        let _ = a.update(Msg::DragEnd);
        let _ = a.update(Msg::DragStart(Split::Local));
        let _ = a.update(Msg::DragMove(Point::new(0.0, 0.0)));
        assert_eq!(a.store.layout.local_height, a.window_size.height - 300.0, "le panneau cible garde de la place");
        let _ = a.update(Msg::DragEnd);
        assert!(a.drag.is_none());
    }

    // ------------------------------------------------------------ refus et sudo

    #[test]
    fn envoi_refuse_rejoue_toute_la_file() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        let f = &mut a.tabs[0].files;
        f.current_upload = Some("a".into());
        f.queue = VecDeque::from([PathBuf::from("b"), PathBuf::from("c")]);
        f.transfer = Some(("↑ a".into(), 0.3));
        let tab = a.tabs[0].id;
        let d = Denied { dir: "/etc".into(), user: "admin".into(), owner: "root".into() };
        let _ = a.update(Msg::Transfer(tab, Transfer::Denied(d)));
        let f = &a.tabs[0].files;
        assert!(f.transfer.is_none() && f.queue.is_empty());
        match &f.denied {
            Some((d, Pending::Upload(p))) => {
                assert_eq!((d.user.as_str(), d.owner.as_str()), ("admin", "root"));
                assert_eq!(p, &[PathBuf::from("a"), "b".into(), "c".into()]);
            }
            x => panic!("refus attendu, obtenu {:?}", x.as_ref().map(|x| &x.1)),
        }
    }

    #[test]
    fn toujours_sudo_est_enregistre() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        let d = Denied { dir: "/etc".into(), user: "admin".into(), owner: "root".into() };
        a.tabs[0].files.denied = Some((d.clone(), Pending::Mkdir("/etc/x".into())));
        let _ = a.update(Msg::SudoOnce);
        assert!(a.tabs[0].sudo_now && !a.store.sessions[0].use_sudo, "une fois : pas enregistré");
        a.tabs[0].files.denied = Some((d, Pending::Mkdir("/etc/x".into())));
        let _ = a.update(Msg::SudoAlways);
        assert!(a.store.sessions[0].use_sudo && a.tabs[0].session.use_sudo, "toujours : enregistré");
    }

    #[test]
    fn mot_de_passe_sudo_saisi_puis_garde() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        a.tabs[0].files.sudo_ask = Some(Pending::Remove(vec!["/etc/x".into()]));
        let _ = a.update(Msg::SudoInput("secret".into()));
        let _ = a.update(Msg::SudoSubmit);
        assert_eq!(a.tabs[0].sudo_pw.as_deref(), Some("secret"));
        assert!(a.tabs[0].files.sudo_input.is_empty(), "champ vidé");
        assert!(a.tabs[0].files.sudo_ask.is_none());
    }

    // ------------------------------------------------------------ raccourcis

    fn key(c: &str) -> iced::keyboard::Key {
        iced::keyboard::Key::Character(c.into())
    }

    #[test]
    fn raccourcis_hors_et_dans_le_terminal() {
        use iced::keyboard::Key;
        use iced::keyboard::key::Named;
        let ctrl = Modifiers::CTRL;
        let cs = Modifiers::CTRL | Modifiers::SHIFT;
        // Hors terminal / champ : raccourcis courts.
        assert_eq!(shortcut(&key("t"), ctrl, false), Some(Shortcut::NewSession));
        assert_eq!(shortcut(&key("w"), ctrl, false), Some(Shortcut::CloseTab));
        assert_eq!(shortcut(&Key::Named(Named::F2), Modifiers::empty(), false), Some(Shortcut::Rename));
        assert_eq!(shortcut(&Key::Named(Named::Delete), Modifiers::empty(), false), Some(Shortcut::Delete));
        assert_eq!(shortcut(&key("a"), ctrl, false), Some(Shortcut::SelectAll));
        // Dans le terminal (touche prise) : Ctrl+W et Suppr restent au shell…
        assert_eq!(shortcut(&key("w"), ctrl, true), None);
        assert_eq!(shortcut(&Key::Named(Named::Delete), Modifiers::empty(), true), None);
        assert_eq!(shortcut(&key("a"), ctrl, true), None);
        // … mais les variantes avec Maj marchent partout.
        assert_eq!(shortcut(&key("W"), cs, true), Some(Shortcut::CloseTab));
        assert_eq!(shortcut(&key("T"), cs, true), Some(Shortcut::NewSession));
        assert_eq!(shortcut(&Key::Named(Named::Tab), ctrl, true), Some(Shortcut::NextTab));
        assert_eq!(shortcut(&Key::Named(Named::Tab), cs, true), Some(Shortcut::PrevTab));
        // Zoom, y compris Ctrl+0 en AZERTY (« à »).
        assert_eq!(shortcut(&key("+"), cs, true), Some(Shortcut::ZoomIn));
        assert_eq!(shortcut(&key("à"), ctrl, false), Some(Shortcut::ZoomReset));
        assert_eq!(shortcut(&key("x"), Modifiers::empty(), false), None);
        // Tab : champ suivant dans la fiche ; dans le terminal il reste au shell (complétion).
        assert_eq!(shortcut(&Key::Named(Named::Tab), Modifiers::empty(), false), Some(Shortcut::FocusNext));
        assert_eq!(shortcut(&Key::Named(Named::Tab), Modifiers::SHIFT, false), Some(Shortcut::FocusPrev));
        assert_eq!(shortcut(&Key::Named(Named::Tab), Modifiers::empty(), true), None);
    }

    #[test]
    fn ctrl_a_puis_suppr_demande_confirmation() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        a.tabs[0].files.entries = entries(&["a", "b"]);
        let _ = a.update(Msg::RowPress(Pane::Remote, "a".into()));
        let _ = a.update(Msg::MouseUp);
        let _ = a.update(Msg::Shortcut(Shortcut::SelectAll));
        assert_eq!(a.tabs[0].files.selected, ["a", "b"]);
        let _ = a.update(Msg::Shortcut(Shortcut::Delete));
        assert!(a.tabs[0].files.confirm_delete, "Suppr ne supprime pas directement");
        let _ = a.update(Msg::Shortcut(Shortcut::Escape));
        assert!(!a.tabs[0].files.confirm_delete);
    }

    #[test]
    fn onglet_suivant_en_boucle() {
        let mut a = app();
        for _ in 0..3 {
            let id = add_session(&mut a, AuthMethod::Password, "");
            let _ = a.update(Msg::Connect(id));
        }
        assert_eq!(a.active, Some(2));
        let _ = a.update(Msg::Shortcut(Shortcut::NextTab));
        assert_eq!(a.active, Some(0));
        let _ = a.update(Msg::Shortcut(Shortcut::PrevTab));
        assert_eq!(a.active, Some(2));
    }

    #[test]
    fn zoom_borne_et_reinitialise() {
        let mut a = app();
        for _ in 0..20 {
            let _ = a.update(Msg::Shortcut(Shortcut::ZoomIn));
        }
        assert_eq!(a.store.prefs.ui_scale, 1.8);
        let _ = a.update(Msg::Shortcut(Shortcut::ZoomReset));
        assert_eq!(a.store.prefs.ui_scale, 1.0);
        let _ = a.update(Msg::PrefTermFont(50.0));
        assert_eq!(a.store.prefs.term_font, 24.0);
    }

    // ------------------------------------------------------------ notifications, tri, menus

    #[test]
    fn message_d_etat_devient_notification_sans_doublon() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        let tab = a.tabs[0].id;
        let _ = a.update(Msg::Transfer(tab, Transfer::Finished(Err("disque plein".into()))));
        assert_eq!(a.toasts.len(), 1);
        assert!(a.toasts[0].error && a.toasts[0].text.contains("disque plein"));
        let _ = a.update(Msg::Noop);
        assert_eq!(a.toasts.len(), 1, "état inchangé : pas de nouvelle notification");
        let tid = a.toasts[0].id;
        let _ = a.update(Msg::ToastClose(tid));
        assert!(a.toasts.is_empty());
    }

    #[test]
    fn tri_par_colonne() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        a.tabs[0].files.entries = vec![
            Entry { name: "petit".into(), size: 1, mtime: Some(30), ..Default::default() },
            Entry { name: "gros".into(), size: 900, mtime: Some(10), ..Default::default() },
            Entry { name: "moyen".into(), size: 50, mtime: Some(20), ..Default::default() },
        ];
        let names = |a: &App| a.tabs[0].files.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        let _ = a.update(Msg::SortBy(Pane::Remote, remote::SortKey::Size));
        assert_eq!(names(&a), ["gros", "moyen", "petit"], "taille : plus gros d'abord");
        let _ = a.update(Msg::SortBy(Pane::Remote, remote::SortKey::Size));
        assert_eq!(names(&a), ["petit", "moyen", "gros"], "second clic : inverse");
        let _ = a.update(Msg::SortBy(Pane::Remote, remote::SortKey::Date));
        assert_eq!(names(&a), ["petit", "moyen", "gros"], "date : plus récent d'abord");
        let _ = a.update(Msg::SortBy(Pane::Remote, remote::SortKey::Name));
        assert_eq!(names(&a), ["gros", "moyen", "petit"]);
        assert_eq!(a.store.layout.remote_sort, remote::SortKey::Name);
    }

    #[test]
    fn clic_droit_selectionne_et_droits_preremplis() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        a.tabs[0].files.entries = vec![
            Entry { name: "run.sh".into(), mode: Some(0o750), ..Default::default() },
            Entry { name: "b".into(), ..Default::default() },
        ];
        let _ = a.update(Msg::ListCursor(Pane::Remote, Point::new(40.0, 80.0)));
        let _ = a.update(Msg::FileMenuOpen(Pane::Remote, "run.sh".into()));
        assert_eq!(a.tabs[0].files.selected, ["run.sh"]);
        assert_eq!(a.file_menu.map(|m| (m.pane, m.at)), Some((Pane::Remote, Point::new(40.0, 80.0))));
        let _ = a.update(Msg::ChmodStart);
        assert!(a.file_menu.is_none(), "une action ferme le menu");
        assert_eq!(a.tabs[0].files.chmod.as_deref(), Some("750"));
        let _ = a.update(Msg::ChmodInput("7x7".into()));
        let _ = a.update(Msg::ChmodOk);
        assert!(a.tabs[0].files.status.starts_with("Erreur"), "droits invalides refusés");
    }

    #[test]
    fn theme_clair_et_sombre() {
        let mut a = app();
        let _ = a.update(Msg::ToggleTheme);
        // (la palette globale est partagée entre tests parallèles : on vérifie la préférence)
        assert!(a.store.prefs.light);
        let _ = a.update(Msg::ToggleTheme);
        assert!(!a.store.prefs.light);
    }

    // ------------------------------------------------------------ plusieurs cibles, journal

    #[test]
    fn ouvrir_un_groupe() {
        let mut a = app();
        for g in ["Banc", "Banc", "Labo"] {
            let id = add_session(&mut a, AuthMethod::Password, "");
            a.store.sessions.last_mut().unwrap().group = g.into();
            let _ = id;
        }
        let _ = a.update(Msg::OpenGroup("Banc".into()));
        assert_eq!(a.tabs.len(), 2);
        let _ = a.update(Msg::OpenGroup("Banc".into()));
        assert_eq!(a.tabs.len(), 2, "déjà ouverts : pas de doublons");
    }

    #[test]
    fn diffusion_choix_des_onglets() {
        let mut a = app();
        for _ in 0..2 {
            let id = add_session(&mut a, AuthMethod::Password, "");
            let _ = a.update(Msg::Connect(id));
        }
        let _ = a.update(Msg::ToggleBroadcast);
        assert!(a.broadcast);
        let t0 = a.tabs[0].id;
        let _ = a.update(Msg::BroadcastInclude(t0));
        assert!(!a.tabs[0].broadcast_on && a.tabs[1].broadcast_on);
        let _ = a.update(Msg::BroadcastLine("uptime".into()));
        let _ = a.update(Msg::BroadcastSend);
        assert!(a.broadcast_line.is_empty());
        assert!(a.toasts.last().unwrap().text.contains("0 cible"), "aucune cible connectée ici");
    }

    #[test]
    fn journal_demarre_et_s_arrete() {
        let mut a = app();
        let dir = std::env::temp_dir().join(format!("lucarne-logs-{}", std::process::id()));
        a.store.prefs.log_dir = dir.display().to_string();
        let id = add_session(&mut a, AuthMethod::Password, "");
        a.store.sessions[0].name = "Banc / 2".into();
        let _ = a.update(Msg::Connect(id));
        let _ = a.update(Msg::ToggleLog);
        let path = a.tabs[0].log_path.clone().expect("journal démarré");
        assert!(path.starts_with(dir.join("Banc _ 2")), "un dossier par session, nom sûr : {path:?}");
        a.tabs[0].log.lock().unwrap().as_mut().unwrap().feed(b"\x1b[32mhello\x1b[0m\r\n", "T").unwrap();
        let _ = a.update(Msg::ToggleLog);
        assert!(a.tabs[0].log_path.is_none());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("début du journal") && text.contains("[T] hello") && text.contains("fin du journal"), "{text}");
    }


    // ------------------------------------------------------------ sessions multiples, performances

    #[test]
    fn deuxieme_onglet_sur_la_meme_session() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Password, "");
        let _ = a.update(Msg::Connect(id));
        let _ = a.update(Msg::Connect(id));
        assert_eq!(a.tabs.len(), 1, "clic simple : on revient à l'onglet");
        let _ = a.update(Msg::ConnectNew(id));
        assert_eq!(a.tabs.len(), 2);
        assert_eq!(a.active, Some(1));
        a.modifiers = Modifiers::CTRL;
        let _ = a.update(Msg::Connect(id));
        assert_eq!(a.tabs.len(), 3, "Ctrl+clic ouvre aussi un onglet de plus");
        assert_eq!(view::tab_label_for_tests(&a.tabs, 0), a.tabs[0].session.label());
        assert!(view::tab_label_for_tests(&a.tabs, 2).ends_with("(3)"));
        assert_ne!(a.tabs[1].id, a.tabs[2].id);
    }

    #[test]
    fn dupliquer_une_session() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "~/.ssh/k");
        {
            let s = &mut a.store.sessions[0];
            s.name = "Banc".into();
            s.favorite = true;
            s.group = "Labo".into();
            s.last_dir = "/opt/app".into();
        }
        let _ = a.update(Msg::DuplicateSession(id));
        let e = a.editor.clone().expect("fiche de la copie");
        assert_ne!(e.id, id);
        assert_eq!(e.name, "Banc (copie)");
        assert_eq!((e.host.as_str(), e.group.as_str(), e.key_path.as_str()), ("10.0.0.1", "Labo", "~/.ssh/k"));
        assert!(!e.favorite && e.last_dir.is_empty());
        assert_eq!(a.store.sessions.len(), 1, "rien d'enregistré avant « Enregistrer »");
        let _ = a.update(Msg::Editor(Ed::Save));
        assert_eq!(a.store.sessions.len(), 2);
    }

    #[test]
    fn releve_de_performances_route_vers_le_bon_onglet() {
        let mut a = app();
        for _ in 0..2 {
            let id = add_session(&mut a, AuthMethod::Password, "");
            let _ = a.update(Msg::Connect(id));
        }
        let t0 = a.tabs[0].id;
        a.tabs[0].mon.busy = true;
        let out = String::from_utf8(
            std::process::Command::new("sh").arg("-c").arg(lucarne::monitor::script(false)).output().unwrap().stdout,
        )
        .unwrap();
        let _ = a.update(Msg::MonSample(t0, Ok(out)));
        assert!(!a.tabs[0].mon.busy);
        assert!(a.tabs[0].mon.stats.is_some());
        assert!(a.tabs[1].mon.stats.is_none());
        let _ = a.update(Msg::MonSample(t0, Err("coupé".into())));
        assert!(a.tabs[0].mon.stats.is_some(), "on garde le dernier relevé");
        assert_eq!(a.tabs[0].mon.error.as_deref(), Some("coupé"));
        // Onglet fermé entre-temps : ignoré sans paniquer.
        let _ = a.update(Msg::MonSample(9999, Ok(String::new())));
        let _ = a.update(Msg::MonSort(lucarne::monitor::ProcSort::Mem));
        assert_eq!(a.tabs[1].mon.sort, lucarne::monitor::ProcSort::Mem, "tri sur l'onglet actif");
    }

    #[test]
    fn detail_et_preference_des_performances() {
        let mut a = app();
        assert!(a.store.prefs.monitor, "activé par défaut");
        let _ = a.update(Msg::MonOpen(true));
        assert!(a.mon_open);
        let _ = a.update(Msg::PrefMonitor(false));
        assert!(!a.store.prefs.monitor && !a.mon_open);
        // Pas d'onglet connecté : le relevé ne lance rien.
        let _ = a.update(Msg::MonTick);
        let _ = a.update(Msg::TermScrollTo(10));
    }


    // ------------------------------------------------------------ commandes favorites

    fn snippet(a: &mut App, name: &str, cmd: &str, abbrev: &str, key: &str) -> u64 {
        let _ = a.update(Msg::NewSnippet);
        let _ = a.update(Msg::SnippetEdit(SnippetEd::Name(name.into())));
        let f = a.snippet_form.as_mut().unwrap();
        f.content = iced::widget::text_editor::Content::with_text(cmd);
        f.s.key = key.into();
        let _ = a.update(Msg::SnippetEdit(SnippetEd::Abbrev(abbrev.into())));
        let _ = a.update(Msg::SnippetEdit(SnippetEd::Save));
        a.snippet_form.as_ref().unwrap().s.id
    }

    #[test]
    fn creer_modifier_supprimer_une_commande() {
        let mut a = app();
        let id = snippet(&mut a, "Statut", "systemctl status app\n", " st ", "f9");
        assert_eq!(a.store.snippets.len(), 1);
        let s = &a.store.snippets[0];
        assert_eq!((s.command.as_str(), s.abbrev.as_str(), s.key.as_str()), ("systemctl status app", "st", "F9"), "nettoyé et normalisé");
        // Deuxième commande avec la même abréviation : refusée, rien d'enregistré.
        snippet(&mut a, "Autre", "uptime", "st", "");
        assert_eq!(a.store.snippets.len(), 1);
        assert!(a.snippet_form.as_ref().unwrap().error.as_deref().unwrap().contains("déjà"));
        // Suppression en deux clics.
        let _ = a.update(Msg::OpenSnippets(Some(id)));
        let _ = a.update(Msg::SnippetEdit(SnippetEd::Delete));
        assert_eq!(a.store.snippets.len(), 1);
        let _ = a.update(Msg::SnippetEdit(SnippetEd::Delete));
        assert!(a.store.snippets.is_empty());
    }

    #[test]
    fn capture_d_un_raccourci() {
        use iced::keyboard::{Key, key::Named};
        let mut a = app();
        let _ = a.update(Msg::NewSnippet);
        let _ = a.update(Msg::SnippetEdit(SnippetEd::Capture));
        assert!(a.snippet_form.as_ref().unwrap().capturing);
        // Lettre seule : refusée, on reste en capture.
        let _ = a.update(Msg::Key(Key::Character("r".into()), Modifiers::empty(), true));
        let f = a.snippet_form.as_ref().unwrap();
        assert!(f.capturing && f.error.is_some() && f.s.key.is_empty());
        let _ = a.update(Msg::Key(Key::Named(Named::F5), Modifiers::SHIFT, true));
        let f = a.snippet_form.as_ref().unwrap();
        assert!(!f.capturing && f.error.is_none());
        assert_eq!(f.s.key, "Maj+F5");
        let _ = a.update(Msg::SnippetEdit(SnippetEd::Capture));
        let _ = a.update(Msg::Key(Key::Named(Named::Escape), Modifiers::empty(), false));
        assert!(!a.snippet_form.as_ref().unwrap().capturing, "Échap annule");
        assert_eq!(a.snippet_form.as_ref().unwrap().s.key, "Maj+F5", "sans rien changer");
    }

    #[test]
    fn raccourci_lance_la_commande_avec_confirmation_si_dangereuse() {
        use iced::keyboard::{Key, key::Named};
        let mut a = app();
        let sid = add_session(&mut a, AuthMethod::Password, "");
        let _ = a.update(Msg::Connect(sid));
        let id = snippet(&mut a, "Arrêt", "shutdown -h now", "toto", "F9");
        let _ = a.update(Msg::Shortcut(Shortcut::Escape));
        assert!(!a.snippets_open);
        let _ = a.update(Msg::Key(Key::Named(Named::F9), Modifiers::empty(), false));
        assert_eq!(a.snippet_confirm, Some((id, 0)), "shutdown : confirmation d'office");
        let _ = a.update(Msg::SnippetConfirm(false));
        assert_eq!(a.snippet_confirm, None);
        // Commande sans danger : envoyée directement (ici pas de terminal → message d'erreur).
        let id2 = snippet(&mut a, "Uptime", "uptime", "", "Alt+U");
        let _ = a.update(Msg::Shortcut(Shortcut::Escape));
        let _ = a.update(Msg::Key(Key::Character("u".into()), Modifiers::ALT, false));
        assert_eq!(a.snippet_confirm, None);
        assert!(a.toasts.last().unwrap().text.contains("pas de terminal"));
        let _ = id2;
        // Pendant l'écran des commandes, les raccourcis ne lancent rien.
        let _ = a.update(Msg::OpenSnippets(None));
        let _ = a.update(Msg::Key(Key::Named(Named::F9), Modifiers::empty(), false));
        assert_eq!(a.snippet_confirm, None);
    }

    #[test]
    fn touches_reservees_au_terminal() {
        use iced::keyboard::key::Named;
        use iced_term::bindings::InputKind;
        let mut a = app();
        let s1 = add_session(&mut a, AuthMethod::Password, "");
        snippet(&mut a, "A", "uptime", "", "F9");
        snippet(&mut a, "B", "df -h", "", "Ctrl+Maj+K");
        a.snippet_form.as_mut().unwrap().s.scope = lucarne::snippets::Scope::Session(s1 + 1000);
        let _ = a.update(Msg::SnippetEdit(SnippetEd::Save));
        let sess = a.store.sessions[0].clone();
        let keys = pass_keys(&a.store.snippets, &sess);
        assert_eq!(keys, vec![(InputKind::KeyCode(Named::F9), Modifiers::empty())], "B est pour une autre session");
        assert_eq!(
            key_spec(&iced::keyboard::Key::Character("K".into()), Modifiers::CTRL | Modifiers::SHIFT).unwrap().to_string(),
            "Ctrl+Maj+K"
        );
    }

    // ------------------------------------------------------------ dossiers, débit, terminal local

    #[test]
    fn recuperer_des_dossiers_demande_avant_de_fusionner() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        let pc = std::env::temp_dir().join(format!("lucarne-ui-dl-{}", std::process::id()));
        std::fs::create_dir_all(pc.join("projet")).unwrap();
        let f = &mut a.tabs[0].files;
        f.local_dir = pc;
        f.entries = ["projet", "neuf"].iter().map(|n| Entry { name: n.to_string(), is_dir: true, ..Default::default() }).collect();
        let _ = a.update(Msg::DownloadInto(vec!["projet".into(), "neuf".into()]));
        let o = a.tabs[0].files.overwrite.as_ref().expect("confirmation avant de fusionner dans un dossier existant");
        assert_eq!(o.conflicts, vec!["projet"]);
        assert!(o.all.len() == 2 && o.all.iter().all(|p| p.is_dir));
    }

    #[test]
    fn debit_suivi_pendant_le_transfert_puis_efface() {
        let mut a = app();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        let tab = a.tabs[0].id;
        a.tabs[0].files.transfer = Some(("↓ projet/".into(), 0.0));
        let _ = a.update(Msg::Transfer(tab, Transfer::Progress { done: 1000, total: 4000 }));
        let f = &a.tabs[0].files;
        assert_eq!(f.transfer.as_ref().unwrap().1, 0.25);
        assert_eq!(f.rate.as_ref().unwrap().label, "↓ projet/");
        // Un autre transfert repart de zéro.
        a.tabs[0].files.transfer = Some(("↑ b".into(), 0.0));
        let _ = a.update(Msg::Transfer(tab, Transfer::Progress { done: 10, total: 100 }));
        assert_eq!(a.tabs[0].files.rate.as_ref().unwrap().label, "↑ b");
        let _ = a.update(Msg::Transfer(tab, Transfer::Finished(Ok("b envoyé".into()))));
        let f = &a.tabs[0].files;
        assert!(f.rate.is_none() && f.transfer.is_none());
        assert_eq!(f.status, "b envoyé", "trop court pour afficher une vitesse moyenne");
    }

    #[test]
    fn terminal_local_sans_connexion() {
        let mut a = app();
        let _ = a.update(Msg::OpenLocalTerm);
        let t = &a.tabs[0];
        assert!(t.local && t.term.is_some(), "shell local lancé : {}", t.files.status);
        assert!(!t.session.host.is_empty(), "nom du shell affiché");
        assert!(!t.broadcast_on, "hors diffusion");
        let _ = a.update(Msg::ToggleLog);
        assert!(a.tabs[0].log_path.is_none(), "pas de journal pour le terminal local");
        let _ = a.update(Msg::Shortcut(Shortcut::LocalTerminal));
        assert_eq!(a.tabs.len(), 2);
        assert_eq!(crate::view::tab_label_for_tests(&a.tabs, 1), "Ce PC (2)");
        let _ = a.update(Msg::Tick);
        assert!(matches!(a.tabs[0].files.conn, Conn::NeedSecret), "jamais de reconnexion");
        let _ = a.update(Msg::CloseTab(1));
        let _ = a.update(Msg::CloseTab(0));
        assert!(a.tabs.is_empty());
    }

    #[test]
    fn ctrl_maj_l_reserve() {
        let m = Modifiers::CTRL | Modifiers::SHIFT;
        assert_eq!(shortcut(&key("L"), m, true), Some(Shortcut::LocalTerminal), "marche aussi depuis le terminal");
    }

    #[test]
    fn vue_construite_dans_les_nouveaux_etats() {
        let mut a = app();
        let _ = a.view();
        let _ = a.update(Msg::OpenLocalTerm);
        let _ = a.view();
        let id = add_session(&mut a, AuthMethod::Key, "k");
        let _ = a.update(Msg::Connect(id));
        let tab = a.tabs[1].id;
        a.tabs[1].files.transfer = Some(("↓ un dossier au nom vraiment très très long/".into(), 0.0));
        let _ = a.update(Msg::Transfer(tab, Transfer::Progress { done: 1, total: 10 }));
        let _ = a.view();
        let _ = a.update(Msg::ToggleBroadcast);
        let _ = a.view();
        let _ = a.update(Msg::OpenPrefs);
        let _ = a.view();
    }
}
