//! Dossiers transférés par `tar`, en un seul canal : pour beaucoup de petits
//! fichiers, on évite trois allers-retours par fichier. Toujours facultatif :
//! ce que `tar` n'a pas su faire passe ensuite par `cat` (voir `transfer`).

use super::transfer::{FOLLOW_LINK, LocalFile, Meter, sudo_exec};
use super::*;
use std::collections::HashMap;
use std::io::{Read, Write};

/// `tar` ne vaut le coup que pour de nombreux petits fichiers ; les gros
/// profitent davantage de plusieurs canaux.
pub(super) fn worth_tar(count: usize, total: u64) -> bool {
    count >= 8 && total / (count as u64) < 1024 * 1024
}

/// Script qui reçoit l'archive sur son entrée et installe `name` dans `dir`.
/// Il répond `ok` quand il est prêt, puis la sortie de `md5sum`. L'extraction
/// se fait dans un dossier temporaire voisin, toujours supprimé : rien ne
/// bouge si l'archive est incomplète. Les fichiers remplacés gardent leurs droits.
pub fn unpack_script(dir: &str, name: &str, count: usize, need_kb: u64) -> String {
    format!(
        r#"cd -- {d} || exit 1
command -v tar >/dev/null && command -v find >/dev/null || exit 1
set -- $(df -Pk . | tail -n 1); [ "$4" -gt {need_kb} ] || exit 1
t=$(mktemp -d ./.lucarne.XXXXXX) || exit 1
trap 'rm -rf "$t"' EXIT
trap 'exit 1' HUP INT TERM
n={n}; s="$t/$n"
echo ok
tar xof - -C "$t" || {{ cat >/dev/null; exit 1; }}
[ "$(find "$s" -type f | wc -l)" -eq {count} ] || exit 1
if command -v md5sum >/dev/null; then
  (cd "$s" && {{ find . -type f -exec md5sum {{}} + 2>/dev/null || find . -type f -exec md5sum {{}} \; ; }})
fi
if [ -e "./$n" ] || [ -L "./$n" ]; then
  (cd "$s" && find . -type d) | while IFS= read -r f; do mkdir -p "./$n/$f" || exit 1; done || exit 1
  (cd "$s" && find . -type f) | while IFS= read -r f; do
    d="./$n/$f"
    {FOLLOW_LINK}
    [ -e "$d" ] && chmod "$(stat -c %a "$d")" "$s/$f" 2>/dev/null
    mv -f "$s/$f" "$d" || exit 1
  done || exit 1
else
  mv "$s" "./$n" || exit 1
fi"#,
        d = quote(dir),
        n = quote(name),
    )
}

/// Compte (et résume) ce qui passe, pour la progression et le MD5.
struct Tap<'a, R> {
    inner: R,
    md5: Md5,
    size: u64,
    seen: &'a AtomicU64,
}

impl<R: Read> Read for Tap<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.md5.update(&buf[..n]);
        self.size += n as u64;
        self.seen.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// Écrit l'archive de `name/…` ; renvoie le MD5 de chaque fichier (chemin relatif).
fn write_tar(out: impl Write, name: &str, dirs: &[String], files: &[LocalFile], seen: &AtomicU64) -> Result<HashMap<String, String>, String> {
    let mut tar = tar::Builder::new(out);
    let mtime = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let header = |kind, mode, size| {
        let mut h = tar::Header::new_gnu();
        h.set_entry_type(kind);
        h.set_mode(mode);
        h.set_size(size);
        h.set_mtime(mtime);
        h.set_uid(0);
        h.set_gid(0);
        h
    };
    let dir = |d: String| (header(tar::EntryType::Directory, 0o755, 0), d);
    for (mut h, path) in std::iter::once(dir(format!("{name}/"))).chain(dirs.iter().map(|d| dir(format!("{name}/{d}/")))) {
        tar.append_data(&mut h, path, std::io::empty()).map_err(|e| e.to_string())?;
    }
    let mut sums = HashMap::new();
    for (rel, path, size) in files {
        let err = |e: std::io::Error| format!("{} : {e}", path.display());
        let file = std::fs::File::open(path).map_err(err)?;
        let mut tap = Tap { inner: file.take(*size), md5: Md5::new(), size: 0, seen };
        tar.append_data(&mut header(tar::EntryType::Regular, 0o644, *size), format!("{name}/{rel}"), &mut tap).map_err(err)?;
        if tap.size != *size {
            return Err(format!("{} : modifié pendant l'envoi", path.display()));
        }
        sums.insert(rel.clone(), tap.md5.finalize().iter().map(|b| format!("{b:02x}")).collect());
    }
    tar.into_inner().and_then(|mut w| w.flush()).map_err(|e| e.to_string())?;
    Ok(sums)
}

/// Compare la sortie de `md5sum` aux MD5 locaux ; renvoie le nombre de
/// fichiers dont la cible n'a pas donné le MD5.
fn check_sums(sums: &HashMap<String, String>, md5sum: &str) -> Result<usize, String> {
    let theirs: HashMap<&str, &str> = md5sum.lines().filter_map(|l| Some((l.get(34..)?.strip_prefix("./")?, l.get(..32)?))).collect();
    let mut unverified = 0;
    for (rel, md5) in sums {
        match theirs.get(rel.as_str()) {
            Some(t) if t == md5 => {}
            Some(_) => return Err(format!("{rel} : MD5 différent")),
            None => unverified += 1,
        }
    }
    Ok(unverified)
}

/// Extrait de l'archive les seuls fichiers attendus (`want` : chemin relatif →
/// chemin du PC). Les chemins de l'archive ne servent jamais à écrire. Renvoie
/// ceux qui manquent et le nombre d'octets des fichiers complets.
fn read_tar(input: impl Read, mut want: HashMap<String, PathBuf>, seen: &AtomicU64) -> (HashMap<String, PathBuf>, u64) {
    let mut done = 0;
    let mut archive = tar::Archive::new(input);
    for entry in archive.entries().into_iter().flatten() {
        let Ok(entry) = entry else { break };
        let path = String::from_utf8_lossy(&entry.path_bytes()).into_owned();
        let rel = path.strip_prefix("./").unwrap_or(&path);
        // Liens physiques compris : seul un fichier avec son contenu compte.
        if entry.header().entry_type() != tar::EntryType::Regular {
            continue;
        }
        let Some(local) = want.get(rel) else { continue };
        let size = entry.size();
        let mut tap = Tap { inner: entry, md5: Md5::new(), size: 0, seen };
        let file = crate::local::PartFile::new(local);
        let copied = std::fs::File::create(&file.part).and_then(|mut f| std::io::copy(&mut tap, &mut f));
        if !matches!(copied, Ok(n) if n == size) || file.commit().is_err() {
            break;
        }
        done += size;
        want.remove(rel);
    }
    (want, done)
}

/// Bout « fil bloquant » d'un tuyau vers le canal SSH.
struct PipeWriter(mpsc::Sender<Vec<u8>>);

impl Write for PipeWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.blocking_send(buf.to_vec()).map_err(|_| std::io::ErrorKind::BrokenPipe)?;
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

struct PipeReader {
    rx: mpsc::Receiver<Vec<u8>>,
    buf: std::io::Cursor<Vec<u8>>,
}

impl Read for PipeReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        loop {
            let n = Read::read(&mut self.buf, out)?;
            if n > 0 || out.is_empty() {
                return Ok(n);
            }
            match self.rx.blocking_recv() {
                Some(b) => self.buf = std::io::Cursor::new(b),
                None => return Ok(0),
            }
        }
    }
}

/// Envoie un dossier du PC dans `dir/name`. Renvoie le nombre de fichiers non
/// vérifiés. En cas d'erreur, la progression est annulée : à l'appelant de
/// renvoyer le dossier autrement.
pub(super) async fn send_tree(remote: &Remote, dir: &str, name: &str, dirs: &[String], files: &[LocalFile], meter: &Meter) -> Result<usize, String> {
    let mut sent = 0;
    let res = send_tree_inner(remote, dir, name, dirs, files, meter, &mut sent).await;
    if res.is_err() {
        meter.undo(sent);
    }
    res
}

async fn send_tree_inner(
    remote: &Remote,
    dir: &str,
    name: &str,
    dirs: &[String],
    files: &[LocalFile],
    meter: &Meter,
    sent: &mut u64,
) -> Result<usize, String> {
    // Place prise par des blocs de 4 Ko : les cibles ont de petites mémoires flash.
    let need_kb = files.iter().map(|f| f.2.div_ceil(4096) * 4).sum::<u64>() + 4 * dirs.len() as u64;
    let script = unpack_script(dir, name, files.len(), need_kb);
    let mut ch = remote.exec(&format!("sh -c {}", quote(&script))).await?;
    let mut stdout = vec![];
    while !stdout.starts_with(b"ok\n") {
        match ch.next().await? {
            Some(ChannelMsg::Data { data }) => stdout.extend_from_slice(&data),
            Some(ChannelMsg::ExitStatus { .. }) | None => return Err("tar indisponible".into()),
            _ => {}
        }
    }

    let (tx, mut rx) = mpsc::channel(8);
    let seen = Arc::new(AtomicU64::new(0));
    let job = {
        let (name, dirs, files, seen) = (name.to_string(), dirs.to_vec(), files.to_vec(), seen.clone());
        tokio::task::spawn_blocking(move || write_tar(std::io::BufWriter::with_capacity(CHUNK, PipeWriter(tx)), &name, &dirs, &files, &seen))
    };
    while let Some(chunk) = rx.recv().await {
        // Arrêt avant la fin (disque plein…) : l'appelant reprend fichier par fichier.
        if !ch.send(&chunk).await? {
            return Err("extraction interrompue".into());
        }
        let n = seen.swap(0, Ordering::Relaxed);
        *sent += n;
        meter.add(n).await;
    }
    let sums = job.await.map_err(|e| e.to_string())??;
    ch.eof().await?;

    let done = ch.output().await?;
    if done.code != Some(0) {
        return Err(done.stderr);
    }
    stdout.extend(done.stdout);
    check_sums(&sums, &String::from_utf8_lossy(&stdout[3..]))
}

/// Récupère les fichiers `want` (chemin relatif → chemin du PC) du dossier
/// `dir`. Renvoie ceux qui n'ont pas pu l'être, à reprendre un par un.
pub(super) async fn fetch_tree(remote: &Remote, dir: &str, want: HashMap<String, PathBuf>, sudo: &Sudo, meter: &Meter) -> Result<HashMap<String, PathBuf>, String> {
    let mut ch = sudo_exec(remote, &format!("tar cf - -C {} .", quote(dir)), sudo).await?;
    let (tx, rx) = mpsc::channel(8);
    let seen = Arc::new(AtomicU64::new(0));
    let job = {
        let seen = seen.clone();
        tokio::task::spawn_blocking(move || read_tar(PipeReader { rx, buf: Default::default() }, want, &seen))
    };
    let mut got = 0;
    while let Some(msg) = ch.next().await? {
        if let ChannelMsg::Data { data } = msg {
            if tx.send(data.to_vec()).await.is_err() {
                break; // lecture finie (ou fichier du PC impossible à écrire)
            }
            let n = seen.swap(0, Ordering::Relaxed);
            got += n;
            meter.add(n).await;
        }
    }
    drop(tx);
    let (left, done) = job.await.map_err(|e| e.to_string())?;
    let n = seen.swap(0, Ordering::Relaxed);
    meter.add(n).await;
    meter.undo(got + n - done); // fichier entamé, repris en entier
    Ok(left)
}

#[cfg(test)]
mod tests {
    use super::super::testutil::temp_dir;
    #[cfg(unix)]
    use super::super::testutil::{run_sh, shells};
    use super::*;

    /// Dossier d'essai : noms difficiles, nom trop long pour l'en-tête `tar`,
    /// fichier et dossier vides.
    fn sample(d: &std::path::Path) -> (Vec<String>, Vec<LocalFile>, Vec<u8>, HashMap<String, String>) {
        let long = format!("{}/{}.txt", "d".repeat(90), "f".repeat(90));
        let dirs = vec!["d".repeat(90), "vide".to_string()];
        let files: Vec<LocalFile> = [("l'été à.txt", "bonjour"), ("zéro", ""), (long.as_str(), "long")]
            .iter()
            .enumerate()
            .map(|(i, (rel, text))| {
                let p = d.join(format!("src{i}"));
                std::fs::write(&p, text).unwrap();
                (rel.to_string(), p, text.len() as u64)
            })
            .collect();
        let (mut out, seen) = (vec![], AtomicU64::new(0));
        let sums = write_tar(&mut out, "projet", &dirs, &files, &seen).unwrap();
        assert_eq!(seen.into_inner(), 11);
        (dirs, files, out, sums)
    }

    #[test]
    fn quand_utiliser_tar() {
        assert!(worth_tar(1000, 5_000_000));
        assert!(!worth_tar(3, 300), "peu de fichiers");
        assert!(!worth_tar(10, 500 << 20), "gros fichiers");
        assert!(!worth_tar(0, 0));
    }

    #[test]
    fn archive_relue_a_l_identique() {
        let d = temp_dir("tar-rt");
        let (_, files, tar, _) = sample(&d);
        let want: HashMap<_, _> = files.iter().enumerate().map(|(i, f)| (format!("projet/{}", f.0), d.join(format!("out{i}")))).collect();
        let seen = AtomicU64::new(0);
        let (left, done) = read_tar(&tar[..], want.clone(), &seen);
        assert!(left.is_empty(), "{left:?}");
        assert_eq!((done, std::fs::read_to_string(d.join("out0")).unwrap().as_str()), (11, "bonjour"));
        // Archive coupée au milieu : ce qui manque est rendu, pas perdu.
        let (left, done) = read_tar(&tar[..tar.len() / 2], want, &seen);
        assert!(!left.is_empty() && done < 11, "{left:?}");
    }

    #[test]
    fn archive_hostile_n_ecrit_que_les_fichiers_attendus() {
        let d = temp_dir("tar-evil");
        let mut b = tar::Builder::new(vec![]);
        for name in ["../evil", "autre", "a"] {
            let mut h = tar::Header::new_gnu();
            h.as_gnu_mut().unwrap().name[..name.len()].copy_from_slice(name.as_bytes());
            h.set_size(1);
            h.set_mode(0o644);
            h.set_cksum();
            b.append(&h, &b"x"[..]).unwrap();
        }
        let tar = b.into_inner().unwrap();
        let sub = d.join("in");
        std::fs::create_dir(&sub).unwrap();
        let (left, done) = read_tar(&tar[..], [("a".to_string(), sub.join("a"))].into(), &AtomicU64::new(0));
        assert!(left.is_empty() && done == 1);
        assert_eq!((std::fs::read_dir(&d).unwrap().count(), std::fs::read_dir(&sub).unwrap().count()), (1, 1));
    }

    #[test]
    fn verification_des_md5() {
        let m = |c: &str| c.repeat(32);
        let sums: HashMap<String, String> = [("a b".to_string(), m("1")), ("c".to_string(), m("2"))].into();
        assert_eq!(check_sums(&sums, &format!("{}  ./a b\n{}  ./c\n", m("1"), m("2"))), Ok(0));
        assert_eq!(check_sums(&sums, &format!("{}  ./c\n", m("2"))), Ok(1));
        assert_eq!(check_sums(&sums, ""), Ok(2), "pas de md5sum");
        assert!(check_sums(&sums, &format!("{}  ./c\n", m("3"))).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn extraction_sur_la_cible() {
        use std::os::unix::fs::PermissionsExt;
        for (name, sh) in shells() {
            let d = temp_dir(&format!("tar-in-{name}"));
            let (_, files, tar, sums) = sample(&d);
            let dest = d.join("ici l'eau");
            std::fs::create_dir(&dest).unwrap();
            let script = |count| unpack_script(&dest.display().to_string(), "projet", count, 8);
            let run = |s: &str, input: &[u8]| run_sh(sh.clone(), s, input);
            let hidden = || std::fs::read_dir(&dest).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().starts_with('.')).count();

            // Archive incomplète : rien n'est installé.
            let (code, ..) = run(&script(9), &tar);
            assert!(code != 0 && !dest.join("projet").exists() && hidden() == 0, "[{name}]");
            // Dossier neuf.
            let (code, out, err) = run(&script(3), &tar);
            assert_eq!(code, 0, "[{name}] {err}");
            assert_eq!(check_sums(&sums, out.strip_prefix("ok\n").unwrap()), Ok(0), "[{name}] {out}");
            assert!(dest.join("projet/vide").is_dir());
            // Par-dessus un dossier existant : droits gardés, autres fichiers aussi.
            let f = dest.join("projet").join(&files[0].0);
            std::fs::write(&f, "vieux").unwrap();
            std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o750)).unwrap();
            std::fs::write(dest.join("projet/autre"), "gardé").unwrap();
            // Un fichier du dossier est un lien : c'est sa cible qui est remplacée.
            std::fs::remove_file(dest.join("projet/zéro")).unwrap();
            std::fs::write(dest.join("vrai"), "vieux").unwrap();
            std::os::unix::fs::symlink("../vrai", dest.join("projet/zéro")).unwrap();
            let (code, _, err) = run(&script(3), &tar);
            assert_eq!(code, 0, "[{name}] {err}");
            assert_eq!(std::fs::read_to_string(&f).unwrap(), "bonjour");
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o750);
            assert!(std::fs::symlink_metadata(dest.join("projet/zéro")).unwrap().is_symlink() && std::fs::read(dest.join("vrai")).unwrap().is_empty(), "[{name}] lien suivi");
            assert!(dest.join("projet/autre").exists() && hidden() == 0, "[{name}]");
            // Pas assez de place : refusé avant l'envoi.
            let (code, out, _) = run(&unpack_script(&dest.display().to_string(), "projet", 3, u64::MAX / 4096), &[]);
            assert!(code != 0 && out.is_empty(), "[{name}] {out}");
        }
    }
}
