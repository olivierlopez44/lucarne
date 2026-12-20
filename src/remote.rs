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
    UnknownHost { fingerprint: String, key: PublicKey },
    /// La clé a changé (cible reflashée ?) : ligne de known_hosts concernée.
    KeyChanged { fingerprint: String, key: PublicKey, line: usize },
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
    /// MD5 du fichier envoyé (juste avant `Finished`), pour l'historique.
    Hashed(String),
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
        let reason = match check_known_hosts(&self.host, self.port, key) {
            Ok(true) => return Ok(true),
            Ok(false) => ConnectError::UnknownHost { fingerprint, key: key.clone() },
            Err(russh::keys::Error::KeyChanged { line }) => {
                ConnectError::KeyChanged { fingerprint, key: key.clone(), line }
            }
            Err(e) => format!("impossible de vérifier la clé d'hôte : {e}").into(),
        };
        *self.refusal.lock().unwrap() = Some(reason);
        Ok(false)
    }
}

pub struct Remote {
    handle: client::Handle<Handler>,
}

impl std::fmt::Debug for Remote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Remote")
    }
}

pub async fn connect(p: ConnectParams) -> Result<Arc<Remote>, ConnectError> {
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

    let mut handle = tokio::time::timeout(
        Duration::from_secs(10),
        client::connect(config, (p.host.as_str(), p.port), handler),
    )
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
        return Err("Authentification refusée".to_string().into());
    }
    Ok(Arc::new(Remote { handle }))
}

fn known_hosts_file() -> Result<PathBuf, String> {
    std::env::home_dir()
        .map(|h| h.join(".ssh").join("known_hosts"))
        .ok_or_else(|| "dossier personnel introuvable".to_string())
}

/// Ajoute la clé de la cible à ~/.ssh/known_hosts (format OpenSSH, lisible
/// aussi par ssh.exe et PuTTY-compatibles).
fn learn_known_hosts(host: &str, port: u16, key: &PublicKey) -> Result<(), String> {
    learn_known_hosts_in(&known_hosts_file()?, host, port, key)
}

pub fn learn_known_hosts_in(path: &std::path::Path, host: &str, port: u16, key: &PublicKey) -> Result<(), String> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let existing = std::fs::read_to_string(path).unwrap_or_default();
    let host_port = if port == 22 { host.to_string() } else { format!("[{host}]:{port}") };
    let mut key_txt = key.to_openssh().map_err(|e| e.to_string())?;
    // On retire le commentaire éventuel : « type base64 »
    key_txt = key_txt.split_whitespace().take(2).collect::<Vec<_>>().join(" ");
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())?;
    let sep = if existing.is_empty() || existing.ends_with('\n') { "" } else { "\n" };
    writeln!(f, "{sep}{host_port} {key_txt}").map_err(|e| e.to_string())
}

/// Ajoute la clé de la cible à ~/.ssh/known_hosts (premier contact accepté).
pub fn trust_host(host: &str, port: u16, key: &PublicKey) -> Result<(), String> {
    learn_known_hosts(host, port, key)
}

/// Remplace l'ancienne clé (ligne `line` au sens de russh, qui ne compte pas
/// les commentaires) par la nouvelle. Une copie `known_hosts.bak` est gardée.
pub fn replace_host_key(host: &str, port: u16, key: &PublicKey, line: usize) -> Result<(), String> {
    replace_host_key_in(&known_hosts_file()?, host, port, key, line)
}

pub fn replace_host_key_in(
    path: &std::path::Path,
    host: &str,
    port: u16,
    key: &PublicKey,
    line: usize,
) -> Result<(), String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    std::fs::write(path.with_extension("bak"), &text).map_err(|e| e.to_string())?;
    let mut n = 0;
    let kept: Vec<&str> = text
        .split_inclusive('\n')
        .filter(|l| {
            if l.starts_with('#') {
                return true;
            }
            n += 1;
            n != line
        })
        .collect();
    std::fs::write(path, kept.concat()).map_err(|e| e.to_string())?;
    learn_known_hosts_in(path, host, port, key)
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

/// Commande d'écriture d'un envoi : données sur l'entrée standard → `.part`,
/// droits du fichier remplacé repris, puis renommage.
pub fn upload_cmd(tmp: &str, dest: &str) -> String {
    format!(
        "cat > {t} && {{ [ -e {d} ] && chmod \"$(stat -c %a -- {d})\" {t} 2>/dev/null; mv -f -- {t} {d}; }}",
        t = quote(tmp),
        d = quote(dest)
    )
}

/// Script lancé en root (sudo) pour déplacer `tmp` vers `dest` dans `dir`,
/// en reprenant droits + propriétaire du fichier remplacé, ou le
/// propriétaire du dossier pour un nouvel élément.
pub fn sudo_move_script(tmp: &str, dest: &str, dir: &str) -> String {
    format!(
        r#"t={t}; d={d}; p={p}
if [ -e "$d" ] && [ ! -d "$t" ]; then
  chmod "$(stat -c %a -- "$d")" "$t" && chown "$(stat -c %u:%g -- "$d")" "$t" || exit 1
else
  chown -R "$(stat -c %u:%g -- "$p")" "$t" || exit 1
fi
if [ -d "$t" ] && [ -d "$d" ]; then cp -a "$t/." "$d/" || exit 1; else mv -f -- "$t" "$d" || exit 1; fi"#,
        t = quote(tmp),
        d = quote(dest),
        p = quote(dir),
    )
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

/// Crée une paire de clés ed25519 au format OpenSSH (`path` et `path.pub`).
/// Si la clé existe déjà, elle est simplement relue.
pub fn ensure_key(path: &std::path::Path, comment: &str) -> Result<PublicKey, String> {
    if path.exists() {
        let k = load_secret_key(path, None).map_err(|e| format!("clé existante {} : {e}", path.display()))?;
        return Ok(k.public_key().clone());
    }
    let mut seed = [0u8; 32];
    getrandom::fill(&mut seed).map_err(|e| e.to_string())?;
    let kp = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&seed);
    let mut key = russh::keys::PrivateKey::from(kp);
    key.set_comment(comment);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let pem = key.to_openssh(russh::keys::ssh_key::LineEnding::LF).map_err(|e| e.to_string())?;
    std::fs::write(path, pem.as_bytes()).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    let public = key.public_key().clone();
    let line = public.to_openssh().map_err(|e| e.to_string())?;
    std::fs::write(path.with_extension("pub"), format!("{line}\n")).map_err(|e| e.to_string())?;
    Ok(public)
}

/// Script qui ajoute une clé publique à ~/.ssh/authorized_keys (sans doublon,
/// avec les droits que sshd et dropbear exigent).
pub fn install_key_script(public_line: &str) -> String {
    let k = quote(public_line.trim());
    format!(
        "umask 077; mkdir -p ~/.ssh && touch ~/.ssh/authorized_keys && \
         {{ grep -qxF {k} ~/.ssh/authorized_keys || echo {k} >> ~/.ssh/authorized_keys; }} && \
         chmod 700 ~/.ssh && chmod 600 ~/.ssh/authorized_keys"
    )
}

/// Assistant « plus de mot de passe » : crée (ou réutilise) la clé `key_path`,
/// se connecte une fois avec le mot de passe, installe la clé, puis vérifie
/// qu'une connexion par clé fonctionne.
pub async fn install_key(host: &str, port: u16, user: &str, password: &str, key_path: &std::path::Path) -> Result<(), String> {
    let public = ensure_key(key_path, &format!("lucarne@{user}"))?;
    let line = public.to_openssh().map_err(|e| e.to_string())?;
    let p = ConnectParams { host: host.into(), port, user: user.into(), auth: Auth::Password(password.into()) };
    let r = connect(p).await.map_err(|e| match e {
        ConnectError::UnknownHost { .. } | ConnectError::KeyChanged { .. } => {
            "Connecte-toi d'abord une fois à cette cible pour valider sa clé d'hôte, puis relance l'assistant.".to_string()
        }
        e => e.message(),
    })?;
    let out = r.run(&install_key_script(&line)).await?;
    r.close().await;
    if out.code != Some(0) {
        return Err(format!("installation de la clé : {}", out.stderr.trim()));
    }
    let k = Auth::Key { path: key_path.display().to_string(), passphrase: None };
    let check = connect(ConnectParams { host: host.into(), port, user: user.into(), auth: k })
        .await
        .map_err(|e| format!("clé installée mais refusée par la cible : {}", e.message()))?;
    check.close().await;
    Ok(())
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
    }

    /// Exécute une commande et récupère toute sa sortie.
    async fn run(&self, cmd: &str) -> Result<Output, String> {
        let mut ch = self.handle.channel_open_session().await.map_err(|e| e.to_string())?;
        ch.exec(true, cmd).await.map_err(|e| e.to_string())?;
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
        let mut ch = self.handle.channel_open_session().await.map_err(|e| e.to_string())?;
        ch.exec(true, cmd).await.map_err(|e| e.to_string())?;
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

/// Envoie un fichier local (ou un dossier, récursivement) vers `remote_dir`.
///
/// Sans sudo : si le dossier n'est pas inscriptible, on n'envoie rien et on
/// renvoie `Transfer::Denied` avec le diagnostic.
/// Avec sudo : envoi dans un dossier temporaire de /tmp (en tant que
/// l'utilisateur connecté, MD5 vérifié), puis déplacement en root vers la
/// destination, en reprenant droits et propriétaire du fichier remplacé (ou
/// le propriétaire du dossier pour un nouveau fichier).
pub fn upload(
    remote: Arc<Remote>,
    local: PathBuf,
    remote_dir: String,
    sudo: Sudo,
) -> impl Stream<Item = Transfer> {
    iced::stream::channel(64, async move |mut out| {
        let msg = match upload_any(&remote, &local, &remote_dir, &sudo, &mut out).await {
            Ok(m) => Transfer::Finished(Ok(m)),
            Err(OpError::Denied(d)) => Transfer::Denied(d),
            Err(OpError::SudoPassword) => Transfer::SudoPassword,
            Err(OpError::Msg(e)) => Transfer::Finished(Err(e)),
        };
        let _ = out.send(msg).await;
    })
}

async fn upload_any(
    remote: &Remote,
    local: &std::path::Path,
    remote_dir: &str,
    sudo: &Sudo,
    out: &mut iced::futures::channel::mpsc::Sender<Transfer>,
) -> Result<String, OpError> {
    if !sudo.enabled {
        // Vérification préalable : évite d'envoyer 50 Mo pour rien.
        let check = remote.run(&format!("[ -w {} ]", quote(remote_dir))).await?;
        if check.code != Some(0) {
            return Err(OpError::Denied(remote.diagnose(remote_dir).await));
        }
        return Ok(upload_inner(remote, local, remote_dir, out).await?);
    }

    let name = local.file_name().ok_or("nom de fichier invalide".to_string())?.to_string_lossy().to_string();
    let tmp = remote.run("mktemp -d /tmp/lucarne.XXXXXX").await?;
    let tmp_dir = String::from_utf8_lossy(&tmp.stdout).trim().to_string();
    if tmp.code != Some(0) || tmp_dir.is_empty() {
        return Err(OpError::Msg(format!("impossible de créer un dossier dans /tmp : {}", tmp.stderr.trim())));
    }
    let cleanup = format!("rm -rf -- {}", quote(&tmp_dir));
    let sent = match upload_inner(remote, local, &tmp_dir, out).await {
        Ok(m) => m,
        Err(e) => {
            let _ = remote.run(&cleanup).await;
            return Err(OpError::Msg(e));
        }
    };
    let script = sudo_move_script(&join(&tmp_dir, &name), &join(remote_dir, &name), remote_dir);
    let res = remote.sudo(&script, sudo.password.as_deref()).await;
    let _ = remote.run(&cleanup).await;
    let out = res?;
    if out.code != Some(0) {
        return Err(OpError::Msg(format!("déplacement avec sudo : {}", out.stderr.trim())));
    }
    Ok(format!("{sent} · via sudo"))
}

/// Nombre de fichiers transférés en même temps (un canal SSH chacun, sur la
/// même connexion). Masque les allers-retours par fichier (ouverture du
/// canal, `cat`, `md5sum`), ce qui compte surtout pour beaucoup de petits
/// fichiers. Reste sous la limite d'OpenSSH (`MaxSessions` = 10 canaux).
pub const PARALLEL: usize = 4;

/// Intervalle minimal entre deux messages de progression vers l'interface.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

type Out = iced::futures::channel::mpsc::Sender<Transfer>;

/// Compteur d'octets partagé par des transferts parallèles. Prévient
/// l'interface au plus toutes les `PROGRESS_EVERY` (à 100 Mo/s, un message
/// par bloc de 32 Ko ferait 3 000 rafraîchissements par seconde).
struct Meter {
    done: AtomicU64,
    total: u64,
    last: Mutex<Option<Instant>>,
    out: Out,
}

impl Meter {
    fn new(total: u64, out: Out) -> Self {
        Self { done: AtomicU64::new(0), total, last: Mutex::new(None), out }
    }

    async fn add(&self, n: u64) {
        let done = self.done.fetch_add(n, Ordering::Relaxed) + n;
        let due = {
            let mut last = self.last.lock().unwrap();
            let due = last.is_none_or(|t| t.elapsed() >= PROGRESS_EVERY);
            if due {
                *last = Some(Instant::now());
            }
            due
        };
        if due {
            let _ = self.out.clone().send(Transfer::Progress { done, total: self.total }).await;
        }
    }

    /// Dernière progression (100 %), même si elle tombe entre deux envois.
    async fn flush(&self) {
        let done = self.done.load(Ordering::Relaxed);
        let _ = self.out.clone().send(Transfer::Progress { done, total: self.total }).await;
    }
}

/// Contenu d'un dossier de la cible, chemins relatifs avec `/`.
#[derive(Debug, Default, PartialEq)]
pub struct Tree {
    pub dirs: Vec<String>,
    pub files: Vec<(String, u64)>,
    /// Liens symboliques, ignorés (risque de boucle ou de sortir du dossier).
    pub links: usize,
}

/// Script de listage récursif, compatible BusyBox : trois sections
/// (`#d` dossiers, `#l` liens, `#f` « taille chemin » des fichiers), chemins
/// en `./…` comme les donne `find`. `stat` en un seul appel pour tous les
/// fichiers si possible (`-exec … {} +`), sinon `ls -ldn` fichier par fichier.
pub fn tree_script(dir: &str) -> String {
    format!(
        r#"cd -- {d} || exit 1
echo '#d'; find . -type d
echo '#l'; find . -type l
echo '#f'
if find /dev/null -exec true {{}} + >/dev/null 2>&1 && stat -c %s /dev/null >/dev/null 2>&1; then
  find . -type f -exec stat -c '%s %n' {{}} +
else
  find . -type f | while IFS= read -r f; do set -- $(ls -ldn -- "$f" 2>/dev/null); printf '%s %s\n' "${{5:-0}}" "$f"; done
fi"#,
        d = quote(dir)
    )
}

/// Chemin relatif sans `..` ni composant vide : une cible ne doit pas
/// pouvoir faire écrire en dehors du dossier choisi sur le PC.
fn safe_rel(rel: &str) -> bool {
    !rel.is_empty() && rel.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
}

/// Lit la sortie de `tree_script`.
pub fn parse_tree(text: &str) -> Tree {
    let mut t = Tree::default();
    let mut section = ' ';
    for line in text.lines() {
        match line {
            "#d" => section = 'd',
            "#l" => section = 'l',
            "#f" => section = 'f',
            _ => {
                let rel = |p: &str| p.strip_prefix("./").filter(|r| safe_rel(r)).map(str::to_string);
                match section {
                    'd' => t.dirs.extend(rel(line)),
                    'l' => t.links += usize::from(rel(line).is_some()),
                    'f' => {
                        if let Some((size, path)) = line.split_once(' ') {
                            if let Some(r) = rel(path) {
                                t.files.push((r, size.parse().unwrap_or(0)));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    t
}

/// Chemin local d'un chemin relatif de la cible (`a/b/c`).
fn local_join(base: &std::path::Path, rel: &str) -> PathBuf {
    rel.split('/').fold(base.to_path_buf(), |p, c| p.join(c))
}

/// Contenu d'un dossier du PC : dossiers puis fichiers (relatifs, avec `/`).
/// Les liens vers des dossiers sont ignorés (boucles possibles).
fn walk_local(root: &std::path::Path) -> Result<(Vec<String>, Vec<(String, PathBuf, u64)>), String> {
    let (mut dirs, mut files) = (vec![], vec![]);
    let mut todo = vec![(root.to_path_buf(), String::new())];
    while let Some((dir, rel)) = todo.pop() {
        for e in std::fs::read_dir(&dir).map_err(|e| format!("{} : {e}", dir.display()))? {
            let e = e.map_err(|e| e.to_string())?;
            let name = e.file_name().to_string_lossy().to_string();
            let r = if rel.is_empty() { name } else { format!("{rel}/{name}") };
            let ft = e.file_type().map_err(|e| e.to_string())?;
            if ft.is_dir() {
                dirs.push(r.clone());
                todo.push((e.path(), r));
            } else if let Ok(m) = std::fs::metadata(e.path()) {
                // Lien vers un fichier : suivi ; lien vers un dossier : ignoré.
                if m.is_file() {
                    files.push((r, e.path(), m.len()));
                }
            }
        }
    }
    dirs.sort();
    Ok((dirs, files))
}

/// Résultat de la vérification MD5 d'un fichier envoyé.
enum Check {
    Verified,
    /// La cible n'a pas `md5sum`.
    Unverified,
}

/// Envoie un fichier dans `dest` (via `.part`), avec MD5 calculé à la volée
/// puis comparé à `md5sum` sur la cible. Renvoie le MD5 local.
async fn send_file(remote: &Remote, local: &std::path::Path, dest: &str, meter: &Meter) -> Result<(String, Check), String> {
    let name = dest.rsplit('/').next().unwrap_or(dest).to_string();
    let mut file = tokio::fs::File::open(local).await.map_err(|e| format!("{} : {e}", local.display()))?;
    // Écriture dans un .part puis renommage (le fichier n'apparaît qu'une fois complet).
    // Si le fichier existait, on reprend ses droits (ex. +x d'un binaire ou d'un script).
    let cmd = upload_cmd(&format!("{dest}.part"), dest);

    let mut ch = remote.handle.channel_open_session().await.map_err(|e| e.to_string())?;
    ch.exec(true, cmd).await.map_err(|e| e.to_string())?;

    let mut buf = vec![0u8; CHUNK];
    let mut hasher = Md5::new();
    loop {
        let n = file.read(&mut buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        ch.data(&buf[..n]).await.map_err(|e| e.to_string())?;
        meter.add(n as u64).await;
    }
    ch.eof().await.map_err(|e| e.to_string())?;

    let mut code = None;
    let mut stderr = String::new();
    while let Some(msg) = ch.wait().await {
        match msg {
            ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
            ChannelMsg::ExtendedData { data, .. } => stderr.push_str(&String::from_utf8_lossy(&data)),
            _ => {}
        }
    }
    if code != Some(0) {
        return Err(format!("{name} : {}", stderr.trim()));
    }

    let local_md5: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let check = remote.run(&format!("md5sum -- {}", quote(dest))).await?;
    let remote_md5 = String::from_utf8_lossy(&check.stdout).split_whitespace().next().unwrap_or_default().to_lowercase();
    match check.code {
        Some(0) if remote_md5 == local_md5 => Ok((local_md5, Check::Verified)),
        Some(0) => Err(format!("{name} : MD5 différent ! local {local_md5}, cible {remote_md5}. Fichier corrompu, renvoie-le.")),
        _ => Ok((local_md5, Check::Unverified)),
    }
}

/// `mkdir -p` de nombreux dossiers, par paquets (ligne de commande bornée
/// sur les petites cibles).
async fn mkdirs(remote: &Remote, paths: &[String]) -> Result<(), String> {
    let mut batch = String::new();
    for (i, p) in paths.iter().enumerate() {
        batch.push(' ');
        batch.push_str(&quote(p));
        if batch.len() > 16 * 1024 || i + 1 == paths.len() {
            remote.run_ok(&format!("mkdir -p --{batch}")).await?;
            batch.clear();
        }
    }
    Ok(())
}

async fn upload_inner(remote: &Remote, local: &std::path::Path, remote_dir: &str, out: &mut Out) -> Result<String, String> {
    let name = local.file_name().ok_or("nom de fichier invalide")?.to_string_lossy().to_string();

    if !local.is_dir() {
        let total = tokio::fs::metadata(local).await.map_err(|e| e.to_string())?.len();
        let meter = Meter::new(total, out.clone());
        let (md5, check) = send_file(remote, local, &join(remote_dir, &name), &meter).await?;
        meter.flush().await;
        let _ = out.send(Transfer::Hashed(md5)).await;
        let size = human_size(total);
        return Ok(match check {
            Check::Verified => format!("{name} envoyé ({size}) · MD5 vérifié ✓"),
            Check::Unverified => format!("{name} envoyé ({size}) · md5sum absent sur la cible, non vérifié"),
        });
    }

    // Dossier : toute l'arborescence d'abord (dossiers créés en une fois),
    // puis les fichiers, `PARALLEL` à la fois.
    let root = local.to_path_buf();
    let (dirs, files) = tokio::task::spawn_blocking(move || walk_local(&root)).await.map_err(|e| e.to_string())??;
    let target = join(remote_dir, &name);
    let mut all_dirs = vec![target.clone()];
    all_dirs.extend(dirs.iter().map(|d| join(&target, d)));
    mkdirs(remote, &all_dirs).await?;

    let total: u64 = files.iter().map(|f| f.2).sum();
    let count = files.len();
    let meter = Meter::new(total, out.clone());
    let mut unverified = 0;
    {
        let meter = &meter;
        let target = &target;
        let mut jobs = stream::iter(files.into_iter().map(|(rel, path, _)| async move {
            send_file(remote, &path, &join(target, &rel), meter).await
        }))
        .buffer_unordered(PARALLEL);
        while let Some(r) = jobs.next().await {
            if let (_, Check::Unverified) = r? {
                unverified += 1;
            }
        }
    }
    meter.flush().await;
    let what = format!("{name}/ envoyé ({count} fichier{}, {})", if count > 1 { "s" } else { "" }, human_size(total));
    Ok(match unverified {
        0 if count > 0 => format!("{what} · MD5 vérifié ✓"),
        0 => what,
        n if n == count => format!("{what} · md5sum absent sur la cible, non vérifié"),
        n => format!("{what} · {n} non vérifié(s)"),
    })
}

/// Élément à récupérer : un fichier, ou un dossier entier.
#[derive(Debug, Clone)]
pub struct Fetch {
    pub remote: String,
    pub local: PathBuf,
    pub size: u64,
    pub is_dir: bool,
}

/// Récupère un fichier distant vers un chemin local (`sudo cat` si besoin).
async fn fetch(remote: &Remote, remote_path: &str, local: &std::path::Path, sudo: &Sudo, meter: &Meter) -> Result<u64, OpError> {
    let mut ch = remote.handle.channel_open_session().await.map_err(|e| e.to_string())?;
    let cat = format!("cat -- {}", quote(remote_path));
    let cmd = match (&sudo.enabled, &sudo.password) {
        (false, _) => cat,
        (true, Some(_)) => format!("sudo -S -p '' {cat}"),
        (true, None) => format!("sudo -n {cat}"),
    };
    ch.exec(true, cmd).await.map_err(|e| e.to_string())?;
    if let (true, Some(pw)) = (sudo.enabled, &sudo.password) {
        ch.data(format!("{pw}\n").as_bytes()).await.map_err(|e| e.to_string())?;
    }
    let mut file = tokio::fs::File::create(local).await.map_err(|e| format!("{} : {e}", local.display()))?;
    let (mut done, mut code, mut stderr) = (0u64, None, String::new());
    while let Some(msg) = ch.wait().await {
        match msg {
            ChannelMsg::Data { data } => {
                file.write_all(&data).await.map_err(|e| e.to_string())?;
                done += data.len() as u64;
                meter.add(data.len() as u64).await;
            }
            ChannelMsg::ExtendedData { data, .. } => stderr.push_str(&String::from_utf8_lossy(&data)),
            ChannelMsg::ExitStatus { exit_status } => code = Some(exit_status),
            _ => {}
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    if code == Some(0) {
        return Ok(done);
    }
    let _ = tokio::fs::remove_file(local).await;
    let low = stderr.to_lowercase();
    if sudo.enabled && (low.contains("password is required") || low.contains("incorrect password") || low.contains("try again")) {
        return Err(OpError::SudoPassword);
    }
    if !sudo.enabled && is_denied(&stderr) {
        return Err(OpError::Denied(remote.diagnose(&parent(remote_path)).await));
    }
    let name = remote_path.rsplit('/').next().unwrap_or(remote_path);
    Err(OpError::Msg(format!("{name} : {}", stderr.trim())))
}

impl Remote {
    /// Arborescence d'un dossier (via sudo si demandé, pour les dossiers
    /// réservés à root).
    pub async fn tree(&self, dir: &str, sudo: &Sudo) -> Result<Tree, OpError> {
        let script = tree_script(dir);
        let out = if sudo.enabled {
            self.sudo(&script, sudo.password.as_deref()).await?
        } else {
            self.run(&format!("sh -c {}", quote(&script))).await?
        };
        // `find` continue après un sous-dossier illisible : sans sudo, on ne
        // veut pas d'une copie incomplète qui passerait inaperçue.
        if !sudo.enabled && is_denied(&out.stderr) {
            return Err(OpError::Denied(self.diagnose(dir).await));
        }
        if out.code != Some(0) {
            let err = out.stderr.trim();
            return Err(OpError::Msg(if err.is_empty() { format!("impossible de lister {dir}") } else { err.to_string() }));
        }
        Ok(parse_tree(&String::from_utf8_lossy(&out.stdout)))
    }
}

/// Récupère des fichiers et des dossiers entiers, `PARALLEL` fichiers à la
/// fois, avec une progression globale.
pub fn download_items(remote: Arc<Remote>, items: Vec<Fetch>, sudo: Sudo) -> impl Stream<Item = Transfer> {
    iced::stream::channel(64, async move |mut out| {
        let msg = match download_all(&remote, items, &sudo, out.clone()).await {
            Ok(m) => Transfer::Finished(Ok(m)),
            Err(OpError::Denied(d)) => Transfer::Denied(d),
            Err(OpError::SudoPassword) => Transfer::SudoPassword,
            Err(OpError::Msg(e)) => Transfer::Finished(Err(e)),
        };
        let _ = out.send(msg).await;
    })
}

async fn download_all(remote: &Remote, items: Vec<Fetch>, sudo: &Sudo, out: Out) -> Result<String, OpError> {
    let single = match items.as_slice() {
        [one] if !one.is_dir => one.local.file_name().map(|n| n.to_string_lossy().to_string()),
        _ => None,
    };
    // Les dossiers sont développés en fichiers ; leur arborescence est
    // recréée sur le PC (dossiers vides compris).
    let mut files: Vec<(String, PathBuf, u64)> = vec![];
    let (mut dirs, mut links) = (0usize, 0usize);
    for it in items {
        if !it.is_dir {
            files.push((it.remote, it.local, it.size));
            continue;
        }
        let tree = remote.tree(&it.remote, sudo).await?;
        dirs += 1 + tree.dirs.len();
        links += tree.links;
        let mk = |p: &std::path::Path| std::fs::create_dir_all(p).map_err(|e| OpError::Msg(format!("{} : {e}", p.display())));
        mk(&it.local)?;
        for d in &tree.dirs {
            mk(&local_join(&it.local, d))?;
        }
        for (rel, size) in tree.files {
            files.push((join(&it.remote, &rel), local_join(&it.local, &rel), size));
        }
    }

    let total: u64 = files.iter().map(|f| f.2).sum();
    let count = files.len();
    let meter = Meter::new(total, out);
    {
        let meter = &meter;
        let mut jobs = stream::iter(files.into_iter().map(|(r, l, _)| async move { fetch(remote, &r, &l, sudo, meter).await }))
            .buffer_unordered(PARALLEL);
        // Première erreur : on arrête tout (les canaux en cours sont fermés).
        while let Some(r) = jobs.next().await {
            r?;
        }
    }
    meter.flush().await;
    let size = human_size(meter.done.load(Ordering::Relaxed));
    let mut msg = match (single, dirs) {
        (Some(name), _) => format!("{name} récupéré ({size})"),
        (None, 0) => format!("{count} fichiers récupérés ({size})"),
        (None, d) => format!(
            "{count} fichier{} récupéré{} ({size}), {d} dossier{}",
            if count > 1 { "s" } else { "" },
            if count > 1 { "s" } else { "" },
            if d > 1 { "s" } else { "" }
        ),
    };
    if links > 0 {
        msg.push_str(&format!(" · {links} lien(s) symbolique(s) ignoré(s)"));
    }
    Ok(msg)
}

/// Récupère un fichier distant vers un chemin local.
pub fn download(remote: Arc<Remote>, remote_path: String, total: u64, local: PathBuf, sudo: Sudo) -> impl Stream<Item = Transfer> {
    download_items(remote, vec![Fetch { remote: remote_path, local, size: total, is_dir: false }], sudo)
}

/// Récupère plusieurs fichiers, progression globale.
/// Chaque élément : (chemin distant, taille, chemin local).
pub fn download_many(remote: Arc<Remote>, items: Vec<(String, u64, PathBuf)>, sudo: Sudo) -> impl Stream<Item = Transfer> {
    let items = items.into_iter().map(|(remote, size, local)| Fetch { remote, local, size, is_dir: false }).collect();
    download_items(remote, items, sudo)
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
    use russh::keys::check_known_hosts_path;

    // ------------------------------------------------------------ chemins

    #[test]
    fn quote_simple_et_apostrophe() {
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("l'eau"), r"'l'\''eau'");
        assert_eq!(quote(""), "''");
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
    fn generation_de_cle() {
        let d = temp_dir("keygen");
        let p = d.join("lucarne_ed25519");
        let a = ensure_key(&p, "lucarne@test").unwrap();
        assert!(std::fs::read_to_string(&p).unwrap().contains("BEGIN OPENSSH PRIVATE KEY"));
        assert!(std::fs::read_to_string(p.with_extension("pub")).unwrap().starts_with("ssh-ed25519 "));
        let b = ensure_key(&p, "x").unwrap();
        assert_eq!(a, b, "clé existante réutilisée, pas écrasée");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[cfg(unix)]
    #[test]
    fn installation_de_cle_sans_doublon() {
        for (name, sh) in shells() {
            let home = temp_dir(&format!("akeys-{name}"));
            let mut path = sh.path.clone().map(|p| p.display().to_string()).unwrap_or_else(|| std::env::var("PATH").unwrap());
            if !path.contains("grep") && which("grep").is_ok() {
                path = format!("{path}:{}", std::env::var("PATH").unwrap());
            }
            let line = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl lucarne@x";
            for _ in 0..2 {
                let mut c = sh.cmd();
                c.env("HOME", &home).env("PATH", &path);
                let o = c.arg("-c").arg(install_key_script(line)).output().unwrap();
                assert!(o.status.success(), "[{name}] {}", String::from_utf8_lossy(&o.stderr));
            }
            let ak = home.join(".ssh/authorized_keys");
            assert_eq!(std::fs::read_to_string(&ak).unwrap().lines().filter(|l| *l == line).count(), 1, "[{name}] une seule fois");
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&ak).unwrap().permissions().mode() & 0o777, 0o600);
            assert_eq!(std::fs::metadata(home.join(".ssh")).unwrap().permissions().mode() & 0o777, 0o700);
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

    // ------------------------------------------------------------ known_hosts

    fn test_key(seed: u8) -> PublicKey {
        let kp = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[seed; 32]);
        russh::keys::PrivateKey::from(kp).public_key().clone()
    }

    fn temp_dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("lucarne-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn known_hosts_ajout_lisible_par_russh() {
        let d = temp_dir("kh-add");
        let f = d.join("known_hosts");
        let k = test_key(1);
        learn_known_hosts_in(&f, "10.0.0.5", 22, &k).unwrap();
        learn_known_hosts_in(&f, "10.0.0.5", 2222, &k).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.starts_with("10.0.0.5 ssh-ed25519 "), "port 22 : nom seul");
        assert!(text.contains("[10.0.0.5]:2222 ssh-ed25519 "), "autre port : [hôte]:port");
        assert!(check_known_hosts_path("10.0.0.5", 22, &k, &f).unwrap());
        assert!(check_known_hosts_path("10.0.0.5", 2222, &k, &f).unwrap());
        assert!(!check_known_hosts_path("10.0.0.6", 22, &k, &f).unwrap(), "autre hôte inconnu");
    }

    #[test]
    fn known_hosts_sans_retour_final() {
        let d = temp_dir("kh-nl");
        let f = d.join("known_hosts");
        std::fs::write(&f, "autre ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl").unwrap();
        learn_known_hosts_in(&f, "h", 22, &test_key(2)).unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert_eq!(text.lines().count(), 2, "la nouvelle clé ne doit pas être collée à la ligne précédente");
    }

    #[test]
    fn known_hosts_remplacement_apres_reflash() {
        let d = temp_dir("kh-repl");
        let f = d.join("known_hosts");
        let (old, new, other) = (test_key(3), test_key(4), test_key(5));
        std::fs::write(&f, "# commentaire gardé\n").unwrap();
        learn_known_hosts_in(&f, "autre", 22, &other).unwrap();
        learn_known_hosts_in(&f, "cible", 22, &old).unwrap();

        // La cible a été reflashée : russh signale la ligne de l'ancienne clé.
        let line = match check_known_hosts_path("cible", 22, &new, &f) {
            Err(russh::keys::Error::KeyChanged { line }) => line,
            r => panic!("KeyChanged attendu, obtenu {r:?}"),
        };
        replace_host_key_in(&f, "cible", 22, &new, line).unwrap();

        assert!(check_known_hosts_path("cible", 22, &new, &f).unwrap());
        assert!(check_known_hosts_path("autre", 22, &other, &f).unwrap(), "les autres hôtes restent");
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("# commentaire gardé"));
        assert!(f.with_extension("bak").exists(), "copie de sauvegarde");
    }

    // ------------------------------------------------------------ scripts shell
    // Les scripts envoyés à la cible sont exécutés ici avec le `sh` local, et
    // aussi avec BusyBox s'il est installé (comme sur les cibles Buildroot).

    /// Un interpréteur de test : `sh` du système, ou BusyBox avec ses applets.
    #[cfg(unix)]
    #[derive(Clone)]
    struct Sh {
        prog: PathBuf,
        path: Option<PathBuf>,
    }

    #[cfg(unix)]
    impl Sh {
        fn cmd(&self) -> std::process::Command {
            let mut c = std::process::Command::new(&self.prog);
            if let Some(p) = &self.path {
                c.env("PATH", p);
            }
            c
        }
    }

    #[cfg(unix)]
    fn shells() -> Vec<(String, Sh)> {
        let mut v = vec![("sh".to_string(), Sh { prog: "sh".into(), path: None })];
        if let Ok(bb) = which("busybox") {
            // Dossier d'applets : ls, stat, mv… viennent alors de BusyBox.
            let applets = std::env::temp_dir().join(format!("lucarne-bb-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&applets);
            for a in ["sh", "ls", "stat", "cat", "mv", "chmod", "chown", "cp", "pwd", "printf", "rm", "mkdir", "dirname", "find", "true"] {
                let _ = std::os::unix::fs::symlink(&bb, applets.join(a));
            }
            v.push(("busybox".to_string(), Sh { prog: applets.join("sh"), path: Some(applets) }));
        }
        v
    }

    #[cfg(unix)]
    fn which(prog: &str) -> Result<PathBuf, ()> {
        std::env::var_os("PATH")
            .and_then(|p| std::env::split_paths(&p).map(|d| d.join(prog)).find(|f| f.exists()))
            .ok_or(())
    }

    #[cfg(unix)]
    fn run_sh(sh: Sh, script: &str, stdin: &[u8]) -> (i32, String, String) {
        use std::io::Write;
        let mut child = sh
            .cmd()
            .arg("-c")
            .arg(script)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin).unwrap();
        let o = child.wait_with_output().unwrap();
        (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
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

    #[test]
    fn analyse_arborescence_et_chemins_dangereux() {
        let out = "#d\n.\n./a b\n./a b/vide\n./../evasion\n#l\n./lien\n#f\n5 ./a b/x y.txt\n0 ./-tiret\n3 ./../../etc/passwd\n7 /abs\n";
        let t = parse_tree(out);
        assert_eq!(t.dirs, vec!["a b", "a b/vide"]);
        assert_eq!(t.files, vec![("a b/x y.txt".to_string(), 5), ("-tiret".to_string(), 0)]);
        assert_eq!(t.links, 1);
        let base = std::path::Path::new("base");
        assert_eq!(local_join(base, "a b/x y.txt"), base.join("a b").join("x y.txt"));
    }

    #[test]
    fn parcours_d_un_dossier_du_pc() {
        let d = temp_dir("walk");
        std::fs::create_dir_all(d.join("a/vide")).unwrap();
        std::fs::write(d.join("a/f.txt"), b"abc").unwrap();
        std::fs::write(d.join("racine"), b"x").unwrap();
        let (dirs, mut files) = walk_local(&d).unwrap();
        files.sort();
        assert_eq!(dirs, vec!["a", "a/vide"]);
        let rel: Vec<(&str, u64)> = files.iter().map(|f| (f.0.as_str(), f.2)).collect();
        assert_eq!(rel, vec![("a/f.txt", 3), ("racine", 1)]);
    }

    #[cfg(unix)]
    #[test]
    fn listage_recursif_noms_difficiles() {
        for (name, sh) in shells() {
            let d = temp_dir(&format!("tree-{name}"));
            std::fs::create_dir_all(d.join("a b/vide")).unwrap();
            std::fs::create_dir_all(d.join("l'eau")).unwrap();
            std::fs::write(d.join("a b/x y.txt"), vec![0u8; 1234]).unwrap();
            std::fs::write(d.join("l'eau/*"), b"etoile").unwrap();
            std::fs::write(d.join("-tiret"), b"").unwrap();
            std::fs::write(d.join(".cache"), b"xy").unwrap();
            std::os::unix::fs::symlink(d.join("-tiret"), d.join("lien")).unwrap();

            let (code, out, err) = run_sh(sh, &tree_script(&d.display().to_string()), b"");
            assert_eq!(code, 0, "[{name}] {err}");
            let mut t = parse_tree(&out);
            t.dirs.sort();
            t.files.sort();
            assert_eq!(t.dirs, vec!["a b", "a b/vide", "l'eau"], "[{name}]");
            assert_eq!(
                t.files,
                vec![("-tiret".into(), 0), (".cache".into(), 2), ("a b/x y.txt".into(), 1234), ("l'eau/*".into(), 6)],
                "[{name}]"
            );
            assert_eq!(t.links, 1, "[{name}]");
        }
        for (name, sh) in shells() {
            let (code, _, _) = run_sh(sh, &tree_script("/n/existe/pas"), b"");
            assert_ne!(code, 0, "[{name}] dossier absent → erreur");
        }
    }

    #[cfg(unix)]
    #[test]
    fn envoi_conserve_les_droits() {
        use std::os::unix::fs::PermissionsExt;
        for (name, sh) in shells() {
            let d = temp_dir(&format!("up-{name}"));
            let dest = d.join("run.sh");
            std::fs::write(&dest, b"ancien").unwrap();
            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o750)).unwrap();
            let ds = dest.display().to_string();
            let (code, _, err) = run_sh(sh, &upload_cmd(&format!("{ds}.part"), &ds), b"nouveau contenu");
            assert_eq!(code, 0, "[{name}] {err}");
            assert_eq!(std::fs::read(&dest).unwrap(), b"nouveau contenu");
            assert_eq!(std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o750, "[{name}]");
            assert!(!d.join("run.sh.part").exists(), "[{name}] pas de .part qui traîne");
        }
    }

    #[cfg(unix)]
    #[test]
    fn envoi_nouveau_fichier() {
        for (name, sh) in shells() {
            let d = temp_dir(&format!("upnew-{name}"));
            let ds = d.join("neuf l'eau.bin").display().to_string();
            let (code, _, err) = run_sh(sh, &upload_cmd(&format!("{ds}.part"), &ds), &[1, 2, 3]);
            assert_eq!(code, 0, "[{name}] {err}");
            assert_eq!(std::fs::read(&ds).unwrap(), [1, 2, 3]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn deplacement_sudo_reprend_droits_et_fusionne_les_dossiers() {
        use std::os::unix::fs::PermissionsExt;
        // Exécuté sans sudo ici : chown vers son propre uid est autorisé.
        for (name, sh) in shells() {
            let d = temp_dir(&format!("mv-{name}"));
            let (tmp, dst) = (d.join("tmp"), d.join("etc"));
            std::fs::create_dir_all(&tmp).unwrap();
            std::fs::create_dir_all(dst.join("conf.d")).unwrap();
            std::fs::write(dst.join("app.conf"), b"ancien").unwrap();
            std::fs::set_permissions(dst.join("app.conf"), std::fs::Permissions::from_mode(0o640)).unwrap();
            std::fs::write(tmp.join("app.conf"), b"nouveau").unwrap();
            std::fs::set_permissions(tmp.join("app.conf"), std::fs::Permissions::from_mode(0o664)).unwrap();
            // Un dossier envoyé qui existe déjà : son contenu est fusionné.
            std::fs::create_dir_all(tmp.join("conf.d")).unwrap();
            std::fs::write(tmp.join("conf.d/b.conf"), b"b").unwrap();
            std::fs::write(dst.join("conf.d/a.conf"), b"a").unwrap();

            let p = |x: &PathBuf| x.display().to_string();
            for f in ["app.conf", "conf.d"] {
                let script = sudo_move_script(&p(&tmp.join(f)), &p(&dst.join(f)), &p(&dst));
                let (code, _, err) = run_sh(sh.clone(), &script, b"");
                assert_eq!(code, 0, "[{name}] {f} : {err}");
            }
            assert_eq!(std::fs::read(dst.join("app.conf")).unwrap(), b"nouveau");
            assert_eq!(std::fs::metadata(dst.join("app.conf")).unwrap().permissions().mode() & 0o777, 0o640, "[{name}]");
            assert!(dst.join("conf.d/a.conf").exists() && dst.join("conf.d/b.conf").exists(), "[{name}] fusion");
        }
    }
}
