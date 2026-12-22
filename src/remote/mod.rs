//! Accès aux fichiers de la cible par SSH seul (sans SFTP ni scp).
//! Chaque opération ouvre un canal « exec » invisible sur la connexion
//! et lance une commande shell standard (BusyBox suffit) :
//!   lister    -> boucle sh + `ls -ldn`
//!   envoyer   -> `cat > fichier.part && mv fichier.part fichier`
//!   récupérer -> `cat fichier`
//!   supprimer -> `rm -rf`, créer -> `mkdir`, renommer -> `mv`

use iced::futures::{SinkExt, Stream, StreamExt, stream};
use russh::client;
use russh::keys::{
    HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate, check_known_hosts,
    load_secret_key,
};
use russh::{ChannelMsg, Disconnect};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;
use md5::{Digest, Md5};
pub use iced_term::RemoteInput;

mod archive;
mod cwd;
mod hosts;
mod keys;
#[cfg(test)]
mod testutil;
mod sync;
mod transfer;
mod tunnel;

pub use archive::unpack_script;
pub use cwd::shell_cwd_script;
pub use hosts::{KnownHost, find_known_hosts, learn_known_hosts_in, list_known_hosts, remove_known_host, trust_host, replace_host_key, replace_host_key_in};
pub use keys::{ensure_key, install_key_script, install_key};
pub use sync::{Change, Plan, compare, send_changes};
pub use tunnel::{Tunnel, TunnelState, tunnel};
pub use transfer::{
    Fetch, PARALLEL, Tree, download, download_items, download_many, md5_file, parse_tree, sudo_move_script, tree_script, upload, upload_cmd,
    upload_many,
};

pub const AUTH_REFUSED: &str = "Authentification refusée";

const CHUNK: usize = 32 * 1024;

#[derive(Debug, Clone)]
pub enum Auth {
    Password(String),
    Key { path: String, passphrase: Option<String> },
}

#[derive(Debug, Clone)]
pub struct ConnectParams {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: Auth,
    /// Machine relais par laquelle passer (équivalent de `ProxyJump`).
    pub via: Option<Box<ConnectParams>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    /// Droits en octal (ex. 0o755), si connus.
    pub mode: Option<u32>,
    /// Date de modification (secondes depuis 1970), si connue.
    pub mtime: Option<i64>,
}

impl Entry {
    /// Exécutable par quelqu'un (fichier seulement).
    pub fn is_exec(&self) -> bool {
        !self.is_dir && self.mode.is_some_and(|m| m & 0o111 != 0)
    }
}

/// Critère de tri d'une liste de fichiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum SortKey {
    #[default]
    Name,
    Size,
    Date,
}

/// Trie : dossiers d'abord, puis selon le critère (nom sans casse en cas d'égalité).
pub fn sort_entries(v: &mut [Entry], key: SortKey, desc: bool) {
    v.sort_by(|a, b| {
        let by = match key {
            SortKey::Name => std::cmp::Ordering::Equal,
            SortKey::Size => a.size.cmp(&b.size),
            SortKey::Date => a.mtime.cmp(&b.mtime),
        };
        let by = by.then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        b.is_dir.cmp(&a.is_dir).then(if desc { by.reverse() } else { by })
    });
}

/// Échec de connexion. Les deux cas de clé d'hôte proposent une action dans l'interface.
#[derive(Debug, Clone)]
pub enum ConnectError {
    Other(String),
    /// Première connexion à cette cible : on montre l'empreinte.
    /// `host`/`port` : la machine en cause, cible ou relais.
    UnknownHost { host: String, port: u16, fingerprint: String, key: PublicKey },
    /// La clé a changé (cible reflashée ?) : ligne de known_hosts concernée.
    KeyChanged { host: String, port: u16, fingerprint: String, key: PublicKey, line: usize },
}

impl ConnectError {
    pub fn message(&self) -> String {
        match self {
            ConnectError::Other(m) => m.clone(),
            ConnectError::UnknownHost { .. } => "Première connexion à cette cible. Vérifie l'empreinte de sa clé avant de lui faire confiance.".into(),
            ConnectError::KeyChanged { .. } => "La clé de la cible a changé depuis la dernière connexion. Normal si elle a été reflashée ; sinon, méfiance.".into(),
        }
    }
}

impl From<String> for ConnectError {
    fn from(s: String) -> Self {
        ConnectError::Other(s)
    }
}

/// Progression d'un transfert, envoyée à l'interface.
#[derive(Debug, Clone)]
pub enum Transfer {
    Progress { done: u64, total: u64 },
    Finished(Result<String, String>),
    /// Écriture refusée (droits) : l'appli propose de passer par sudo.
    Denied(Denied),
    /// sudo demande un mot de passe (ou il est faux).
    SudoPassword,
    /// MD5 d'un fichier envoyé (chemin du PC), avant `Finished`, pour
    /// l'historique et la détection des conflits d'édition.
    Hashed(PathBuf, String),
}

/// Diagnostic d'un refus d'écriture.
#[derive(Debug, Clone)]
pub struct Denied {
    pub dir: String,
    /// Utilisateur de la connexion SSH.
    pub user: String,
    /// Propriétaire du dossier visé.
    pub owner: String,
}

/// Mode d'écriture : direct, ou via sudo (avec mot de passe éventuel).
#[derive(Debug, Clone, Default)]
pub struct Sudo {
    pub enabled: bool,
    pub password: Option<String>,
}

/// Échec d'une opération sur les fichiers.
#[derive(Debug, Clone)]
pub enum OpError {
    Denied(Denied),
    SudoPassword,
    Msg(String),
}

impl From<String> for OpError {
    fn from(s: String) -> Self {
        OpError::Msg(s)
    }
}

pub fn is_denied(stderr: &str) -> bool {
    stderr.contains("Permission denied") || stderr.contains("Operation not permitted")
}

// ---------------------------------------------------------------------------
// Vérification de la clé d'hôte via ~/.ssh/known_hosts (le même fichier
// qu'utilise le terminal OpenSSH : si tu acceptes la clé dans le terminal,
// le panneau fichiers l'accepte aussi après « Réessayer »).

struct Handler {
    host: String,
    port: u16,
    refusal: Arc<Mutex<Option<ConnectError>>>,
}

impl client::Handler for Handler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let PublicKeyOrCertificate::PublicKey { key, .. } = key else {
            *self.refusal.lock().unwrap() = Some("certificats d'hôte non gérés".to_string().into());
            return Ok(false);
        };
        let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
        let (host, port) = (self.host.clone(), self.port);
        let reason = match check_known_hosts(&self.host, self.port, key) {
            Ok(true) => return Ok(true),
            Ok(false) => ConnectError::UnknownHost { host, port, fingerprint, key: key.clone() },
            Err(russh::keys::Error::KeyChanged { line }) => {
                ConnectError::KeyChanged { host, port, fingerprint, key: key.clone(), line }
            }
            Err(e) => format!("impossible de vérifier la clé d'hôte : {e}").into(),
        };
        *self.refusal.lock().unwrap() = Some(reason);
        Ok(false)
    }
}

pub struct Remote {
    handle: client::Handle<Handler>,
    /// Connexion au relais : la lâcher couperait celle-ci.
    relay: Option<Arc<Remote>>,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Remote")
    }
}

pub async fn connect(p: ConnectParams) -> Result<Arc<Remote>, ConnectError> {
    // Relais d'abord : la cible est ensuite jointe par un canal de sa connexion.
    let relay = match p.via {
        Some(via) => {
            let name = via.host.clone();
            Some(Box::pin(connect(*via)).await.map_err(|e| match e {
                ConnectError::Other(m) => ConnectError::Other(format!("Relais {name} : {m}")),
                e => e,
            })?)
        }
        None => None,
    };
    let config = Arc::new(client::Config {
        inactivity_timeout: None,
        // Détecte vite une cible qui redémarre ou perd le réseau (~8 s).
        keepalive_interval: Some(Duration::from_secs(2)),
        keepalive_max: 3,
        ..Default::default()
    });
    let refusal = Arc::new(Mutex::new(None));
    let handler = Handler {
        host: p.host.clone(),
        port: p.port,
        refusal: refusal.clone(),
    };

    let open = async {
        match &relay {
            Some(r) => {
                let ch = r.handle.channel_open_direct_tcpip(p.host.as_str(), p.port.into(), "127.0.0.1", 0).await.map_err(|e| {
                    *refusal.lock().unwrap() =
                        Some(format!("Le relais n'arrive pas à joindre {}:{} ({e})", p.host, p.port).into());
                    e
                })?;
                client::connect_stream(config, ch.into_stream(), handler).await
            }
            None => client::connect(config, (p.host.as_str(), p.port), handler).await,
        }
    };
    let mut handle = tokio::time::timeout(Duration::from_secs(10), open)
        .await
        .map_err(|_| ConnectError::Other("Pas de réponse de la cible (délai dépassé)".into()))?
        .map_err(|e| refusal.lock().unwrap().take().unwrap_or_else(|| friendly(&e.to_string()).into()))?;

    let ok = match p.auth {
        Auth::Password(pw) => handle
            .authenticate_password(&p.user, pw)
            .await
            .map_err(|e| e.to_string())?
            .success(),
        Auth::Key { path, passphrase } => {
            let path = expand_home(&path);
            let key = load_secret_key(&path, passphrase.as_deref())
                .map_err(|e| match e {
                    russh::keys::Error::KeyIsEncrypted => {
                        "la clé privée est chiffrée : saisis sa phrase de passe puis Réessayer".to_string()
                    }
                    e => format!("clé privée {path} : {e}"),
                })?;
            let key = key;
            let hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|e| e.to_string())?
                .flatten();
            handle
                .authenticate_publickey(&p.user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
                .await
                .map_err(|e| e.to_string())?
                .success()
        }
    };
    if !ok {
        return Err(AUTH_REFUSED.to_string().into());
    }
    Ok(Arc::new(Remote { handle, relay }))
}

/// `~/x` → chemin absolu (pratique pour les clés).
pub fn expand_home(p: &str) -> String {
    match (p.strip_prefix("~/").or_else(|| p.strip_prefix("~\\")), std::env::home_dir()) {
        (Some(rest), Some(h)) => h.join(rest).display().to_string(),
        _ => p.to_string(),
    }
}

/// Script de listage, compatible BusyBox ash : `pwd` puis une ligne
/// « type<TAB>taille<TAB>droits<TAB>date<TAB>nom » par entrée (droits et
/// date vides si la cible n'a pas `stat`). Un dossier vide = dossier personnel.
pub fn list_script(dir: &str) -> String {
    let cd = if dir.is_empty() { "cd".to_string() } else { format!("cd -- {}", quote(dir)) };
    format!(
        r#"{cd} || exit 1; pwd; for f in .* *; do
  [ "$f" = . ] || [ "$f" = .. ] && continue
  [ -e "$f" ] || [ -L "$f" ] || continue
  if st=$(stat -c '%a %Y %s' -- "$f" 2>/dev/null); then set -- $st; m=$1; y=$2; s=$3
  else set -- $(ls -ldn -- "$f" 2>/dev/null); m=; y=; s=${{5:-0}}; fi
  if [ -d "$f" ]; then t=d; s=0; else t=f; fi
  [ -L "$f" ] && t="${{t}}l"
  printf '%s\t%s\t%s\t%s\t%s\n' "$t" "$s" "$m" "$y" "$f"
done"#
    )
}

/// Lit la sortie de `list_script` : (dossier absolu, entrées triées).
pub fn parse_listing(text: &str) -> (String, Vec<Entry>) {
    let mut lines = text.lines();
    let cwd = lines.next().unwrap_or("/").to_string();
    let mut entries: Vec<Entry> = lines
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(5, '\t').collect();
            let (t, size, mode, mtime, name) = match f.as_slice() {
                [t, s, m, y, n] => (*t, *s, u32::from_str_radix(m, 8).ok(), y.parse().ok(), *n),
                [t, s, rest] => (*t, *s, None, None, *rest), // ancien format
                _ => return None,
            };
            // Un nom ne contient jamais `/` : une cible malveillante ferait
            // écrire hors du dossier choisi sur le PC.
            if name.contains('/') || matches!(name, "" | "." | "..") {
                return None;
            }
            Some(Entry {
                name: name.to_string(),
                is_dir: t.starts_with('d'),
                is_link: t.ends_with('l'),
                size: size.parse().unwrap_or(0),
                mode,
                mtime,
            })
        })
        .collect();
    sort_entries(&mut entries, SortKey::Name, false);
    (cwd, entries)
}

/// Droits acceptés : octal (644, 0755, 4755) ou symbolique (u+x, go-w, a=r,u+w).
pub fn valid_mode(m: &str) -> bool {
    let m = m.trim();
    if m.is_empty() {
        return false;
    }
    if m.chars().all(|c| c.is_ascii_digit()) {
        return (3..=4).contains(&m.len()) && m.chars().all(|c| c <= '7');
    }
    m.split(',').all(|part| {
        let who_end = part.find(|c: char| !"ugoa".contains(c)).unwrap_or(part.len());
        let rest = &part[who_end..];
        let mut chars = rest.chars();
        matches!(chars.next(), Some('+' | '-' | '='))
            && rest[1..].chars().all(|c| "rwxXst".contains(c))
            && rest.len() > 1
    })
}

/// Traduit les erreurs réseau courantes.
pub fn friendly(e: &str) -> String {
    let l = e.to_lowercase();
    if l.contains("refused") {
        "Connexion refusée : aucun serveur SSH n'écoute sur ce port".into()
    } else if l.contains("no route") || l.contains("unreachable") {
        "Cible injoignable : vérifie l'adresse et le câble réseau".into()
    } else if l.contains("timed out") {
        "Pas de réponse de la cible (délai dépassé)".into()
    } else if l.contains("failed to lookup") || l.contains("not known") || l.contains("no such host") {
        "Nom d'hôte inconnu".into()
    } else {
        e.to_string()
    }
}

/// Protège une chaîne pour le shell : 'abc' ; l'apostrophe devient '\''
pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// Concatène un dossier distant et un nom.
pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

pub fn parent(dir: &str) -> String {
    match dir.trim_end_matches('/').rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => dir[..i].to_string(),
    }
}

/// Canal d'une commande. Lâché avant la fin (erreur, annulation), il est
/// fermé : russh ne le fait pas, et la commande resterait bloquée sur la
/// cible, où le nombre de canaux est limité.
struct Exec {
    ch: Option<russh::Channel<client::Msg>>,
    rt: tokio::runtime::Handle,
}

impl std::ops::Deref for Exec {
    type Target = russh::Channel<client::Msg>;
    fn deref(&self) -> &Self::Target {
        self.ch.as_ref().expect("présent jusqu'au drop")
    }
}

impl std::ops::DerefMut for Exec {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.ch.as_mut().expect("présent jusqu'au drop")
    }
}

impl Drop for Exec {
    fn drop(&mut self) {
        if let Some(ch) = self.ch.take() {
            self.rt.spawn(async move { ch.close().await });
        }
    }
}

struct Output {
    stdout: Vec<u8>,
    stderr: String,
    code: Option<u32>,
}

impl Remote {
    /// Vrai quand la connexion est perdue (keepalive sans réponse, reboot…).
    pub fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }

    /// Ouvre un shell interactif avec PTY sur la connexion existante.
    /// Renvoie l'entrée (frappes, redimensionnements) et la sortie (octets).
    pub async fn open_shell(
        &self,
    ) -> Result<(mpsc::UnboundedSender<RemoteInput>, mpsc::UnboundedReceiver<Vec<u8>>), String> {
        let ch = self.handle.channel_open_session().await.map_err(|e| e.to_string())?;
        ch.request_pty(true, "xterm-256color", 80, 24, 0, 0, &[])
            .await
            .map_err(|e| e.to_string())?;
        ch.request_shell(true).await.map_err(|e| e.to_string())?;

        let (in_tx, mut in_rx) = mpsc::unbounded_channel::<RemoteInput>();
        let (out_tx, out_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        tokio::spawn(async move {
            let (mut rd, wr) = ch.split();
            loop {
                tokio::select! {
                    msg = rd.wait() => match msg {
                        Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                            if out_tx.send(data.to_vec()).is_err() { break; }
                        }
                        Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                        _ => {}
                    },
                    input = in_rx.recv() => match input {
                        Some(RemoteInput::Data(b)) => { let _ = wr.data(&b[..]).await; }
                        Some(RemoteInput::Resize { cols, rows }) => {
                            let _ = wr.window_change(cols as u32, rows as u32, 0, 0).await;
                        }
                        None => { let _ = wr.close().await; break; }
                    },
                }
            }
        });
        Ok((in_tx, out_rx))
    }

    pub async fn close(&self) {
        let _ = self.handle.disconnect(Disconnect::ByApplication, "", "fr").await;
        if let Some(r) = &self.relay {
            let _ = r.handle.disconnect(Disconnect::ByApplication, "", "fr").await;
        }
    }

    async fn exec(&self, cmd: &str) -> Result<Exec, String> {
        let ch = self.handle.channel_open_session().await.map_err(|e| e.to_string())?;
        let ch = Exec { ch: Some(ch), rt: tokio::runtime::Handle::current() };
        ch.exec(true, cmd).await.map_err(|e| e.to_string())?;
        Ok(ch)
    }

    /// Exécute une commande et récupère toute sa sortie.
    async fn run(&self, cmd: &str) -> Result<Output, String> {
        let mut ch = self.exec(cmd).await?;
        let mut out = Output { stdout: vec![], stderr: String::new(), code: None };
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::Data { data } => out.stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => {
                    out.stderr.push_str(&String::from_utf8_lossy(&data))
                }
                ChannelMsg::ExitStatus { exit_status } => out.code = Some(exit_status),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Lance une commande et renvoie (code, stdout, stderr) en texte.
    /// Pratique pour les tests et les diagnostics.
    pub async fn exec_text(&self, cmd: &str) -> Result<(Option<u32>, String, String), String> {
        let o = self.run(cmd).await?;
        Ok((o.code, String::from_utf8_lossy(&o.stdout).into_owned(), o.stderr))
    }

    /// Comme `run`, avec des données envoyées sur l'entrée standard.
    async fn run_input(&self, cmd: &str, input: &[u8]) -> Result<Output, String> {
        let mut ch = self.exec(cmd).await?;
        ch.data(input).await.map_err(|e| e.to_string())?;
        ch.eof().await.map_err(|e| e.to_string())?;
        let mut out = Output { stdout: vec![], stderr: String::new(), code: None };
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::Data { data } => out.stdout.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => out.stderr.push_str(&String::from_utf8_lossy(&data)),
                ChannelMsg::ExitStatus { exit_status } => out.code = Some(exit_status),
                _ => {}
            }
        }
        Ok(out)
    }

    /// Lance un script sh en root via sudo. Le mot de passe, s'il y en a un,
    /// passe par l'entrée standard (jamais sur la ligne de commande).
    async fn sudo(&self, script: &str, password: Option<&str>) -> Result<Output, OpError> {
        let out = match password {
            Some(pw) => {
                self.run_input(&format!("sudo -S -p '' sh -c {}", quote(script)), format!("{pw}\n").as_bytes()).await?
            }
            None => self.run(&format!("sudo -n sh -c {}", quote(script))).await?,
        };
        let err = out.stderr.to_lowercase();
        if out.code == Some(127) && err.contains("sudo") && err.contains("not found") {
            return Err(OpError::Msg("sudo n'est pas installé sur la cible : connecte-toi directement en root".into()));
        }
        if err.contains("password is required") || err.contains("incorrect password") || err.contains("try again") {
            return Err(OpError::SudoPassword);
        }
        if err.contains("not in the sudoers") || err.contains("not allowed to") {
            return Err(OpError::Msg(format!("sudo refusé : {}", out.stderr.trim())));
        }
        Ok(out)
    }

    /// Qui est connecté, et à qui appartient le dossier ?
    pub async fn diagnose(&self, dir: &str) -> Denied {
        let out = self.run(&format!("id -un; stat -c %U -- {}", quote(dir))).await;
        let text = out.map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        let mut l = text.lines();
        Denied {
            dir: dir.to_string(),
            user: l.next().unwrap_or("?").trim().to_string(),
            owner: l.next().unwrap_or("?").trim().to_string(),
        }
    }

    /// Exécute une commande qui écrit, directement ou via sudo.
    /// `dir` sert au diagnostic en cas de refus.
    pub async fn write_cmd(&self, cmd: &str, dir: &str, sudo: &Sudo) -> Result<(), OpError> {
        let out = if sudo.enabled {
            self.sudo(cmd, sudo.password.as_deref()).await?
        } else {
            self.run(&format!("sh -c {}", quote(cmd))).await?
        };
        if out.code == Some(0) {
            return Ok(());
        }
        if !sudo.enabled && is_denied(&out.stderr) {
            return Err(OpError::Denied(self.diagnose(dir).await));
        }
        Err(OpError::Msg(if out.stderr.trim().is_empty() {
            format!("échec (code {:?})", out.code)
        } else {
            out.stderr.trim().to_string()
        }))
    }

    async fn run_ok(&self, cmd: &str) -> Result<(), String> {
        let out = self.run(cmd).await?;
        match out.code {
            Some(0) => Ok(()),
            _ => Err(if out.stderr.trim().is_empty() {
                format!("échec (code {:?})", out.code)
            } else {
                out.stderr.trim().to_string()
            }),
        }
    }

    /// Liste un dossier. Renvoie le chemin absolu réel et les entrées.
    /// Un chemin vide ouvre le dossier personnel.
    pub async fn list(&self, dir: &str) -> Result<(String, Vec<Entry>), String> {
        let out = self.run(&format!("sh -c {}", quote(&list_script(dir)))).await?;
        if out.code != Some(0) {
            return Err(if out.stderr.trim().is_empty() {
                format!("impossible d'ouvrir {dir}")
            } else {
                out.stderr.trim().to_string()
            });
        }
        Ok(parse_listing(&String::from_utf8_lossy(&out.stdout)))
    }

    pub async fn mkdir(&self, path: &str, sudo: &Sudo) -> Result<(), OpError> {
        self.write_cmd(&format!("mkdir -- {}", quote(path)), &parent(path), sudo).await
    }

    pub async fn remove(&self, path: &str) -> Result<(), String> {
        self.run_ok(&format!("rm -rf -- {}", quote(path))).await
    }

    /// Supprime plusieurs chemins en une commande.
    pub async fn remove_many(&self, paths: &[String], sudo: &Sudo) -> Result<(), OpError> {
        let args: Vec<String> = paths.iter().map(|p| quote(p)).collect();
        let dir = paths.first().map(|p| parent(p)).unwrap_or_else(|| "/".into());
        self.write_cmd(&format!("rm -rf -- {}", args.join(" ")), &dir, sudo).await
    }

    /// Change les droits (octal « 755 » ou symbolique « u+x,go-w »).
    pub async fn chmod(&self, paths: &[String], mode: &str, sudo: &Sudo) -> Result<(), OpError> {
        if !valid_mode(mode) {
            return Err(OpError::Msg(format!("droits invalides : « {mode} »")));
        }
        let args: Vec<String> = paths.iter().map(|p| quote(p)).collect();
        let dir = paths.first().map(|p| parent(p)).unwrap_or_else(|| "/".into());
        self.write_cmd(&format!("chmod {} -- {}", quote(mode.trim()), args.join(" ")), &dir, sudo).await
    }

    pub async fn rename(&self, from: &str, to: &str, sudo: &Sudo) -> Result<(), OpError> {
        self.write_cmd(&format!("mv -- {} {}", quote(from), quote(to)), &parent(from), sudo).await
    }
}

pub fn human_size(n: u64) -> String {
    const U: [&str; 5] = ["o", "Ko", "Mo", "Go", "To"];
    let mut v = n as f64;
    let mut i = 0;
    while v >= 1024.0 && i < U.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{n} o") } else { format!("{v:.1} {}", U[i]) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use testutil::{run_sh, shells, temp_dir};

    // ------------------------------------------------------------ chemins

    #[test]
    fn quote_simple_et_apostrophe() {
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("l'eau"), r"'l'\''eau'");
        assert_eq!(quote(""), "''");
    }

    #[test]
    fn noms_hostiles_ignores() {
        let (_, e) = parse_listing("/d\nf\t1\t644\t0\t../../.bashrc\nf\t1\t644\t0\t..\nf\t1\t644\t0\tok\n");
        assert_eq!(e.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["ok"]);
    }

    #[test]
    fn join_et_parent() {
        assert_eq!(join("/", "etc"), "/etc");
        assert_eq!(join("/root", "x"), "/root/x");
        assert_eq!(join("/root/", "x"), "/root/x");
        assert_eq!(parent("/root/x"), "/root");
        assert_eq!(parent("/root/x/"), "/root");
        assert_eq!(parent("/root"), "/");
        assert_eq!(parent("/"), "/");
        assert_eq!(parent("relatif"), "/");
    }

    #[test]
    fn tailles_lisibles() {
        assert_eq!(human_size(0), "0 o");
        assert_eq!(human_size(1023), "1023 o");
        assert_eq!(human_size(1024), "1.0 Ko");
        assert_eq!(human_size(1536), "1.5 Ko");
        assert_eq!(human_size(4_200_000), "4.0 Mo");
        assert_eq!(human_size(5 * 1024u64.pow(4)), "5.0 To");
    }

    #[test]
    fn messages_reseau_traduits() {
        assert!(friendly("Connection refused (os error 111)").contains("refusée"));
        assert!(friendly("No route to host").contains("injoignable"));
        assert!(friendly("connection timed out").contains("délai"));
        assert!(friendly("failed to lookup address information").contains("inconnu"));
        assert_eq!(friendly("autre chose"), "autre chose");
    }

    #[test]
    fn detection_des_refus() {
        assert!(is_denied("sh: can't create /etc/x.part: Permission denied"));
        assert!(is_denied("chown: Operation not permitted"));
        assert!(!is_denied("No space left on device"));
    }

    #[test]
    fn tilde_developpe() {
        if let Some(h) = std::env::home_dir() {
            assert_eq!(expand_home("~/.ssh/id"), h.join(".ssh/id").display().to_string());
        }
        assert_eq!(expand_home("/abs/id"), "/abs/id");
    }

    #[test]
    fn analyse_du_listage() {
        let (cwd, e) = parse_listing("/home/x\nf\t12\tb.txt\nd\t0\tsrc\nfl\t3\tlien\nf\t1\tA.txt\nligne cassée\n");
        assert_eq!(cwd, "/home/x");
        let names: Vec<&str> = e.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["src", "A.txt", "b.txt", "lien"], "dossiers d'abord, puis alphabétique sans casse");
        assert!(e[0].is_dir);
        assert!(e[3].is_link && !e[3].is_dir);
        assert_eq!(e[2].size, 12);
    }

    #[test]
    fn analyse_nom_avec_tabulation() {
        // Une tabulation dans le nom est conservée (le nom est le dernier champ).
        let (_, e) = parse_listing("/\nf\t5\t644\t1700000000\tnom\tavec tab\n");
        assert_eq!(e[0].name, "nom\tavec tab");
        assert_eq!((e[0].mode, e[0].mtime), (Some(0o644), Some(1_700_000_000)));
    }

    #[test]
    fn analyse_sans_stat_sur_la_cible() {
        let (_, e) = parse_listing("/\nf\t5\t\t\tx\n");
        assert_eq!((e[0].name.as_str(), e[0].size, e[0].mode, e[0].mtime), ("x", 5, None, None));
    }

    #[test]
    fn tri_nom_taille_date() {
        let mk = |n: &str, d: bool, s: u64, t: i64| Entry { name: n.into(), is_dir: d, size: s, mtime: Some(t), ..Default::default() };
        let mut v = vec![mk("b", false, 10, 3), mk("A", false, 30, 1), mk("dir", true, 0, 2), mk("c", false, 20, 2)];
        let names = |v: &[Entry]| v.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        sort_entries(&mut v, SortKey::Name, false);
        assert_eq!(names(&v), ["dir", "A", "b", "c"]);
        sort_entries(&mut v, SortKey::Size, true);
        assert_eq!(names(&v), ["dir", "A", "c", "b"], "dossiers toujours en tête");
        sort_entries(&mut v, SortKey::Date, true);
        assert_eq!(names(&v), ["dir", "b", "c", "A"]);
    }

    #[test]
    fn droits_valides() {
        for ok in ["644", "0755", "4755", "u+x", "go-w", "a=r,u+w", "+x", "ug+rwX"] {
            assert!(valid_mode(ok), "{ok}");
        }
        for bad in ["", "8", "75", "77777", "999", "u+", "x", "u+x;rm -rf /", "a=q", "755 /etc"] {
            assert!(!valid_mode(bad), "{bad}");
        }
    }

    #[test]
    fn executable() {
        let e = Entry { mode: Some(0o750), ..Default::default() };
        assert!(e.is_exec());
        assert!(!Entry { mode: Some(0o644), ..Default::default() }.is_exec());
        assert!(!Entry { mode: Some(0o755), is_dir: true, ..Default::default() }.is_exec());
    }

    #[test]
    fn erreurs_de_connexion_lisibles() {
        let e: ConnectError = "x".to_string().into();
        assert_eq!(e.message(), "x");
    }

    #[cfg(unix)]
    #[test]
    fn quote_resiste_au_shell() {
        for (name, sh) in shells() {
            let nasty = "a b'c\"d$e`f\\g;rm -rf /;*";
            let (code, out, _) = run_sh(sh, &format!("printf '%s' {}", quote(nasty)), b"");
            assert_eq!((code, out.as_str()), (0, nasty), "[{name}]");
        }
    }

    #[cfg(unix)]
    #[test]
    fn listage_noms_difficiles() {
        use std::os::unix::fs::PermissionsExt;
        for (name, sh) in shells() {
            let d = temp_dir(&format!("list-{name}"));
            std::fs::write(d.join("a b.txt"), vec![0u8; 1234]).unwrap();
            std::fs::write(d.join("l'eau"), b"x").unwrap();
            std::fs::write(d.join("-tiret"), b"").unwrap();
            std::fs::write(d.join(".cache"), b"xy").unwrap();
            std::fs::write(d.join("*"), b"etoile").unwrap();
            std::fs::create_dir(d.join("dossier")).unwrap();
            std::os::unix::fs::symlink(d.join("l'eau"), d.join("lien")).unwrap();
            std::os::unix::fs::symlink(d.join("absent"), d.join("lien-casse")).unwrap();
            std::fs::set_permissions(d.join("-tiret"), std::fs::Permissions::from_mode(0o000)).unwrap();

            let (code, out, err) = run_sh(sh, &list_script(&d.display().to_string()), b"");
            assert_eq!(code, 0, "[{name}] {err}");
            let (cwd, e) = parse_listing(&out);
            assert_eq!(std::fs::canonicalize(&cwd).unwrap(), std::fs::canonicalize(&d).unwrap(), "[{name}]");
            let get = |n: &str| e.iter().find(|x| x.name == n).unwrap_or_else(|| panic!("[{name}] {n} absent : {e:?}"));
            assert_eq!(get("a b.txt").size, 1234);
            assert!(get("a b.txt").mtime.unwrap() > 1_600_000_000, "[{name}] date lue");
            assert_eq!(get("-tiret").mode, Some(0), "[{name}] droits lus (000)");
            assert_eq!(get("l'eau").size, 1);
            assert_eq!(get("*").size, 6, "[{name}] un fichier nommé * ne doit pas être développé");
            assert!(get("dossier").is_dir);
            assert!(get("lien").is_link);
            assert!(get("lien-casse").is_link, "[{name}] lien cassé quand même listé");
            get("-tiret");
            get(".cache");
            assert_eq!(e.len(), 8, "[{name}] ni . ni .. : {e:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn listage_dossier_vide_et_absent() {
        for (name, sh) in shells() {
            let d = temp_dir(&format!("empty-{name}"));
            let (code, out, _) = run_sh(sh, &list_script(&d.display().to_string()), b"");
            assert_eq!(code, 0);
            assert!(parse_listing(&out).1.is_empty(), "[{name}] dossier vide : {out:?}");
        }
        for (name, sh) in shells() {
            let (code, _, _) = run_sh(sh, &list_script("/n/existe/pas"), b"");
            assert_ne!(code, 0, "[{name}] dossier absent → erreur");
        }
    }
}
