//! Connexion SSH d'un onglet : authentification, clé d'hôte, coupure et reconnexion.

use super::*;

/// Pause après un refus d'authentification pendant une reconnexion.
const AUTH_RETRY: Duration = Duration::from_secs(180);

/// Paramètres de connexion d'une session, avec son mot de passe ou sa phrase de passe.
pub(super) fn session_params(s: &Session, secret: String, via: Option<ConnectParams>) -> ConnectParams {
    let auth = match s.auth {
        AuthMethod::Password => Auth::Password(secret),
        AuthMethod::Key => Auth::Key {
            path: s.key_path.trim().to_string(),
            passphrase: (!secret.is_empty()).then_some(secret),
        },
    };
    ConnectParams { host: s.host.trim().to_string(), port: s.port, user: s.user.trim().to_string(), auth, via: via.map(Box::new) }
}

fn params(tab: &Tab) -> ConnectParams {
    let pick = |typed: &String, mem: &String| if typed.is_empty() { mem.clone() } else { typed.clone() };
    let relay = tab.relay.iter().flatten().next();
    let via = relay.map(|r| session_params(r, pick(&tab.files.relay_secret, &tab.relay_mem), None));
    session_params(&tab.session, pick(&tab.files.secret, &tab.secret_mem), via)
}

pub(super) fn begin_connect(tab: &mut Tab) -> Task<Msg> {
    if tab.vnc.is_some() {
        return open_vnc(tab);
    }
    if tab.session.auth == AuthMethod::Key && tab.session.key_path.trim().is_empty() {
        tab.files.conn = Conn::Failed("Aucune clé privée dans la session".to_string().into());
        return Task::none();
    }
    if let Err(e) = &tab.relay {
        tab.files.conn = Conn::Failed(e.clone().into());
        return Task::none();
    }
    tab.files.conn = Conn::Connecting;
    connect(tab)
}

/// Nouvelle tentative. La précédente est abandonnée : son échec, arrivé en
/// retard, effacerait la réussite de celle-ci.
fn connect(tab: &mut Tab) -> Task<Msg> {
    let id = tab.id;
    let (task, handle) = Task::perform(remote::connect(params(tab)), move |r| Msg::Connected(id, r)).abortable();
    tab.files.connect_task = Some(handle.abort_on_drop());
    task
}

/// Rend les lignes d'historique des transferts coupés, s'il y en avait.
#[must_use]
pub(super) fn mark_lost(tab: &mut Tab, why: &str) -> Vec<history::Item> {
    let mut items = vec![];
    if matches!(tab.files.conn, Conn::Ready(_)) {
        tab.files.conn = Conn::Lost {
            attempts: 0,
            last_try: Instant::now().checked_sub(RETRY_EVERY).unwrap_or_else(Instant::now),
            in_flight: false,
            last_error: why.to_string(),
        };
        // Celui qui attend ta réponse (sudo) sera rejoué après la reconnexion.
        let asked = match (&tab.files.denied, &tab.files.sudo_ask) {
            (Some((_, Pending::Job(id))), _) | (_, Some(Pending::Job(id))) => Some(*id),
            _ => None,
        };
        let (kept, cut): (Vec<Job>, Vec<Job>) = std::mem::take(&mut tab.files.jobs).into_iter().partition(|j| Some(j.id) == asked);
        tab.files.jobs = kept;
        items = cut.iter().flat_map(|j| history_items(&tab.session, j, false, "coupé avant la fin du transfert")).collect();
        if !cut.is_empty() {
            tab.files.status = "Erreur : transfert interrompu par la coupure, à relancer après la reconnexion".into();
        }
        tab.files.sync = None;
        tab.files.listing.cancel();
        // Fichier en édition qui partait : renvoyé à la reconnexion.
        tab.files.edits.iter_mut().filter(|e| e.uploading).for_each(|e| e.stamp = None);
        tab.tunnels.clear();
        tab.menu = None;
    }
    items
}

/// Ouvre les tunnels de la session (en fermant ceux qui le seraient déjà).
pub(super) fn start_tunnels(tab: &mut Tab) -> Task<Msg> {
    tab.tunnels.clear();
    let Some(r) = tab.files.remote() else { return Task::none() };
    let id = tab.id;
    let mut tasks = vec![];
    for (i, t) in tab.session.tunnels.iter().enumerate() {
        let (task, handle) = Task::run(remote::tunnel(r.clone(), t.clone()), move |s| Msg::Tunnel(id, i, s)).abortable();
        tab.tunnels.push((handle.abort_on_drop(), remote::TunnelState::Opening));
        tasks.push(task);
    }
    Task::batch(tasks)
}

/// Ouvre le port série de l'onglet. Le fil du port réessaie tout seul :
/// `Conn::Lost` n'est ici qu'un affichage, d'où `in_flight` toujours vrai.
pub(super) fn open_serial(tab: &mut Tab) -> Task<Msg> {
    let Some(s) = tab.session.serial.clone() else { return Task::none() };
    let (link, io, events) = serial::start(s);
    tab.serial = Some(link);
    tab.files.conn = Conn::Connecting;
    let id = tab.id;
    let events = iced::futures::stream::unfold(events, |mut rx| async { rx.recv().await.map(|e| (e, rx)) });
    Task::batch([
        Task::done(Msg::ShellOpened(id, Ok(ShellIo(Arc::new(Mutex::new(Some(io))))))),
        Task::run(events, move |e| Msg::SerialEvent(id, e)),
    ])
}

impl App {
    /// Connexion, clé d'hôte, surveillance et reconnexion.
    pub(super) fn update_connection(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Secret(s) => {
                if let Some(t) = self.active_tab() {
                    t.files.secret = s;
                }
            }
            Msg::RelaySecret(s) => {
                if let Some(t) = self.active_tab() {
                    t.files.relay_secret = s;
                }
            }
            Msg::ConnectFiles => {
                if let Some(t) = self.active_tab() {
                    if !t.files.secret.is_empty() {
                        t.secret_mem = t.files.secret.clone();
                    }
                    if !t.files.relay_secret.is_empty() {
                        t.relay_mem = t.files.relay_secret.clone();
                    }
                    return begin_connect(t);
                }
            }
            Msg::Connected(id, res) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                // Annulée entre-temps.
                if !matches!(tab.files.conn, Conn::Connecting | Conn::Lost { .. }) {
                    if let Ok(r) = res {
                        tokio::spawn(async move { r.close().await });
                    }
                    return Task::none();
                }
                tab.files.secret.clear();
                tab.files.relay_secret.clear();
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
                        return Task::batch([open_shell(tab), list(tab, dir), start_tunnels(tab), start_jobs(tab)]);
                    }
                    Err(e) => {
                        let host_key_issue = !matches!(e, ConnectError::Other(_));
                        match &mut tab.files.conn {
                            // Pendant une reconnexion, on continue d'essayer,
                            // sauf si la clé d'hôte a changé (reflash) : on demande.
                            Conn::Lost { in_flight, last_error, last_try, .. } if !host_key_issue => {
                                *in_flight = false;
                                *last_error = e.message();
                                // Mot de passe changé, ou cible pas encore prête : insister
                                // toutes les 2 s bloquerait le compte ou notre adresse.
                                if last_error.contains(remote::AUTH_REFUSED) {
                                    *last_try = Instant::now() + AUTH_RETRY;
                                    last_error.push_str(" · nouvel essai dans 3 min");
                                }
                            }
                            _ => tab.files.conn = Conn::Failed(e),
                        }
                    }
                }
            }
            Msg::CancelConnect => {
                if let Some(t) = self.active_tab() {
                    if let Some(v) = &mut t.vnc {
                        v.stop();
                    }
                    t.files.connect_task = None;
                    t.files.conn = Conn::Failed("Connexion annulée".to_string().into());
                }
            }
            Msg::TrustHost | Msg::ReplaceHostKey => {
                if let Some(t) = self.active_tab() {
                    let res = match &t.files.conn {
                        Conn::Failed(ConnectError::UnknownHost { host, port, key, .. }) => {
                            remote::trust_host(host, *port, key)
                        }
                        Conn::Failed(ConnectError::KeyChanged { host, port, key, line, .. }) => {
                            remote::replace_host_key(host, *port, key, *line)
                        }
                        _ => return Task::none(),
                    };
                    match res {
                        Ok(()) => return begin_connect(t),
                        Err(e) => t.files.status = format!("Erreur : known_hosts : {e}"),
                    }
                }
            }
            Msg::Tunnel(id, i, state) => {
                let Some(t) = self.tab_index(id) else { return Task::none() };
                if let Some((_, s)) = self.tabs[t].tunnels.get_mut(i) {
                    *s = state;
                }
            }
            Msg::SerialEvent(id, e) => {
                let Some(i) = self.tab_index(id) else { return Task::none() };
                let tab = &mut self.tabs[i];
                // Port libéré entre-temps : ce message est périmé.
                if tab.serial.as_ref().is_none_or(|l| l.paused()) {
                    return Task::none();
                }
                match (e, &mut tab.files.conn) {
                    (serial::Event::Open, c) => {
                        if matches!(c, Conn::Lost { .. }) {
                            tab.files.status = "Port série de nouveau ouvert".into();
                        }
                        *c = Conn::SerialOpen;
                    }
                    (serial::Event::Lost(why), Conn::Lost { attempts, last_error, .. }) => {
                        *attempts += 1;
                        *last_error = why;
                    }
                    (serial::Event::Lost(why), c) => *c = Conn::Lost { attempts: 1, last_try: Instant::now(), in_flight: true, last_error: why },
                }
            }
            Msg::SerialPause(on) => {
                if let Some(t) = self.active_tab()
                    && let Some(l) = &t.serial
                {
                    l.pause(on);
                    t.files.conn = if on { Conn::SerialFree } else { Conn::Connecting };
                }
            }
            Msg::Tick => {
                let mut tasks = vec![];
                let mut cut = vec![];
                for tab in &mut self.tabs {
                    // Coupure détectée par le keepalive (cible qui redémarre…).
                    if tab.files.remote().is_some_and(|r| r.is_closed()) {
                        cut.extend(mark_lost(tab, "connexion interrompue"));
                    }
                    if let Some(v) = &mut tab.vnc {
                        v.wake();
                    }
                    if tab.log_path.is_some() && tab.log.lock().unwrap().is_none() {
                        tab.log_path = None;
                        tab.files.status = "Erreur : journal arrêté, écriture impossible (disque plein ?)".into();
                    }
                    // Fichiers en édition : renvoi dès qu'ils changent sur le PC.
                    tasks.extend(poll_edits(tab));
                    if let Conn::Lost { attempts, last_try, in_flight, .. } = &mut tab.files.conn
                        && !*in_flight && last_try.elapsed() >= RETRY_EVERY {
                            *attempts += 1;
                            *last_try = Instant::now();
                            *in_flight = true;
                            tasks.push(if tab.vnc.is_some() { open_vnc(tab) } else { connect(tab) });
                        }
                }
                self.record(cut);
                return Task::batch(tasks);
            }
            Msg::ReconnectNow => {
                if let Some(t) = self.active_tab()
                    && let Conn::Lost { last_try, .. } = &mut t.files.conn {
                        *last_try = Instant::now().checked_sub(RETRY_EVERY).unwrap_or_else(Instant::now);
                    }
                return self.update(Msg::Tick);
            }
            Msg::StopReconnect => {
                if let Some(t) = self.active_tab() {
                    t.files.connect_task = None;
                    t.files.conn = Conn::Failed(ConnectError::Other("Reconnexion arrêtée".into()));
                    if let Some(v) = &mut t.vnc {
                        v.stop();
                    }
                }
            }
            other => unreachable!("message routé ailleurs : {other:?}"),
        }
        Task::none()
    }
}
