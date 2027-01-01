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
    OnConnect(String),
    Jump(Option<u64>),
    Tunnel(TunnelEd),
    /// Déplie ou replie les options avancées.
    Advanced(bool),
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
    /// Renoncer à la connexion en cours, ou à une clé d'hôte.
    CancelConnect,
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
    /// Onglet, numéro de la demande, réponse.
    Listed(u64, u64, Result<(String, Vec<Entry>), String>),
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
    /// Éléments du PC à envoyer sur la cible d'un onglet (aucun : l'onglet affiché).
    UploadPicked(Option<u64>, Vec<PathBuf>),
    Download,
    /// Fichier à récupérer, à l'endroit choisi sur le PC. L'onglet et les
    /// éléments sont ceux du moment où la fenêtre de choix s'est ouverte.
    DownloadTo(u64, PendingDownload),
    /// Idem pour plusieurs éléments (dossiers compris), dans un dossier choisi.
    DownloadToDir(u64, Vec<PendingDownload>),
    /// Onglet, transfert de la liste, avancement.
    Transfer(u64, u64, Transfer),
    /// Copier la sélection de la cible affichée vers la cible d'un autre onglet.
    SendToTab(u64),
    /// Lance ce qui attend dans la liste de cet onglet.
    StartJobs(u64),
    RowPress(Pane, String),
    PressMove(Point),
    /// Toute touche pressée (raccourcis des commandes, puis raccourcis de l'appli).
    Key(iced::keyboard::Key, Modifiers, bool),
    OpenSnippets(Option<u64>),
    NewSnippet,
    SnippetEdit(SnippetEd),
    RunSnippet(u64),
    SnippetConfirm(bool),
    CloseSnippets,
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
    MouseUp,
    CursorLeft,
    HoverPane(Option<Pane>),
    WindowResized(Size),
    // Panneau PC
    ToggleLocal,
    LocalListed(u64, u64, Result<(PathBuf, Vec<Entry>), String>),
    LocalOpen(String),
    LocalHover(Option<String>),
    LocalUp,
    LocalRefresh,
    LocalInput(String),
    LocalSubmit,
    LocalBrowse,
    LocalBrowsed(u64, PathBuf),
    DownloadInto(Vec<String>),
    OverwriteAll,
    OverwriteSkip,
    OverwriteCancel,
    /// Remplacer (`true`) ou non les éléments qui existent déjà sur la cible.
    UploadReplace(bool),
    /// Un transfert de la liste ; aucun : tous.
    TransferCancel(Option<u64>),
    /// Comparer le dossier affiché du PC à celui de la cible.
    SyncCompare,
    SyncReady(u64, Result<remote::Plan, OpError>),
    SyncSend,
    SyncCancel,
    Modifiers(iced::keyboard::Modifiers),
    Noop,
    // Modifier un fichier distant
    EditRemote,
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
    OpenManual,
    // Raccourcis, notifications
    ToastClose(u64),
    ToastTick,
    // Menu clic droit sur les fichiers
    /// Défilement d'une liste (pixels depuis le haut).
    ListScroll(Pane, f32),
    FileMenuOpen(Pane, String),
    CopyPath(String),
    LocalOpenSystem(String),
    LocalReveal(String),
    ChmodStart,
    ChmodInput(String),
    ChmodOk,
    SortBy(Pane, remote::SortKey),
    /// Texte du filtre d'une liste.
    Filter(Pane, String),
    /// Entrée dans le filtre : ouvrir la ligne choisie, ou la seule affichée.
    FilterOpen(Pane),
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
    /// Rouvrir les sessions ouvertes la dernière fois.
    ReopenTabs,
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
