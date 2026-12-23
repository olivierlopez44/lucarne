//! Messages de l'application (modèle Elm d'iced).

use super::*;

#[derive(Debug, Clone)]
pub(crate) enum SnippetEd {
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

#[derive(Debug, Clone)]
pub(crate) enum Ed {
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
    FollowCd(bool),
    Jump(Option<u64>),
    Tunnel(TunnelEd),
    /// Réglages du port série ; aucun : session SSH.
    Serial(Option<serial::Settings>),
    /// Réglages de l'écran VNC.
    Vnc(lucarne::vnc::Settings),
    /// Réglages du bureau à distance.
    Rdp(lucarne::rdp::Settings),
    Save,
    Cancel,
}

/// Tunnels de la fiche (rang dans la liste).
#[derive(Debug, Clone)]
pub(crate) enum TunnelEd {
    Add,
    Remove(usize),
    Port(usize, String),
    Host(usize, String),
    Dest(usize, String),
}

/// Réponse à un conflit d'édition (le fichier a changé sur la cible).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EditChoice {
    /// Envoyer quand même la copie du PC.
    Overwrite,
    /// Récupérer leur version à côté de la copie du PC, pour comparer.
    Theirs,
    /// Ne rien envoyer pour l'instant.
    Later,
}

#[derive(Debug, Clone)]
pub(crate) enum Msg {
    // Sessions
    NewSession,
    /// Importer les machines de ~/.ssh/config.
    ImportSsh,
    EditSession(u64),
    DeleteSession(u64),
    ToggleFavorite(u64),
    HoverSession(Option<u64>),
    Connect(u64),
    Editor(Ed),
    /// Chercher les ports série du PC.
    SerialScan,
    SerialPorts(Vec<serial::Port>),
    Ssh(SshMsg),
    Search(String),
    ToggleGroup(String),
    // Onglets
    SelectTab(usize),
    CloseTab(usize),
    /// Croix de la fenêtre.
    CloseWindow,
    /// Fermer malgré tout (`true`) ou revenir.
    CloseConfirm(bool),
    Terminal(iced_term::Event),
    RestartShell,
    ShellOpened(u64, Result<ShellIo, String>),
    /// Dossier courant du shell (suivi du terminal) ; `true` au relevé initial.
    ShellCwd(u64, bool, Option<String>),
    // Menu contextuel du terminal
    TermCursor(Point),
    TermMenuOpen,
    TermMenuClose,
    TermCopy,
    TermPaste,
    TermPasteText(u64, Option<String>),
    TermClear,
    // Recherche dans le terminal
    FindOpen,
    FindQuery(String),
    FindStep(iced_term::SearchStep),
    FindClose,
    // Disposition
    DragStart(Split),
    DragMove(Point),
    DragEnd,
    ToggleCompact,
    // Connexion
    Secret(String),
    RelaySecret(String),
    ConnectFiles,
    Connected(u64, Result<Arc<Remote>, ConnectError>),
    TrustHost,
    ReplaceHostKey,
    /// État d'un tunnel : onglet, rang dans la session.
    Tunnel(u64, usize, remote::TunnelState),
    Vnc(VncMsg),
    SerialEvent(u64, serial::Event),
    /// Libérer le port série (`true`) ou le reprendre.
    SerialPause(bool),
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
    /// Remplacer (`true`) ou non les éléments qui existent déjà sur la cible.
    UploadReplace(bool),
    TransferCancel,
    /// Comparer le dossier affiché du PC à celui de la cible.
    SyncCompare,
    SyncReady(u64, Result<remote::Plan, OpError>),
    SyncSend,
    SyncCancel,
    Modifiers(iced::keyboard::Modifiers),
    Noop,
    // Modifier un fichier distant
    EditRemote,
    EditReady(u64, String, PathBuf, Result<(), String>),
    EditOpened(Result<(), String>),
    EditTransfer(u64, PathBuf, Transfer),
    /// MD5 actuel du fichier sur la cible, avant de renvoyer la copie du PC.
    EditChecked(u64, PathBuf, Option<String>),
    EditConflict(PathBuf, EditChoice),
    /// Leur version récupérée (copie du PC, chemin de leur version, MD5).
    EditTheirs(u64, PathBuf, PathBuf, String, Result<(), String>),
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
    // Mise à jour de Lucarne
    PrefAutoUpdate(bool),
    UpdateRun,
    UpdateDone(Result<update::Outcome, String>),
    UpdateRestart,
    UpdatePage,
    UpdateHide,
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
