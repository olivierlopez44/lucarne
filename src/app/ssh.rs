//! Écran « Dossier .ssh » : hôtes connus et machines de `~/.ssh/config`.

use super::*;
use lucarne::sshedit::{self, Block, Entry as Host};
use remote::KnownHost;

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum SshPage {
    Known,
    Config,
}

/// Champ de la fiche d'une machine.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HostField {
    Names,
    HostName,
    User,
    Port,
    Key,
    Jump,
}

#[derive(Debug, Clone)]
pub(crate) enum SshMsg {
    Open(SshPage),
    Close,
    OpenDir,
    // Hôtes connus
    Query(String),
    /// Ligne du fichier ; deux clics pour supprimer.
    RemoveKnown(usize),
    // Machines
    NewHost,
    /// Ligne où commence le bloc `Host`.
    EditHost(usize),
    RemoveHost(usize),
    Set(HostField, String),
    BrowseKey,
    KeyPicked(Option<PathBuf>),
    SaveHost,
    CancelHost,
    /// Fiche remplie d'après une session enregistrée.
    FromSession(u64),
}

pub(crate) struct SshScreen {
    pub(crate) page: SshPage,
    pub(crate) known: Vec<KnownHost>,
    pub(crate) query: String,
    /// Lignes trouvées par leur nom exact, masqué compris.
    pub(crate) found: Vec<usize>,
    /// Texte de `config` tel que lu ; en erreur, on ne modifie rien.
    pub(crate) config: Result<String, String>,
    pub(crate) hosts: Vec<Block>,
    /// Clés privées présentes dans le dossier (`~/.ssh/…`).
    pub(crate) keys: Vec<String>,
    /// Ligne dont la suppression attend un second clic.
    pub(crate) confirm: Option<usize>,
    pub(crate) form: Option<HostForm>,
}

pub(crate) struct HostForm {
    /// Bloc modifié ; aucun pour une nouvelle machine.
    pub(crate) at: Option<usize>,
    pub(crate) e: Host,
    pub(crate) errors: Vec<String>,
    pub(crate) warnings: Vec<String>,
    /// Bloc tel qu'il sera écrit.
    pub(crate) preview: String,
}

impl HostForm {
    fn new(config: &str, at: Option<usize>, e: Host) -> Self {
        let mut f = Self { at, e, errors: vec![], warnings: vec![], preview: String::new() };
        f.refresh(config);
        f
    }

    fn refresh(&mut self, config: &str) {
        (self.errors, self.warnings) = sshedit::check(config, self.at, &self.e);
        self.preview = if self.errors.is_empty() {
            let (text, at) = sshedit::write(config, self.at, &self.e);
            sshedit::preview(&text, at)
        } else {
            String::new()
        };
    }
}

fn read_config(dir: &std::path::Path) -> Result<String, String> {
    match std::fs::read(dir.join("config")) {
        Ok(b) => String::from_utf8(b).map_err(|_| "ce fichier n'est pas en UTF-8 : Lucarne ne le modifie pas".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e.to_string()),
    }
}

/// Remplace `config`, après une copie `config.bak`.
fn save_config(dir: &std::path::Path, text: &str) -> Result<(), String> {
    let f = dir.join("config");
    if !dir.exists() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        std::fs::set_permissions(dir, std::os::unix::fs::PermissionsExt::from_mode(0o700)).map_err(|e| e.to_string())?;
    }
    if f.exists() {
        std::fs::copy(&f, dir.join("config.bak")).map_err(|e| e.to_string())?;
    }
    local::write_atomic(&f, text.as_bytes()).map_err(|e| e.to_string())
}

/// Clés privées du dossier : les fichiers qui ont leur `.pub`.
fn private_keys(dir: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".pub")?.to_string()))
        .filter(|n| dir.join(n).is_file())
        .map(|n| format!("~/.ssh/{n}"))
        .collect();
    v.sort();
    v
}

impl App {
    /// Relit les deux fichiers.
    fn load_ssh(&self, page: SshPage) -> SshScreen {
        let dir = &self.ssh_dir;
        let config = read_config(dir);
        let known = std::fs::read(dir.join("known_hosts")).unwrap_or_default();
        SshScreen {
            page,
            known: remote::list_known_hosts(&String::from_utf8_lossy(&known)),
            query: String::new(),
            found: vec![],
            hosts: config.as_deref().map(sshedit::blocks).unwrap_or_default(),
            config,
            keys: private_keys(dir),
            confirm: None,
            form: None,
        }
    }

    /// Écrit `text(config actuel)`, sauf si le fichier a changé depuis sa lecture.
    fn change_config(&mut self, change: impl FnOnce(&str) -> String) -> Result<(), String> {
        let Some(Ok(old)) = self.ssh.as_ref().map(|s| &s.config) else { return Err("fichier illisible".into()) };
        if read_config(&self.ssh_dir).as_ref() != Ok(old) {
            return Err("le fichier a changé entre-temps, il a été relu : vérifie puis recommence".into());
        }
        save_config(&self.ssh_dir, &change(old))
    }

    pub(super) fn update_ssh(&mut self, msg: SshMsg) -> Task<Msg> {
        match msg {
            SshMsg::Open(page) => {
                self.close_screens();
                self.ssh = Some(self.load_ssh(page));
                return Task::none();
            }
            SshMsg::OpenDir => return open_path(self.ssh_dir.clone()),
            SshMsg::FromSession(id) => {
                let Some(s) = self.store.sessions.iter().find(|s| s.id == id) else { return Task::none() };
                let relay = match self.store.relay(s) {
                    Ok(r) => r,
                    Err(e) => {
                        self.notify(format!("Erreur : {e}"));
                        return Task::none();
                    }
                };
                let mut screen = self.load_ssh(SshPage::Config);
                if let Ok(text) = &screen.config {
                    let home = std::env::home_dir().unwrap_or_default().display().to_string();
                    let (at, e) = sshedit::from_session(text, s, relay.as_ref(), &home);
                    screen.form = Some(HostForm::new(text, at, e));
                }
                self.close_screens();
                self.ssh = Some(screen);
                return Task::none();
            }
            _ => {}
        }

        let Some(s) = self.ssh.as_mut() else { return Task::none() };
        // Un seul clic en attente à la fois : toute autre action l'annule.
        let confirmed = s.confirm.take();
        match msg {
            SshMsg::Close => self.ssh = None,
            SshMsg::Query(q) => {
                s.found = remote::find_known_hosts(&self.ssh_dir.join("known_hosts"), &q);
                s.query = q;
            }
            SshMsg::RemoveKnown(line) if confirmed != Some(line) => s.confirm = Some(line),
            SshMsg::RemoveKnown(line) => {
                let Some(h) = s.known.iter().find(|h| h.line == line) else { return Task::none() };
                let res = remote::remove_known_host(&self.ssh_dir.join("known_hosts"), h);
                let query = std::mem::take(&mut s.query);
                self.ssh = Some(self.load_ssh(SshPage::Known));
                self.notify(match res {
                    Ok(()) => "Hôte oublié (copie : known_hosts.bak)".into(),
                    Err(e) => format!("Erreur : known_hosts : {e}"),
                });
                return self.update_ssh(SshMsg::Query(query));
            }
            SshMsg::NewHost => {
                if let Ok(text) = &s.config {
                    s.form = Some(HostForm::new(text, None, Host::default()));
                }
            }
            SshMsg::EditHost(at) => {
                if let (Ok(text), Some(b)) = (&s.config, s.hosts.iter().find(|b| b.lines.start == at)) {
                    s.form = Some(HostForm::new(text, Some(at), b.entry.clone()));
                }
            }
            SshMsg::RemoveHost(at) if confirmed != Some(at) => s.confirm = Some(at),
            SshMsg::RemoveHost(at) => {
                let res = self.change_config(|t| sshedit::remove(t, at));
                self.ssh = Some(self.load_ssh(SshPage::Config));
                self.notify(match res {
                    Ok(()) => "Machine retirée (copie : config.bak)".into(),
                    Err(e) => format!("Erreur : config : {e}"),
                });
            }
            SshMsg::Set(field, v) => {
                if let (Ok(text), Some(f)) = (&s.config, &mut s.form) {
                    *match field {
                        HostField::Names => &mut f.e.names,
                        HostField::HostName => &mut f.e.hostname,
                        HostField::User => &mut f.e.user,
                        HostField::Port => &mut f.e.port,
                        HostField::Key => &mut f.e.key,
                        HostField::Jump => &mut f.e.jump,
                    } = v;
                    f.refresh(text);
                }
            }
            SshMsg::BrowseKey => {
                let dir = self.ssh_dir.clone();
                return Task::perform(
                    async move {
                        let d = rfd::AsyncFileDialog::new().set_title("Clé privée SSH").set_directory(dir);
                        d.pick_file().await.map(|h| h.path().to_path_buf())
                    },
                    |p| Msg::Ssh(SshMsg::KeyPicked(p)),
                );
            }
            SshMsg::KeyPicked(p) => {
                if let Some(p) = p {
                    let home = std::env::home_dir().unwrap_or_default().display().to_string();
                    let key = sshedit::tidy_key(&p.display().to_string(), &home);
                    return self.update_ssh(SshMsg::Set(HostField::Key, key));
                }
            }
            SshMsg::SaveHost => {
                let Some(f) = s.form.take() else { return Task::none() };
                if !f.errors.is_empty() {
                    s.form = Some(f);
                    return Task::none();
                }
                let res = self.change_config(|t| sshedit::write(t, f.at, &f.e).0);
                let mut screen = self.load_ssh(SshPage::Config);
                match res {
                    Ok(()) => {
                        let name = f.e.names.split_whitespace().next().unwrap_or_default().to_string();
                        self.notify(format!("Enregistré : « ssh {name} » marche maintenant dans tous les terminaux"));
                    }
                    Err(e) => {
                        // La saisie n'est pas perdue. Les lignes ont pu bouger :
                        // on retrouve le bloc par son nom.
                        if let Ok(text) = &screen.config {
                            let old = f.at.and_then(|_| screen.hosts.iter().find(|b| b.entry.names == f.e.names)).map(|b| b.lines.start);
                            screen.form = Some(HostForm::new(text, old, f.e));
                        }
                        self.notify(format!("Erreur : config : {e}"));
                    }
                }
                self.ssh = Some(screen);
            }
            SshMsg::CancelHost => s.form = None,
            SshMsg::Open(_) | SshMsg::OpenDir | SshMsg::FromSession(_) => {}
        }
        Task::none()
    }
}
