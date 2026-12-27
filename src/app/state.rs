//! État d'un onglet (connexion, terminal, panneaux de fichiers) et petits types de l'interface.

use super::*;

#[derive(Debug, Clone)]
pub(crate) struct Toast {
    pub(crate) id: u64,
    pub(crate) text: String,
    pub(crate) error: bool,
    pub(crate) at: Instant,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct FileMenu {
    pub(crate) pane: Pane,
    pub(crate) at: Point,
}

#[derive(Debug, Default)]
pub(crate) struct KeyAssist {
    pub(crate) password: String,
    /// Installation en cours ; la lâcher l'abandonne (autre fiche ouverte).
    pub(crate) task: Option<iced::task::Handle>,
    pub(crate) result: Option<Result<String, String>>,
}

/// Recherche dans le terminal : texte, et (rang, total) du résultat courant.
#[derive(Debug, Default)]
pub(crate) struct Find {
    pub(crate) query: String,
    pub(crate) pos: (usize, usize),
}

/// Synchronisation du dossier du PC vers la cible.
pub(crate) enum Sync {
    /// La lâcher arrête la comparaison.
    Comparing(#[allow(dead_code)] iced::task::Handle),
    Ready(remote::Plan),
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) enum Pane {
    #[default]
    Remote,
    Local,
}

pub(crate) struct Dnd {
    pub(crate) tab: u64,
    pub(crate) src: Pane,
    /// Éléments glissés (toute la sélection).
    pub(crate) names: Vec<String>,
    /// Clic simple sur un élément déjà sélectionné parmi plusieurs : au
    /// relâchement sans glisser, on ne garde que lui (comme l'Explorateur).
    pub(crate) collapse_to: Option<String>,
    pub(crate) origin: Option<Point>,
    pub(crate) pos: Point,
    pub(crate) active: bool,
}

/// Largeur de la barre latérale en mode compact.
pub(crate) const COMPACT_WIDTH: f32 = 60.0;
/// Délai entre deux tentatives de reconnexion.
pub(crate) const RETRY_EVERY: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Split {
    Sidebar,
    Files,
    Local,
}

pub(crate) struct Tab {
    pub(crate) id: u64,
    pub(crate) session: Session,
    /// Terminal local (shell du PC) : pas de connexion, pas de cible.
    pub(crate) local: bool,
    /// Port série de l'onglet ; le lâcher ferme le port.
    pub(crate) serial: Option<serial::Link>,
    /// Écran distant de l'onglet, VNC ou RDP.
    pub(crate) vnc: Option<Vnc>,
    /// Terminal affiché (gardé même après une coupure, pour l'historique).
    pub(crate) term: Option<iced_term::Terminal>,
    /// Le shell s'est terminé (exit) alors que la connexion est toujours là.
    pub(crate) shell_ended: bool,
    /// Mot de passe / phrase de passe gardé en mémoire (jamais sur disque)
    /// pour pouvoir se reconnecter tout seul.
    pub(crate) secret_mem: String,
    /// Session relais (résolue à l'ouverture de l'onglet) et son secret.
    pub(crate) relay: Result<Option<Session>, String>,
    pub(crate) relay_mem: String,
    /// Position de la souris dans le terminal et menu contextuel ouvert.
    pub(crate) term_cursor: Point,
    pub(crate) menu: Option<TermMenu>,
    pub(crate) files: Files,
    /// sudo accepté pour cette connexion (sans l'enregistrer dans la session).
    pub(crate) sudo_now: bool,
    /// Mot de passe sudo saisi (mémoire seulement).
    pub(crate) sudo_pw: Option<String>,
    /// Inclus dans la saisie diffusée.
    pub(crate) broadcast_on: bool,
    /// Journal de session en cours (partagé avec le fil qui lit le shell).
    pub(crate) log: SharedLog,
    pub(crate) log_path: Option<PathBuf>,
    /// Suivi des performances de la cible.
    pub(crate) mon: lucarne::monitor::Monitor,
    /// Ligne tapée dans le terminal (abréviations).
    pub(crate) line: lucarne::snippets::LineTracker,
    /// Dernier dossier connu du shell (option « suivre le terminal »).
    pub(crate) shell_cwd: Option<String>,
    /// Recherche ouverte dans le terminal.
    pub(crate) find: Option<Find>,
    /// Tunnels de la session ; lâcher la tâche ferme le port.
    pub(crate) tunnels: Vec<(iced::task::Handle, remote::TunnelState)>,
}

impl Tab {
    fn new(id: u64, session: Session, local: bool, files: Files) -> Self {
        Self {
            id,
            broadcast_on: !local && session.is_ssh(),
            session,
            local,
            serial: None,
            vnc: None,
            term: None,
            shell_ended: false,
            secret_mem: String::new(),
            relay: Ok(None),
            relay_mem: String::new(),
            term_cursor: Point::ORIGIN,
            menu: None,
            files,
            sudo_now: false,
            sudo_pw: None,
            log: Arc::new(Mutex::new(None)),
            log_path: None,
            mon: Default::default(),
            line: Default::default(),
            shell_cwd: None,
            find: None,
            tunnels: vec![],
        }
    }

    /// Onglet connecté à une cible, ouvert sur les dossiers de départ de la session.
    pub(crate) fn remote(id: u64, session: Session, relay: Result<Option<Session>, String>) -> Self {
        let files = Files { path_input: session.initial_remote_dir(), local_dir: session.initial_local_dir(), ..Default::default() };
        Self { relay, ..Self::new(id, session, false, files) }
    }

    /// Terminal local (shell du PC), sans connexion.
    pub(crate) fn local(id: u64, session: Session, dir: PathBuf) -> Self {
        Self::new(id, session, true, Files { local_dir: dir, ..Default::default() })
    }
}

/// Action d'écriture à rejouer après un refus (via sudo).
#[derive(Debug, Clone)]
pub(crate) enum Pending {
    /// Transfert de la liste, remis en attente.
    Job(u64),
    Mkdir(String),
    Rename(String, String),
    Remove(Vec<String>),
    Edit(PathBuf),
    Chmod(Vec<String>, String),
    /// Comparaison avant une synchronisation.
    Compare,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct TermMenu {
    pub(crate) at: Point,
    pub(crate) has_selection: bool,
}

#[derive(Default)]
pub(crate) enum Conn {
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
    /// Port série ouvert.
    SerialOpen,
    /// Port série laissé aux autres programmes.
    SerialFree,
    /// Écran VNC ou RDP connecté.
    VncOpen,
}

#[derive(Default)]
pub(crate) struct Files {
    /// Dernier panneau cliqué : celui que visent F2, Suppr et Ctrl+A.
    pub(crate) last_pane: Pane,
    pub(crate) conn: Conn,
    /// Tentative de connexion ; la lâcher l'abandonne.
    pub(crate) connect_task: Option<iced::task::Handle>,
    pub(crate) secret: String,
    pub(crate) relay_secret: String,
    pub(crate) cwd: String,
    pub(crate) path_input: String,
    pub(crate) entries: Vec<Entry>,
    pub(crate) selected: Vec<String>,
    pub(crate) anchor: Option<String>,
    pub(crate) hovered: Option<String>,
    pub(crate) new_dir: Option<String>,
    /// Renommage : chemin complet de l'élément (on peut cliquer ailleurs
    /// pendant la saisie) et nouveau nom.
    pub(crate) rename: Option<(String, String)>,
    pub(crate) confirm_delete: bool,
    /// Listages demandés, en attente de réponse (voir `Listing`).
    pub(crate) listing: Listing,
    pub(crate) local_listing: Listing,
    /// Texte qui filtre chaque liste, cible puis PC.
    pub(crate) filter: [String; 2],
    /// Transferts en cours et en attente, dans l'ordre demandé.
    pub(crate) jobs: Vec<Job>,
    /// Envois qui remplaceraient un élément de la cible (dossier affiché au
    /// moment du choix, élément du PC) : on demande d'abord.
    pub(crate) upload_ask: Vec<(String, PathBuf)>,
    /// Idem pour des copies venues d'un autre onglet.
    pub(crate) copy_ask: Vec<Work>,
    pub(crate) status: String,
    // Panneau PC
    pub(crate) local_dir: PathBuf,
    pub(crate) local_input: String,
    pub(crate) local_entries: Vec<Entry>,
    pub(crate) local_selected: Vec<String>,
    pub(crate) local_anchor: Option<String>,
    pub(crate) local_hovered: Option<String>,
    /// Récupération en attente : des fichiers existent déjà sur le PC.
    pub(crate) overwrite: Option<Overwrite>,
    /// Fichiers distants ouverts dans un éditeur du PC.
    pub(crate) edits: Vec<RemoteEdit>,
    /// Écriture refusée : diagnostic + action à rejouer.
    pub(crate) denied: Option<(Denied, Pending)>,
    /// sudo attend un mot de passe pour cette action.
    pub(crate) sudo_ask: Option<Pending>,
    pub(crate) sudo_input: String,
    /// Boîte « Droits… » ouverte (valeur saisie).
    pub(crate) chmod: Option<String>,
    pub(crate) sync: Option<Sync>,
}

#[derive(Debug, Clone)]
pub(crate) struct PendingDownload {
    pub(crate) name: String,
    /// Chemin complet sur la cible.
    pub(crate) remote: String,
    pub(crate) size: u64,
    pub(crate) local: PathBuf,
    /// Dossier entier (récupéré récursivement).
    pub(crate) is_dir: bool,
}

pub(crate) struct Overwrite {
    pub(crate) all: Vec<PendingDownload>,
    pub(crate) conflicts: Vec<String>,
}

/// Fichier distant en cours d'édition sur le PC : renvoyé dès qu'il change.
pub(crate) struct RemoteEdit {
    pub(crate) remote_path: String,
    pub(crate) local: PathBuf,
    pub(crate) stamp: Option<(SystemTime, u64)>,
    /// Modifié sur le PC, pas encore arrivé sur la cible.
    pub(crate) unsent: bool,
    /// « Arrêter de suivre » demandé alors que `unsent` : à confirmer.
    pub(crate) abandon: bool,
    pub(crate) uploading: bool,
    pub(crate) saves: u32,
    /// MD5 de la version de la cible sur laquelle repose la copie locale
    /// (à l'ouverture, puis après chaque renvoi).
    pub(crate) base_md5: Option<String>,
    /// MD5 annoncé par l'envoi en cours (pour l'historique).
    pub(crate) sent_md5: Option<String>,
    /// Le fichier a changé sur la cible depuis : MD5 de leur version, en
    /// attente d'un choix (écraser, ouvrir leur version, plus tard).
    pub(crate) conflict: Option<String>,
}

/// Listage en attente. Seule la réponse au dernier demandé compte : une cible
/// lente peut répondre dans le désordre quand on navigue vite.
#[derive(Debug, Default)]
pub(crate) struct Listing(Option<(u64, Instant)>);

impl Listing {
    pub(super) fn start(&mut self) -> u64 {
        static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0 = Some((n, Instant::now()));
        n
    }
    /// La réponse `n` est-elle celle qu'on attend ? Si oui, elle ne l'est plus.
    pub(super) fn finish(&mut self, n: u64) -> bool {
        self.0.take_if(|(x, _)| *x == n).is_some()
    }
    pub(super) fn cancel(&mut self) {
        self.0 = None;
    }
    pub(crate) fn pending(&self) -> bool {
        self.0.is_some()
    }
    /// Assez long pour être signalé (sinon l'affichage clignoterait).
    pub(crate) fn slow(&self) -> bool {
        self.0.is_some_and(|(_, t)| t.elapsed() > Duration::from_millis(300))
    }
}

/// Fermeture demandée alors que du travail serait perdu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Closing {
    Window,
    /// Identifiant de l'onglet.
    Tab(u64),
}

impl Files {
    pub(crate) fn remote(&self) -> Option<Arc<Remote>> {
        match &self.conn {
            Conn::Ready(r) => Some(r.clone()),
            _ => None,
        }
    }
    /// Lignes affichées dans un panneau : celles que le filtre laisse passer.
    pub(crate) fn shown(&self, pane: Pane) -> Vec<&Entry> {
        let q = self.filter[pane as usize].trim().to_lowercase();
        let all = if pane == Pane::Remote { &self.entries } else { &self.local_entries };
        all.iter().filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q)).collect()
    }
    /// Sélection d'un panneau, et point de départ d'une plage (Maj+clic, flèches).
    pub(crate) fn selection(&mut self, pane: Pane) -> (&mut Vec<String>, &mut Option<String>) {
        match pane {
            Pane::Remote => (&mut self.selected, &mut self.anchor),
            Pane::Local => (&mut self.local_selected, &mut self.local_anchor),
        }
    }
    /// Désélectionne ce qui n'est plus affiché : « Supprimer » ne doit jamais
    /// viser un fichier qu'on ne voit pas.
    pub(crate) fn keep_shown_selected(&mut self, pane: Pane) {
        let shown: std::collections::HashSet<String> = self.shown(pane).into_iter().map(|e| e.name.clone()).collect();
        self.selection(pane).0.retain(|n| shown.contains(n));
    }
    /// Noms des éléments de la cible qu'on demande avant de remplacer.
    pub(crate) fn to_replace(&self) -> Vec<String> {
        let sent = self.upload_ask.iter().filter_map(|(_, p)| Some(p.file_name()?.to_string_lossy().into_owned()));
        let copied = self.copy_ask.iter().flat_map(|w| if let Work::Copy { from, .. } = w { from.paths.as_slice() } else { &[] });
        sent.chain(copied.map(|p| remote::base_name(p).to_string())).collect()
    }
    /// L'entrée sélectionnée, s'il y en a exactement une.
    pub(crate) fn selected_entry(&self) -> Option<&Entry> {
        match self.selected.as_slice() {
            [s] => self.entries.iter().find(|e| &e.name == s),
            _ => None,
        }
    }
}

/// Entrée/sortie d'un shell distant, transportée dans un message (qui doit
/// être `Clone`) : le premier qui la prend la garde.
#[derive(Clone)]
pub(crate) struct ShellIo(pub(crate) Arc<Mutex<Option<ShellPipes>>>);

/// Saisie vers le shell et sortie qu'il affiche.
pub(crate) type ShellPipes = (tokio::sync::mpsc::UnboundedSender<RemoteInput>, tokio::sync::mpsc::UnboundedReceiver<Vec<u8>>);

impl std::fmt::Debug for ShellIo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ShellIo")
    }
}
