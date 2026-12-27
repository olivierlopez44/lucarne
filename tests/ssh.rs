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
        ConnectParams { host: self.host.clone(), port, user: user.into(), auth, via: None }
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

/// La cible sert ici de relais vers elle-même (compte admin → compte normal).
#[tokio::test]
async fn connexion_par_un_relais() {
    let Some(e) = env() else { return };
    let via = |p: ConnectParams, relay: ConnectParams| ConnectParams { via: Some(Box::new(relay)), ..p };
    let user = || e.params(&e.user, e.port, e.key());
    let admin = |auth| e.params(&e.admin, e.port, auth);

    let r = remote::connect(via(user(), admin(e.key()))).await.expect("connexion par le relais");
    assert_eq!(sh(&r, "id -un").await, e.user);
    let l = local_dir("jump");
    std::fs::write(l.join("a.bin"), vec![7u8; 1_000_000]).unwrap();
    let d = scratch(&r, "jump").await;
    let m = ok(finish(remote::upload(r.clone(), l.join("a.bin"), d, Sudo::default())).await);
    assert!(m.contains("MD5 vérifié ✓"), "{m}");

    // Les erreurs disent quelle machine est en cause.
    let bad = remote::connect(via(user(), admin(Auth::Password("faux".into())))).await;
    assert!(matches!(bad, Err(ConnectError::Other(ref m)) if m.starts_with("Relais ") && m.contains("refusée")), "{bad:?}");
    let closed = remote::connect(via(e.params(&e.user, 1, e.key()), admin(e.key()))).await;
    assert!(matches!(closed, Err(ConnectError::Other(ref m)) if m.contains("n'arrive pas à joindre")), "{closed:?}");
    let unknown = remote::connect(via(user(), e.params(&e.user, e.port_unknown, e.key()))).await;
    assert!(matches!(unknown, Err(ConnectError::UnknownHost { port, .. }) if port == e.port_unknown), "{unknown:?}");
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

#[tokio::test]
async fn dossier_du_shell_suivi() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let (input, mut output) = r.open_shell().await.unwrap();
    // Vide la sortie du shell en tâche de fond (sinon le canal se remplit).
    let drain = tokio::spawn(async move { while output.recv().await.is_some() {} });
    let wait_for = |want: String| {
        let r = r.clone();
        async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
            loop {
                let got = r.shell_cwd().await;
                if got.as_deref() == Some(want.as_str()) {
                    return;
                }
                assert!(tokio::time::Instant::now() < deadline, "attendu {want}, obtenu {got:?}");
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }
    };
    wait_for(format!("/home/{}", e.user)).await;
    let d = scratch(&r, "cwd").await;
    input.send(RemoteInput::Data(format!("cd {d}\n").into_bytes())).unwrap();
    wait_for(d.clone()).await;
    // Programme au premier plan : c'est son dossier qui compte.
    input.send(RemoteInput::Data(b"cd /tmp && sleep 3\n".to_vec())).unwrap();
    wait_for("/tmp".into()).await;
    input.send(RemoteInput::Data(b"exit\n".to_vec())).unwrap();
    let _ = drain.await;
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
async fn envoi_de_plusieurs_elements_en_un_lot() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let d = scratch(&r, "batch").await;
    let l = local_dir("batch");
    std::fs::create_dir_all(l.join("rep")).unwrap();
    std::fs::write(l.join("rep/c.txt"), "C").unwrap();
    let mut locals = vec![l.join("rep")];
    for i in 0..6 {
        let f = l.join(format!("f{i}.txt"));
        std::fs::write(&f, format!("contenu {i}")).unwrap();
        locals.push(f);
    }
    let mut s = Box::pin(remote::upload_many(r.clone(), locals, d.clone(), Sudo::default()));
    let (mut hashed, mut last) = (vec![], None);
    while let Some(t) = s.next().await {
        match t {
            Transfer::Hashed(p, md5) => hashed.push((p, md5)),
            Transfer::Progress { .. } => {}
            other => last = Some(other),
        }
    }
    let m = ok(last.unwrap());
    assert!(m.starts_with("7 éléments envoyés (7 fichiers") && m.contains("MD5 vérifié ✓"), "{m}");
    assert_eq!(sh(&r, &format!("cat {d}/f5.txt {d}/rep/c.txt")).await, "contenu 5C");
    let (_, md5) = hashed.iter().find(|(p, _)| p.ends_with("f0.txt")).expect("MD5 de f0.txt");
    assert_eq!(md5, &remote::md5_file(&l.join("f0.txt")).unwrap());
    assert_eq!(r.md5(&format!("{d}/f0.txt"), &Sudo::default()).await.as_ref(), Some(md5));
    assert_eq!(r.md5(&format!("{d}/absent"), &Sudo::default()).await, None);
}

/// Transferts annulés en route, plus de fois que sshd n'accepte de canaux :
/// l'original reste entier, rien ne traîne, la connexion sert toujours.
#[tokio::test]
async fn annulation_ne_casse_rien() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let d = scratch(&r, "cancel").await;
    let l = local_dir("cancel");
    std::fs::write(l.join("gros.bin"), vec![5u8; 20_000_000]).unwrap();
    sh(&r, &format!("printf original > {d}/gros.bin")).await;
    for _ in 0..12 {
        let mut s = Box::pin(remote::upload(r.clone(), l.join("gros.bin"), d.clone(), Sudo::default()));
        assert!(matches!(s.next().await, Some(Transfer::Progress { .. })));
    }
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(sh(&r, &format!("cat {d}/gros.bin; ls -A {d}")).await, "originalgros.bin");

    // Récupération annulée : l'ancien fichier du PC reste, sans reliquat.
    ok(finish(remote::upload(r.clone(), l.join("gros.bin"), d.clone(), Sudo::default())).await);
    let back = local_dir("cancel-back");
    std::fs::write(back.join("gros.bin"), "ancien").unwrap();
    for _ in 0..12 {
        let mut s = Box::pin(remote::download(r.clone(), format!("{d}/gros.bin"), 20_000_000, back.join("gros.bin"), Sudo::default()));
        assert!(matches!(s.next().await, Some(Transfer::Progress { .. })));
    }
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(std::fs::read_to_string(back.join("gros.bin")).unwrap(), "ancien");
    ok(finish(remote::download(r.clone(), format!("{d}/gros.bin"), 20_000_000, back.join("gros.bin"), Sudo::default())).await);
    assert_eq!(std::fs::metadata(back.join("gros.bin")).unwrap().len(), 20_000_000);
}

fn origin(r: &Arc<Remote>, paths: &[String]) -> remote::Origin {
    remote::Origin { remote: r.clone(), name: "Build".into(), sudo: Sudo::default(), paths: paths.to_vec() }
}

/// D'une cible à l'autre, sans passer par le disque du PC.
#[tokio::test]
async fn copie_entre_deux_cibles() {
    let Some(e) = env() else { return };
    let (build, banc) = (e.as_user().await, e.as_admin().await);
    let (from, to) = (scratch(&build, "copie-de").await, scratch(&banc, "copie-vers").await);
    sh(&build, &format!("dd if=/dev/urandom of='{from}/l image.img' bs=1M count=20 2>/dev/null; ln -s 'l image.img' {from}/lien.img; : > {from}/vide; echo v2 > {from}/run.sh")).await;
    sh(&banc, &format!("echo v1 > {to}/run.sh; chmod 750 {to}/run.sh")).await;
    let names = ["l image.img", "lien.img", "vide", "run.sh"];
    let paths = names.map(|n| format!("{from}/{n}"));
    let all: Vec<Transfer> = remote::copy_between(banc.clone(), origin(&build, &paths), to.clone(), Sudo::default()).collect().await;
    assert!(matches!(&all[0], Transfer::Sizes(v) if v == &[20 << 20, 20 << 20, 0, 3]), "lien suivi : {:?}", all[0]);
    let m = ok(all.last().unwrap().clone());
    assert!(m.starts_with("4 fichiers copiés depuis Build") && m.contains("MD5 vérifié ✓"), "{m}");
    let sums = |d: &str| format!("cd {d} && md5sum 'l image.img' lien.img vide run.sh");
    assert_eq!(sh(&banc, &sums(&to)).await, sh(&build, &sums(&from)).await);
    assert_eq!(sh(&banc, &format!("stat -c %a {to}/run.sh; ls -A {to} | wc -l")).await, "750\n4", "droits gardés, rien ne traîne");

    // Source disparue ou illisible : le message le dit, l'arrivée reste intacte.
    let copy = |p: String| remote::copy_between(banc.clone(), origin(&build, &[p]), to.clone(), Sudo::default());
    let gone = finish(copy(format!("{from}/absent"))).await;
    assert!(matches!(&gone, Transfer::Finished(Err(m)) if m.contains("absent : n'existe plus sur Build")), "{gone:?}");
    sh(&build, &format!("chmod 000 {from}/run.sh")).await;
    let refused = finish(copy(format!("{from}/run.sh"))).await;
    assert!(matches!(&refused, Transfer::Finished(Err(m)) if m.contains("run.sh : lecture refusée sur Build")), "{refused:?}");
    assert_eq!(sh(&banc, &format!("cat {to}/run.sh; ls -A {to} | wc -l")).await, "v2\n4");

    // Source coupée en route : l'ancienne image reste entière.
    sh(&banc, &format!("printf ancienne > '{to}/l image.img'")).await;
    let mut s = Box::pin(copy(format!("{from}/l image.img")));
    assert!(matches!(s.next().await, Some(Transfer::Sizes(_))));
    assert!(matches!(s.next().await, Some(Transfer::Progress { .. })));
    build.close().await;
    let cut = tokio::time::timeout(Duration::from_secs(20), finish(s)).await.expect("bloqué");
    assert!(matches!(cut, Transfer::Finished(Err(_))), "{cut:?}");
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert_eq!(sh(&banc, &format!("cat '{to}/l image.img'; ls -A {to} | wc -l")).await, "ancienne4");
}

/// Beaucoup de copies dans les deux sens à la fois : aucune n'attend sans fin.
#[tokio::test]
async fn copies_croisees() {
    let Some(e) = env() else { return };
    let (a, b) = (e.as_user().await, e.as_admin().await);
    let (da, db) = (scratch(&a, "croise-a").await, scratch(&b, "croise-b").await);
    for (r, d, c) in [(&a, &da, 'a'), (&b, &db, 'b')] {
        sh(r, &format!("i=0; while [ $i -lt 30 ]; do head -c 100000 /dev/zero > {d}/{c}$i; i=$((i+1)); done")).await;
    }
    let paths = |d: &str, c: char| (0..30).map(|i| format!("{d}/{c}{i}")).collect::<Vec<_>>();
    let copies = [0, 10, 20].into_iter().flat_map(|i| {
        [
            finish(remote::copy_between(b.clone(), origin(&a, &paths(&da, 'a')[i..i + 10]), db.clone(), Sudo::default())),
            finish(remote::copy_between(a.clone(), origin(&b, &paths(&db, 'b')[i..i + 10]), da.clone(), Sudo::default())),
        ]
    });
    let done = tokio::time::timeout(Duration::from_secs(60), iced::futures::future::join_all(copies)).await.expect("bloqué");
    done.into_iter().for_each(|t| drop(ok(t)));
    assert_eq!((sh(&a, &format!("ls {da} | wc -l")).await, sh(&b, &format!("ls {db} | wc -l")).await), ("60".into(), "60".into()));
}

/// Vers un dossier de root : sudo à l'arrivée, droits et propriétaire gardés.
#[tokio::test]
async fn copie_vers_un_dossier_root_via_sudo() {
    let Some(e) = env() else { return };
    let _lock = ROOT_DIR_LOCK.lock().await;
    let (build, banc) = (e.as_user().await, e.as_admin().await);
    let d = scratch(&build, "copie-root").await;
    sh(&build, &format!("printf '#!/bin/sh\\necho v3\\n' > {d}/run.sh")).await;
    let from = || origin(&build, &[format!("{d}/run.sh")]);
    let t = finish(remote::copy_between(banc.clone(), from(), e.root_dir.clone(), Sudo::default())).await;
    assert!(matches!(t, Transfer::Denied(_)), "{t:?}");
    let before = leftovers(&banc).await;
    let m = ok(finish(remote::copy_between(banc.clone(), from(), e.root_dir.clone(), e.sudo())).await);
    assert!(m.contains("via sudo") && m.contains("MD5 vérifié ✓"), "{m}");
    assert_eq!(sh(&banc, &format!("stat -c '%a %U:%G' {0}/run.sh; {0}/run.sh", e.root_dir)).await, "755 root:root\nv3");
    assert_eq!(leftovers(&banc).await, before, "dossier temporaire nettoyé");
}

/// Beaucoup de petits fichiers : le dossier passe par `tar`, dans les deux sens.
#[tokio::test]
async fn dossier_de_petits_fichiers_par_tar() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let d = scratch(&r, "tar").await;
    let l = local_dir("tar");
    std::fs::create_dir_all(l.join("projet/sous l'eau/vide")).unwrap();
    for i in 0..300 {
        std::fs::write(l.join(format!("projet/sous l'eau/f{i}.txt")), format!("contenu {i}").repeat(i)).unwrap();
    }
    for _ in 0..2 {
        // 2ᵉ passage : par-dessus l'existant, droits gardés.
        let m = ok(finish(remote::upload(r.clone(), l.join("projet"), d.clone(), Sudo::default())).await);
        assert!(m.contains("300 fichiers") && m.contains("MD5 vérifié ✓"), "{m}");
        sh(&r, &format!("chmod 750 \"{d}/projet/sous l'eau/f1.txt\"")).await;
    }
    assert_eq!(sh(&r, &format!("cd {d} && ls -A && stat -c %a \"projet/sous l'eau/f1.txt\"")).await, "projet\n750");

    let back = l.join("retour");
    let item = remote::Fetch { remote: format!("{d}/projet"), local: back.clone(), size: 0, is_dir: true };
    let m = ok(finish(remote::download_items(r.clone(), vec![item], Sudo::default())).await);
    assert!(m.contains("300 fichiers"), "{m}");
    assert!(back.join("sous l'eau/vide").is_dir());
    for i in [0, 1, 299] {
        let rel = format!("sous l'eau/f{i}.txt");
        assert_eq!(std::fs::read(back.join(&rel)).unwrap(), std::fs::read(l.join("projet").join(&rel)).unwrap());
    }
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
    assert_eq!(sh(&r, &format!("ls {d}")).await, "run.sh", "pas de copie qui traîne");
    // À travers un lien : le fichier désigné est remplacé, le lien reste.
    sh(&r, &format!("ln -s run.sh {d}/courant")).await;
    std::fs::write(l.join("courant"), "#!/bin/sh\necho v3\n").unwrap();
    ok(finish(remote::upload(r.clone(), l.join("courant"), d.clone(), Sudo::default())).await);
    assert_eq!(sh(&r, &format!("readlink {d}/courant; {d}/run.sh")).await, "run.sh\nv3");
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
    // Nom déjà pris : refusé, rien n'est écrasé ni rangé dans le dossier.
    let res = r.rename(&format!("{d}/a renommé"), &format!("{d}/nouveau dossier"), &no).await;
    assert!(format!("{res:?}").contains("existe déjà"), "{res:?}");
    assert_eq!(r.list(&d).await.unwrap().1.len(), 2);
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
    let target = |pw: &str| e.params(&e.admin, e.port, Auth::Password(pw.into()));
    remote::install_key(target(&e.admin_password), &key).await.expect("installation");
    assert!(key.exists() && key.with_extension("pub").exists());
    let r = remote::connect(e.params(&e.admin, e.port, Auth::Key { path: key.display().to_string(), passphrase: None }))
        .await
        .expect("connexion avec la nouvelle clé");
    remote::install_key(target(&e.admin_password), &key).await.expect("2ᵉ installation");
    let pubkey = std::fs::read_to_string(key.with_extension("pub")).unwrap();
    let b64 = pubkey.split_whitespace().nth(1).unwrap();
    let n = r.exec_text(&format!("grep -c {} ~/.ssh/authorized_keys", remote::quote(b64))).await.unwrap();
    assert_eq!(n.1.trim(), "1", "pas de doublon dans authorized_keys");
    // Mauvais mot de passe : message clair, rien d'installé.
    let err = remote::install_key(target("faux"), &dir.join("autre")).await.unwrap_err();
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

// ---------------------------------------------------------------- tunnels

#[tokio::test]
async fn tunnel_ouvert_refuse_puis_ferme() {
    use lucarne::remote::{Tunnel, TunnelState, tunnel};
    use tokio::io::AsyncReadExt;
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let free = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();

    // Vers le serveur SSH de la cible : il se présente dès la connexion.
    let port = free();
    let mut s = Box::pin(tunnel(r.clone(), Tunnel { port, host: String::new(), dest: e.port }));
    assert_eq!(s.next().await, Some(TunnelState::Open));
    let pump = tokio::spawn(async move { while s.next().await.is_some() {} });
    for _ in 0..2 {
        let mut sock = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        let mut hello = [0; 4];
        sock.read_exact(&mut hello).await.unwrap();
        assert_eq!(&hello, b"SSH-");
    }
    pump.abort();
    let _ = pump.await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err(), "tunnel lâché : port fermé");

    // Rien n'écoute côté cible : signalé, et le tunnel reste ouvert.
    let port = free();
    let mut s = Box::pin(tunnel(r.clone(), Tunnel { port, host: "127.0.0.1".into(), dest: free() }));
    assert_eq!(s.next().await, Some(TunnelState::Open));
    let _sock = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    assert!(matches!(s.next().await, Some(TunnelState::Error(m)) if m.contains("rien ne répond")));

    // Port déjà pris sur le PC : signalé, puis repris dès qu'il se libère.
    let taken = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let mut s = Box::pin(tunnel(r, Tunnel { port: taken.local_addr().unwrap().port(), host: String::new(), dest: e.port }));
    assert!(matches!(s.next().await, Some(TunnelState::Error(m)) if m.contains("déjà utilisé")));
    drop(taken);
    let next = tokio::time::timeout(Duration::from_secs(5), async { while s.next().await != Some(TunnelState::Open) {} }).await;
    assert!(next.is_ok(), "port libéré : le tunnel s'ouvre");
}

// ---------------------------------------------------------------- synchronisation

#[tokio::test]
async fn synchronisation_n_envoie_que_les_differences() {
    let Some(e) = env() else { return };
    let r = e.as_user().await;
    let dir = scratch(&r, "sync").await;
    let pc = local_dir("sync");
    std::fs::create_dir_all(pc.join("bin/vide")).unwrap();
    for (name, text) in [("bin/l'app", "v1"), ("conf.ini", "a=1"), ("lisez moi.txt", "bonjour")] {
        std::fs::write(pc.join(name), text).unwrap();
    }
    let none = Sudo { enabled: false, password: None };
    let compare = || async { remote::compare(r.clone(), pc.clone(), dir.clone(), none.clone()).await.unwrap() };

    let p = compare().await;
    assert_eq!((p.new_dirs.len(), p.changes.len(), p.same), (2, 3, 0), "première fois : tout");
    let m = ok(finish(remote::send_changes(r.clone(), p, none.clone())).await);
    assert!(m.contains("3 fichiers") && m.contains("MD5 vérifié"), "{m}");
    assert!(compare().await.is_empty(), "à jour");

    // Même taille mais contenu différent, un nouveau, un ancien resté sur la cible.
    std::fs::write(pc.join("conf.ini"), "a=2").unwrap();
    std::fs::write(pc.join("bin/neuf"), "n").unwrap();
    sh(&r, &format!("echo x > {dir}/journal.log; chmod 640 {dir}/conf.ini")).await;
    let p = compare().await;
    assert_eq!(p.changes.iter().map(|c| (c.rel.as_str(), c.new)).collect::<Vec<_>>(), [("bin/neuf", true), ("conf.ini", false)]);
    assert_eq!((p.same, p.extra), (2, 1));
    ok(finish(remote::send_changes(r.clone(), p, none.clone())).await);
    assert_eq!(sh(&r, &format!("cat {dir}/conf.ini")).await, "a=2");
    assert_eq!(sh(&r, &format!("cat {dir}/journal.log")).await, "x", "rien n'est supprimé");
    assert!(compare().await.is_empty());
    sh(&r, &format!("rm -rf {dir}")).await;
}

#[tokio::test]
async fn synchronisation_vers_un_dossier_root() {
    let Some(e) = env() else { return };
    let _g = ROOT_DIR_LOCK.lock().await;
    let r = e.as_admin().await;
    let pc = local_dir("sync-root");
    std::fs::create_dir_all(pc.join("sous")).unwrap();
    std::fs::write(pc.join("sous/neuf.conf"), "x=1").unwrap();
    // « v2 » est déjà posé par un autre test : il faut un contenu à part.
    std::fs::write(pc.join("run.sh"), "#!/bin/sh\necho sync\n").unwrap();
    let before = leftovers(&r).await;

    let none = Sudo { enabled: false, password: None };
    let p = remote::compare(r.clone(), pc.clone(), e.root_dir.clone(), none.clone()).await.unwrap();
    assert!(matches!(finish(remote::send_changes(r.clone(), p, none)).await, Transfer::Denied(_)), "sans sudo : refusé");

    let p = remote::compare(r.clone(), pc.clone(), e.root_dir.clone(), e.sudo()).await.unwrap();
    assert_eq!(p.changes.len(), 2);
    ok(finish(remote::send_changes(r.clone(), p, e.sudo())).await);
    let d = &e.root_dir;
    assert_eq!(sh(&r, &format!("stat -c '%U %a' {d}/run.sh")).await, "root 755", "droits et propriétaire gardés");
    assert_eq!(sh(&r, &format!("stat -c %U {d}/sous; stat -c %U {d}/sous/neuf.conf")).await, "root\nroot");
    let p = remote::compare(r.clone(), pc, e.root_dir.clone(), e.sudo()).await.unwrap();
    assert!(p.is_empty(), "à jour : {p:?}");
    assert_eq!(leftovers(&r).await, before, "/tmp nettoyé");
    // Remis comme avant pour les autres tests.
    let clean = format!("rm -rf {d}/sous; printf '#!/bin/sh\\necho v1\\n' > {d}/run.sh");
    r.write_cmd(&clean, d, &e.sudo()).await.unwrap();
}
