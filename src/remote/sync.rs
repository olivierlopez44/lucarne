//! Synchronisation d'un dossier du PC vers la cible : comparaison (taille
//! puis MD5), puis envoi de ce qui diffère. Rien n'est supprimé sur la cible.

use super::transfer::{Meter, Out, Send, TmpDir, check_writable, mkdirs, send_files, verified, walk_local};
use super::*;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    /// Chemin relatif, avec `/`.
    pub rel: String,
    pub local: PathBuf,
    pub size: u64,
    /// Absent de la cible (sinon : contenu différent).
    pub new: bool,
}

/// Ce qu'il faut envoyer pour mettre la cible à jour.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Plan {
    pub local: PathBuf,
    pub remote: String,
    pub new_dirs: Vec<String>,
    pub changes: Vec<Change>,
    /// Fichiers déjà identiques.
    pub same: usize,
    /// Fichiers présents seulement sur la cible : laissés en place.
    pub extra: usize,
    /// Éléments qui sont des liens symboliques sur la cible : laissés en place.
    pub links: usize,
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty() && self.new_dirs.is_empty()
    }

    pub fn size(&self) -> u64 {
        self.changes.iter().map(|c| c.size).sum()
    }
}

/// Compare un dossier du PC à un dossier de la cible.
pub async fn compare(remote: Arc<Remote>, local: PathBuf, dir: String, sudo: Sudo) -> Result<Plan, OpError> {
    let root = local.clone();
    let (dirs, files) = tokio::task::spawn_blocking(move || walk_local(&root)).await.map_err(|e| e.to_string())??;
    let tree = remote.tree(&dir, &sudo).await?;

    // Même chemin et même taille : seul le MD5 peut les départager.
    let sizes: HashMap<&str, u64> = tree.files.iter().map(|(p, s)| (p.as_str(), *s)).collect();
    let twins: Vec<(String, PathBuf)> =
        files.iter().filter(|(rel, _, size)| sizes.get(rel.as_str()) == Some(size)).map(|(rel, path, _)| (rel.clone(), path.clone())).collect();
    let names: Vec<String> = twins.iter().map(|t| t.0.clone()).collect();
    let (ours, theirs) = tokio::join!(
        tokio::task::spawn_blocking(move || {
            twins.into_iter().map(|(rel, p)| md5_file(&p).map(|m| (rel, m)).map_err(|e| format!("{} : {e}", p.display()))).collect::<Result<HashMap<_, _>, _>>()
        }),
        md5_many(&remote, &dir, &names, &sudo)
    );
    let ours = ours.map_err(|e| e.to_string())??;
    let theirs = theirs?;
    let same: HashSet<String> = ours.into_iter().filter(|(rel, m)| theirs.get(rel) == Some(m)).map(|(rel, _)| rel).collect();
    Ok(plan(local, dir, dirs, files, tree, &same)?)
}

/// `same` : fichiers au contenu identique des deux côtés.
fn plan(local: PathBuf, remote: String, dirs: Vec<String>, files: Vec<(String, PathBuf, u64)>, tree: Tree, same: &HashSet<String>) -> Result<Plan, String> {
    let links: HashSet<&str> = tree.links.iter().map(String::as_str).collect();
    // Vrai pour un lien, et pour ce qui se trouverait derrière un lien.
    let linked = |rel: &str| rel.match_indices('/').map(|(i, _)| &rel[..i]).chain([rel]).any(|p| links.contains(p));
    let their_dirs: HashSet<&str> = tree.dirs.iter().map(String::as_str).collect();
    let mut left: HashSet<&str> = tree.files.iter().map(|(p, _)| p.as_str()).collect();

    let mut p = Plan { local, remote, ..Default::default() };
    for d in dirs.into_iter().filter(|d| !linked(d)) {
        if left.contains(d.as_str()) {
            return Err(format!("« {d} » est un dossier sur le PC mais un fichier sur la cible"));
        }
        if !their_dirs.contains(d.as_str()) {
            p.new_dirs.push(d);
        }
    }
    for (rel, path, size) in files {
        if linked(&rel) {
            p.links += 1;
        } else if their_dirs.contains(rel.as_str()) {
            return Err(format!("« {rel} » est un fichier sur le PC mais un dossier sur la cible"));
        } else {
            let there = left.remove(rel.as_str());
            if same.contains(&rel) {
                p.same += 1;
            } else {
                p.changes.push(Change { rel, local: path, size, new: !there });
            }
        }
    }
    p.extra = left.len();
    p.changes.sort_by(|a, b| a.rel.cmp(&b.rel));
    Ok(p)
}

/// MD5 de fichiers de `dir`. Un fichier illisible, ou une cible sans
/// `md5sum`, manque dans le résultat : il compte alors comme différent.
async fn md5_many(remote: &Remote, dir: &str, names: &[String], sudo: &Sudo) -> Result<HashMap<String, String>, OpError> {
    let mut sums = HashMap::new();
    let mut batch = String::new();
    for (i, n) in names.iter().enumerate() {
        batch.push(' ');
        batch.push_str(&quote(n));
        if batch.len() > 16 * 1024 || i + 1 == names.len() {
            let cmd = format!("cd -- {} && md5sum --{batch}", quote(dir));
            let out = if sudo.enabled { remote.sudo(&cmd, sudo.password.as_deref()).await? } else { remote.run(&format!("sh -c {}", quote(&cmd))).await? };
            sums.extend(parse_sums(&String::from_utf8_lossy(&out.stdout)));
            batch.clear();
        }
    }
    Ok(sums)
}

fn parse_sums(text: &str) -> HashMap<String, String> {
    text.lines().filter_map(|l| Some((l.get(34..)?.to_string(), l.get(..32)?.to_lowercase()))).collect()
}

/// Envoie ce que la comparaison a trouvé.
pub fn send_changes(remote: Arc<Remote>, plan: Plan, sudo: Sudo) -> impl Stream<Item = Transfer> {
    iced::stream::channel(64, async move |mut out| {
        let msg = match send_inner(&remote, &plan, &sudo, &out).await {
            Ok(m) => Transfer::Finished(Ok(m)),
            Err(OpError::Denied(d)) => Transfer::Denied(d),
            Err(OpError::SudoPassword) => Transfer::SudoPassword,
            Err(OpError::Msg(e)) => Transfer::Finished(Err(e)),
        };
        let _ = out.send(msg).await;
    })
}

async fn send_inner(remote: &Arc<Remote>, plan: &Plan, sudo: &Sudo, out: &Out) -> Result<String, OpError> {
    let meter = Meter::new(plan.size(), out.clone());
    let files = |base: &str| plan.changes.iter().map(|c| Send { local: c.local.clone(), dest: join(base, &c.rel), size: c.size, chosen: false }).collect();
    let paths = |base: &str| plan.new_dirs.iter().map(|d| join(base, d)).collect::<Vec<_>>();
    let unverified = if sudo.enabled {
        // Envoi dans /tmp avec notre compte, puis mise en place en root.
        let (guard, tmp) = TmpDir::create(remote).await?;
        let res = async {
            let mut parents: Vec<String> = plan.changes.iter().map(|c| parent(&join(&tmp, &c.rel))).collect();
            parents.sort();
            parents.dedup();
            mkdirs(remote, &parents).await?;
            let n = send_files(remote, files(&tmp), &meter, out).await?;
            for script in place_scripts(plan, &tmp) {
                let o = remote.sudo(&script, sudo.password.as_deref()).await?;
                if o.code != Some(0) {
                    return Err(OpError::Msg(format!("déplacement avec sudo : {}", o.stderr.trim())));
                }
            }
            Ok(n)
        }
        .await;
        guard.remove().await;
        res?
    } else {
        check_writable(remote, &plan.remote).await?;
        mkdirs(remote, &paths(&plan.remote)).await?;
        send_files(remote, files(&plan.remote), &meter, out).await?
    };
    meter.flush().await;
    let n = plan.changes.len();
    let s = if n > 1 { "s" } else { "" };
    let msg = verified(format!("Dossier synchronisé ({n} fichier{s}, {})", human_size(plan.size())), n, unverified);
    Ok(if sudo.enabled { format!("{msg} · via sudo") } else { msg })
}

/// Scripts root de mise en place, par paquets (ligne de commande bornée).
fn place_scripts(plan: &Plan, tmp: &str) -> Vec<String> {
    let dirs = plan.new_dirs.iter().map(|d| {
        let d = join(&plan.remote, d);
        format!("d={}; p={}; [ -d \"$d\" ] || {{ mkdir -- \"$d\" && chown \"$(stat -c %u:%g -- \"$p\")\" \"$d\"; }} || exit 1", quote(&d), quote(&parent(&d)))
    });
    let files = plan.changes.iter().map(|c| {
        let dest = join(&plan.remote, &c.rel);
        sudo_move_script(&join(tmp, &c.rel), &dest, &parent(&dest))
    });
    dirs.chain(files).collect::<Vec<_>>().chunks(40).map(|c| c.join("\n")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(rel: &str, size: u64) -> (String, PathBuf, u64) {
        (rel.into(), PathBuf::from(rel), size)
    }

    fn tree() -> Tree {
        Tree {
            dirs: vec!["bin".into()],
            files: vec![("bin/app".into(), 10), ("conf.ini".into(), 5), ("reste.log".into(), 7)],
            links: vec!["lien".into(), "bin/actuel".into()],
        }
    }

    #[test]
    fn seulement_ce_qui_differe() {
        let dirs = vec!["bin".into(), "lien".into(), "neuf".into(), "neuf/vide".into()];
        let files = vec![file("bin/app", 10), file("bin/actuel", 1), file("conf.ini", 6), file("lien/x", 1), file("neuf/a", 3)];
        let p = plan("pc".into(), "/opt".into(), dirs, files, tree(), &HashSet::from(["bin/app".to_string()])).unwrap();
        assert_eq!(p.new_dirs, ["neuf", "neuf/vide"]);
        assert_eq!(p.changes.iter().map(|c| (c.rel.as_str(), c.new)).collect::<Vec<_>>(), [("conf.ini", false), ("neuf/a", true)]);
        assert_eq!((p.same, p.extra, p.links, p.size()), (1, 1, 2, 9), "reste.log et les liens ne sont pas touchés");
    }

    #[test]
    fn fichier_contre_dossier_refuse() {
        let same = HashSet::new();
        assert!(plan("pc".into(), "/opt".into(), vec![], vec![file("bin", 1)], tree(), &same).is_err());
        assert!(plan("pc".into(), "/opt".into(), vec!["conf.ini".into()], vec![], tree(), &same).is_err());
    }

    #[test]
    fn sommes_relues() {
        let m = "900150983cd24fb0d6963f7d28e17f72";
        let r = parse_sums(&format!("{m}  a b.txt\nmd5sum: x: Permission denied\n{m}  é/c\n"));
        assert_eq!(r.get("a b.txt").map(String::as_str), Some(m));
        assert_eq!(r.get("é/c").map(String::as_str), Some(m));
    }

    /// Mise en place : les scripts tournent vraiment (sans changer de propriétaire).
    #[cfg(unix)]
    #[test]
    fn mise_en_place() {
        for (name, sh) in crate::remote::testutil::shells() {
            let base = crate::remote::testutil::temp_dir(&format!("sync-{name}"));
            let (tmp, dest) = (base.join("tmp"), base.join("l'app"));
            std::fs::create_dir_all(tmp.join("neuf/sous")).unwrap();
            std::fs::create_dir_all(&dest).unwrap();
            std::fs::write(tmp.join("neuf/sous/a b"), "1").unwrap();
            std::fs::write(tmp.join("run.sh"), "v2").unwrap();
            std::fs::write(dest.join("run.sh"), "v1").unwrap();
            std::fs::set_permissions(dest.join("run.sh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
            let change = |rel: &str, new| Change { rel: rel.into(), local: PathBuf::new(), size: 1, new };
            let p = Plan {
                remote: dest.display().to_string(),
                new_dirs: vec!["neuf".into(), "neuf/sous".into(), "neuf/vide".into()],
                changes: vec![change("neuf/sous/a b", true), change("run.sh", false)],
                ..Default::default()
            };
            for s in place_scripts(&p, &tmp.display().to_string()) {
                let (code, _, err) = crate::remote::testutil::run_sh(sh.clone(), &s, b"");
                assert_eq!(code, 0, "[{name}] {err}");
            }
            assert_eq!(std::fs::read(dest.join("neuf/sous/a b")).unwrap(), b"1");
            assert!(dest.join("neuf/vide").is_dir());
            assert_eq!(std::fs::read(dest.join("run.sh")).unwrap(), b"v2");
            let mode = std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(dest.join("run.sh")).unwrap().permissions());
            assert_eq!(mode & 0o777, 0o755, "[{name}] droits gardés");
        }
    }
}
