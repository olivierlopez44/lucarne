//! Transferts par `cat` sur des canaux exec : envois (avec MD5 vérifié et
//! droits conservés), récupérations, dossiers entiers en parallèle, sudo.

use super::archive::{fetch_tree, send_tree, worth_tar};
use super::*;

/// Destination `$d` d'un fichier : un lien symbolique est suivi (c'est le
/// fichier désigné qui est remplacé, pas le lien), et un dossier refusé (`mv`
/// rangerait le fichier dedans).
pub(super) const FOLLOW_LINK: &str = r#"if [ -L "$d" ]; then d=$(readlink -f -- "$d") && [ -n "$d" ] || { echo "ce lien symbolique ne mène nulle part" >&2; exit 1; }; fi
if [ -d "$d" ]; then echo "un dossier porte déjà ce nom" >&2; exit 1; fi"#;

/// Commande d'écriture d'un envoi : données sur l'entrée standard →
/// `.lucarne-part`, droits du fichier remplacé repris (et son propriétaire si
/// on est root), puis renommage. La taille est vérifiée d'abord : si la
/// connexion coupe, `cat` voit une fin de fichier normale et l'original serait
/// remplacé par une copie tronquée. Pendant l'envoi, la copie d'un fichier
/// existant n'est lisible que par nous : il est peut-être secret.
pub fn upload_cmd(dest: &str, size: u64) -> String {
    format!(
        r#"d={d}
{FOLLOW_LINK}
t="$d.lucarne-part"
m=$(stat -c %a -- "$d" 2>/dev/null); o=$(stat -c %u:%g -- "$d" 2>/dev/null)
{{ [ -n "$m" ] && chmod 600 "$t" 2>/dev/null; cat; }} > "$t" && {{ s=$(wc -c < "$t" 2>/dev/null || stat -c %s -- "$t" 2>/dev/null); [ ${{s:-{size}}} -eq {size} ]; }} &&
{{ [ -n "$m" ] && {{ chown "$o" "$t"; chmod "$m" "$t"; }} 2>/dev/null; mv -f -- "$t" "$d"; }} || {{ rm -f -- "$t"; exit 1; }}"#,
        d = quote(dest)
    )
}

/// Script lancé en root (sudo) pour déplacer `tmp` vers `dest` dans `dir`,
/// en reprenant droits + propriétaire de chaque élément remplacé, ou le
/// propriétaire du dossier pour un nouvel élément. `chown` d'abord : il efface
/// le bit setuid.
pub fn sudo_move_script(tmp: &str, dest: &str, dir: &str) -> String {
    format!(
        r#"t={t}; d={d}; p={p}
if [ ! -d "$t" ]; then
{FOLLOW_LINK}
fi
like() {{ chown "$(stat -L -c %u:%g -- "$2")" "$1" && chmod "$(stat -L -c %a -- "$2")" "$1"; }}
if [ -e "$d" ] && [ ! -d "$t" ]; then
  like "$t" "$d" || exit 1
else
  chown -R "$(stat -c %u:%g -- "$p")" "$t" || exit 1
fi
if [ -d "$t" ] && [ -d "$d" ]; then
  (cd "$t" && find .) | while IFS= read -r f; do [ ! -e "$d/$f" ] || like "$t/$f" "$d/$f" || exit 1; done || exit 1
  cp -a "$t/." "$d/" || exit 1
else mv -f -- "$t" "$d" || exit 1; fi"#,
        t = quote(tmp),
        d = quote(dest),
        p = quote(dir),
    )
}

/// Envoie un fichier local (ou un dossier, récursivement) vers `remote_dir`.
/// Voir [`upload_many`].
pub fn upload(remote: Arc<Remote>, local: PathBuf, remote_dir: String, sudo: Sudo) -> impl Stream<Item = Transfer> {
    upload_many(remote, vec![local], remote_dir, sudo)
}

/// Envoie des fichiers et des dossiers du PC vers `remote_dir`, en un seul
/// lot : tous les fichiers, contenu des dossiers compris, partent
/// `PARALLEL` à la fois avec une progression globale. Le MD5 de chaque
/// fichier choisi (hors contenu des dossiers) est signalé par `Transfer::Hashed`.
///
/// Sans sudo : si le dossier n'est pas inscriptible, on n'envoie rien et on
/// renvoie `Transfer::Denied` avec le diagnostic.
/// Avec sudo : envoi dans un dossier temporaire de /tmp (en tant que
/// l'utilisateur connecté, MD5 vérifié), puis déplacement en root vers la
/// destination, en reprenant droits et propriétaire du fichier remplacé (ou
/// le propriétaire du dossier pour un nouveau fichier).
pub fn upload_many(remote: Arc<Remote>, locals: Vec<PathBuf>, remote_dir: String, sudo: Sudo) -> impl Stream<Item = Transfer> {
    put(remote, Source::Pc(locals), remote_dir, sudo)
}

/// D'où vient ce qu'on envoie.
pub(super) enum Source {
    Pc(Vec<PathBuf>),
    /// Une autre cible.
    Target(Origin),
}

impl Source {
    fn names(&self) -> Result<Vec<String>, String> {
        match self {
            Source::Pc(locals) => locals.iter().map(|l| file_name(l)).collect(),
            Source::Target(o) => Ok(o.paths.iter().map(|p| base_name(p).to_string()).collect()),
        }
    }

    async fn send(&self, remote: &Remote, remote_dir: &str, out: &Out) -> Result<String, String> {
        match self {
            Source::Pc(locals) => upload_inner(remote, locals, remote_dir, out).await,
            Source::Target(o) => o.send(remote, remote_dir, out).await,
        }
    }
}

/// Envoi vers `remote_dir`, quelle que soit la source (voir [`upload_many`]).
pub(super) fn put(remote: Arc<Remote>, source: Source, remote_dir: String, sudo: Sudo) -> impl Stream<Item = Transfer> {
    iced::stream::channel(64, async move |mut out| {
        let msg = match upload_any(&remote, &source, &remote_dir, &sudo, &out).await {
            Ok(m) => Transfer::Finished(Ok(m)),
            Err(OpError::Denied(d)) => Transfer::Denied(d),
            Err(OpError::SudoPassword) => Transfer::SudoPassword,
            Err(OpError::Msg(e)) => Transfer::Finished(Err(e)),
        };
        let _ = out.send(msg).await;
    })
}

/// Dossier temporaire de la cible, supprimé même si l'envoi est annulé.
pub(super) struct TmpDir {
    remote: Arc<Remote>,
    cleanup: Option<String>,
    rt: tokio::runtime::Handle,
}

impl TmpDir {
    /// Crée un dossier dans /tmp ; renvoie aussi son chemin.
    pub(super) async fn create(remote: &Arc<Remote>) -> Result<(Self, String), OpError> {
        let tmp = remote.run("mktemp -d /tmp/lucarne.XXXXXX").await?;
        let dir = String::from_utf8_lossy(&tmp.stdout).trim().to_string();
        if tmp.code != Some(0) || dir.is_empty() {
            return Err(OpError::Msg(format!("impossible de créer un dossier dans /tmp : {}", tmp.stderr.trim())));
        }
        let cleanup = Some(format!("rm -rf -- {}", quote(&dir)));
        Ok((Self { remote: remote.clone(), cleanup, rt: tokio::runtime::Handle::current() }, dir))
    }

    pub(super) async fn remove(mut self) {
        if let Some(cmd) = self.cleanup.take() {
            let _ = self.remote.run(&cmd).await;
        }
    }
}

impl Drop for TmpDir {
    fn drop(&mut self) {
        if let Some(cmd) = self.cleanup.take() {
            let r = self.remote.clone();
            self.rt.spawn(async move { r.run(&cmd).await });
        }
    }
}

/// Vérification préalable : évite d'envoyer 50 Mo pour rien.
pub(super) async fn check_writable(remote: &Remote, dir: &str) -> Result<(), OpError> {
    match remote.run(&format!("[ -w {} ]", quote(dir))).await?.code {
        Some(0) => Ok(()),
        _ => Err(OpError::Denied(remote.diagnose(dir).await)),
    }
}

async fn upload_any(remote: &Arc<Remote>, source: &Source, remote_dir: &str, sudo: &Sudo, out: &Out) -> Result<String, OpError> {
    if !sudo.enabled {
        check_writable(remote, remote_dir).await?;
        return match source.send(remote, remote_dir, out).await {
            // Refus plus loin que le dossier vérifié (sous-dossier, lien symbolique).
            Err(e) if is_denied(&e) => Err(OpError::Denied(remote.diagnose(remote_dir).await)),
            r => Ok(r?),
        };
    }

    let names = source.names()?;
    let (guard, tmp_dir) = TmpDir::create(remote).await?;
    let sent = match source.send(remote, &tmp_dir, out).await {
        Ok(m) => m,
        Err(e) => {
            guard.remove().await;
            return Err(OpError::Msg(e));
        }
    };
    let scripts = names.iter().map(|n| sudo_move_script(&join(&tmp_dir, n), &join(remote_dir, n), remote_dir));
    let res = remote.sudo_scripts(scripts, sudo).await;
    guard.remove().await;
    res?;
    Ok(format!("{sent} · via sudo"))
}

fn file_name(p: &std::path::Path) -> Result<String, String> {
    p.file_name().map(|n| n.to_string_lossy().to_string()).ok_or_else(|| format!("{} : nom de fichier invalide", p.display()))
}

/// Nombre de fichiers transférés en même temps (un canal SSH chacun, sur la
/// même connexion). Masque les allers-retours par fichier (ouverture du
/// canal, `cat`, `md5sum`), ce qui compte surtout pour beaucoup de petits
/// fichiers. Reste sous la limite d'OpenSSH (`MaxSessions` = 10 canaux).
pub const PARALLEL: usize = 4;

/// Idem pour tous les transferts d'une connexion réunis : un gros lot laisse
/// toujours une place aux autres. Avec le shell, les relevés et les canaux de
/// service de trois transferts, on atteint au pire la limite de 10.
pub(super) const STREAMS: usize = PARALLEL + 1;

/// Intervalle minimal entre deux messages de progression vers l'interface.
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

pub(super) type Out = iced::futures::channel::mpsc::Sender<Transfer>;

/// Compteur d'octets partagé par des transferts parallèles. Prévient
/// l'interface au plus toutes les `PROGRESS_EVERY` (à 100 Mo/s, un message
/// par bloc de 32 Ko ferait 3 000 rafraîchissements par seconde).
pub(super) struct Meter {
    done: AtomicU64,
    total: u64,
    last: Mutex<Option<Instant>>,
    out: Out,
}

impl Meter {
    pub(super) fn new(total: u64, out: Out) -> Self {
        Self { done: AtomicU64::new(0), total, last: Mutex::new(None), out }
    }

    pub(super) async fn add(&self, n: u64) {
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

    /// Retire des octets comptés pour rien (transfert à refaire).
    pub(super) fn undo(&self, n: u64) {
        self.done.fetch_sub(n, Ordering::Relaxed);
    }

    /// Dernière progression (100 %), même si elle tombe entre deux envois.
    pub(super) async fn flush(&self) {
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
    pub links: Vec<String>,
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
    for line in text.split('\n') {
        match line {
            "#d" => section = 'd',
            "#l" => section = 'l',
            "#f" => section = 'f',
            _ => {
                let rel = |p: &str| p.strip_prefix("./").filter(|r| safe_rel(r)).map(str::to_string);
                match section {
                    'd' => t.dirs.extend(rel(line)),
                    'l' => t.links.extend(rel(line)),
                    'f' => {
                        if let Some((size, path)) = line.split_once(' ')
                            && let Some(r) = rel(path) {
                                t.files.push((r, size.parse().unwrap_or(0)));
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

/// Fichier d'un dossier du PC : chemin relatif (avec `/`), chemin complet, taille.
pub(super) type LocalFile = (String, PathBuf, u64);

/// Contenu d'un dossier du PC : dossiers puis fichiers (relatifs, avec `/`).
/// Les liens vers des dossiers sont ignorés (boucles possibles).
pub(super) fn walk_local(root: &std::path::Path) -> Result<(Vec<String>, Vec<LocalFile>), String> {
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
pub(super) enum Check {
    Verified,
    /// La cible n'a pas `md5sum`.
    Unverified,
}

/// Envoie un fichier dans `dest` (via `.lucarne-part`), avec MD5 calculé à la volée
/// puis comparé à `md5sum` sur la cible. Renvoie le MD5 local.
async fn send_file(remote: &Remote, local: &std::path::Path, dest: &str, meter: &Meter) -> Result<(String, Check), String> {
    let err = |e: std::io::Error| format!("{} : {e}", local.display());
    let file = tokio::fs::File::open(local).await.map_err(err)?;
    let size = file.metadata().await.map_err(err)?.len();
    send_stream(remote, file, size, dest, meter).await
}

/// Comme `send_file`, pour les `size` octets lus dans `from`.
pub(super) async fn send_stream(remote: &Remote, from: impl tokio::io::AsyncRead + Unpin, size: u64, dest: &str, meter: &Meter) -> Result<(String, Check), String> {
    let name = base_name(dest);
    let mut from = from.take(size); // un fichier qui grossit pendant l'envoi : on s'arrête là
    // Écriture à côté puis renommage (le fichier n'apparaît qu'une fois complet).
    // Si le fichier existait, on reprend ses droits (ex. +x d'un binaire ou d'un script).
    let mut ch = remote.exec(&upload_cmd(dest, size)).await?;

    let mut buf = vec![0u8; CHUNK];
    let mut hasher = Md5::new();
    loop {
        let n = from.read(&mut buf).await.map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        if !ch.send(&buf[..n]).await? {
            break;
        }
        meter.add(n as u64).await;
    }
    ch.eof().await?;

    let done = ch.output().await.map_err(|e| format!("{name} : {e}"))?;
    if done.code != Some(0) {
        let why = if done.stderr.trim().is_empty() { "envoi incomplet, l'ancien fichier est intact" } else { done.stderr.trim() };
        return Err(format!("{name} : {why}"));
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

/// `mkdir -p` de nombreux dossiers.
pub(super) async fn mkdirs(remote: &Remote, paths: &[String]) -> Result<(), String> {
    for args in batches(paths.iter().map(|p| quote(p)), " ") {
        remote.run_ok(&format!("mkdir -p -- {args}")).await?;
    }
    Ok(())
}

/// Un fichier à envoyer. `chosen` : choisi lui-même (son MD5 est signalé),
/// et non trouvé dans un dossier envoyé.
pub(super) struct Send {
    pub(super) local: PathBuf,
    pub(super) dest: String,
    pub(super) size: u64,
    pub(super) chosen: bool,
}

/// Envoie des fichiers, `PARALLEL` à la fois ; renvoie le nombre de fichiers
/// que la cible n'a pas pu vérifier.
pub(super) async fn send_files(remote: &Remote, files: Vec<Send>, meter: &Meter, out: &Out) -> Result<usize, String> {
    let mut unverified = 0;
    let mut jobs = stream::iter(files.into_iter().map(|f| async move {
        let _slot = remote.streams.acquire().await;
        send_file(remote, &f.local, &f.dest, meter).await.map(|(md5, check)| (f, md5, check))
    }))
    .buffer_unordered(PARALLEL);
    while let Some(r) = jobs.next().await {
        let (f, md5, check) = r?;
        if f.chosen {
            let _ = out.clone().send(Transfer::Hashed(f.local, md5)).await;
        }
        if let Check::Unverified = check {
            unverified += 1;
        }
    }
    Ok(unverified)
}

async fn upload_inner(remote: &Remote, locals: &[PathBuf], remote_dir: &str, out: &Out) -> Result<String, String> {
    // Toute l'arborescence d'abord (dossiers créés en une fois), puis les
    // fichiers, `PARALLEL` à la fois.
    let (mut dirs, mut files, mut trees) = (vec![], vec![], vec![]);
    for local in locals {
        let target = join(remote_dir, &file_name(local)?);
        if local.is_dir() {
            let root = local.clone();
            let (sub, inner) = tokio::task::spawn_blocking(move || walk_local(&root)).await.map_err(|e| e.to_string())??;
            if worth_tar(inner.len(), inner.iter().map(|f| f.2).sum()) {
                trees.push((file_name(local)?, sub, inner));
                continue;
            }
            dirs.push(target.clone());
            dirs.extend(sub.iter().map(|d| join(&target, d)));
            files.extend(inner.into_iter().map(|(rel, path, size)| Send { local: path, dest: join(&target, &rel), size, chosen: false }));
        } else {
            let size = tokio::fs::metadata(local).await.map_err(|e| format!("{} : {e}", local.display()))?.len();
            files.push(Send { local: local.clone(), dest: target, size, chosen: true });
        }
    }
    let total: u64 = files.iter().map(|f| f.size).sum::<u64>() + trees.iter().flat_map(|t| &t.2).map(|f| f.2).sum::<u64>();
    let count = files.len() + trees.iter().map(|t| t.2.len()).sum::<usize>();
    let meter = Meter::new(total, out.clone());
    let mut unverified = 0;
    for (name, sub, inner) in trees {
        match send_tree(remote, remote_dir, &name, &sub, &inner, &meter).await {
            Ok(n) => unverified += n,
            // Pas de `tar`, pas assez de place pour une copie… : fichier par fichier.
            Err(_) => {
                let target = join(remote_dir, &name);
                dirs.push(target.clone());
                dirs.extend(sub.iter().map(|d| join(&target, d)));
                files.extend(inner.into_iter().map(|(rel, path, size)| Send { local: path, dest: join(&target, &rel), size, chosen: false }));
            }
        }
    }
    if !dirs.is_empty() {
        mkdirs(remote, &dirs).await?;
    }
    unverified += send_files(remote, files, &meter, out).await?;
    meter.flush().await;
    Ok(upload_message(locals, count, total, unverified))
}

/// « a.bin envoyé (3 Mo) · MD5 vérifié ✓ », « src/ envoyé (12 fichiers, …) »,
/// « 3 éléments envoyés (14 fichiers, …) ».
fn upload_message(locals: &[PathBuf], count: usize, total: u64, unverified: usize) -> String {
    let size = human_size(total);
    let s = if count > 1 { "s" } else { "" };
    let name = |p: &PathBuf| file_name(p).unwrap_or_default();
    let what = match locals {
        [one] if !one.is_dir() => format!("{} envoyé ({size})", name(one)),
        [one] => format!("{}/ envoyé ({count} fichier{s}, {size})", name(one)),
        many => format!("{} éléments envoyés ({count} fichier{s}, {size})", many.len()),
    };
    verified(what, count, unverified)
}

pub(super) fn verified(what: String, count: usize, unverified: usize) -> String {
    match unverified {
        0 if count > 0 => format!("{what} · MD5 vérifié ✓"),
        0 => what,
        n if n == count => format!("{what} · md5sum absent sur la cible, non vérifié"),
        n => format!("{what} · {n} non vérifié(s)"),
    }
}

/// Élément à récupérer : un fichier, ou un dossier entier.
#[derive(Debug, Clone)]
pub struct Fetch {
    pub remote: String,
    pub local: PathBuf,
    pub size: u64,
    pub is_dir: bool,
}

/// Lance `cmd`, via sudo si demandé.
pub(super) async fn sudo_exec(remote: &Remote, cmd: &str, sudo: &Sudo) -> Result<Exec, String> {
    let full = match (sudo.enabled, &sudo.password) {
        (false, _) => cmd.to_string(),
        (true, Some(_)) => format!("sudo -S -p '' {cmd}"),
        (true, None) => format!("sudo -n {cmd}"),
    };
    let mut ch = remote.exec(&full).await?;
    if let (true, Some(pw)) = (sudo.enabled, &sudo.password) {
        ch.send(format!("{pw}\n").as_bytes()).await?;
        // Sans fin de saisie, `sudo` attendrait un autre mot de passe si celui-ci est faux.
        ch.eof().await?;
    }
    Ok(ch)
}

/// Récupère un fichier distant vers un chemin local (`sudo cat` si besoin).
/// `false` : il n'existe plus sur la cible.
async fn fetch(remote: &Remote, remote_path: &str, local: &std::path::Path, sudo: &Sudo, meter: &Meter) -> Result<bool, OpError> {
    let mut ch = sudo_exec(remote, &format!("cat -- {}", quote(remote_path)), sudo).await?;
    // L'éventuel fichier du PC n'est remplacé qu'une fois la copie complète.
    let part = crate::local::PartFile::new(local);
    let mut file = tokio::fs::File::create(&part.part).await.map_err(|e| format!("{} : {e}", local.display()))?;
    let mut end = Output { stdout: vec![], stderr: String::new(), code: None };
    while let Some(msg) = ch.next().await? {
        match msg {
            ChannelMsg::Data { data } => {
                file.write_all(&data).await.map_err(|e| format!("{} : {e}", local.display()))?;
                meter.add(data.len() as u64).await;
            }
            ChannelMsg::ExtendedData { data, .. } => end.stderr.push_str(&String::from_utf8_lossy(&data)),
            ChannelMsg::ExitStatus { exit_status } => end.code = Some(exit_status),
            _ => {}
        }
    }
    file.flush().await.map_err(|e| format!("{} : {e}", local.display()))?;
    drop(file);
    if end.code == Some(0) {
        part.commit().map_err(|e| format!("{} : {e}", local.display()))?;
        return Ok(true);
    }
    if end.stderr.contains(GONE) {
        return Ok(false);
    }
    let low = end.stderr.to_lowercase();
    if sudo.enabled && (low.contains("password is required") || low.contains("incorrect password") || low.contains("try again")) {
        return Err(OpError::SudoPassword);
    }
    if !sudo.enabled && is_denied(&end.stderr) {
        return Err(OpError::Denied(remote.diagnose(&parent(remote_path)).await));
    }
    let name = remote_path.rsplit('/').next().unwrap_or(remote_path);
    Err(OpError::Msg(format!("{name} : {}", end.why())))
}

/// Fichier supprimé entre le listage et sa lecture.
pub(super) const GONE: &str = "No such file or directory";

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
        let text = String::from_utf8_lossy(&out.stdout);
        // Journal tourné, fichier temporaire : ce qui disparaît pendant le
        // listage n'empêche pas de prendre le reste.
        let only_gone = out.code.is_some() && text.contains("\n#f\n") && out.stderr.lines().all(|l| l.contains(GONE));
        if out.code != Some(0) && !only_gone {
            return Err(OpError::Msg(format!("{dir} : {}", out.why())));
        }
        Ok(parse_tree(&text))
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
    // Dernier champ : trouvé dans un dossier, et non choisi lui-même.
    let mut files: Vec<(String, PathBuf, u64, bool)> = vec![];
    let mut trees = vec![];
    let batch = items.len() > 1;
    let (mut dirs, mut links, mut renamed) = (0usize, 0usize, 0usize);
    for it in items {
        // Nom déjà adapté par l'appelant (`local_paths`) : compté aussi, sauf
        // celui d'un fichier seul, qui a pu être choisi à la main.
        let name = it.remote.rsplit('/').next().unwrap_or_default();
        let given = it.local.file_name().unwrap_or_default().to_string_lossy();
        if cfg!(windows) && given != name && (batch || given == crate::local::windows_name(name)) {
            renamed += 1;
        }
        if !it.is_dir {
            files.push((it.remote, it.local, it.size, false));
            continue;
        }
        let tree = remote.tree(&it.remote, sudo).await?;
        dirs += 1 + tree.dirs.len();
        links += tree.links.len();
        let mk = |p: &std::path::Path| std::fs::create_dir_all(p).map_err(|e| OpError::Msg(format!("{} : {e}", p.display())));
        mk(&it.local)?;
        let mut names = LocalTree::new(&it.local, cfg!(windows));
        for d in &tree.dirs {
            mk(&names.place(d, true))?;
        }
        let inner: Vec<_> = tree.files.into_iter().map(|(rel, size)| (names.place(&rel, false), rel, size)).collect();
        if worth_tar(inner.len(), inner.iter().map(|f| f.2).sum()) {
            trees.push((it.remote, inner));
        } else {
            files.extend(inner.into_iter().map(|(local, rel, size)| (join(&it.remote, &rel), local, size, true)));
        }
        renamed += names.renamed;
    }

    let total: u64 = files.iter().map(|f| f.2).sum::<u64>() + trees.iter().flat_map(|t| &t.1).map(|f| f.2).sum::<u64>();
    let count = files.len() + trees.iter().map(|t| t.1.len()).sum::<usize>();
    let meter = Meter::new(total, out);
    for (dir, inner) in trees {
        let want = inner.into_iter().map(|(local, rel, _)| (rel, local)).collect();
        // Ce que `tar` n'a pas donné est repris fichier par fichier, avec
        // les diagnostics habituels (droits, sudo).
        let left = fetch_tree(remote, &dir, want, sudo, &meter).await?;
        files.extend(left.into_iter().map(|(rel, local)| (join(&dir, &rel), local, 0, true)));
    }
    let mut gone = 0;
    {
        let meter = &meter;
        let mut jobs = stream::iter(files.into_iter().map(|(r, l, _, inner)| async move {
            let _slot = remote.streams.acquire().await;
            (fetch(remote, &r, &l, sudo, meter).await, inner, r)
        }))
        .buffer_unordered(PARALLEL);
        // Première erreur : on arrête tout (les canaux en cours sont fermés).
        while let Some((there, inner, path)) = jobs.next().await {
            if !there? {
                if !inner {
                    return Err(OpError::Msg(format!("{} : n'existe plus sur la cible", path.rsplit('/').next().unwrap_or_default())));
                }
                gone += 1;
            }
        }
    }
    let count = count - gone;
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
    if gone > 0 {
        msg.push_str(&format!(" · {gone} disparu(s) de la cible entre-temps"));
    }
    if links > 0 {
        msg.push_str(&format!(" · {links} lien(s) symbolique(s) ignoré(s)"));
    }
    if renamed > 0 {
        msg.push_str(&format!(" · {renamed} nom(s) adapté(s) pour Windows"));
    }
    Ok(msg)
}

/// Chemins du PC pour l'arborescence d'un dossier de la cible. Sous Windows,
/// les noms sont adaptés (`local::windows_name`) et, comme Windows ignore la
/// casse, deux noms qui tomberaient sur le même fichier (`README` et
/// `readme`, `a:b` et `a_b`) sont départagés : `readme~2`.
struct LocalTree {
    base: PathBuf,
    windows: bool,
    /// Dossiers déjà placés : chemin relatif de la cible → chemin du PC.
    dirs: std::collections::HashMap<String, PathBuf>,
    used: std::collections::HashSet<String>,
    renamed: usize,
}

impl LocalTree {
    fn new(base: &std::path::Path, windows: bool) -> Self {
        Self { base: base.to_path_buf(), windows, dirs: Default::default(), used: Default::default(), renamed: 0 }
    }

    /// Chemin du PC de `rel` (`a/b/c`, relatif au dossier récupéré). Les
    /// dossiers doivent être placés avant leur contenu (ordre de `find`).
    fn place(&mut self, rel: &str, is_dir: bool) -> PathBuf {
        let (parent, name) = match rel.rsplit_once('/') {
            Some((p, n)) => (self.dirs.get(p).cloned().unwrap_or_else(|| local_join(&self.base, p)), n),
            None => (self.base.clone(), rel),
        };
        let path = if self.windows {
            let fixed = crate::local::windows_name(name);
            let (stem, ext) = match fixed.rfind('.') {
                Some(i) if i > 0 && !is_dir => fixed.split_at(i),
                _ => (fixed.as_str(), ""),
            };
            let mut candidate = fixed.clone();
            let mut k = 1;
            while !self.used.insert(parent.join(&candidate).to_string_lossy().to_lowercase()) {
                k += 1;
                candidate = format!("{stem}~{k}{ext}");
            }
            if candidate != name {
                self.renamed += 1;
            }
            parent.join(candidate)
        } else {
            parent.join(name)
        };
        if is_dir {
            self.dirs.insert(rel.to_string(), path.clone());
        }
        path
    }
}

/// Chemins du PC, dans `dir`, d'éléments (nom, dossier ?) d'un même dossier
/// de la cible : noms adaptés à Windows, tous différents.
pub fn local_paths<'a>(dir: &std::path::Path, items: impl IntoIterator<Item = (&'a str, bool)>) -> Vec<PathBuf> {
    let mut names = LocalTree::new(dir, cfg!(windows));
    items.into_iter().map(|(name, is_dir)| names.place(name, is_dir)).collect()
}

/// MD5 d'un fichier du PC, en hexadécimal.
pub fn md5_file(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let (mut h, mut buf) = (Md5::new(), vec![0u8; CHUNK]);
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

impl Remote {
    /// MD5 d'un fichier de la cible (`md5sum`), ou `None` quand on ne peut
    /// pas le savoir : pas de `md5sum`, fichier absent ou illisible, sudo
    /// qui attend un mot de passe.
    pub async fn md5(&self, path: &str, sudo: &Sudo) -> Option<String> {
        let cmd = format!("md5sum -- {}", quote(path));
        let out = if sudo.enabled { self.sudo(&cmd, sudo.password.as_deref()).await.ok()? } else { self.run(&cmd).await.ok()? };
        let sum = String::from_utf8_lossy(&out.stdout).split_whitespace().next()?.to_lowercase();
        (out.code == Some(0) && sum.len() == 32).then_some(sum)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::testutil::temp_dir;
    #[cfg(unix)]
    use super::super::testutil::{run_sh, shells};

    #[test]
    fn analyse_arborescence_et_chemins_dangereux() {
        let out = "#d\n.\n./a b\n./a b/vide\n./../evasion\n#l\n./lien\n#f\n5 ./a b/x y.txt\n0 ./-tiret\n3 ./../../etc/passwd\n7 /abs\n";
        let t = parse_tree(out);
        assert_eq!(t.dirs, vec!["a b", "a b/vide"]);
        assert_eq!(t.files, vec![("a b/x y.txt".to_string(), 5), ("-tiret".to_string(), 0)]);
        assert_eq!(t.links.len(), 1);
        let base = std::path::Path::new("base");
        assert_eq!(local_join(base, "a b/x y.txt"), base.join("a b").join("x y.txt"));
    }

    #[test]
    fn noms_adaptes_a_windows_sans_collision() {
        let base = std::path::Path::new("pc");
        let mut t = LocalTree::new(base, true);
        assert_eq!(t.place("a:b", true), base.join("a_b"));
        assert_eq!(t.place("a_b", true), base.join("a_b~2"), "même nom une fois adapté");
        assert_eq!(t.place("a:b/x?.txt", false), base.join("a_b").join("x_.txt"), "le contenu suit son dossier renommé");
        assert_eq!(t.place("a_b/x?.txt", false), base.join("a_b~2").join("x_.txt"), "autre dossier : pas de collision");
        assert_eq!(t.place("README", false), base.join("README"));
        assert_eq!(t.place("readme", false), base.join("readme~2"), "Windows ignore la casse");
        assert_eq!(t.place("Notes.TXT", false), base.join("Notes.TXT"));
        assert_eq!(t.place("notes.txt", false), base.join("notes~2.txt"), "suffixe avant l'extension");
        assert_eq!(t.renamed, 6);
        let mut u = LocalTree::new(base, false);
        assert_eq!((u.place("a:b", false), u.place("A:B", false), u.renamed), (base.join("a:b"), base.join("A:B"), 0), "hors Windows : rien à changer");
    }

    #[test]
    fn md5_d_un_fichier_du_pc() {
        let d = temp_dir("md5");
        std::fs::write(d.join("f"), b"abc").unwrap();
        assert_eq!(md5_file(&d.join("f")).unwrap(), "900150983cd24fb0d6963f7d28e17f72");
    }

    #[test]
    fn messages_d_envoi() {
        let d = temp_dir("upmsg");
        std::fs::create_dir_all(d.join("src")).unwrap();
        let f = d.join("a.bin");
        assert_eq!(upload_message(std::slice::from_ref(&f), 1, 3, 0), "a.bin envoyé (3 o) · MD5 vérifié ✓");
        assert_eq!(upload_message(&[d.join("src")], 12, 2048, 0), "src/ envoyé (12 fichiers, 2.0 Ko) · MD5 vérifié ✓");
        assert_eq!(upload_message(&[d.join("src")], 0, 0, 0), "src/ envoyé (0 fichier, 0 o)");
        assert_eq!(upload_message(&[f.clone(), d.join("src")], 3, 10, 3), "2 éléments envoyés (3 fichiers, 10 o) · md5sum absent sur la cible, non vérifié");
        assert_eq!(upload_message(&[f, d.join("b")], 2, 10, 1), "2 éléments envoyés (2 fichiers, 10 o) · 1 non vérifié(s)");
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
            assert_eq!(t.links.len(), 1, "[{name}]");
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
            let (code, _, err) = run_sh(sh.clone(), &upload_cmd(&ds, 15), b"nouveau contenu");
            assert_eq!(code, 0, "[{name}] {err}");
            assert_eq!(std::fs::read(&dest).unwrap(), b"nouveau contenu");
            assert_eq!(std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o750, "[{name}]");
            assert!(!d.join("run.sh.lucarne-part").exists(), "[{name}] pas de copie qui traîne");
            // Connexion coupée en route : l'original reste entier.
            let (code, ..) = run_sh(sh.clone(), &upload_cmd(&ds, 100), b"tronq");
            assert!(code != 0 && !d.join("run.sh.lucarne-part").exists(), "[{name}]");
            assert_eq!(std::fs::read(&dest).unwrap(), b"nouveau contenu", "[{name}]");
            // Pendant l'envoi d'un fichier existant, sa copie n'est lisible que par nous.
            std::fs::set_permissions(&dest, std::fs::Permissions::from_mode(0o444)).unwrap();
            let spy = upload_cmd(&ds, 1).replace("cat; }", "cat; stat -c %a \"$t\" >&2; }");
            let (code, _, err) = run_sh(sh, &spy, b"x");
            assert_eq!((code, err.trim()), (0, "600"), "[{name}]");
            assert_eq!(std::fs::metadata(&dest).unwrap().permissions().mode() & 0o777, 0o444, "[{name}]");
        }
    }

    /// `app.conf → versions/v1.conf` : le fichier désigné est remplacé, le lien reste.
    #[cfg(unix)]
    #[test]
    fn envoi_a_travers_un_lien_symbolique() {
        for (name, sh) in shells() {
            let d = temp_dir(&format!("uplink-{name}"));
            std::fs::create_dir(d.join("versions")).unwrap();
            std::fs::write(d.join("versions/v1.conf"), b"ancien").unwrap();
            std::os::unix::fs::symlink("versions/v1.conf", d.join("app.conf")).unwrap();
            std::os::unix::fs::symlink("versions", d.join("dossier")).unwrap();
            std::fs::write(d.join("recu"), b"root").unwrap();
            let p = |x: &str| d.join(x).display().to_string();
            let is_link = || std::fs::symlink_metadata(d.join("app.conf")).unwrap().is_symlink();
            let text = || std::fs::read_to_string(d.join("versions/v1.conf")).unwrap();

            let (code, _, err) = run_sh(sh.clone(), &upload_cmd(&p("app.conf"), 4), b"neuf");
            assert_eq!((code, is_link(), text().as_str()), (0, true, "neuf"), "[{name}] {err}");
            let (code, _, err) = run_sh(sh.clone(), &sudo_move_script(&p("recu"), &p("app.conf"), &p("")), b"");
            assert_eq!((code, is_link(), text().as_str()), (0, true, "root"), "[{name}] {err}");
            // Un fichier ne se range pas dans le dossier du même nom.
            let (code, _, err) = run_sh(sh, &upload_cmd(&p("dossier"), 1), b"x");
            assert!(code != 0 && err.contains("dossier porte déjà"), "[{name}] {err}");
            assert_eq!(std::fs::read_dir(d.join("versions")).unwrap().count(), 1, "[{name}]");
        }
    }

    #[cfg(unix)]
    #[test]
    fn envoi_nouveau_fichier() {
        for (name, sh) in shells() {
            let d = temp_dir(&format!("upnew-{name}"));
            let ds = d.join("neuf l'eau.bin").display().to_string();
            let (code, _, err) = run_sh(sh, &upload_cmd(&ds, 3), &[1, 2, 3]);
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
            // … et ce qui est remplacé garde ses droits, dossier compris.
            std::fs::write(tmp.join("conf.d/secret"), b"neuf").unwrap();
            std::fs::write(dst.join("conf.d/secret"), b"vieux").unwrap();
            std::fs::set_permissions(dst.join("conf.d/secret"), std::fs::Permissions::from_mode(0o600)).unwrap();
            std::fs::set_permissions(dst.join("conf.d"), std::fs::Permissions::from_mode(0o750)).unwrap();

            let p = |x: &PathBuf| x.display().to_string();
            for f in ["app.conf", "conf.d"] {
                let script = sudo_move_script(&p(&tmp.join(f)), &p(&dst.join(f)), &p(&dst));
                let (code, _, err) = run_sh(sh.clone(), &script, b"");
                assert_eq!(code, 0, "[{name}] {f} : {err}");
            }
            assert_eq!(std::fs::read(dst.join("app.conf")).unwrap(), b"nouveau");
            assert_eq!(std::fs::metadata(dst.join("app.conf")).unwrap().permissions().mode() & 0o777, 0o640, "[{name}]");
            assert!(dst.join("conf.d/a.conf").exists() && dst.join("conf.d/b.conf").exists(), "[{name}] fusion");
            let mode = |f: &str| std::fs::metadata(dst.join(f)).unwrap().permissions().mode() & 0o777;
            assert_eq!((std::fs::read(dst.join("conf.d/secret")).unwrap().as_slice(), mode("conf.d/secret"), mode("conf.d")), (&b"neuf"[..], 0o600, 0o750), "[{name}]");
        }
    }
}
