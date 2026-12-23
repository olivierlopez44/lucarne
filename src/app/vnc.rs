//! Onglet VNC : connexion, questions (mot de passe, certificat, absence de
//! chiffrement), images, clavier et souris.

use super::*;
use iced::widget::image;
use lucarne::vnc::{self, Input, Params, Problem, Safety};

#[derive(Debug, Clone)]
pub(crate) enum VncMsg {
    /// Onglet, connexion (une ancienne peut encore avoir un message en route).
    Event(u64, u32, vnc::Event),
    /// L'image est sur la carte graphique, prête à être dessinée.
    Shown(u64, u32, Result<image::Allocation, image::Error>),
    /// Clavier et souris ; un clic donne le clavier à l'écran distant.
    Input(Vec<Input>),
    /// Clic ailleurs.
    Blur,
    /// Fenêtre quittée : les touches sont relâchées, le clavier revient avec elle.
    Release,
    /// Certificat, absence de certificat ou de chiffrement acceptés.
    Accept,
    CtrlAltDel,
    /// Presse-papiers du PC vers la cible, et l'inverse.
    Paste,
    Pasted(u64, Option<String>),
    Copy,
}

#[derive(Default)]
pub(crate) struct Vnc {
    /// La lâcher ferme la connexion.
    task: Option<iced::task::Handle>,
    pub(super) run: u32,
    input: Option<tokio::sync::mpsc::UnboundedSender<Input>>,
    pub(crate) name: String,
    pub(crate) safety: Safety,
    pub(crate) shown: Option<image::Allocation>,
    /// Image affichée, suivante pas encore demandée (onglet caché).
    waiting: bool,
    /// Touches et boutons enfoncés côté cible, à relâcher en partant.
    held: Vec<u32>,
    pointer: (u8, u16, u16),
    /// Le clavier va à l'écran distant.
    pub(crate) focused: bool,
    pub(crate) clipboard: Option<String>,
    pub(crate) problem: Option<Problem>,
}

impl Vnc {
    fn send(&self, i: Input) {
        if let Some(tx) = &self.input {
            let _ = tx.send(i);
        }
    }

    /// Relâche tout : sinon, Ctrl resterait enfoncé là-bas après un Ctrl+Tab ici.
    pub(super) fn release(&mut self) {
        for k in std::mem::take(&mut self.held) {
            self.send(Input::Key(false, k));
        }
        let (buttons, x, y) = self.pointer;
        if buttons != 0 {
            self.pointer.0 = 0;
            self.send(Input::Pointer(0, x, y));
        }
    }

    /// Abandonne la connexion en cours, messages déjà en route compris.
    pub(super) fn stop(&mut self) {
        (self.task, self.input) = (None, None);
        self.run += 1;
    }

    /// Demande l'image suivante si elle attend.
    pub(super) fn wake(&mut self) {
        if std::mem::take(&mut self.waiting) {
            self.send(Input::Next);
        }
    }
}

/// (Re)connecte l'onglet.
pub(super) fn open_vnc(tab: &mut Tab) -> Task<Msg> {
    let (Some(v), Some(settings)) = (&mut tab.vnc, &tab.session.vnc) else { return Task::none() };
    if !matches!(tab.files.conn, Conn::Lost { .. }) {
        tab.files.conn = Conn::Connecting;
    }
    tab.files.secret.clear();
    v.stop();
    v.problem = None;
    v.waiting = false;
    let s = &tab.session;
    let p = Params { host: s.host.trim().into(), port: s.port, user: s.user.trim().into(), password: tab.secret_mem.clone(), settings: settings.clone() };
    let (id, run) = (tab.id, v.run);
    let (task, handle) = Task::run(vnc::session(p), move |e| Msg::Vnc(VncMsg::Event(id, run, e))).abortable();
    v.task = Some(handle.abort_on_drop());
    task
}

impl App {
    pub(super) fn update_vnc(&mut self, msg: VncMsg) -> Task<Msg> {
        match msg {
            VncMsg::Event(id, run, e) => {
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let Some(v) = tab.vnc.as_mut().filter(|v| v.run == run) else { return Task::none() };
                match e {
                    vnc::Event::Open { name, safety, input } => {
                        (v.name, v.safety, v.input, v.focused) = (name, safety, Some(input), true);
                        if matches!(tab.files.conn, Conn::Lost { .. }) {
                            tab.files.status = "Reconnecté".into();
                        }
                        tab.files.conn = Conn::VncOpen;
                    }
                    vnc::Event::Frame(h) => return image::allocate(h).map(move |r| Msg::Vnc(VncMsg::Shown(id, run, r))),
                    vnc::Event::Clipboard(t) => v.clipboard = Some(t),
                    vnc::Event::Closed(why) => {
                        (v.task, v.input) = (None, None);
                        v.held.clear();
                        match (why, &mut tab.files.conn) {
                            (Problem::Other(e), Conn::Lost { in_flight, last_error, .. }) => (*in_flight, *last_error) = (false, e),
                            (Problem::Other(e), c @ Conn::VncOpen) => {
                                *c = Conn::Lost { attempts: 0, last_try: Instant::now(), in_flight: false, last_error: e };
                            }
                            (Problem::Other(e), c) => *c = Conn::Failed(e.into()),
                            // Une question : on n'insiste pas tout seul.
                            (p, c) => {
                                if matches!(p, Problem::Password(_)) {
                                    tab.secret_mem.clear();
                                }
                                (*c, v.problem) = (Conn::NeedSecret, Some(p));
                            }
                        }
                    }
                }
            }
            VncMsg::Shown(id, run, r) => {
                let active = self.active.and_then(|i| self.tabs.get(i)).is_some_and(|t| t.id == id);
                let Some(tab) = self.tabs.iter_mut().find(|t| t.id == id) else { return Task::none() };
                let Some(v) = tab.vnc.as_mut().filter(|v| v.run == run) else { return Task::none() };
                match r {
                    Ok(a) => v.shown = Some(a),
                    Err(e) => tab.files.status = format!("Erreur : image impossible à afficher : {e}"),
                }
                v.waiting = true;
                // Onglet caché : `Msg::Tick` se contente d'une image par seconde.
                if active {
                    v.wake();
                }
            }
            VncMsg::Pasted(id, text) => {
                if let (Some(v), Some(t)) = (self.tabs.iter().find(|t| t.id == id).and_then(|t| t.vnc.as_ref()), text) {
                    v.send(Input::Clipboard(t));
                }
            }
            VncMsg::Accept => return self.accept_vnc(),
            msg => {
                let Some(tab) = self.active_tab() else { return Task::none() };
                let id = tab.id;
                let Some(v) = &mut tab.vnc else { return Task::none() };
                match msg {
                    VncMsg::Input(l) if matches!(tab.files.conn, Conn::VncOpen) => {
                        for i in l {
                            match i {
                                Input::Key(true, k) if !v.held.contains(&k) => v.held.push(k),
                                Input::Key(false, k) => v.held.retain(|x| *x != k),
                                Input::Pointer(b, x, y) => {
                                    v.focused |= b != 0;
                                    v.pointer = (b, x, y);
                                }
                                _ => {}
                            }
                            v.send(i);
                        }
                    }
                    VncMsg::Blur => {
                        v.release();
                        v.focused = false;
                    }
                    VncMsg::Release => v.release(),
                    VncMsg::CtrlAltDel => {
                        let keys = [0xffe3, 0xffe9, 0xffff];
                        keys.iter().for_each(|k| v.send(Input::Key(true, *k)));
                        keys.iter().rev().for_each(|k| v.send(Input::Key(false, *k)));
                    }
                    VncMsg::Paste => return iced::clipboard::read().map(move |t| Msg::Vnc(VncMsg::Pasted(id, t))),
                    VncMsg::Copy => {
                        if let Some(t) = v.clipboard.clone() {
                            tab.files.status = "Copié".into();
                            return iced::clipboard::write(t);
                        }
                    }
                    _ => {}
                }
            }
        }
        Task::none()
    }

    /// Retient la réponse dans la session, puis se connecte.
    fn accept_vnc(&mut self) -> Task<Msg> {
        let Some(i) = self.active else { return Task::none() };
        let Some(tab) = self.tabs.get_mut(i) else { return Task::none() };
        let (Some(v), Some(s)) = (&tab.vnc, &mut tab.session.vnc) else { return Task::none() };
        match &v.problem {
            Some(Problem::Certificate { fingerprint, .. }) => s.cert = Some(fingerprint.clone()),
            Some(Problem::Anonymous(_)) => (s.anon, s.cert) = (true, None),
            Some(Problem::Plain(_)) => (s.plain, s.cert) = (true, None),
            _ => return Task::none(),
        }
        let s = s.clone();
        // Fiche modifiée depuis : la réponse ne vaut pas pour une autre machine.
        if let Some(x) = self.store.sessions.iter_mut().find(|x| x.id == tab.session.id && x.address() == tab.session.address()) {
            x.vnc = Some(s);
        }
        self.save_store();
        open_vnc(&mut self.tabs[i])
    }
}
