//! Tests d'intégration contre une vraie cible SSH sans SFTP.
//!
//! Prérequis : `sudo bash tests/support/setup_target.sh` puis
//! `source /tmp/lucarne-target/env`. Sans ces variables, chaque test
//! affiche « ignoré » et réussit (pour que `cargo test` passe partout).

use iced::futures::StreamExt;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use lucarne::remote::{self, Auth, ConnectError, ConnectParams, OpError, Remote, RemoteInput, Sudo, Transfer};

struct Env {
    host: String,
    port: u16,
    port_unknown: u16,
    port_changed: u16,
    key: String,
    user: String,
    password: String,
    admin: String,
    admin_password: String,
    root_dir: String,
}

fn env() -> Option<Env> {
    let v = |k: &str| std::env::var(k).ok();
    let Some(host) = v("LUCARNE_TEST_HOST") else {
        eprintln!("ignoré : pas de cible de test (voir tests/support/setup_target.sh)");
        return None;
    };
    let p = |k: &str| v(k).and_then(|x| x.parse().ok()).unwrap_or(0);
    Some(Env {
        host,
        port: p("LUCARNE_TEST_PORT"),
        port_unknown: p("LUCARNE_TEST_PORT_UNKNOWN"),
        port_changed: p("LUCARNE_TEST_PORT_CHANGED"),
        key: v("LUCARNE_TEST_KEY").unwrap_or_default(),
        user: v("LUCARNE_TEST_USER").unwrap_or_default(),
        password: v("LUCARNE_TEST_PASSWORD").unwrap_or_default(),
        admin: v("LUCARNE_TEST_ADMIN").unwrap_or_default(),
        admin_password: v("LUCARNE_TEST_ADMIN_PASSWORD").unwrap_or_default(),
        root_dir: v("LUCARNE_TEST_ROOT_DIR").unwrap_or_default(),
    })
}

impl Env {
    fn params(&self, user: &str, port: u16, auth: Auth) -> ConnectParams {
        ConnectParams { host: self.host.clone(), port, user: user.into(), auth }
    }
    fn key(&self) -> Auth {
        Auth::Key { path: self.key.clone(), passphrase: None }
    }
    async fn as_user(&self) -> Arc<Remote> {
        remote::connect(self.params(&self.user, self.port, self.key())).await.expect("connexion tcible")
    }
    async fn as_admin(&self) -> Arc<Remote> {
        remote::connect(self.params(&self.admin, self.port, self.key())).await.expect("connexion tadmin")
    }
    fn sudo(&self) -> Sudo {
        Sudo { enabled: true, password: Some(self.admin_password.clone()) }
    }
}

/// Les tests qui écrivent dans le dossier root partagé passent un par un.
static ROOT_DIR_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Dossiers temporaires laissés dans /tmp par l'envoi via sudo.
async fn leftovers(r: &Remote) -> usize {
    sh(r, "ls -d /tmp/lucarne.* 2>/dev/null | wc -l").await.parse().unwrap()
}

/// Dossier de travail propre sur la cible, propre à chaque test.
async fn scratch(r: &Remote, name: &str) -> String {
    let d = format!("/tmp/tc-it-{name}-{}", std::process::id());
    r.exec_text(&format!("rm -rf {d}; mkdir -p {d}")).await.unwrap();
    d
}

async fn sh(r: &Remote, cmd: &str) -> String {
    let (code, out, err) = r.exec_text(cmd).await.unwrap();
    assert_eq!(code, Some(0), "{cmd} : {err}");
    out.trim().to_string()
}

fn local_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("tc-it-local-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Dernier message d'un transfert (en ignorant la progression).
async fn finish(s: impl iced::futures::Stream<Item = Transfer>) -> Transfer {
    let mut s = Box::pin(s);
    let mut last = None;
    while let Some(t) = s.next().await {
        if !matches!(t, Transfer::Progress { .. }) {
            last = Some(t);
        }
    }
    last.expect("le transfert doit se terminer")
}

fn ok(t: Transfer) -> String {
    match t {
        Transfer::Finished(Ok(m)) => m,
        other => panic!("succès attendu, obtenu {other:?}"),
    }
}

// ---------------------------------------------------------------- connexion

#[tokio::test]
async fn connexion_par_cle_et_par_mot_de_passe() {
    let Some(e) = env() else { return };
    e.as_user().await;
    remote::connect(e.params(&e.user, e.port, Auth::Password(e.password.clone()))).await.expect("mot de passe");
    let bad = remote::connect(e.params(&e.user, e.port, Auth::Password("faux".into()))).await;
    assert!(matches!(bad, Err(ConnectError::Other(ref m)) if m.contains("refusée")), "{bad:?}");
}

#[tokio::test]
async fn cle_d_hote_inconnue_puis_changee() {
    let Some(e) = env() else { return };
    let r = remote::connect(e.params(&e.user, e.port_unknown, e.key())).await;
    match r {
        Err(ConnectError::UnknownHost { fingerprint, .. }) => assert!(fingerprint.starts_with("SHA256:")),
        other => panic!("UnknownHost attendu : {other:?}"),
    }
    let r = remote::connect(e.params(&e.user, e.port_changed, e.key())).await;
    assert!(matches!(r, Err(ConnectError::KeyChanged { .. })), "KeyChanged attendu : {r:?}");
}

#[tokio::test]
async fn port_ferme_message_clair() {
    let Some(e) = env() else { return };
    let r = remote::connect(e.params(&e.user, 1, e.key())).await;
    assert!(matches!(r, Err(ConnectError::Other(ref m)) if m.contains("refusée")), "{r:?}");
}

#[tokio::test]
async fn coupure_detectee() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    assert!(!r.is_closed());
    // Tue le processus sshd de la session : comme une cible qui redémarre.
    let _ = r.exec_text("kill -9 $PPID").await;
    for _ in 0..50 {
        if r.is_closed() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    panic!("la coupure aurait dû être détectée en moins de 10 s");
}

// ---------------------------------------------------------------- terminal

#[tokio::test]
async fn shell_interactif_et_taille() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let (input, mut output) = r.open_shell().await.unwrap();
    input.send(RemoteInput::Resize { cols: 123, rows: 45 }).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    input.send(RemoteInput::Data(b"echo calc=$((6*7)); stty size; echo $TERM\n".to_vec())).unwrap();
    let mut seen = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !(seen.contains("calc=42") && seen.contains("45 123") && seen.contains("xterm-256color")) {
        let chunk = tokio::time::timeout_at(deadline, output.recv()).await.expect("délai").expect("fin du shell");
        seen.push_str(&String::from_utf8_lossy(&chunk));
    }
    input.send(RemoteInput::Data(b"exit\n".to_vec())).unwrap();
    while output.recv().await.is_some() {}
}

// ---------------------------------------------------------------- fichiers

#[tokio::test]
async fn listage_et_dossier_absent() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let (home, _) = r.list("").await.unwrap();
    assert_eq!(home, format!("/home/{}", e.user));
    let d = scratch(&r, "list").await;
    sh(&r, &format!("cd {d} && mkdir sous && echo -n abc > 'a b' && ln -s 'a b' lien")).await;
    let (cwd, entries) = r.list(&d).await.unwrap();
    assert_eq!(cwd, d);
    let names: Vec<_> = entries.iter().map(|x| (x.name.as_str(), x.is_dir, x.is_link, x.size)).collect();
    assert_eq!(names, [("sous", true, false, 0), ("a b", false, false, 3), ("lien", false, true, 3)]);
    assert!(r.list("/n/existe/pas").await.is_err());
}

#[tokio::test]
async fn envoi_md5_recuperation_identique() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let d = scratch(&r, "updown").await;
    let l = local_dir("updown");
    let data: Vec<u8> = (0..3_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
    std::fs::write(l.join("firmware l'eau.bin"), &data).unwrap();

    let m = ok(finish(remote::upload(r.clone(), l.join("firmware l'eau.bin"), d.clone(), Sudo::default())).await);
    assert!(m.contains("MD5 vérifié ✓"), "{m}");

    let back = l.join("retour.bin");
    ok(finish(remote::download(r.clone(), format!("{d}/firmware l'eau.bin"), data.len() as u64, back.clone(), Sudo::default())).await);
    assert_eq!(std::fs::read(back).unwrap(), data, "octets identiques");
}

#[tokio::test]
async fn envoi_dossier_et_recuperation_multiple() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let d = scratch(&r, "tree").await;
    let l = local_dir("tree");
    std::fs::create_dir_all(l.join("projet/sous dossier")).unwrap();
    std::fs::write(l.join("projet/a.txt"), "A").unwrap();
    std::fs::write(l.join("projet/sous dossier/b.txt"), "BB").unwrap();
    let m = ok(finish(remote::upload(r.clone(), l.join("projet"), d.clone(), Sudo::default())).await);
    assert!(m.contains("2 fichiers") && m.contains("MD5 vérifié ✓"), "{m}");
    assert_eq!(sh(&r, &format!("cat '{d}/projet/sous dossier/b.txt'")).await, "BB");

    let out = local_dir("tree-back");
    let items = vec![
        (format!("{d}/projet/a.txt"), 1, out.join("a.txt")),
        (format!("{d}/projet/sous dossier/b.txt"), 2, out.join("b.txt")),
    ];
    let m = ok(finish(remote::download_many(r.clone(), items, Sudo::default())).await);
    assert!(m.starts_with("2 fichiers"), "{m}");
    assert_eq!(std::fs::read_to_string(out.join("b.txt")).unwrap(), "BB");
}

#[tokio::test]
async fn recuperation_d_un_dossier_entier_en_parallele() {
    use md5::{Digest, Md5};
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let d = scratch(&r, "dirdl").await;
    sh(
        &r,
        &format!(
            "mkdir -p '{d}/src/sous dossier/vide' && i=0; while [ $i -lt 40 ]; do printf \"f$i\" > '{d}/src/sous dossier/f'$i.txt; i=$((i+1)); done; \
             head -c 300000 /dev/urandom > {d}/src/gros.bin && ln -s gros.bin {d}/src/lien"
        ),
    )
    .await;
    let out = local_dir("dirdl");
    let item = remote::Fetch { remote: format!("{d}/src"), local: out.join("src"), size: 0, is_dir: true };
    let m = ok(finish(remote::download_items(r.clone(), vec![item], Sudo::default())).await);
    assert!(m.starts_with("41 fichiers récupérés") && m.contains("1 lien"), "{m}");
    assert_eq!(std::fs::read_to_string(out.join("src/sous dossier/f7.txt")).unwrap(), "f7");
    assert!(out.join("src/sous dossier/vide").is_dir(), "dossier vide recréé");
    assert!(!out.join("src/lien").exists(), "lien ignoré");
    let local_md5: String = Md5::digest(std::fs::read(out.join("src/gros.bin")).unwrap()).iter().map(|b| format!("{b:02x}")).collect();
    let remote_md5 = sh(&r, &format!("md5sum {d}/src/gros.bin | cut -d' ' -f1")).await;
    assert_eq!(local_md5, remote_md5);
}

#[tokio::test]
async fn dossier_root_refuse_puis_recupere_via_sudo() {
    let Some(e) = env() else { return };
    let _lock = ROOT_DIR_LOCK.lock().await;
    let item = |l: &PathBuf| vec![remote::Fetch { remote: e.root_dir.clone(), local: l.join("root"), size: 0, is_dir: true }];
    let l = local_dir("dirdl-root");
    let r = e.as_user().await;
    let t = finish(remote::download_items(r.clone(), item(&l), Sudo::default())).await;
    assert!(matches!(t, Transfer::Denied(_)), "{t:?}");
    let r = e.as_admin().await;
    ok(finish(remote::download_items(r.clone(), item(&l), e.sudo())).await);
    assert!(std::fs::read_to_string(l.join("root/app.conf")).unwrap().contains("[modbus]"));
}

#[tokio::test]
async fn ecraser_garde_les_droits_meme_binaire_en_cours() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let d = scratch(&r, "perm").await;
    // Un script exécutable « en cours d'exécution » (sleep lancé depuis lui).
    sh(&r, &format!("printf '#!/bin/sh\\nsleep 30\\n' > {d}/run.sh && chmod 750 {d}/run.sh && ({d}/run.sh >/dev/null 2>&1 &)")).await;
    let l = local_dir("perm");
    std::fs::write(l.join("run.sh"), "#!/bin/sh\necho v2\n").unwrap();
    ok(finish(remote::upload(r.clone(), l.join("run.sh"), d.clone(), Sudo::default())).await);
    assert_eq!(sh(&r, &format!("stat -c %a {d}/run.sh")).await, "750", "droits conservés");
    assert_eq!(sh(&r, &format!("{d}/run.sh")).await, "v2");
    assert_eq!(sh(&r, &format!("ls {d}")).await, "run.sh", "pas de .part qui traîne");
}

#[tokio::test]
async fn renommer_supprimer_creer() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let d = scratch(&r, "ops").await;
    let no = Sudo::default();
    r.mkdir(&format!("{d}/nouveau dossier"), &no).await.unwrap();
    sh(&r, &format!("touch {d}/a {d}/b {d}/c")).await;
    r.rename(&format!("{d}/a"), &format!("{d}/a renommé"), &no).await.unwrap();
    r.remove_many(&[format!("{d}/b"), format!("{d}/c")], &no).await.unwrap();
    let (_, entries) = r.list(&d).await.unwrap();
    let names: Vec<_> = entries.iter().map(|x| x.name.as_str()).collect();
    assert_eq!(names, ["nouveau dossier", "a renommé"]);
}

// ---------------------------------------------------------------- droits et sudo

#[tokio::test]
async fn refus_diagnostique() {
    let Some(e) = env() else { return };
    let _lock = ROOT_DIR_LOCK.lock().await;
    let r = e.as_user().await;
    let l = local_dir("denied");
    std::fs::write(l.join("x.conf"), "x").unwrap();
    match finish(remote::upload(r.clone(), l.join("x.conf"), e.root_dir.clone(), Sudo::default())).await {
        Transfer::Denied(d) => {
            assert_eq!((d.user.as_str(), d.owner.as_str(), d.dir.as_str()), (e.user.as_str(), "root", e.root_dir.as_str()));
        }
        other => panic!("refus attendu : {other:?}"),
    }
    let mk = r.mkdir(&format!("{}/d", e.root_dir), &Sudo::default()).await;
    assert!(matches!(mk, Err(OpError::Denied(_))), "{mk:?}");
    // Lecture d'un fichier réservé à root.
    let rd = finish(remote::download(r.clone(), format!("{}/app.conf", e.root_dir), 0, l.join("app.conf"), Sudo::default())).await;
    assert!(matches!(rd, Transfer::Denied(_)), "{rd:?}");
}

#[tokio::test]
async fn sudo_envoi_conserve_droits_et_proprietaire() {
    let Some(e) = env() else { return };
    let _lock = ROOT_DIR_LOCK.lock().await;
    let r = e.as_admin().await;
    let before = leftovers(&r).await;
    let l = local_dir("sudo");
    std::fs::write(l.join("run.sh"), "#!/bin/sh\necho v2\n").unwrap();
    std::fs::write(l.join("nouveau.txt"), "neuf").unwrap();
    let m = ok(finish(remote::upload(r.clone(), l.join("run.sh"), e.root_dir.clone(), e.sudo())).await);
    assert!(m.contains("via sudo") && m.contains("MD5 vérifié ✓"), "{m}");
    ok(finish(remote::upload(r.clone(), l.join("nouveau.txt"), e.root_dir.clone(), e.sudo())).await);
    let rd = &e.root_dir;
    assert_eq!(sh(&r, &format!("stat -c '%a %U:%G' {rd}/run.sh")).await, "755 root:root");
    assert_eq!(sh(&r, &format!("stat -c '%U' {rd}/nouveau.txt")).await, "root", "propriétaire du dossier");
    assert_eq!(sh(&r, &format!("{rd}/run.sh")).await, "v2");
    assert_eq!(leftovers(&r).await, before, "dossier temporaire nettoyé");
    // Remise en état pour les autres tests.
    r.remove_many(&[format!("{rd}/nouveau.txt")], &e.sudo()).await.unwrap();
}

#[tokio::test]
async fn sudo_lecture_fichier_root() {
    let Some(e) = env() else { return };
    let _lock = ROOT_DIR_LOCK.lock().await;
    let r = e.as_admin().await;
    let l = local_dir("sudo-read");
    ok(finish(remote::download(r.clone(), format!("{}/app.conf", e.root_dir), 0, l.join("app.conf"), e.sudo())).await);
    assert!(std::fs::read_to_string(l.join("app.conf")).unwrap().contains("[modbus]"));
}

#[tokio::test]
async fn sudo_mauvais_mot_de_passe_ou_absent() {
    let Some(e) = env() else { return };
    let _lock = ROOT_DIR_LOCK.lock().await;
    let r = e.as_admin().await;
    let before = leftovers(&r).await;
    let faux = Sudo { enabled: true, password: Some("faux".into()) };
    let res = r.mkdir(&format!("{}/x", e.root_dir), &faux).await;
    assert!(matches!(res, Err(OpError::SudoPassword)), "{res:?}");
    let sans = Sudo { enabled: true, password: None };
    let res = r.mkdir(&format!("{}/x", e.root_dir), &sans).await;
    assert!(matches!(res, Err(OpError::SudoPassword)), "sudo -n sans mot de passe : {res:?}");
    let l = local_dir("sudo-bad");
    std::fs::write(l.join("f"), "f").unwrap();
    let t = finish(remote::upload(r.clone(), l.join("f"), e.root_dir.clone(), faux)).await;
    assert!(matches!(t, Transfer::SudoPassword), "{t:?}");
    assert_eq!(leftovers(&r).await, before, "rien ne traîne après un échec");
}

#[tokio::test]
async fn sudo_renommer_et_supprimer() {
    let Some(e) = env() else { return };
    let _lock = ROOT_DIR_LOCK.lock().await;
    let r = e.as_admin().await;
    let rd = &e.root_dir;
    r.mkdir(&format!("{rd}/tmp-it"), &e.sudo()).await.unwrap();
    r.rename(&format!("{rd}/tmp-it"), &format!("{rd}/tmp-it2"), &e.sudo()).await.unwrap();
    r.remove_many(&[format!("{rd}/tmp-it2")], &e.sudo()).await.unwrap();
    assert_eq!(sh(&r, &format!("ls {rd}")).await.lines().count(), 2, "app.conf et run.sh seulement");
}

/// Assistant clé : une clé neuve est créée, installée avec le mot de passe,
/// puis la connexion par clé fonctionne ; une 2ᵉ installation n'ajoute pas de doublon.
#[tokio::test]
async fn assistant_cle_installe_et_verifie() {
    let Some(e) = env() else { return };
    let dir = std::env::temp_dir().join(format!("lucarne-assist-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let key = dir.join("id_test");
    remote::install_key(&e.host, e.port, &e.admin, &e.admin_password, &key).await.expect("installation");
    assert!(key.exists() && key.with_extension("pub").exists());
    let r = remote::connect(e.params(&e.admin, e.port, Auth::Key { path: key.display().to_string(), passphrase: None }))
        .await
        .expect("connexion avec la nouvelle clé");
    remote::install_key(&e.host, e.port, &e.admin, &e.admin_password, &key).await.expect("2ᵉ installation");
    let pubkey = std::fs::read_to_string(key.with_extension("pub")).unwrap();
    let b64 = pubkey.split_whitespace().nth(1).unwrap();
    let n = r.exec_text(&format!("grep -c {} ~/.ssh/authorized_keys", remote::quote(b64))).await.unwrap();
    assert_eq!(n.1.trim(), "1", "pas de doublon dans authorized_keys");
    // Mauvais mot de passe : message clair, rien d'installé.
    let err = remote::install_key(&e.host, e.port, &e.admin, "faux", &dir.join("autre")).await.unwrap_err();
    assert!(!err.is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// Performances : le script tourne sur la cible via SSH, deux relevés
/// donnent des pourcentages, et la liste des processus contient le shell.
#[tokio::test]
async fn performances_de_la_cible() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let mut m = lucarne::monitor::Monitor::default();
    for _ in 0..2 {
        let (_, out, _) = r.exec_text(&lucarne::monitor::script(true)).await.unwrap();
        m.feed(&out);
        assert!(m.error.is_none(), "{:?}", m.error);
        tokio::time::sleep(Duration::from_millis(600)).await;
    }
    let s = m.stats.as_ref().unwrap();
    assert!(s.cpu.is_some_and(|c| (0.0..=100.0).contains(&c)));
    assert!(s.mem_total_k > 0 && s.mem_used_k <= s.mem_total_k);
    assert!(s.main_disk().is_some());
    assert!(!s.procs.is_empty());
    assert!(s.procs.iter().any(|p| p.pid == 1));
}
