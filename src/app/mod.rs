//! Logique de l'application : état, messages et traitement des messages.
//!
//! `update` aiguille chaque message vers le module de son domaine
//! (sessions, terminal, fichiers, transferts…) ; chaque module traite les
//! siens dans un `update_<domaine>`.

mod connection;
mod edit;
mod files;
mod keys;
mod monitor;
mod msg;
mod ops;
mod prefs;
mod sessions;
mod snippets;
mod ssh;
mod state;
mod terminal;
mod transfers;
mod updates;
mod vnc;
#[cfg(test)]
pub(crate) mod tests;

pub(crate) use files::list_id;
pub(crate) use keys::{F_KEYS, app_key, find_id, inline_id, search_id, sudo_id};
pub(crate) use msg::*;
pub(crate) use snippets::{SnippetForm, snippet_name_id};
pub(crate) use ssh::*;
pub(crate) use state::*;
pub(crate) use transfers::{Job, Work};
pub(crate) use vnc::{EDGE, Vnc, VncMsg};

use connection::{begin_connect, open_serial, start_tunnels, mark_lost, session_params};
use edit::{poll_edits, unsent_edits};
use files::{list, list_local};
use keys::pass_keys;
use ops::sudo_for;
use terminal::{SharedLog, cwd_after, open_shell, start_local_shell, stop_log};
use vnc::open_vnc;
use transfers::{add_job, drop_refused, history_items, start_compare, start_drag_out, start_jobs};

use crate::style;
use iced::keyboard::Modifiers;
use iced::{Event, Point, Size, Subscription, Task, event, window};
use lucarne::{history, local, log as tlog, remote, serial, session, update};
use remote::{Auth, ConnectError, ConnectParams, Denied, Entry, OpError, Remote, RemoteInput, Sudo, Transfer};
use session::{AuthMethod, Session, Store};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub(crate) struct App {
    pub(crate) store: Store,
    pub(crate) editor: Option<Session>,
    /// Options avancées de la fiche dépliées.
    pub(crate) editor_advanced: bool,
    pub(crate) confirm_delete_session: Option<u64>,
    pub(crate) hovered_session: Option<u64>,
    pub(crate) search: String,
    pub(crate) tabs: Vec<Tab>,
    pub(crate) active: Option<usize>,
    pub(crate) next_id: u64,
    pub(crate) hovering_file: bool,
    pub(crate) drag: Option<Split>,
    pub(crate) window_size: Size,
    /// Glisser interne d'une ligne (PC ↔ cible) en cours.
    pub(crate) dnd: Option<Dnd>,
    /// Panneau survolé (pour savoir où l'on dépose).
    pub(crate) hover_pane: Option<Pane>,
    /// Touches Ctrl / Maj enfoncées (sélection multiple).
    pub(crate) modifiers: iced::keyboard::Modifiers,
    /// Fiche « Préférences » ouverte.
    pub(crate) prefs_open: bool,
    /// Écran « À propos ».
    pub(crate) about_open: bool,
    /// Notifications affichées en bas à droite.
    pub(crate) toasts: Vec<Toast>,
    /// Historique des transferts (le plus récent d'abord).
    pub(crate) history: Vec<history::Item>,
    pub(crate) history_open: bool,
    pub(crate) history_query: String,
    pub(crate) history_confirm_clear: bool,
    /// Menu clic droit sur un fichier.
    pub(crate) file_menu: Option<FileMenu>,
    /// Vue détaillée des performances (à la place du terminal).
    pub(crate) mon_open: bool,
    /// Écran « Commandes favorites ».
    pub(crate) snippets_open: bool,
    pub(crate) snippet_form: Option<SnippetForm>,
    /// Commande en attente de confirmation : (id, caractères tapés à effacer).
    pub(crate) snippet_confirm: Option<(u64, usize)>,
    /// Défilement de la liste affichée, cible puis PC : seules les lignes
    /// visibles sont construites.
    pub(crate) list_scroll: [f32; 2],
    /// Saisie diffusée à plusieurs onglets.
    pub(crate) broadcast: bool,
    pub(crate) broadcast_line: String,
    /// Assistant « créer et installer une clé ».
    pub(crate) key_assist: KeyAssist,
    /// Sessions ouvertes à la dernière fermeture, proposées tant qu'aucun onglet n'est ouvert.
    pub(crate) reopen: Vec<u64>,
    /// Fermeture à confirmer (transfert en cours, édition non envoyée).
    pub(crate) closing: Option<Closing>,
    /// Ports série présents (relevés à l'ouverture d'une fiche).
    pub(crate) serial_ports: Vec<serial::Port>,
    /// Écran « Dossier .ssh ».
    pub(crate) ssh: Option<SshScreen>,
    pub(crate) ssh_dir: PathBuf,
    /// Résultat de la dernière recherche de mise à jour.
    pub(crate) update: Option<Result<update::Outcome, String>>,
    pub(crate) update_busy: bool,
    /// Bandeau de mise à jour affiché.
    pub(crate) update_bar: bool,
    /// Relancer Lucarne après la fermeture demandée.
    pub(crate) restart: bool,
    /// Un onglet a été fermé avec une modification jamais envoyée : sa copie
    /// de travail reste sur le PC, comme annoncé.
    pub(crate) keep_work: bool,
}

/// Dernière position de la souris dans la fenêtre, pour placer un menu. Hors
/// de l'état de l'appli : un message par mouvement redessinerait tout.
static CURSOR: Mutex<Point> = Mutex::new(Point::ORIGIN);

impl App {
    pub(crate) fn new() -> (Self, Task<Msg>) {
        let (store, warning) = Store::load();
        let mut a = Self::with_store(store);
        if let Some(w) = warning {
            a.notify(w);
        }
        a.history = history::load(500);
        local::clean_old_work();
        update::clean();
        let task = if a.store.prefs.auto_update { a.update_updates(Msg::UpdateRun) } else { Task::none() };
        (a, task)
    }

    /// État initial avec un jeu de sessions donné (utilisé aussi par les tests).
    pub(super) fn with_store(mut store: Store) -> Self {
        style::set_light(store.prefs.light);
        let mut reopen = std::mem::take(&mut store.layout.open_tabs);
        reopen.retain(|id| store.sessions.iter().any(|s| s.id == *id));
        Self {
            store,
            reopen,
            editor: None,
            editor_advanced: false,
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
            mon_open: false,
            snippets_open: false,
            snippet_form: None,
            snippet_confirm: None,
            list_scroll: [0.0; 2],
            broadcast: false,
            broadcast_line: String::new(),
            key_assist: KeyAssist::default(),
            closing: None,
            serial_ports: vec![],
            ssh: None,
            ssh_dir: std::env::home_dir().unwrap_or_default().join(".ssh"),
            update: None,
            update_busy: false,
            update_bar: false,
            restart: false,
            keep_work: false,
        }
    }

    pub(super) fn new_id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    pub(super) fn tab_index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }

    /// Onglet propriétaire d'un terminal (les terminaux ont leur propre id).
    pub(super) fn tab_of_term(&self, term_id: u64) -> Option<usize> {
        self.tabs
            .iter()
            .position(|t| t.term.as_ref().is_some_and(|x| x.id == term_id))
    }

    pub(super) fn active_tab(&mut self) -> Option<&mut Tab> {
        self.active.and_then(|i| self.tabs.get_mut(i))
    }

    /// Mémorise les derniers dossiers de la session (si elle le demande).
    pub(super) fn remember(&mut self, session_id: u64, remote: Option<String>, local: Option<String>) {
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

    pub(super) fn save_store(&mut self) {
        if let Err(e) = self.store.save() {
            self.notify(format!("Erreur : sauvegarde des sessions impossible : {e}"));
        }
    }

    /// Point d'entrée : traite le message, puis transforme les nouveaux
    /// messages d'état des onglets en notifications.
    pub(crate) fn update(&mut self, msg: Msg) -> Task<Msg> {
        let keeps_menu = matches!(
            msg,
            Msg::ListScroll(..)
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
                | Msg::Vnc(_)
                | Msg::Noop
        );
        if !keeps_menu && self.file_menu.take().is_some() && matches!(&msg, Msg::Key(k, ..) if keys::is_escape(k)) {
            return Task::none(); // Échap n'a fermé que le menu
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
        // Retenu à chaque ouverture ou fermeture d'onglet, et non en quittant :
        // la liste survit ainsi à un arrêt brutal du PC.
        let open: Vec<u64> = self.tabs.iter().filter(|t| !t.local).map(|t| t.session.id).collect();
        if open != self.store.layout.open_tabs {
            self.store.layout.open_tabs = open;
            self.save_store();
        }
        task
    }

    /// Ajoute une notification (sans doublon immédiat).
    pub(super) fn notify(&mut self, text: String) {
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
    pub(super) fn close_screens(&mut self) {
        self.snippets_open = false;
        self.snippet_form = None;
        self.editor = None;
        self.editor_advanced = false;
        self.key_assist = KeyAssist::default(); // ni mot de passe ni résultat d'une fiche à l'autre
        if std::mem::take(&mut self.prefs_open) {
            self.save_store(); // les champs texte ne sont pas enregistrés à chaque lettre
        }
        self.history_open = false;
        self.history_confirm_clear = false;
        self.about_open = false;
        self.ssh = None;
    }

    /// Ajoute des transferts à l'historique (fichier et liste affichée).
    pub(super) fn record(&mut self, items: Vec<history::Item>) {
        for it in items {
            let _ = history::append(&it);
            self.history.insert(0, it);
        }
        self.history.truncate(500);
    }

    /// Aiguillage des messages vers le module de leur domaine.
    fn update_inner(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::NewSession | Msg::SerialScan | Msg::SerialPorts(..) | Msg::ImportSsh | Msg::DuplicateSession(..) | Msg::EditSession(..) | Msg::DeleteSession(..)
            | Msg::HoverSession(..) | Msg::ToggleFavorite(..) | Msg::Search(..) | Msg::ToggleGroup(..)
            | Msg::Connect(..) | Msg::ConnectNew(..) | Msg::OpenLocalTerm | Msg::SelectTab(..) | Msg::CloseTab(..) | Msg::CloseWindow | Msg::CloseConfirm(..)
            | Msg::KeyAssistPw(..) | Msg::KeyAssistRun | Msg::KeyAssistDone(..) | Msg::OpenGroup(..) | Msg::ReopenTabs => self.update_sessions(msg),
            Msg::Terminal(..) | Msg::RestartShell | Msg::ShellOpened(..) | Msg::ShellCwd(..) | Msg::TermCursor(..) | Msg::TermMenuOpen
            | Msg::TermMenuClose | Msg::TermCopy | Msg::TermPaste | Msg::TermPasteText(..) | Msg::TermScrollTo(..)
            | Msg::TermClear | Msg::ToggleBroadcast | Msg::BroadcastInclude(..) | Msg::BroadcastLine(..)
            | Msg::BroadcastSend | Msg::FindOpen | Msg::FindQuery(..) | Msg::FindStep(..) | Msg::FindClose | Msg::ToggleLog | Msg::OpenLogDir => self.update_terminal(msg),
            Msg::Key(..) => self.update_keys(msg),
            Msg::OpenSnippets(..) | Msg::NewSnippet | Msg::SnippetEdit(..) | Msg::RunSnippet(..)
            | Msg::SnippetConfirm(..) | Msg::CloseSnippets => self.update_snippets(msg),
            Msg::MonTick | Msg::MonSample(..) | Msg::MonOpen(..) | Msg::MonSort(..) => self.update_monitor(msg),
            Msg::Secret(..) | Msg::RelaySecret(..) | Msg::ConnectFiles | Msg::Connected(..) | Msg::CancelConnect | Msg::TrustHost | Msg::ReplaceHostKey
            | Msg::Tunnel(..) | Msg::SerialEvent(..) | Msg::SerialPause(..) | Msg::Tick | Msg::ReconnectNow | Msg::StopReconnect => self.update_connection(msg),
            Msg::Listed(..) | Msg::HoverFile(..) | Msg::Open(..) | Msg::Up | Msg::Refresh | Msg::PathInput(..)
            | Msg::PathSubmit | Msg::RowPress(..) | Msg::PressMove(..) | Msg::CursorLeft | Msg::HoverPane(..)
            | Msg::MouseUp | Msg::LocalListed(..) | Msg::LocalOpen(..) | Msg::LocalHover(..) | Msg::LocalUp
            | Msg::LocalRefresh | Msg::LocalInput(..) | Msg::LocalSubmit | Msg::LocalBrowse | Msg::LocalBrowsed(..)
            | Msg::Modifiers(..) | Msg::ListScroll(..) | Msg::FileMenuOpen(..) | Msg::CopyPath(..)
            | Msg::LocalOpenSystem(..) | Msg::LocalReveal(..) | Msg::SortBy(..) | Msg::Filter(..) | Msg::FilterOpen(..) => self.update_files(msg),
            Msg::ChmodStart | Msg::ChmodInput(..) | Msg::ChmodOk | Msg::PrivDone(..) | Msg::SudoOnce
            | Msg::SudoAlways | Msg::DeniedCancel | Msg::SudoInput(..) | Msg::SudoSubmit | Msg::SudoCancel
            | Msg::NewDirStart | Msg::NewDirName(..) | Msg::NewDirOk | Msg::RenameStart | Msg::RenameName(..)
            | Msg::RenameOk | Msg::DeleteAsk | Msg::DeleteConfirm | Msg::CancelInline => self.update_ops(msg),
            Msg::FileHovered | Msg::HoverLeft | Msg::FileDropped(..) | Msg::UploadPick | Msg::UploadPicked(..)
            | Msg::Download | Msg::DownloadTo(..) | Msg::DownloadToDir(..) | Msg::Transfer(..)
            | Msg::DownloadInto(..) | Msg::OverwriteAll | Msg::OverwriteSkip | Msg::OverwriteCancel | Msg::UploadReplace(..) | Msg::TransferCancel(..)
            | Msg::SyncCompare | Msg::SyncReady(..) | Msg::SyncSend | Msg::SyncCancel
            | Msg::SendToTab(..) | Msg::StartJobs(..) | Msg::DragOutDone(..) => self.update_transfers(msg),
            Msg::EditRemote
            | Msg::EditOpened(..)
            | Msg::EditTransfer(..)
            | Msg::EditChecked(..)
            | Msg::EditConflict(..)
            | Msg::EditTheirs(..)
            | Msg::EditStop(..) => self.update_edit(msg),
            Msg::DragStart(..) | Msg::DragMove(..) | Msg::DragEnd | Msg::ToggleCompact | Msg::WindowResized(..)
            | Msg::ToggleLocal | Msg::ToggleTheme | Msg::PrefScale(..) | Msg::PrefTermFont(..) | Msg::OpenAbout
            | Msg::CloseAbout | Msg::OpenConfigDir | Msg::OpenManual | Msg::ToastClose(..) | Msg::ToastTick | Msg::OpenHistory
            | Msg::CloseHistory | Msg::HistoryQuery(..) | Msg::HistoryClear | Msg::PrefLogAuto(..)
            | Msg::PrefMonitor(..) | Msg::PrefLogDir(..) | Msg::PrefBrowseLogDir | Msg::PrefLogDirPicked(..)
            | Msg::OpenPrefs | Msg::ClosePrefs | Msg::PrefEditor(..) | Msg::PrefLocalShell(..) | Msg::PrefBrowseShell
            | Msg::PrefShellPicked(..) | Msg::PrefBrowseEditor | Msg::PrefEditorPicked(..) => self.update_prefs(msg),
            Msg::PrefAutoUpdate(..) | Msg::UpdateRun | Msg::UpdateDone(..) | Msg::UpdateRestart | Msg::UpdatePage
            | Msg::UpdateHide => self.update_updates(msg),
            Msg::Editor(ed) => self.update_editor(ed),
            Msg::Ssh(m) => self.update_ssh(m),
            Msg::Vnc(m) => self.update_vnc(m),
            Msg::Noop => Task::none(),
        }
    }

    pub(crate) fn subscription(&self) -> Subscription<Msg> {
        let terms = self.tabs.iter().filter_map(|t| t.term.as_ref().map(|term| term.subscription()));
        let drops = event::listen_with(|e, _, _| match e {
            Event::Window(window::Event::FileDropped(p)) => Some(Msg::FileDropped(p)),
            Event::Window(window::Event::FileHovered(_)) => Some(Msg::FileHovered),
            Event::Window(window::Event::FilesHoveredLeft) => Some(Msg::HoverLeft),
            Event::Window(window::Event::Resized(s)) => Some(Msg::WindowResized(s)),
            Event::Keyboard(iced::keyboard::Event::ModifiersChanged(m)) => Some(Msg::Modifiers(m)),
            Event::Mouse(iced::mouse::Event::CursorMoved { position }) => {
                *CURSOR.lock().unwrap() = position;
                None
            }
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
        let pressing = self.dnd.is_some() || self.tabs.iter().any(|t| t.files.jobs.iter().any(|j| matches!(j.work, Work::DragOut { .. })));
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
        // Surveillance des connexions (coupure, reconnexion) et des journaux.
        let watch = if self.tabs.iter().any(|t| t.log_path.is_some() || matches!(t.files.conn, Conn::Ready(_) | Conn::VncOpen | Conn::Lost { .. })) {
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
        let close = window::close_requests().map(|_| Msg::CloseWindow);
        Subscription::batch([Subscription::batch(terms).map(Msg::Terminal), close, drops, drag, release, watch, mon, keys, toasts])
    }
}

/// Ouvre un fichier ou un dossier avec le programme par défaut du système.
pub(super) fn open_path(p: PathBuf) -> Task<Msg> {
    Task::perform(
        async move { tokio::task::spawn_blocking(move || opener::open(&p).map_err(|e| e.to_string())).await.map_err(|e| e.to_string())? },
        |r: Result<(), String>| match r {
            Ok(()) => Msg::Noop,
            Err(e) => Msg::EditOpened(Err(e)),
        },
    )
}
