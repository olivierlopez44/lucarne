use super::*;
use super::{edit, files::click_select, keys::{Shortcut, key_spec, shortcut}, ops::sudo_for_parts};
use iced::keyboard::{Key, Modifiers, key::Named};
use lucarne::remote::{connect, trust_host};

#[allow(dead_code)]
#[path = "../remote/testutil.rs"]
mod testutil;

#[path = "manuel.rs"]
pub(crate) mod manuel;

/// Isole la configuration et le dossier personnel (`~/.ssh/known_hosts`) dans
/// un dossier temporaire : jamais ceux de l'utilisateur.
fn app() -> App {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let d = std::env::temp_dir().join(format!("lucarne-ui-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        // Sûr : fait une seule fois, avant toute lecture.
        unsafe {
            std::env::set_var("LUCARNE_CONFIG_DIR", &d);
            std::env::set_var("USERPROFILE", &d);
            std::env::set_var("HOME", &d);
        }
    });
    let mut a = App::with_store(Store::default());
    // Jamais le vrai ~/.ssh.
    a.ssh_dir = std::env::temp_dir().join(format!("lucarne-ui-{}", std::process::id())).join("ssh-vide");
    a
}

fn entries(names: &[&str]) -> Vec<Entry> {
    names.iter().map(|n| Entry { name: n.to_string(), size: 1, ..Default::default() }).collect()
}

fn add_session(a: &mut App, auth: AuthMethod, key: &str) -> u64 {
    let id = a.store.next_id();
    let mut s = Session::new(id);
    s.host = "10.0.0.1".into();
    s.auth = auth;
    s.key_path = key.into();
    a.store.sessions.push(s);
    id
}

/// Ajoute à l'onglet un transfert donné pour commencé ; rend son numéro.
fn running(f: &mut Files, work: Work) -> u64 {
    let mut j = Job::new(work);
    j.run = Some(transfers::Run::new(Task::<Msg>::none().abortable().1, false));
    f.jobs.push(j);
    f.jobs.last().unwrap().id
}

fn upload_of(dir: &str, paths: &[&str]) -> Work {
    Work::Upload { dir: dir.into(), paths: paths.iter().map(PathBuf::from).collect() }
}

fn download_of(name: &str) -> Work {
    Work::Download(vec![PendingDownload { name: name.into(), remote: format!("/opt/{name}"), local: format!("C:/x/{name}").into(), size: 3, is_dir: false }])
}

/// Transferts de l'onglet : libellé, et s'il est en cours.
fn jobs(f: &Files) -> Vec<(String, bool)> {
    f.jobs.iter().map(|j| (j.work.label(), j.run.is_some())).collect()
}

// ------------------------------------------------------------ sélection

#[test]
fn selection_clic_ctrl_maj() {
    let e = entries(&["a", "b", "c", "d", "e"]);
    let (mut sel, mut anchor) = (vec![], None);
    click_select(&mut sel, &mut anchor, &e, "b", Modifiers::empty());
    assert_eq!(sel, ["b"]);
    click_select(&mut sel, &mut anchor, &e, "d", Modifiers::CTRL);
    assert_eq!(sel, ["b", "d"], "Ctrl ajoute");
    click_select(&mut sel, &mut anchor, &e, "b", Modifiers::CTRL);
    assert_eq!(sel, ["d"], "Ctrl retire");
    // Comme l'Explorateur : le Ctrl+clic place l'ancre sur « b », même en le retirant.
    click_select(&mut sel, &mut anchor, &e, "a", Modifiers::SHIFT);
    assert_eq!(sel, ["a", "b"], "Maj : plage vers le haut depuis l'ancre");
    click_select(&mut sel, &mut anchor, &e, "e", Modifiers::SHIFT);
    assert_eq!(sel, ["b", "c", "d", "e"], "l'ancre ne bouge pas avec Maj");
    click_select(&mut sel, &mut anchor, &e, "c", Modifiers::empty());
    assert_eq!(sel, ["c"], "clic simple : un seul");
}

#[test]
fn selection_maj_sans_ancre() {
    let e = entries(&["a", "b"]);
    let (mut sel, mut anchor) = (vec![], None);
    click_select(&mut sel, &mut anchor, &e, "b", Modifiers::SHIFT);
    assert_eq!(sel, ["b"]);
}

#[test]
fn sudo_mot_de_passe_de_connexion_essaye_d_abord() {
    let mut s = Session::new(1);
    s.auth = AuthMethod::Password;
    let x = sudo_for_parts(&s, false, &None, "pw");
    assert!(!x.enabled);
    assert_eq!(x.password.as_deref(), Some("pw"));
    let x = sudo_for_parts(&s, true, &Some("autre".into()), "pw");
    assert!(x.enabled);
    assert_eq!(x.password.as_deref(), Some("autre"), "mot de passe sudo saisi prioritaire");
    s.auth = AuthMethod::Key;
    assert_eq!(sudo_for_parts(&s, false, &None, "").password, None, "clé : rien à essayer");
    s.use_sudo = true;
    assert!(sudo_for_parts(&s, false, &None, "").enabled, "option de session");
}

// ------------------------------------------------------------ fiche session

#[test]
fn creer_une_session() {
    let mut a = app();
    let _ = a.update(Msg::NewSession);
    let _ = a.update(Msg::Editor(Ed::Host("192.168.1.9".into())));
    let _ = a.update(Msg::Editor(Ed::Port("abc".into())));
    assert_eq!(a.editor.as_ref().unwrap().port, 22, "port non numérique ignoré");
    let _ = a.update(Msg::Editor(Ed::Port("".into())));
    let _ = a.update(Msg::Editor(Ed::Save));
    assert!(a.editor.is_some() && a.store.sessions.is_empty(), "port vide : pas d'enregistrement");
    let _ = a.update(Msg::Editor(Ed::Port("2200".into())));
    let _ = a.update(Msg::Editor(Ed::Group("  Labo  ".into())));
    let _ = a.update(Msg::Editor(Ed::UseSudo(true)));
    let _ = a.update(Msg::Editor(Ed::Save));
    assert!(a.editor.is_none());
    let s = &a.store.sessions[0];
    assert_eq!((s.port, s.group.as_str(), s.use_sudo), (2200, "Labo", true));
}

#[test]
fn modifier_puis_annuler() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::EditSession(id));
    let _ = a.update(Msg::Editor(Ed::Host("autre".into())));
    let _ = a.update(Msg::Editor(Ed::Cancel));
    assert_eq!(a.store.sessions[0].host, "10.0.0.1", "Annuler ne modifie rien");
}

#[test]
fn suppression_en_deux_clics_et_annulee_en_quittant() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::DeleteSession(id));
    assert_eq!(a.store.sessions.len(), 1, "premier clic : confirmation");
    let _ = a.update(Msg::HoverSession(None));
    assert_eq!(a.confirm_delete_session, None, "quitter la ligne annule");
    let _ = a.update(Msg::DeleteSession(id));
    let _ = a.update(Msg::DeleteSession(id));
    assert!(a.store.sessions.is_empty());
}

#[test]
fn favoris_groupes_compact() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::ToggleFavorite(id));
    assert!(a.store.sessions[0].favorite);
    let _ = a.update(Msg::ToggleGroup("Labo".into()));
    assert_eq!(a.store.layout.collapsed_groups, ["Labo"]);
    let _ = a.update(Msg::ToggleGroup("Labo".into()));
    assert!(a.store.layout.collapsed_groups.is_empty());
    let _ = a.update(Msg::ToggleCompact);
    assert!(a.store.layout.compact);
}

// ------------------------------------------------------------ onglets et connexion

#[test]
fn ouvrir_une_session() {
    let mut a = app();
    let sans_cle = add_session(&mut a, AuthMethod::Key, "");
    let pwd = add_session(&mut a, AuthMethod::Password, "");
    let _ = a.update(Msg::Connect(sans_cle));
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)), "clé non renseignée : erreur claire");
    let _ = a.update(Msg::Connect(pwd));
    assert!(matches!(a.tabs[1].files.conn, Conn::NeedSecret), "mot de passe : on le demande");
    assert_eq!(a.active, Some(1));
    let _ = a.update(Msg::Connect(sans_cle));
    assert_eq!(a.tabs.len(), 2, "session déjà ouverte : pas de doublon");
    assert_eq!(a.active, Some(0), "… on revient sur son onglet");
    let _ = a.update(Msg::CloseTab(0));
    assert_eq!((a.tabs.len(), a.active), (1, Some(0)));
    let _ = a.update(Msg::CloseTab(0));
    assert_eq!((a.tabs.len(), a.active), (0, None));
}

#[test]
fn reconnexion_echec_reseau_continue_mais_cle_changee_arrete() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    let tab = a.tabs[0].id;
    a.tabs[0].files.conn = Conn::Lost { attempts: 2, last_try: Instant::now(), in_flight: true, last_error: String::new() };
    let _ = a.update(Msg::Connected(tab, Err("Connexion refusée".to_string().into())));
    assert!(matches!(a.tabs[0].files.conn, Conn::Lost { in_flight: false, .. }), "on réessaiera");
    let kp = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[9; 32]);
    let key = russh::keys::PrivateKey::from(kp).public_key().clone();
    let _ = a.update(Msg::Connected(tab, Err(ConnectError::KeyChanged { host: "10.0.0.1".into(), port: 22, fingerprint: "SHA256:x".into(), key, line: 1 })));
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(ConnectError::KeyChanged { .. })), "reflash : on demande");
}

#[test]
fn selection_multiple_et_clic_sur_un_element_deja_selectionne() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    a.tabs[0].files.entries = entries(&["a", "b", "c"]);
    let _ = a.update(Msg::RowPress(Pane::Remote, "a".into()));
    let _ = a.update(Msg::MouseUp);
    let _ = a.update(Msg::Modifiers(Modifiers::SHIFT));
    let _ = a.update(Msg::RowPress(Pane::Remote, "c".into()));
    let _ = a.update(Msg::MouseUp);
    let _ = a.update(Msg::Modifiers(Modifiers::empty()));
    assert_eq!(a.tabs[0].files.selected, ["a", "b", "c"]);
    // Appui sur « b » : la sélection reste (pour pouvoir la glisser)…
    let _ = a.update(Msg::RowPress(Pane::Remote, "b".into()));
    assert_eq!(a.tabs[0].files.selected.len(), 3);
    assert_eq!(a.dnd.as_ref().unwrap().names, ["a", "b", "c"], "on glisserait les trois");
    // … et un simple clic sans glisser ne garde que lui.
    let _ = a.update(Msg::MouseUp);
    assert_eq!(a.tabs[0].files.selected, ["b"]);
}

#[test]
fn glisser_demarre_apres_quelques_pixels() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    a.tabs[0].files.entries = entries(&["a"]);
    let _ = a.update(Msg::RowPress(Pane::Remote, "a".into()));
    let _ = a.update(Msg::PressMove(Point::new(100.0, 100.0)));
    let _ = a.update(Msg::PressMove(Point::new(103.0, 101.0)));
    assert!(!a.dnd.as_ref().unwrap().active, "4 px : pas encore un glisser");
    let _ = a.update(Msg::PressMove(Point::new(110.0, 104.0)));
    assert!(a.dnd.as_ref().unwrap().active);
    let _ = a.update(Msg::HoverPane(Some(Pane::Remote)));
    let _ = a.update(Msg::MouseUp);
    assert!(a.dnd.is_none(), "déposé sur son propre panneau : rien");
}

#[test]
fn panneaux_bornes() {
    let mut a = app();
    let _ = a.update(Msg::DragStart(Split::Sidebar));
    let _ = a.update(Msg::DragMove(Point::new(5.0, 0.0)));
    assert_eq!(a.store.layout.sidebar_width, 200.0);
    let _ = a.update(Msg::DragMove(Point::new(9000.0, 0.0)));
    assert_eq!(a.store.layout.sidebar_width, 480.0);
    let _ = a.update(Msg::DragEnd);
    let _ = a.update(Msg::DragStart(Split::Local));
    let _ = a.update(Msg::DragMove(Point::new(0.0, 0.0)));
    assert_eq!(a.store.layout.local_height, a.window_size.height - 300.0, "le panneau cible garde de la place");
    let _ = a.update(Msg::DragEnd);
    assert!(a.drag.is_none());
}

// ------------------------------------------------------------ refus et sudo

#[tokio::test(flavor = "multi_thread")]
async fn envoi_refuse_attend_la_reponse_puis_repart() {
    let mut a = app();
    let tab = on_target(&mut a).await;
    let denied = || Transfer::Denied(Denied { dir: "/etc".into(), user: "admin".into(), owner: "root".into() });
    let f = &mut a.tabs[0].files;
    let first = running(f, upload_of("/etc", &["a"]));
    let second = running(f, upload_of("/etc", &["b"]));
    f.jobs.push(Job::new(upload_of("/etc", &["c"])));
    f.jobs.push(Job::new(upload_of("/tmp", &["d"])));
    let _ = a.update(Msg::Transfer(tab, first, denied()));
    let _ = a.update(Msg::Transfer(tab, second, denied()));
    let f = &a.tabs[0].files;
    assert!(matches!(&f.denied, Some((d, Pending::Job(id))) if *id == first && d.owner == "root"), "une seule question");
    assert!(jobs(f).iter().all(|(_, on)| !on) && f.jobs.len() == 4, "tous attendent la réponse : {:?}", jobs(f));

    // Accepté : tout repart, dans l'ordre et trois à la fois.
    let _ = a.update(Msg::SudoOnce);
    assert_eq!(jobs(&a.tabs[0].files), [("↑ a", true), ("↑ b", true), ("↑ c", true), ("↑ d", false)].map(|(l, on)| (l.to_string(), on)));

    // Refusé : ce qui allait dans ce dossier est abandonné, le reste part.
    a.tabs[0].sudo_now = false;
    for j in &mut a.tabs[0].files.jobs {
        j.run = None;
    }
    let job = &mut a.tabs[0].files.jobs[0];
    job.run = Some(transfers::Run::new(Task::<Msg>::none().abortable().1, false));
    let _ = a.update(Msg::Transfer(tab, first, denied()));
    let _ = a.update(Msg::DeniedCancel);
    assert_eq!(jobs(&a.tabs[0].files), [("↑ d".to_string(), true)]);
}

/// sudo accepté pendant qu'un autre transfert courait sans : lui aussi repart,
/// sans reposer la question.
#[tokio::test(flavor = "multi_thread")]
async fn refus_apres_sudo_accepte_repart_tout_seul() {
    let mut a = app();
    let tab = on_target(&mut a).await;
    let job = running(&mut a.tabs[0].files, upload_of("/etc", &["a"]));
    a.tabs[0].sudo_now = true;
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Denied(Denied { dir: "/etc".into(), user: "u".into(), owner: "root".into() })));
    assert!(a.tabs[0].files.denied.is_none());
    assert_eq!(jobs(&a.tabs[0].files), [("↑ a".to_string(), true)]);
}

#[test]
fn toujours_sudo_est_enregistre() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    let d = Denied { dir: "/etc".into(), user: "admin".into(), owner: "root".into() };
    a.tabs[0].files.denied = Some((d.clone(), Pending::Mkdir("/etc/x".into())));
    let _ = a.update(Msg::SudoOnce);
    assert!(a.tabs[0].sudo_now && !a.store.sessions[0].use_sudo, "une fois : pas enregistré");
    a.tabs[0].files.denied = Some((d, Pending::Mkdir("/etc/x".into())));
    let _ = a.update(Msg::SudoAlways);
    assert!(a.store.sessions[0].use_sudo && a.tabs[0].session.use_sudo, "toujours : enregistré");
}

#[test]
fn mot_de_passe_sudo_saisi_puis_garde() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    a.tabs[0].files.sudo_ask = Some(Pending::Remove(vec!["/etc/x".into()]));
    let _ = a.update(Msg::SudoInput("secret".into()));
    let _ = a.update(Msg::SudoSubmit);
    assert_eq!(a.tabs[0].sudo_pw.as_deref(), Some("secret"));
    assert!(a.tabs[0].files.sudo_input.is_empty(), "champ vidé");
    assert!(a.tabs[0].files.sudo_ask.is_none());
}

// ------------------------------------------------------------ raccourcis

fn key(c: &str) -> iced::keyboard::Key {
    iced::keyboard::Key::Character(c.into())
}

#[test]
fn raccourcis_hors_et_dans_le_terminal() {
    use iced::keyboard::Key;
    use iced::keyboard::key::Named;
    let ctrl = Modifiers::CTRL;
    let cs = Modifiers::CTRL | Modifiers::SHIFT;
    // Hors terminal / champ : raccourcis courts.
    assert_eq!(shortcut(&key("t"), ctrl, false), Some(Shortcut::NewSession));
    assert_eq!(shortcut(&key("w"), ctrl, false), Some(Shortcut::CloseTab));
    assert_eq!(shortcut(&Key::Named(Named::F2), Modifiers::empty(), false), Some(Shortcut::Rename));
    assert_eq!(shortcut(&Key::Named(Named::Delete), Modifiers::empty(), false), Some(Shortcut::Delete));
    assert_eq!(shortcut(&key("a"), ctrl, false), Some(Shortcut::SelectAll));
    // Dans le terminal (touche prise) : Ctrl+W et Suppr restent au shell…
    assert_eq!(shortcut(&key("w"), ctrl, true), None);
    assert_eq!(shortcut(&Key::Named(Named::Delete), Modifiers::empty(), true), None);
    assert_eq!(shortcut(&key("a"), ctrl, true), None);
    // … mais les variantes avec Maj marchent partout.
    assert_eq!(shortcut(&key("W"), cs, true), Some(Shortcut::CloseTab));
    assert_eq!(shortcut(&key("T"), cs, true), Some(Shortcut::NewSession));
    assert_eq!(shortcut(&Key::Named(Named::Tab), ctrl, true), Some(Shortcut::NextTab));
    assert_eq!(shortcut(&Key::Named(Named::Tab), cs, true), Some(Shortcut::PrevTab));
    // Zoom, y compris Ctrl+0 en AZERTY (« à »).
    assert_eq!(shortcut(&key("+"), cs, true), Some(Shortcut::ZoomIn));
    assert_eq!(shortcut(&key("à"), ctrl, false), Some(Shortcut::ZoomReset));
    assert_eq!(shortcut(&key("x"), Modifiers::empty(), false), None);
    // Tab : champ suivant dans la fiche ; dans le terminal il reste au shell (complétion).
    assert_eq!(shortcut(&Key::Named(Named::Tab), Modifiers::empty(), false), Some(Shortcut::FocusNext));
    assert_eq!(shortcut(&Key::Named(Named::Tab), Modifiers::SHIFT, false), Some(Shortcut::FocusPrev));
    assert_eq!(shortcut(&Key::Named(Named::Tab), Modifiers::empty(), true), None);
}

#[test]
fn ctrl_a_puis_suppr_demande_confirmation() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    a.tabs[0].files.entries = entries(&["a", "b"]);
    let _ = a.update(Msg::RowPress(Pane::Remote, "a".into()));
    let _ = a.update(Msg::MouseUp);
    let _ = a.on_shortcut(Shortcut::SelectAll);
    assert_eq!(a.tabs[0].files.selected, ["a", "b"]);
    let _ = a.on_shortcut(Shortcut::Delete);
    assert!(a.tabs[0].files.confirm_delete, "Suppr ne supprime pas directement");
    let _ = a.on_shortcut(Shortcut::Escape);
    assert!(!a.tabs[0].files.confirm_delete);
}

#[test]
fn suppr_et_f2_ne_visent_jamais_la_cible_depuis_le_pc() {
    let mut a = app();
    for _ in 0..2 {
        let id = add_session(&mut a, AuthMethod::Password, "");
        let _ = a.update(Msg::Connect(id));
        let f = &mut a.tabs.last_mut().unwrap().files;
        f.entries = entries(&["cible"]);
        f.local_entries = entries(&["pc"]);
        let _ = a.update(Msg::RowPress(Pane::Remote, "cible".into()));
    }
    // Onglet 2 : fichier du PC cliqué après celui de la cible.
    let _ = a.update(Msg::RowPress(Pane::Local, "pc".into()));
    let _ = a.on_shortcut(Shortcut::Delete);
    let _ = a.on_shortcut(Shortcut::Rename);
    let f = &a.tabs[1].files;
    assert!(!f.confirm_delete && f.rename.is_none());
    assert!(a.toasts.last().unwrap().text.contains("Explorateur"));
    // Chaque onglet a son dernier panneau : l'autre vise toujours la cible.
    let _ = a.update(Msg::SelectTab(0));
    let _ = a.on_shortcut(Shortcut::Delete);
    assert!(a.tabs[0].files.confirm_delete);
    let _ = a.update(Msg::SelectTab(1));
    let _ = a.on_shortcut(Shortcut::Delete);
    assert!(!a.tabs[1].files.confirm_delete);
    let _ = a.update(Msg::RowPress(Pane::Remote, "cible".into()));
    let _ = a.on_shortcut(Shortcut::Delete);
    assert!(a.tabs[1].files.confirm_delete);
}

#[test]
fn onglet_suivant_en_boucle() {
    let mut a = app();
    for _ in 0..3 {
        let id = add_session(&mut a, AuthMethod::Password, "");
        let _ = a.update(Msg::Connect(id));
    }
    assert_eq!(a.active, Some(2));
    let _ = a.on_shortcut(Shortcut::NextTab);
    assert_eq!(a.active, Some(0));
    let _ = a.on_shortcut(Shortcut::PrevTab);
    assert_eq!(a.active, Some(2));
}

#[test]
fn zoom_borne_et_reinitialise() {
    let mut a = app();
    for _ in 0..20 {
        let _ = a.on_shortcut(Shortcut::ZoomIn);
    }
    assert_eq!(a.store.prefs.ui_scale, 1.8);
    let _ = a.on_shortcut(Shortcut::ZoomReset);
    assert_eq!(a.store.prefs.ui_scale, 1.0);
    let _ = a.update(Msg::PrefTermFont(50.0));
    assert_eq!(a.store.prefs.term_font, 24.0);
}

// ------------------------------------------------------------ notifications, tri, menus

#[test]
fn message_d_etat_devient_notification_sans_doublon() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    let tab = a.tabs[0].id;
    let job = running(&mut a.tabs[0].files, upload_of("/opt", &["a"]));
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Finished(Err("disque plein".into()))));
    assert_eq!(a.toasts.len(), 1);
    assert!(a.toasts[0].error && a.toasts[0].text.contains("disque plein"));
    let _ = a.update(Msg::Noop);
    assert_eq!(a.toasts.len(), 1, "état inchangé : pas de nouvelle notification");
    let tid = a.toasts[0].id;
    let _ = a.update(Msg::ToastClose(tid));
    assert!(a.toasts.is_empty());
}

#[test]
fn tri_par_colonne() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    a.tabs[0].files.entries = vec![
        Entry { name: "petit".into(), size: 1, mtime: Some(30), ..Default::default() },
        Entry { name: "gros".into(), size: 900, mtime: Some(10), ..Default::default() },
        Entry { name: "moyen".into(), size: 50, mtime: Some(20), ..Default::default() },
    ];
    let names = |a: &App| a.tabs[0].files.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    let _ = a.update(Msg::SortBy(Pane::Remote, remote::SortKey::Size));
    assert_eq!(names(&a), ["gros", "moyen", "petit"], "taille : plus gros d'abord");
    let _ = a.update(Msg::SortBy(Pane::Remote, remote::SortKey::Size));
    assert_eq!(names(&a), ["petit", "moyen", "gros"], "second clic : inverse");
    let _ = a.update(Msg::SortBy(Pane::Remote, remote::SortKey::Date));
    assert_eq!(names(&a), ["petit", "moyen", "gros"], "date : plus récent d'abord");
    let _ = a.update(Msg::SortBy(Pane::Remote, remote::SortKey::Name));
    assert_eq!(names(&a), ["gros", "moyen", "petit"]);
    assert_eq!(a.store.layout.remote_sort, remote::SortKey::Name);
}

#[test]
fn clic_droit_selectionne_et_droits_preremplis() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    a.tabs[0].files.entries = vec![
        Entry { name: "run.sh".into(), mode: Some(0o750), ..Default::default() },
        Entry { name: "b".into(), ..Default::default() },
    ];
    *CURSOR.lock().unwrap() = Point::new(40.0, 80.0);
    let _ = a.update(Msg::FileMenuOpen(Pane::Remote, "run.sh".into()));
    assert_eq!(a.tabs[0].files.selected, ["run.sh"]);
    assert_eq!(a.file_menu.map(|m| (m.pane, m.at)), Some((Pane::Remote, Point::new(40.0, 80.0))));
    let _ = a.update(Msg::ChmodStart);
    assert!(a.file_menu.is_none(), "une action ferme le menu");
    assert_eq!(a.tabs[0].files.chmod.as_deref(), Some("750"));
    let _ = a.update(Msg::ChmodInput("7x7".into()));
    let _ = a.update(Msg::ChmodOk);
    assert!(a.tabs[0].files.status.starts_with("Erreur"), "droits invalides refusés");
}

#[test]
fn theme_clair_et_sombre() {
    let mut a = app();
    let _ = a.update(Msg::ToggleTheme);
    // (la palette globale est partagée entre tests parallèles : on vérifie la préférence)
    assert!(a.store.prefs.light);
    let _ = a.update(Msg::ToggleTheme);
    assert!(!a.store.prefs.light);
}

// ------------------------------------------------------------ plusieurs cibles, journal

#[test]
fn ouvrir_un_groupe() {
    let mut a = app();
    for g in ["Banc", "Banc", "Labo"] {
        let id = add_session(&mut a, AuthMethod::Password, "");
        a.store.sessions.last_mut().unwrap().group = g.into();
        let _ = id;
    }
    let _ = a.update(Msg::OpenGroup("Banc".into()));
    assert_eq!(a.tabs.len(), 2);
    let _ = a.update(Msg::OpenGroup("Banc".into()));
    assert_eq!(a.tabs.len(), 2, "déjà ouverts : pas de doublons");
}

#[test]
fn diffusion_choix_des_onglets() {
    let mut a = app();
    for _ in 0..2 {
        let id = add_session(&mut a, AuthMethod::Password, "");
        let _ = a.update(Msg::Connect(id));
    }
    let _ = a.update(Msg::ToggleBroadcast);
    assert!(a.broadcast);
    let t0 = a.tabs[0].id;
    let _ = a.update(Msg::BroadcastInclude(t0));
    assert!(!a.tabs[0].broadcast_on && a.tabs[1].broadcast_on);
    let _ = a.update(Msg::BroadcastLine("uptime".into()));
    let _ = a.update(Msg::BroadcastSend);
    assert!(a.broadcast_line.is_empty());
    assert!(a.toasts.last().unwrap().text.contains("0 cible"), "aucune cible connectée ici");
}

#[test]
fn journal_demarre_et_s_arrete() {
    let mut a = app();
    let dir = std::env::temp_dir().join(format!("lucarne-logs-{}", std::process::id()));
    a.store.prefs.log_dir = dir.display().to_string();
    let id = add_session(&mut a, AuthMethod::Password, "");
    a.store.sessions[0].name = "Banc / 2".into();
    let _ = a.update(Msg::Connect(id));
    let _ = a.update(Msg::ToggleLog);
    let path = a.tabs[0].log_path.clone().expect("journal démarré");
    assert!(path.starts_with(dir.join("Banc _ 2")), "un dossier par session, nom sûr : {path:?}");
    a.tabs[0].log.lock().unwrap().as_mut().unwrap().feed(b"\x1b[32mhello\x1b[0m\r\n", "T").unwrap();
    let _ = a.update(Msg::ToggleLog);
    assert!(a.tabs[0].log_path.is_none());
    // Arrêté par une erreur d'écriture : on le dit.
    let _ = a.update(Msg::ToggleLog);
    *a.tabs[0].log.lock().unwrap() = None;
    let _ = a.update(Msg::Tick);
    assert!(a.tabs[0].log_path.is_none() && a.tabs[0].files.status.contains("journal arrêté"));
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("début du journal") && text.contains("[T] hello") && text.contains("fin du journal"), "{text}");
}


// ------------------------------------------------------------ sessions multiples, performances

#[test]
fn deuxieme_onglet_sur_la_meme_session() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Password, "");
    let _ = a.update(Msg::Connect(id));
    let _ = a.update(Msg::Connect(id));
    assert_eq!(a.tabs.len(), 1, "clic simple : on revient à l'onglet");
    let _ = a.update(Msg::ConnectNew(id));
    assert_eq!(a.tabs.len(), 2);
    assert_eq!(a.active, Some(1));
    a.modifiers = Modifiers::CTRL;
    let _ = a.update(Msg::Connect(id));
    assert_eq!(a.tabs.len(), 3, "Ctrl+clic ouvre aussi un onglet de plus");
    assert_eq!(crate::view::tab_label(&a.tabs, 0), a.tabs[0].session.label());
    assert!(crate::view::tab_label(&a.tabs, 2).ends_with("(3)"));
    assert_ne!(a.tabs[1].id, a.tabs[2].id);
}

#[test]
fn dupliquer_une_session() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "~/.ssh/k");
    {
        let s = &mut a.store.sessions[0];
        s.name = "Banc".into();
        s.favorite = true;
        s.group = "Labo".into();
        s.last_dir = "/opt/app".into();
    }
    let _ = a.update(Msg::DuplicateSession(id));
    let e = a.editor.clone().expect("fiche de la copie");
    assert_ne!(e.id, id);
    assert_eq!(e.name, "Banc (copie)");
    assert_eq!((e.host.as_str(), e.group.as_str(), e.key_path.as_str()), ("10.0.0.1", "Labo", "~/.ssh/k"));
    assert!(!e.favorite && e.last_dir.is_empty());
    assert_eq!(a.store.sessions.len(), 1, "rien d'enregistré avant « Enregistrer »");
    let _ = a.update(Msg::Editor(Ed::Save));
    assert_eq!(a.store.sessions.len(), 2);
}

#[test]
fn releve_de_performances_route_vers_le_bon_onglet() {
    let mut a = app();
    for _ in 0..2 {
        let id = add_session(&mut a, AuthMethod::Password, "");
        let _ = a.update(Msg::Connect(id));
    }
    let t0 = a.tabs[0].id;
    a.tabs[0].mon.busy = true;
    let out = String::from_utf8(
        std::process::Command::new("sh").arg("-c").arg(lucarne::monitor::script(false)).output().unwrap().stdout,
    )
    .unwrap();
    let _ = a.update(Msg::MonSample(t0, Ok(out)));
    assert!(!a.tabs[0].mon.busy);
    assert!(a.tabs[0].mon.stats.is_some());
    assert!(a.tabs[1].mon.stats.is_none());
    let _ = a.update(Msg::MonSample(t0, Err("coupé".into())));
    assert!(a.tabs[0].mon.stats.is_some(), "on garde le dernier relevé");
    assert_eq!(a.tabs[0].mon.error.as_deref(), Some("coupé"));
    // Onglet fermé entre-temps : ignoré sans paniquer.
    let _ = a.update(Msg::MonSample(9999, Ok(String::new())));
    let _ = a.update(Msg::MonSort(lucarne::monitor::ProcSort::Mem));
    assert_eq!(a.tabs[1].mon.sort, lucarne::monitor::ProcSort::Mem, "tri sur l'onglet actif");
}

#[test]
fn detail_et_preference_des_performances() {
    let mut a = app();
    assert!(a.store.prefs.monitor, "activé par défaut");
    let _ = a.update(Msg::MonOpen(true));
    assert!(a.mon_open);
    let _ = a.update(Msg::PrefMonitor(false));
    assert!(!a.store.prefs.monitor && !a.mon_open);
    // Pas d'onglet connecté : le relevé ne lance rien.
    let _ = a.update(Msg::MonTick);
    let _ = a.update(Msg::TermScrollTo(10));
}


// ------------------------------------------------------------ commandes favorites

fn snippet(a: &mut App, name: &str, cmd: &str, abbrev: &str, key: &str) -> u64 {
    let _ = a.update(Msg::NewSnippet);
    let _ = a.update(Msg::SnippetEdit(SnippetEd::Name(name.into())));
    let f = a.snippet_form.as_mut().unwrap();
    f.content = iced::widget::text_editor::Content::with_text(cmd);
    f.s.key = key.into();
    let _ = a.update(Msg::SnippetEdit(SnippetEd::Abbrev(abbrev.into())));
    let _ = a.update(Msg::SnippetEdit(SnippetEd::Save));
    a.snippet_form.as_ref().unwrap().s.id
}

#[test]
fn creer_modifier_supprimer_une_commande() {
    let mut a = app();
    let id = snippet(&mut a, "Statut", "systemctl status app\n", " st ", "f9");
    assert_eq!(a.store.snippets.len(), 1);
    let s = &a.store.snippets[0];
    assert_eq!((s.command.as_str(), s.abbrev.as_str(), s.key.as_str()), ("systemctl status app", "st", "F9"), "nettoyé et normalisé");
    // Deuxième commande avec la même abréviation : refusée, rien d'enregistré.
    snippet(&mut a, "Autre", "uptime", "st", "");
    assert_eq!(a.store.snippets.len(), 1);
    assert!(a.snippet_form.as_ref().unwrap().error.as_deref().unwrap().contains("déjà"));
    // Suppression en deux clics.
    let _ = a.update(Msg::OpenSnippets(Some(id)));
    let _ = a.update(Msg::SnippetEdit(SnippetEd::Delete));
    assert_eq!(a.store.snippets.len(), 1);
    let _ = a.update(Msg::SnippetEdit(SnippetEd::Delete));
    assert!(a.store.snippets.is_empty());
}

#[test]
fn capture_d_un_raccourci() {
    use iced::keyboard::{Key, key::Named};
    let mut a = app();
    let _ = a.update(Msg::NewSnippet);
    let _ = a.update(Msg::SnippetEdit(SnippetEd::Capture));
    assert!(a.snippet_form.as_ref().unwrap().capturing);
    // Lettre seule : refusée, on reste en capture.
    let _ = a.update(Msg::Key(Key::Character("r".into()), Modifiers::empty(), true));
    let f = a.snippet_form.as_ref().unwrap();
    assert!(f.capturing && f.error.is_some() && f.s.key.is_empty());
    let _ = a.update(Msg::Key(Key::Named(Named::F5), Modifiers::SHIFT, true));
    let f = a.snippet_form.as_ref().unwrap();
    assert!(!f.capturing && f.error.is_none());
    assert_eq!(f.s.key, "Maj+F5");
    let _ = a.update(Msg::SnippetEdit(SnippetEd::Capture));
    let _ = a.update(Msg::Key(Key::Named(Named::Escape), Modifiers::empty(), false));
    assert!(!a.snippet_form.as_ref().unwrap().capturing, "Échap annule");
    assert_eq!(a.snippet_form.as_ref().unwrap().s.key, "Maj+F5", "sans rien changer");
}

#[test]
fn raccourci_lance_la_commande_avec_confirmation_si_dangereuse() {
    use iced::keyboard::{Key, key::Named};
    let mut a = app();
    let sid = add_session(&mut a, AuthMethod::Password, "");
    let _ = a.update(Msg::Connect(sid));
    let id = snippet(&mut a, "Arrêt", "shutdown -h now", "toto", "F9");
    let _ = a.on_shortcut(Shortcut::Escape);
    assert!(!a.snippets_open);
    let _ = a.update(Msg::Key(Key::Named(Named::F9), Modifiers::empty(), false));
    assert_eq!(a.snippet_confirm, Some((id, 0)), "shutdown : confirmation d'office");
    let _ = a.update(Msg::SnippetConfirm(false));
    assert_eq!(a.snippet_confirm, None);
    // Commande sans danger : envoyée directement (ici pas de terminal → message d'erreur).
    let id2 = snippet(&mut a, "Uptime", "uptime", "", "Alt+U");
    let _ = a.on_shortcut(Shortcut::Escape);
    let _ = a.update(Msg::Key(Key::Character("u".into()), Modifiers::ALT, false));
    assert_eq!(a.snippet_confirm, None);
    assert!(a.toasts.last().unwrap().text.contains("pas de terminal"));
    let _ = id2;
    // Pendant l'écran des commandes, les raccourcis ne lancent rien.
    let _ = a.update(Msg::OpenSnippets(None));
    let _ = a.update(Msg::Key(Key::Named(Named::F9), Modifiers::empty(), false));
    assert_eq!(a.snippet_confirm, None);
}

#[test]
fn touches_reservees_au_terminal() {
    use iced::keyboard::key::Named;
    use iced_term::bindings::InputKind;
    let mut a = app();
    let s1 = add_session(&mut a, AuthMethod::Password, "");
    snippet(&mut a, "A", "uptime", "", "F9");
    snippet(&mut a, "B", "df -h", "", "Ctrl+Maj+K");
    a.snippet_form.as_mut().unwrap().s.scope = lucarne::snippets::Scope::Session(s1 + 1000);
    let _ = a.update(Msg::SnippetEdit(SnippetEd::Save));
    let sess = a.store.sessions[0].clone();
    let keys = pass_keys(&a.store.snippets, &sess);
    assert_eq!(keys, vec![(InputKind::KeyCode(Named::F9), Modifiers::empty())], "B est pour une autre session");
    assert_eq!(
        key_spec(&iced::keyboard::Key::Character("K".into()), Modifiers::CTRL | Modifiers::SHIFT).unwrap().to_string(),
        "Ctrl+Maj+K"
    );
}

// ------------------------------------------------------------ dossiers, débit, terminal local

#[test]
fn recuperer_des_dossiers_demande_avant_de_fusionner() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    let pc = std::env::temp_dir().join(format!("lucarne-ui-dl-{}", std::process::id()));
    std::fs::create_dir_all(pc.join("projet")).unwrap();
    let f = &mut a.tabs[0].files;
    f.local_dir = pc;
    f.entries = ["projet", "neuf"].iter().map(|n| Entry { name: n.to_string(), is_dir: true, ..Default::default() }).collect();
    let _ = a.update(Msg::DownloadInto(vec!["projet".into(), "neuf".into()]));
    let o = a.tabs[0].files.overwrite.as_ref().expect("confirmation avant de fusionner dans un dossier existant");
    assert_eq!(o.conflicts, vec!["projet"]);
    assert!(o.all.len() == 2 && o.all.iter().all(|p| p.is_dir));
}

#[test]
fn debit_suivi_par_transfert() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    let tab = a.tabs[0].id;
    let one = running(&mut a.tabs[0].files, download_of("projet"));
    let two = running(&mut a.tabs[0].files, upload_of("/opt", &["b"]));
    let _ = a.update(Msg::Transfer(tab, one, Transfer::Progress { done: 1000, total: 4000 }));
    let _ = a.update(Msg::Transfer(tab, two, Transfer::Progress { done: 10, total: 100 }));
    let progress = |a: &App| a.tabs[0].files.jobs.iter().map(|j| j.run.as_ref().unwrap().progress).collect::<Vec<_>>();
    assert_eq!(progress(&a), [0.25, 0.1], "chacun le sien");
    // Compteur qui recule (fichier repris à zéro) : accepté.
    let _ = a.update(Msg::Transfer(tab, one, Transfer::Progress { done: 400, total: 4000 }));
    assert_eq!(progress(&a), [0.1, 0.1]);
    let _ = a.update(Msg::Transfer(tab, two, Transfer::Finished(Ok("b envoyé".into()))));
    let f = &a.tabs[0].files;
    assert_eq!(f.status, "b envoyé", "trop court pour afficher une vitesse moyenne");
    assert_eq!(jobs(f), [("↓ projet".to_string(), true)], "l'autre continue");
}

#[test]
fn terminal_local_sans_connexion() {
    let mut a = app();
    let _ = a.update(Msg::OpenLocalTerm);
    let t = &a.tabs[0];
    assert!(t.local && t.term.is_some(), "shell local lancé : {}", t.files.status);
    assert!(!t.session.host.is_empty(), "nom du shell affiché");
    assert!(!t.broadcast_on, "hors diffusion");
    let _ = a.update(Msg::ToggleLog);
    assert!(a.tabs[0].log_path.is_none(), "pas de journal pour le terminal local");
    let _ = a.on_shortcut(Shortcut::LocalTerminal);
    assert_eq!(a.tabs.len(), 2);
    assert_eq!(crate::view::tab_label(&a.tabs, 1), "Ce PC (2)");
    let _ = a.update(Msg::Tick);
    assert!(matches!(a.tabs[0].files.conn, Conn::NeedSecret), "jamais de reconnexion");
    let _ = a.update(Msg::CloseTab(1));
    let _ = a.update(Msg::CloseTab(0));
    assert!(a.tabs.is_empty());
}

#[test]
fn ctrl_maj_l_reserve() {
    let m = Modifiers::CTRL | Modifiers::SHIFT;
    assert_eq!(shortcut(&key("L"), m, true), Some(Shortcut::LocalTerminal), "marche aussi depuis le terminal");
}

#[test]
fn vue_construite_dans_les_nouveaux_etats() {
    let mut a = app();
    let _ = a.view();
    let _ = a.update(Msg::OpenLocalTerm);
    let _ = a.view();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    let tab = a.tabs[1].id;
    let job = running(&mut a.tabs[1].files, download_of("un dossier au nom vraiment très très long"));
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Progress { done: 1, total: 10 }));
    let _ = a.view();
    a.tabs[1].files.jobs.push(Job::new(upload_of("/opt", &["C:/x/a", "C:/x/b"])));
    let _ = a.view();
    let _ = a.update(Msg::ToggleBroadcast);
    let _ = a.view();
    let _ = a.update(Msg::OpenPrefs);
    let _ = a.view();
}

// ------------------------------------------------------------ envoi par lot

#[test]
fn envoi_par_lot_une_ligne_d_historique_par_fichier() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    let tab = a.tabs[0].id;
    let f = &mut a.tabs[0].files;
    f.cwd = "/ailleurs".into(); // on a navigué pendant l'envoi
    let job = running(f, upload_of("/opt/app", &["C:/x/a.txt", "C:/x/b.txt"]));
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Hashed("C:/x/a.txt".into(), "0123".into())));
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Finished(Ok("2 fichiers envoyés".into()))));
    let find = |n: &str| a.history.iter().find(|h| h.name == n).expect(n);
    assert_eq!((find("a.txt").remote_path.as_str(), find("a.txt").md5.as_deref()), ("/opt/app/a.txt", Some("0123")));
    assert_eq!((find("b.txt").remote_path.as_str(), find("b.txt").md5.as_deref()), ("/opt/app/b.txt", None));
    assert!(a.tabs[0].files.jobs.is_empty());

    // Lot interrompu : ce qui est déjà en place n'est pas donné pour perdu.
    let job = running(&mut a.tabs[0].files, upload_of("/opt/app", &["C:/x/c.txt", "C:/x/d.txt"]));
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Hashed("C:/x/c.txt".into(), "4567".into())));
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Finished(Err("d.txt : No space left on device".into()))));
    let ok = |n: &str| a.history.iter().find(|h| h.name == n).expect(n).ok;
    assert_eq!((ok("c.txt"), ok("d.txt")), (true, false));
    assert!(a.tabs[0].files.status.ends_with("No space left on device · 1 envoyé(s) sur 2"), "{}", a.tabs[0].files.status);
}

// ------------------------------------------------------------ conflits d'édition

fn with_edit(a: &mut App, base: &str) -> (u64, PathBuf) {
    let id = add_session(a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    let local = PathBuf::from("C:/tmp/lucarne/edit/1/config.ini");
    a.tabs[0].files.edits.push(RemoteEdit {
        remote_path: "/etc/config.ini".into(),
        local: local.clone(),
        stamp: None,
        unsent: false,
        abandon: false,
        uploading: true,
        saves: 0,
        base_md5: Some(base.into()),
        sent_md5: None,
        conflict: None,
    });
    (a.tabs[0].id, local)
}

#[test]
fn fichier_change_sur_la_cible_rien_n_est_envoye() {
    let mut a = app();
    let (tab, local) = with_edit(&mut a, "aaaa");
    let _ = a.update(Msg::EditChecked(tab, local.clone(), Some("bbbb".into())));
    let f = &a.tabs[0].files;
    assert_eq!(f.edits[0].conflict.as_deref(), Some("bbbb"));
    assert!(!f.edits[0].uploading);
    assert!(f.status.contains("a changé sur la cible"), "{}", f.status);
    // Tant que le conflit n'est pas réglé, les enregistrements ne partent pas.
    assert!(poll_edits(&mut a.tabs[0]).is_empty());
    let _ = a.update(Msg::EditConflict(local, EditChoice::Later));
    assert!(a.tabs[0].files.edits[0].conflict.is_none());
}

#[test]
fn meme_version_ou_md5_inconnu_pas_de_conflit() {
    let mut a = app();
    let (tab, local) = with_edit(&mut a, "aaaa");
    let _ = a.update(Msg::EditChecked(tab, local.clone(), Some("aaaa".into())));
    assert!(a.tabs[0].files.edits[0].conflict.is_none());
    let _ = a.update(Msg::EditChecked(tab, local, None));
    assert!(a.tabs[0].files.edits[0].conflict.is_none());
}

#[test]
fn leur_version_devient_la_reference() {
    let mut a = app();
    let (tab, local) = with_edit(&mut a, "aaaa");
    a.tabs[0].files.edits[0].conflict = Some("bbbb".into());
    let theirs = edit::theirs_path(&local);
    assert_eq!(theirs.file_name().unwrap(), "config.cible.ini");
    let _ = a.update(Msg::EditTheirs(tab, local, theirs, "bbbb".into(), Ok(())));
    let e = &a.tabs[0].files.edits[0];
    assert_eq!((e.base_md5.as_deref(), e.conflict.is_none()), (Some("bbbb"), true));
    assert!(a.tabs[0].files.status.contains("config.cible.ini"));
}

#[test]
fn nom_de_leur_version() {
    assert_eq!(edit::theirs_path(std::path::Path::new("/t/Makefile")), PathBuf::from("/t/Makefile.cible"));
    assert_eq!(edit::theirs_path(std::path::Path::new("/t/a.tar.gz")), PathBuf::from("/t/a.tar.cible.gz"));
}

// ------------------------------------------------------------ suivi du terminal

#[test]
fn dossier_du_shell_retenu() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    let tab = a.tabs[0].id;
    let _ = a.update(Msg::ShellCwd(tab, true, Some("/root".into())));
    assert_eq!(a.tabs[0].shell_cwd.as_deref(), Some("/root"));
    let _ = a.update(Msg::ShellCwd(tab, false, None));
    assert_eq!(a.tabs[0].shell_cwd.as_deref(), Some("/root"), "relevé raté : on garde le dernier");
    let _ = a.update(Msg::ShellCwd(tab, false, Some("/tmp".into())));
    assert_eq!(a.tabs[0].shell_cwd.as_deref(), Some("/tmp"));
}

#[test]
fn option_suivre_le_terminal_appliquee_aux_onglets_ouverts() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    assert!(!a.tabs[0].session.follow_cd, "désactivé par défaut");
    let _ = a.update(Msg::EditSession(id));
    let _ = a.update(Msg::Editor(Ed::FollowCd(true)));
    let _ = a.update(Msg::Editor(Ed::Save));
    assert!(a.store.sessions[0].follow_cd && a.tabs[0].session.follow_cd);
}

// ------------------------------------------------------------ relais (ProxyJump)

#[test]
fn relais_choisi_dans_la_fiche_puis_protege() {
    let mut a = app();
    let relay = add_session(&mut a, AuthMethod::Password, "");
    let id = add_session(&mut a, AuthMethod::Key, "k");
    let _ = a.update(Msg::EditSession(id));
    let _ = a.update(Msg::Editor(Ed::Jump(Some(relay))));
    let _ = a.view();
    let _ = a.update(Msg::Editor(Ed::Save));
    // Le relais demande un mot de passe : on n'essaie pas sans lui.
    let _ = a.update(Msg::Connect(id));
    assert!(matches!(a.tabs[0].files.conn, Conn::NeedSecret));
    let _ = a.view();
    let _ = a.update(Msg::RelaySecret("pw relais".into()));
    let _ = a.update(Msg::ConnectFiles);
    assert!(matches!(a.tabs[0].files.conn, Conn::Connecting));
    assert_eq!((a.tabs[0].relay_mem.as_str(), a.tabs[0].secret_mem.as_str()), ("pw relais", ""), "secrets séparés");
    // Un relais utilisé ne se supprime pas.
    let _ = a.update(Msg::DeleteSession(relay));
    let _ = a.update(Msg::DeleteSession(relay));
    assert_eq!(a.store.sessions.len(), 2);
}

#[test]
fn relais_introuvable_ou_en_chaine_jamais_de_connexion_directe() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "k");
    a.store.sessions[0].jump = Some(99);
    let _ = a.update(Msg::Connect(id));
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)));
    a.store.sessions[0].jump = Some(id);
    assert!(a.store.relay(&a.store.sessions[0]).is_err(), "relais qui a lui-même un relais");
}

// ------------------------------------------------------------ rien ne se perd

fn connected(a: &mut App) -> u64 {
    let id = add_session(a, AuthMethod::Key, "k");
    let _ = a.update(Msg::Connect(id));
    a.tabs[0].id
}

#[test]
fn fermeture_avec_travail_en_cours_demande_confirmation() {
    let mut a = app();
    connected(&mut a);
    running(&mut a.tabs[0].files, upload_of("/opt", &["gros.bin"]));
    let _ = a.update(Msg::CloseTab(0));
    assert_eq!((a.tabs.len(), a.closing), (1, Some(Closing::Tab(a.tabs[0].id))));
    assert!(a.closing_risks()[0].contains("gros.bin"));
    let _ = a.view();
    let _ = a.update(Msg::CloseConfirm(false));
    assert_eq!((a.tabs.len(), a.closing), (1, None));
    let _ = a.update(Msg::CloseWindow);
    assert_eq!(a.closing, Some(Closing::Window));
    let _ = a.update(Msg::CloseConfirm(false));
    let _ = a.update(Msg::CloseTab(0));
    let _ = a.update(Msg::CloseConfirm(true));
    assert!(a.tabs.is_empty());
}

#[test]
fn conflit_non_regle_signale_a_la_fermeture() {
    let mut a = app();
    with_edit(&mut a, "aaaa");
    a.tabs[0].files.edits[0].uploading = false;
    assert!(a.closing_risks().is_empty(), "rien à envoyer");
    a.tabs[0].files.edits[0].conflict = Some("bbbb".into());
    assert!(a.closing_risks()[0].contains("config.ini"));
}

#[tokio::test(flavor = "multi_thread")]
async fn annuler_un_transfert_laisse_les_autres() {
    let mut a = app();
    on_target(&mut a).await;
    let f = &mut a.tabs[0].files;
    let one = running(f, upload_of("/tmp", &["a"]));
    running(f, upload_of("/tmp", &["b"]));
    running(f, upload_of("/tmp", &["c"]));
    f.jobs.push(Job::new(upload_of("/tmp", &["d"])));
    f.jobs.push(Job::new(upload_of("/tmp", &["e"])));
    let last = f.jobs[4].id;
    let _ = a.view();
    let _ = a.update(Msg::TransferCancel(Some(last)));
    assert!(a.history.is_empty(), "jamais commencé : rien à noter");
    let _ = a.update(Msg::TransferCancel(Some(one)));
    assert_eq!(jobs(&a.tabs[0].files), ["↑ b", "↑ c", "↑ d"].map(|l| (l.to_string(), true)), "le suivant prend la place");
    let _ = a.update(Msg::TransferCancel(None));
    assert!(a.tabs[0].files.jobs.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn transferts_en_parallele_sauf_sur_le_meme_fichier() {
    let mut a = app();
    let tab = on_target(&mut a).await;
    a.tabs[0].files.cwd = "/opt".into();
    let picked = |a: &mut App, p: &str| drop(a.update(Msg::UploadPicked(Some(tab), vec![p.into()])));
    picked(&mut a, "C:/x/a");
    picked(&mut a, "C:/x/b");
    picked(&mut a, "C:/y/a"); // même destination que le premier : après lui
    let _ = a.update(Msg::DownloadToDir(tab, vec![PendingDownload { name: "d".into(), remote: "/var/d".into(), local: "C:/absent/d".into(), size: 1, is_dir: false }]));
    assert_eq!(jobs(&a.tabs[0].files), [("↑ a", true), ("↑ b", true), ("↑ a", false), ("↓ d", true)].map(|(l, on)| (l.to_string(), on)));
    let first = a.tabs[0].files.jobs[0].id;
    let _ = a.update(Msg::Transfer(tab, first, Transfer::Finished(Ok("ok".into()))));
    assert!(jobs(&a.tabs[0].files).iter().all(|(_, on)| *on));

    // Dossier et fichier qu'il contient, dans les deux sens ; noms voisins.
    let _ = a.update(Msg::TransferCancel(None));
    let alone = |x: Work, y: Work| {
        let mut b = app();
        std::mem::swap(&mut b, &mut a);
        b.tabs[0].files.jobs = vec![Job::new(x), Job::new(y)];
        let _ = b.update(Msg::StartJobs(tab));
        let second = b.tabs[0].files.jobs[1].run.is_some();
        a = b;
        !second
    };
    let mut alone = alone;
    assert!(alone(upload_of("/opt", &["C:/x/projet"]), upload_of("/opt/projet", &["C:/y/c"])));
    assert!(alone(upload_of("/opt/projet", &["C:/y/c"]), upload_of("/opt", &["C:/x/projet"])));
    assert!(alone(download_of("a"), upload_of("/tmp", &["C:/x/a"])), "fichier du PC pas encore arrivé");
    assert!(!alone(upload_of("/opt", &["C:/x/projet"]), upload_of("/opt/projet2", &["C:/y/c"])));
}

/// Plusieurs fichiers lâchés depuis l'Explorateur arrivent un par un.
#[tokio::test(flavor = "multi_thread")]
async fn fichiers_laches_reunis_en_un_lot() {
    let mut a = app();
    let tab = on_target(&mut a).await;
    for p in ["C:/x/a", "C:/x/b", "C:/x/c", "C:/y/a"] {
        let _ = a.update(Msg::FileDropped(p.into()));
    }
    let _ = a.update(Msg::StartJobs(tab));
    assert_eq!(jobs(&a.tabs[0].files), [("↑ 3 éléments".to_string(), true), ("↑ a".to_string(), false)]);
}

/// Annulé ou coupé : l'historique garde ce qui est passé et ce qui ne l'est pas.
#[tokio::test]
async fn transfert_annule_ou_coupe_garde_son_historique() {
    let upload = |a: &mut App| {
        let job = running(&mut a.tabs[0].files, upload_of("/opt", &["C:/x/a", "C:/x/b"]));
        let _ = a.update(Msg::Transfer(a.tabs[0].id, job, Transfer::Hashed("C:/x/a".into(), "0123".into())));
        job
    };
    let lines = |a: &App| {
        let mut v: Vec<_> = a.history.iter().map(|h| (h.name.clone(), h.ok, h.detail.clone())).collect();
        v.sort();
        v
    };
    let line = |n: &str, ok: bool, d: &str| (n.to_string(), ok, d.to_string());
    let sent = || line("a", true, "envoyé avant l'arrêt du lot");

    let mut a = app();
    let tab = connected(&mut a);
    let job = upload(&mut a);
    let _ = a.update(Msg::TransferCancel(Some(job)));
    assert_eq!(lines(&a), [sent(), line("b", false, "annulé avant la fin du transfert")]);
    let _ = a.update(Msg::TransferCancel(Some(job)));
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Finished(Ok("trop tard".into()))));
    assert_eq!(a.history.len(), 2, "rien de plus à noter");

    // Récupération.
    a.history.clear();
    running(&mut a.tabs[0].files, download_of("c"));
    let _ = a.update(Msg::TransferCancel(None));
    assert_eq!(lines(&a), [line("c", false, "annulé avant la fin du transfert")]);

    // Avec sudo, tout attendait dans /tmp : rien n'est arrivé.
    a.history.clear();
    upload(&mut a);
    a.tabs[0].files.jobs[0].run = Some(transfers::Run::new(Task::<Msg>::none().abortable().1, true));
    let job = a.tabs[0].files.jobs[0].id;
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Hashed("C:/x/a".into(), "0123".into())));
    let _ = a.update(Msg::TransferCancel(None));
    assert!(a.history.len() == 2 && a.history.iter().all(|h| !h.ok));

    // Coupure : seul celui qui attend une réponse est gardé.
    a.history.clear();
    a.tabs[0].files.conn = Conn::Ready(testutil::fake_target().await.0);
    upload(&mut a);
    let asked = Job::new(upload_of("/etc", &["d"]));
    a.tabs[0].files.denied = Some((Denied { dir: "/etc".into(), user: "u".into(), owner: "root".into() }, Pending::Job(asked.id)));
    a.tabs[0].files.jobs.extend([asked, Job::new(upload_of("/opt", &["e"]))]);
    let cut = mark_lost(&mut a.tabs[0], "coupure");
    a.record(cut);
    assert_eq!(lines(&a), [sent(), line("b", false, "coupé avant la fin du transfert")]);
    assert_eq!(jobs(&a.tabs[0].files), [("↑ d".to_string(), false)]);
    assert!(mark_lost(&mut a.tabs[0], "coupure").is_empty());
}

#[test]
fn mot_de_passe_refuse_n_insiste_pas() {
    let mut a = app();
    let tab = connected(&mut a);
    a.tabs[0].files.conn = Conn::Lost { attempts: 1, last_try: Instant::now(), in_flight: true, last_error: String::new() };
    let _ = a.update(Msg::Connected(tab, Err(remote::AUTH_REFUSED.to_string().into())));
    match &a.tabs[0].files.conn {
        Conn::Lost { last_try, last_error, .. } => {
            assert!(*last_try > Instant::now() + Duration::from_secs(60), "pas d'essai toutes les 2 s");
            assert!(last_error.contains("3 min"));
        }
        _ => panic!("on réessaiera plus tard"),
    }
}

// ------------------------------------------------------------ port série

#[test]
fn session_serie_de_la_fiche_a_l_onglet() {
    use serial::{Event, Settings};
    let mut a = app();
    let _ = a.update(Msg::NewSession);
    let _ = a.update(Msg::Editor(Ed::Serial(Some(Settings::default()))));
    let _ = a.view();
    let _ = a.update(Msg::Editor(Ed::Save));
    assert!(a.editor.is_some(), "sans port : pas d'enregistrement");
    let port = Settings { port: "/n/existe/pas".into(), ..Default::default() };
    let _ = a.update(Msg::Editor(Ed::Serial(Some(port.clone()))));
    let _ = a.update(Msg::Editor(Ed::Save));
    let id = a.store.sessions[0].id;
    assert_eq!(a.store.sessions[0].label(), "/n/existe/pas · 115200 8N1");

    let _ = a.update(Msg::Connect(id));
    let tab = a.tabs[0].id;
    assert!(a.tabs[0].serial.is_some() && !a.tabs[0].broadcast_on);
    let _ = a.update(Msg::SerialEvent(tab, Event::Lost("absent".into())));
    let _ = a.update(Msg::SerialEvent(tab, Event::Lost("absent".into())));
    assert!(matches!(a.tabs[0].files.conn, Conn::Lost { attempts: 2, .. }));
    let _ = a.view();
    let _ = a.update(Msg::Tick);
    assert!(matches!(a.tabs[0].files.conn, Conn::Lost { attempts: 2, .. }), "jamais de reconnexion SSH");
    let _ = a.update(Msg::SerialEvent(tab, Event::Open));
    assert!(matches!(a.tabs[0].files.conn, Conn::SerialOpen));
    let _ = a.view();

    // Libéré : un message en retard ne le fait pas repasser pour ouvert.
    let _ = a.update(Msg::SerialPause(true));
    let _ = a.update(Msg::SerialEvent(tab, Event::Open));
    assert!(matches!(a.tabs[0].files.conn, Conn::SerialFree));
    let _ = a.view();
    let _ = a.update(Msg::SerialPause(false));
    assert!(matches!(a.tabs[0].files.conn, Conn::Connecting));

    // Vitesse changée dans la fiche : l'onglet ouvert suit.
    let _ = a.update(Msg::EditSession(id));
    let _ = a.update(Msg::Editor(Ed::Serial(Some(Settings { baud: 9600, ..port }))));
    let _ = a.update(Msg::Editor(Ed::Save));
    assert_eq!(a.tabs[0].session.serial.as_ref().unwrap().baud, 9600);
    let _ = a.update(Msg::FileDropped("x".into()));
    assert!(a.tabs[0].files.jobs.is_empty(), "rien à envoyer par là");
    let _ = a.update(Msg::CloseTab(0));
    assert!(a.tabs.is_empty());
}

#[test]
fn une_session_serie_ne_sert_pas_de_relais() {
    let mut a = app();
    let relay = add_session(&mut a, AuthMethod::Key, "k");
    a.store.sessions[0].serial = Some(serial::Settings::default());
    let target = add_session(&mut a, AuthMethod::Key, "k");
    a.store.sessions[1].jump = Some(relay);
    let _ = a.update(Msg::Connect(target));
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)));
}

// ------------------------------------------------------------ VNC

fn vnc_tab(a: &mut App) -> u64 {
    let id = add_session(a, AuthMethod::Key, "");
    a.store.sessions.last_mut().unwrap().vnc = Some(Default::default());
    let _ = a.update(Msg::Connect(id));
    a.tabs.last().unwrap().id
}

/// Message de la connexion en cours.
fn vnc_event(a: &mut App, tab: u64, e: lucarne::vnc::Event) {
    let run = a.tabs.iter().find(|t| t.id == tab).unwrap().vnc.as_ref().unwrap().run;
    let _ = a.update(Msg::Vnc(VncMsg::Event(tab, run, e)));
    let _ = a.view();
}

fn vnc_open(a: &mut App, tab: u64) -> tokio::sync::mpsc::UnboundedReceiver<lucarne::vnc::Input> {
    let (input, rx) = tokio::sync::mpsc::unbounded_channel();
    vnc_event(a, tab, lucarne::vnc::Event::Open { name: "écran".into(), safety: lucarne::vnc::Safety::Tls, input });
    rx
}

#[test]
fn session_vnc_dans_la_fiche() {
    let mut a = app();
    let _ = a.update(Msg::NewSession);
    let _ = a.update(Msg::Editor(Ed::Vnc(Default::default())));
    let _ = a.view();
    let _ = a.update(Msg::Editor(Ed::Save));
    assert!(a.editor.is_some(), "sans hôte : pas d'enregistrement");
    let _ = a.update(Msg::Editor(Ed::Host("10.0.0.9".into())));
    // Aller-retour : chaque type retrouve son port et son utilisateur.
    let _ = a.update(Msg::Editor(Ed::Serial(None)));
    let s = a.editor.as_ref().unwrap();
    assert_eq!((s.port, s.user.as_str(), s.is_ssh()), (22, "root", true));
    let _ = a.update(Msg::Editor(Ed::Vnc(Default::default())));
    let _ = a.update(Msg::Editor(Ed::Save));
    assert_eq!(a.store.sessions[0].label(), "10.0.0.9:5900");

    // Le certificat retenu suit la machine, pas la fiche.
    let id = a.store.sessions[0].id;
    a.store.sessions[0].vnc.as_mut().unwrap().cert = Some("AA".into());
    for (edit, kept) in [(Ed::Name("Écran".into()), true), (Ed::Host("10.0.0.8".into()), false)] {
        let _ = a.update(Msg::EditSession(id));
        let _ = a.view();
        let _ = a.update(Msg::Editor(edit));
        let _ = a.update(Msg::Editor(Ed::Save));
        assert_eq!(a.store.sessions[0].vnc.as_ref().unwrap().cert.is_some(), kept);
    }
    // Relu depuis le fichier à l'identique.
    let text = toml::to_string(&a.store).unwrap();
    assert_eq!(toml::from_str::<Store>(&text).unwrap().sessions, a.store.sessions);
    // Jamais un relais SSH.
    let target = add_session(&mut a, AuthMethod::Key, "k");
    a.store.sessions[1].jump = Some(id);
    let _ = a.update(Msg::Connect(target));
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)));
}

#[test]
fn vnc_questions_puis_mot_de_passe() {
    use lucarne::vnc::{Event, Problem};
    let mut a = app();
    let tab = vnc_tab(&mut a);
    assert!(!a.tabs[0].broadcast_on && matches!(a.tabs[0].files.conn, Conn::Connecting));
    let _ = a.view();

    vnc_event(&mut a, tab, Event::Closed(Problem::Plain("rien n'est chiffré".into())));
    assert!(matches!(a.tabs[0].files.conn, Conn::NeedSecret));
    let _ = a.update(Msg::Vnc(VncMsg::Accept));
    assert!(a.store.sessions[0].vnc.as_ref().unwrap().plain, "retenu dans la session");
    assert!(matches!(a.tabs[0].files.conn, Conn::Connecting));

    vnc_event(&mut a, tab, Event::Closed(Problem::Anonymous("sans certificat".into())));
    let _ = a.update(Msg::Vnc(VncMsg::Accept));
    assert!(a.store.sessions[0].vnc.as_ref().unwrap().anon);
    vnc_event(&mut a, tab, Event::Closed(Problem::Certificate { fingerprint: "AA".into(), changed: false }));
    let _ = a.update(Msg::Vnc(VncMsg::Accept));
    assert_eq!(a.store.sessions[0].vnc.as_ref().unwrap().cert.as_deref(), Some("AA"));

    // Fiche passée à une autre machine entre-temps : son certificat n'est pas celui-là.
    a.store.sessions[0].host = "10.0.0.2".into();
    vnc_event(&mut a, tab, Event::Closed(Problem::Certificate { fingerprint: "BB".into(), changed: true }));
    let _ = a.update(Msg::Vnc(VncMsg::Accept));
    assert_eq!(a.store.sessions[0].vnc.as_ref().unwrap().cert.as_deref(), Some("AA"));

    vnc_event(&mut a, tab, Event::Closed(Problem::Password(None)));
    let _ = a.update(Msg::Vnc(VncMsg::Accept));
    assert!(matches!(a.tabs[0].files.conn, Conn::NeedSecret), "rien à accepter ici");
    let _ = a.update(Msg::Secret("cible".into()));
    let _ = a.update(Msg::ConnectFiles);
    assert_eq!((a.tabs[0].secret_mem.as_str(), a.tabs[0].files.secret.as_str()), ("cible", ""));
    vnc_event(&mut a, tab, Event::Closed(Problem::Password(Some("".into()))));
    assert!(a.tabs[0].secret_mem.is_empty(), "refusé : on ne le renvoie pas");
    assert!(!toml::to_string(&a.store).unwrap().contains("cible"));
}

#[test]
fn vnc_coupure_reconnexion_et_messages_perimes() {
    use lucarne::vnc::{Event, Problem};
    let mut a = app();
    let tab = vnc_tab(&mut a);
    vnc_event(&mut a, tab, Event::Closed(Problem::Other("refusé".into())));
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)), "premier essai : on n'insiste pas");
    let _ = a.update(Msg::ConnectFiles);
    let _rx = vnc_open(&mut a, tab);
    assert!(matches!(a.tabs[0].files.conn, Conn::VncOpen));

    vnc_event(&mut a, tab, Event::Closed(Problem::Other("coupé".into())));
    let old = a.tabs[0].vnc.as_ref().unwrap().run;
    let _ = a.update(Msg::ReconnectNow);
    assert!(matches!(a.tabs[0].files.conn, Conn::Lost { attempts: 1, in_flight: true, .. }));
    let late = Event::Closed(Problem::Other("en retard".into()));
    let _ = a.update(Msg::Vnc(VncMsg::Event(tab, old, late)));
    assert!(matches!(a.tabs[0].files.conn, Conn::Lost { in_flight: true, .. }), "ancienne connexion ignorée");
    vnc_event(&mut a, tab, Event::Closed(Problem::Other("encore".into())));
    assert!(matches!(a.tabs[0].files.conn, Conn::Lost { in_flight: false, .. }));
    let _rx = vnc_open(&mut a, tab);
    assert!(matches!(a.tabs[0].files.conn, Conn::VncOpen));

    // Arrêt pendant un essai : il ne doit pas aboutir après coup.
    vnc_event(&mut a, tab, Event::Closed(Problem::Other("coupé".into())));
    let _ = a.update(Msg::ReconnectNow);
    let run = a.tabs[0].vnc.as_ref().unwrap().run;
    let _ = a.update(Msg::StopReconnect);
    let (input, _rx) = tokio::sync::mpsc::unbounded_channel();
    let _ = a.update(Msg::Vnc(VncMsg::Event(tab, run, Event::Open { name: "".into(), safety: Default::default(), input })));
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)));
}

#[test]
fn vnc_dialogue_de_fermeture_garde_le_clavier() {
    let mut a = app();
    let tab = vnc_tab(&mut a);
    let _input = vnc_open(&mut a, tab);
    connected(&mut a);
    running(&mut a.tabs[1].files, upload_of("/opt", &["gros.bin"]));
    let _ = a.update(Msg::SelectTab(0));
    a.tabs[0].vnc.as_mut().unwrap().focused = true;
    let _ = a.update(Msg::CloseWindow);
    assert!(a.closing.is_some() && !a.tabs[0].vnc.as_ref().unwrap().focused);
}

#[test]
fn vnc_touches_relachees_en_partant() {
    use lucarne::vnc::Input;
    let mut a = app();
    let tab = vnc_tab(&mut a);
    vnc_tab(&mut a);
    let _ = a.update(Msg::SelectTab(0));
    let mut rx = vnc_open(&mut a, tab);
    let mut got = || std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    let ctrl = 0xffe3;
    let press = |a: &mut App| {
        let _ = a.update(Msg::Vnc(VncMsg::Input(vec![Input::Pointer(1, 5, 6), Input::Key(true, ctrl)])));
    };
    let freed = [Input::Key(false, ctrl), Input::Pointer(0, 5, 6)];

    press(&mut a);
    assert_eq!(got().len(), 2);
    let _ = a.on_shortcut(Shortcut::ZoomIn);
    assert_eq!(got(), freed, "raccourci de l'appli");
    assert!(a.tabs[0].vnc.as_ref().unwrap().focused);
    press(&mut a);
    got();
    let _ = a.update(Msg::Vnc(VncMsg::Blur));
    assert_eq!(got(), freed);
    assert!(!a.tabs[0].vnc.as_ref().unwrap().focused);
    press(&mut a);
    got();
    let _ = a.update(Msg::Vnc(VncMsg::Release));
    assert_eq!(got(), freed, "autre fenêtre");
    assert!(a.tabs[0].vnc.as_ref().unwrap().focused, "le clavier revient avec la fenêtre");
    press(&mut a);
    got();
    let _ = a.update(Msg::SelectTab(1));
    assert_eq!(got(), freed, "autre onglet");
    let _ = a.update(Msg::SelectTab(0));

    let _ = a.update(Msg::Vnc(VncMsg::CtrlAltDel));
    let del: Vec<_> = got();
    assert_eq!((del.len(), &del[0], &del[5]), (6, &Input::Key(true, ctrl), &Input::Key(false, ctrl)));
    let _ = a.update(Msg::Vnc(VncMsg::Pasted(tab, Some("collé".into()))));
    assert_eq!(got(), [Input::Clipboard("collé".into())]);
}

// ------------------------------------------------------------ RDP

#[test]
fn session_rdp_dans_la_fiche() {
    let mut a = app();
    let _ = a.update(Msg::NewSession);
    let _ = a.update(Msg::Editor(Ed::Vnc(Default::default())));
    let _ = a.update(Msg::Editor(Ed::Rdp(Default::default())));
    let _ = a.view();
    let _ = a.update(Msg::Editor(Ed::Host("10.0.0.9".into())));
    let _ = a.update(Msg::Editor(Ed::Save));
    let s = &a.store.sessions[0];
    assert_eq!((s.label().as_str(), s.user.as_str(), s.vnc.is_some(), s.is_ssh()), ("10.0.0.9:3389", "", false, false));
    let id = s.id;
    a.store.sessions[0].rdp.as_mut().unwrap().cert = Some("AA".into());
    let text = toml::to_string(&a.store).unwrap();
    assert_eq!(toml::from_str::<Store>(&text).unwrap().sessions, a.store.sessions);
    for (edit, kept) in [(Ed::User("LABO\\olivier".into()), true), (Ed::Host("10.0.0.8".into()), false)] {
        let _ = a.update(Msg::EditSession(id));
        let _ = a.view();
        let _ = a.update(Msg::Editor(edit));
        let _ = a.update(Msg::Editor(Ed::Save));
        assert_eq!(a.store.sessions[0].rdp.as_ref().unwrap().cert.is_some(), kept, "le certificat suit la machine");
    }
    let _ = a.update(Msg::EditSession(id));
    let _ = a.update(Msg::Editor(Ed::Serial(None)));
    let s = a.editor.as_ref().unwrap();
    assert_eq!((s.port, s.user.as_str(), s.is_ssh()), (22, "root", true));
}

#[test]
fn rdp_taille_certificat_et_fin_de_session() {
    use lucarne::vnc::{Event, Input, Problem};
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Key, "");
    a.store.sessions[0].rdp = Some(Default::default());
    let _ = a.update(Msg::Connect(id));
    let tab = a.tabs[0].id;
    let _ = a.view();
    let run = |a: &App| a.tabs[0].vnc.as_ref().unwrap().run;
    let room = |a: &mut App, w: f32| {
        let _ = a.update(Msg::Vnc(VncMsg::Scaled(tab, iced::Size::new(w + 4.0, 604.0), 1.0)));
    };
    let before = run(&a);
    assert!(matches!(a.tabs[0].files.conn, Conn::Connecting));
    room(&mut a, 800.0);
    assert_eq!(run(&a), before + 1, "la connexion attend de connaître la taille");
    room(&mut a, 900.0);
    assert_eq!(run(&a), before + 1, "elle ne repart pas si la fenêtre change");

    vnc_event(&mut a, tab, Event::Closed(Problem::Certificate { fingerprint: "AA".into(), changed: false }));
    let _ = a.update(Msg::Vnc(VncMsg::Accept));
    assert_eq!(a.store.sessions[0].rdp.as_ref().unwrap().cert.as_deref(), Some("AA"));

    let mut rx = vnc_open(&mut a, tab);
    let mut got = || std::iter::from_fn(|| rx.try_recv().ok()).collect::<Vec<_>>();
    let widths = |l: Vec<Input>| l.into_iter().map(|i| match i { Input::Area(x) => x.width, i => panic!("{i:?}") }).collect::<Vec<_>>();
    assert_eq!(widths(got()), [900], "fenêtre changée pendant la connexion");
    room(&mut a, 1000.0);
    assert_eq!(widths(got()), [1000]);
    let _ = a.update(Msg::Vnc(VncMsg::CtrlAltDel));
    assert_eq!(got()[..3], [Input::Key(true, 0x1d), Input::Key(true, 0x38), Input::Key(true, 0xe053)]);

    // Coupure : reconnexion. Fin voulue par le serveur : surtout pas, elle rouvrirait une session.
    vnc_event(&mut a, tab, Event::Closed(Problem::Other("coupé".into())));
    assert!(matches!(a.tabs[0].files.conn, Conn::Lost { .. }));
    room(&mut a, 700.0);
    assert_eq!(a.tabs[0].vnc.as_ref().unwrap().area.unwrap().0.width, 1000, "le bandeau de reconnexion ne compte pas");
    let _rx = vnc_open(&mut a, tab);
    vnc_event(&mut a, tab, Event::Closed(Problem::Ended("session fermée".into())));
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)));
}

// ------------------------------------------------------------ dossier .ssh

fn ssh_app(name: &str) -> App {
    let mut a = app();
    a.ssh_dir = std::env::temp_dir().join(format!("lucarne-ui-{}", std::process::id())).join(name);
    let _ = std::fs::remove_dir_all(&a.ssh_dir);
    a
}

fn ssh(a: &mut App, m: SshMsg) {
    let _ = a.update(Msg::Ssh(m));
    let _ = a.view();
}

#[test]
fn machines_du_fichier_config() {
    use HostField as F;
    let mut a = ssh_app("config");
    let file = a.ssh_dir.join("config");
    ssh(&mut a, SshMsg::Open(SshPage::Config));
    ssh(&mut a, SshMsg::NewHost);
    ssh(&mut a, SshMsg::SaveHost);
    assert!(!file.exists(), "fiche vide : rien n'est écrit");
    ssh(&mut a, SshMsg::Set(F::Names, "carte".into()));
    ssh(&mut a, SshMsg::Set(F::HostName, "10.0.0.9".into()));
    assert_eq!(a.ssh.as_ref().unwrap().form.as_ref().unwrap().preview, "Host carte\n  HostName 10.0.0.9");
    ssh(&mut a, SshMsg::SaveHost);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "Host carte\n  HostName 10.0.0.9\n");

    // Fichier modifié ailleurs pendant la saisie : rien n'est écrasé.
    ssh(&mut a, SshMsg::EditHost(0));
    ssh(&mut a, SshMsg::Set(F::User, "root".into()));
    std::fs::write(&file, "# moi\nHost carte\n  HostName 10.0.0.9\n").unwrap();
    ssh(&mut a, SshMsg::SaveHost);
    assert!(std::fs::read_to_string(&file).unwrap().starts_with("# moi\nHost carte\n  HostName 10.0.0.9\n"));
    assert_eq!(a.ssh.as_ref().unwrap().form.as_ref().unwrap().e.user, "root", "saisie gardée");
    ssh(&mut a, SshMsg::SaveHost);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "# moi\nHost carte\n  HostName 10.0.0.9\n  User root\n");

    // Suppression en deux clics, avec copie.
    ssh(&mut a, SshMsg::RemoveHost(1));
    assert_eq!(a.ssh.as_ref().unwrap().hosts.len(), 1);
    ssh(&mut a, SshMsg::RemoveHost(1));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "# moi\n");
    assert!(std::fs::read_to_string(a.ssh_dir.join("config.bak")).unwrap().contains("User root"));

    // Fichier illisible : affiché, jamais modifié.
    std::fs::write(&file, b"Host \xff\n").unwrap();
    ssh(&mut a, SshMsg::Open(SshPage::Config));
    ssh(&mut a, SshMsg::NewHost);
    assert!(a.ssh.as_ref().unwrap().form.is_none());
}

#[test]
fn session_ecrite_dans_config() {
    let mut a = ssh_app("session");
    let id = add_session(&mut a, AuthMethod::Password, "");
    a.store.sessions[0].name = "Banc 3".into();
    ssh(&mut a, SshMsg::FromSession(id));
    ssh(&mut a, SshMsg::SaveHost);
    assert_eq!(std::fs::read_to_string(a.ssh_dir.join("config")).unwrap(), "Host banc-3\n  HostName 10.0.0.1\n  User root\n");
}

#[test]
fn oublier_un_hote_connu() {
    let mut a = ssh_app("known");
    std::fs::create_dir_all(&a.ssh_dir).unwrap();
    let file = a.ssh_dir.join("known_hosts");
    std::fs::write(&file, "carte ssh-ed25519 AAAA\nbanc ssh-ed25519 AAAA\n").unwrap();
    ssh(&mut a, SshMsg::Open(SshPage::Known));
    ssh(&mut a, SshMsg::RemoveKnown(0));
    ssh(&mut a, SshMsg::Query("ca".into()));
    ssh(&mut a, SshMsg::RemoveKnown(0));
    assert_eq!(a.ssh.as_ref().unwrap().known.len(), 2, "autre action entre les deux clics : annulé");
    ssh(&mut a, SshMsg::RemoveKnown(0));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "banc ssh-ed25519 AAAA\n");
    assert_eq!(a.ssh.as_ref().unwrap().query, "ca", "recherche gardée");
}

// ------------------------------------------------------------ mise à jour

#[test]
fn mise_a_jour_bandeau_et_redemarrage() {
    let mut a = app();
    let _ = a.update(Msg::UpdateDone(Err("hors ligne".into())));
    assert!(!a.update_bar, "hors ligne : rien à l'écran");
    let _ = a.update(Msg::UpdateDone(Ok(update::Outcome::UpToDate)));
    assert!(!a.update_bar);

    let id = add_session(&mut a, AuthMethod::Password, "");
    let _ = a.update(Msg::Connect(id));
    running(&mut a.tabs[0].files, upload_of("/opt", &["gros.bin"]));
    let exe = std::env::temp_dir().join("lucarne-absent").join("lucarne");
    let _ = a.update(Msg::UpdateDone(Ok(update::Outcome::Installed { version: "9.0.0".into(), exe })));
    let _ = a.view();
    let _ = a.update(Msg::UpdateRun);
    assert!(!a.update_busy, "déjà installée : pas de deuxième téléchargement");

    let _ = a.update(Msg::UpdateRestart);
    assert_eq!(a.closing, Some(Closing::Window), "transfert en cours : on demande");
    let _ = a.update(Msg::CloseConfirm(false));
    assert!(!a.restart, "« Revenir » annule aussi le redémarrage");

    let _ = a.update(Msg::UpdateRestart);
    let _ = a.update(Msg::CloseConfirm(true));
    assert!(a.toasts.iter().any(|t| t.error && t.text.contains("redémarrage")), "programme introuvable : signalé, Lucarne reste ouverte");

    let _ = a.update(Msg::OpenPrefs);
    let _ = a.update(Msg::PrefAutoUpdate(false));
    assert!(!a.store.prefs.auto_update);
    let _ = a.view();
    let _ = a.update(Msg::UpdateHide);
    assert!(!a.update_bar);
}

// ------------------------------------------------------------ 0.4.0

#[test]
fn recherche_dans_le_terminal() {
    let mut a = app();
    let _ = a.on_shortcut(Shortcut::Find);
    assert!(a.active_tab().is_none(), "sans terminal : recherche de session");

    let id = add_session(&mut a, AuthMethod::Password, "");
    let _ = a.update(Msg::Connect(id));
    let _ = a.update(Msg::FindOpen);
    assert!(a.tabs[0].find.is_none(), "terminal pas encore ouvert");
    let (input, _keys) = tokio::sync::mpsc::unbounded_channel();
    let (_shell, output) = tokio::sync::mpsc::unbounded_channel();
    let _ = a.update(Msg::ShellOpened(a.tabs[0].id, Ok(ShellIo(Arc::new(Mutex::new(Some((input, output))))))));
    let _ = a.on_shortcut(Shortcut::Find);
    let _ = a.update(Msg::FindQuery("absent".into()));
    assert_eq!(a.tabs[0].find.as_ref().map(|f| (f.query.as_str(), f.pos)), Some(("absent", (0, 0))));
    let _ = a.view();
    let _ = a.update(Msg::FindStep(iced_term::SearchStep::Older));
    let esc = iced::keyboard::Key::Named(iced::keyboard::key::Named::Escape);
    let _ = a.update(Msg::Key(esc, Modifiers::empty(), true));
    assert!(a.tabs[0].find.is_none(), "Échap ferme, même tapé dans le champ");
}

#[test]
fn tunnels_de_la_fiche() {
    let mut a = app();
    let _ = a.update(Msg::NewSession);
    let _ = a.update(Msg::Editor(Ed::Host("10.0.0.1".into())));
    let ed = |e| Msg::Editor(Ed::Tunnel(e));
    let _ = a.update(ed(TunnelEd::Add));
    let _ = a.update(ed(TunnelEd::Port(0, "8080".into())));
    let _ = a.update(Msg::Editor(Ed::Save));
    assert!(a.editor.is_some(), "port de la cible manquant : pas enregistré");
    let _ = a.update(ed(TunnelEd::Dest(0, "80".into())));
    let _ = a.update(ed(TunnelEd::Dest(0, "80x".into())));
    let _ = a.update(ed(TunnelEd::Add));
    let _ = a.view();
    let _ = a.update(ed(TunnelEd::Remove(1)));
    let _ = a.update(ed(TunnelEd::Remove(7)));
    let _ = a.update(Msg::Editor(Ed::Save));
    let t = &a.store.sessions[0].tunnels;
    assert_eq!(t, &[remote::Tunnel { port: 8080, host: String::new(), dest: 80 }]);
    assert_eq!(t[0].to_string(), "8080 → 127.0.0.1:80");
}

#[test]
fn synchronisation_affichee_puis_annulee() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Password, "");
    let _ = a.update(Msg::Connect(id));
    let tab = a.tabs[0].id;
    let change = |rel: &str, new| remote::Change { rel: rel.into(), local: rel.into(), size: 3, new };
    let plan = remote::Plan { local: "pc".into(), remote: "/opt".into(), changes: vec![change("a", true), change("b", false)], same: 4, extra: 1, ..Default::default() };
    let _ = a.update(Msg::SyncReady(tab, Ok(plan.clone())));
    assert!(a.tabs[0].files.sync.is_none(), "comparaison annulée entre-temps : ignorée");

    let comparing = || Some(Sync::Comparing(Task::<Msg>::none().abortable().1));
    a.tabs[0].files.sync = comparing();
    let _ = a.view();
    let _ = a.update(Msg::SyncReady(tab, Ok(plan.clone())));
    assert!(matches!(&a.tabs[0].files.sync, Some(Sync::Ready(p)) if *p == plan));
    let _ = a.view();

    // Un autre transfert annulé ne fait pas perdre la comparaison affichée.
    running(&mut a.tabs[0].files, download_of("x"));
    let _ = a.update(Msg::TransferCancel(None));
    assert!(a.tabs[0].files.sync.is_some());
    let _ = a.update(Msg::SyncCancel);
    assert!(a.tabs[0].files.sync.is_none());

    // Terminée : une ligne d'historique pour le dossier.
    let job = running(&mut a.tabs[0].files, Work::Sync(plan.clone()));
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Finished(Ok("Dossier synchronisé".into()))));
    assert!(a.tabs[0].files.jobs.is_empty());
    assert_eq!((a.history[0].kind.as_str(), a.history[0].remote_path.as_str(), a.history[0].size), ("synchronisation", "/opt", 6));

    // Refusée pendant l'envoi : reprise proposée via sudo.
    let job = running(&mut a.tabs[0].files, Work::Sync(plan));
    let d = Denied { dir: "/opt".into(), user: "admin".into(), owner: "root".into() };
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Denied(d)));
    assert!(matches!(a.tabs[0].files.denied, Some((_, Pending::Job(id))) if id == job));
    let _ = a.view();
    assert_eq!(jobs(&a.tabs[0].files), [("↑ 2 fichier(s)".to_string(), false)]);
    let _ = a.update(Msg::DeniedCancel);
    assert!(a.tabs[0].files.jobs.is_empty());

    a.tabs[0].files.sync = comparing();
    let _ = a.update(Msg::SyncReady(tab, Ok(Default::default())));
    assert!(a.tabs[0].files.sync.is_none() && a.tabs[0].files.status.starts_with("Déjà à jour"));
}

// ------------------------------------------------------------ audit

/// Onglet connecté à une fausse cible SSH.
async fn on_target(a: &mut App) -> u64 {
    let home = std::env::home_dir().unwrap();
    assert!(home.ends_with(format!("lucarne-ui-{}", std::process::id())), "jamais le vrai known_hosts : {}", home.display());
    let tab = connected(a);
    a.tabs[0].files.conn = Conn::Ready(testutil::fake_target().await.0);
    tab
}

fn escape(a: &mut App, captured: bool) {
    let _ = a.update(Msg::Key(Key::Named(Named::Escape), Modifiers::empty(), captured));
}

#[tokio::test(flavor = "multi_thread")]
async fn fichier_depose_pendant_une_recuperation_part_aussitot() {
    let mut a = app();
    let tab = on_target(&mut a).await;
    a.tabs[0].files.cwd = "/tmp".into();
    running(&mut a.tabs[0].files, download_of("gros.bin"));
    let _ = a.update(Msg::UploadPicked(Some(tab), vec!["C:/x/a.txt".into()]));
    assert_eq!(jobs(&a.tabs[0].files), [("↓ gros.bin".to_string(), true), ("↑ a.txt".to_string(), true)]);
    a.tabs[0].files.jobs[1].run = None;
    assert!(a.closing_risks()[0].contains("1 transfert(s) en attente"), "{:?}", a.closing_risks());
}

#[tokio::test(flavor = "multi_thread")]
async fn modification_du_pc_jamais_oubliee() {
    let mut a = app();
    let tab = on_target(&mut a).await;
    let local = testutil::temp_dir("edition").join("config.ini");
    std::fs::write(&local, "ma modification").unwrap();
    a.tabs[0].files.edits.push(RemoteEdit {
        remote_path: "/etc/config.ini".into(),
        local: local.clone(),
        stamp: None,
        unsent: false,
        abandon: false,
        uploading: false,
        saves: 0,
        base_md5: Some("aa".into()),
        sent_md5: None,
        conflict: None,
    });
    // Envoi raté : la copie reste signalée à la fermeture.
    assert_eq!(poll_edits(&mut a.tabs[0]).len(), 1);
    let _ = a.update(Msg::EditTransfer(tab, local.clone(), Transfer::Finished(Err("No space left on device".into()))));
    assert!(a.closing_risks()[0].contains("config.ini"), "envoi raté");
    // Conflit, puis « Plus tard » (ici avec Échap).
    a.tabs[0].files.edits[0].conflict = Some("bb".into());
    escape(&mut a, false);
    assert!(a.tabs[0].files.edits[0].conflict.is_none());
    assert!(a.closing_risks()[0].contains("config.ini"), "plus tard");
    // Coupure pendant la vérification : renvoyé à la reconnexion.
    std::fs::write(&local, "encore une").unwrap();
    assert_eq!(poll_edits(&mut a.tabs[0]).len(), 1);
    let conn = std::mem::take(&mut a.tabs[0].files.conn);
    let _ = a.update(Msg::EditChecked(tab, local.clone(), None));
    a.tabs[0].files.conn = conn;
    assert_eq!(poll_edits(&mut a.tabs[0]).len(), 1, "coupure");
    // Arrivé sur la cible : plus rien à signaler.
    let _ = a.update(Msg::EditTransfer(tab, local.clone(), Transfer::Finished(Ok("ok".into()))));
    assert!(a.closing_risks().is_empty());

    // « Arrêter de suivre » avec du travail non envoyé : deux clics.
    a.tabs[0].files.edits[0].unsent = true;
    let _ = a.update(Msg::EditStop(local.clone()));
    assert!(local.exists() && a.tabs[0].files.edits.len() == 1);
    let _ = a.view();
    // Onglet fermé quand même : la copie survivra aussi à la fermeture de Lucarne.
    let _ = a.update(Msg::CloseTab(0));
    let _ = a.update(Msg::CloseConfirm(true));
    assert!(a.tabs.is_empty() && a.keep_work);
}

#[test]
fn fermer_un_autre_onglet_ne_change_pas_celui_affiche() {
    let mut a = app();
    for _ in 0..3 {
        connected(&mut a);
    }
    let ids: Vec<u64> = a.tabs.iter().map(|t| t.id).collect();
    let shown = |a: &App| a.active.map(|i| a.tabs[i].id);
    let _ = a.update(Msg::SelectTab(1));
    let _ = a.update(Msg::CloseTab(2));
    assert_eq!(shown(&a), Some(ids[1]));
    let _ = a.update(Msg::CloseTab(0));
    assert_eq!(shown(&a), Some(ids[1]));
    let _ = a.update(Msg::CloseTab(0));
    assert_eq!(a.active, None);
}

#[tokio::test(flavor = "multi_thread")]
async fn fichiers_choisis_pour_un_onglet_vont_dans_cet_onglet() {
    let mut a = app();
    let first = on_target(&mut a).await;
    connected(&mut a);
    a.tabs[0].files.entries = entries(&["a.txt"]);
    a.tabs[1].files.conn = Conn::Ready(a.tabs[0].files.remote().unwrap());
    // Choix commencé dans l'onglet 0, terminé alors que l'onglet 1 est affiché.
    assert_eq!(a.active, Some(1));
    let _ = a.update(Msg::UploadPicked(Some(first), vec!["C:/x/a.txt".into()]));
    assert_eq!((a.tabs[0].files.upload_ask.len(), a.tabs[1].files.jobs.len()), (1, 0));
    // Onglet fermé entre-temps : rien ne part ailleurs.
    let _ = a.update(Msg::UploadPicked(Some(9999), vec!["C:/x/b.txt".into()]));
    assert_eq!((a.tabs[0].files.jobs.len(), a.tabs[1].files.jobs.len()), (0, 0));
}

/// « Envoyer vers » un autre onglet : l'arrivée s'affiche, demande avant de
/// remplacer, et fermer la source prévient.
#[tokio::test(flavor = "multi_thread")]
async fn copie_vers_un_autre_onglet() {
    let mut a = app();
    let build = on_target(&mut a).await;
    connected(&mut a);
    let banc = a.tabs[1].id;
    a.tabs[1].files.conn = Conn::Ready(testutil::fake_target().await.0);
    let _ = a.update(Msg::SelectTab(0));
    let f = &mut a.tabs[0].files;
    f.cwd = "/work/images".into();
    f.entries = entries(&["a.img", "b.img", "rep"]);
    f.entries[2].is_dir = true;
    f.selected = vec!["a.img".into(), "b.img".into()];
    a.tabs[1].files.cwd = "/tmp".into();
    a.tabs[1].files.entries = entries(&["b.img"]);
    let _ = a.update(Msg::FileMenuOpen(Pane::Remote, "a.img".into()));
    let _ = a.view();

    let _ = a.update(Msg::SendToTab(banc));
    assert_eq!((a.active, a.tabs[0].files.jobs.len()), (Some(1), 0), "l'arrivée s'affiche");
    assert_eq!(jobs(&a.tabs[1].files), [("→ a.img".to_string(), true)]);
    assert_eq!(a.tabs[1].files.to_replace(), ["b.img"], "existe déjà : on demande");
    let _ = a.view();
    let _ = a.update(Msg::UploadReplace(true));
    assert_eq!(jobs(&a.tabs[1].files), [("→ a.img".to_string(), true), ("→ b.img".to_string(), true)]);
    assert!(a.tabs[1].files.to_replace().is_empty());

    // Fermer la source couperait les copies.
    let _ = a.update(Msg::CloseTab(0));
    assert_eq!((a.tabs.len(), a.closing), (2, Some(Closing::Tab(build))));
    assert!(a.closing_risks().iter().any(|r| r.contains("copie depuis cet onglet (→ a.img)")), "{:?}", a.closing_risks());
    let _ = a.update(Msg::CloseConfirm(false));

    // Historique : chemin d'arrivée, taille relevée au départ et MD5.
    let job = a.tabs[1].files.jobs[0].id;
    for t in [Transfer::Sizes(vec![42]), Transfer::Hashed("/work/images/a.img".into(), "0123".into()), Transfer::Finished(Ok("ok".into()))] {
        let _ = a.update(Msg::Transfer(banc, job, t));
    }
    let h = &a.history[0];
    assert_eq!((h.kind.as_str(), h.remote_path.as_str(), h.size, h.md5.as_deref(), h.ok), ("envoi", "/tmp/a.img", 42, Some("0123"), true));
    let _ = a.update(Msg::TransferCancel(None));
    let _ = a.update(Msg::CloseTab(0));
    assert_eq!(a.tabs.len(), 1, "plus rien ne lit cet onglet");
}

#[test]
fn renommer_vise_le_fichier_de_depart() {
    let mut a = app();
    connected(&mut a);
    a.tabs[0].files.cwd = "/etc".into();
    a.tabs[0].files.entries = entries(&["a.txt", "passwd"]);
    let click = |a: &mut App, n: &str| {
        let _ = a.update(Msg::RowPress(Pane::Remote, n.into()));
        let _ = a.update(Msg::MouseUp);
    };
    click(&mut a, "a.txt");
    let _ = a.update(Msg::RenameStart);
    let _ = a.update(Msg::RenameName("b.txt".into()));
    click(&mut a, "passwd");
    let _ = a.view();
    assert_eq!(a.tabs[0].files.rename, Some(("/etc/a.txt".into(), "b.txt".into())));
}

#[test]
fn listage_en_retard_ignore() {
    let mut a = app();
    let tab = connected(&mut a);
    let f = &mut a.tabs[0].files;
    let (slow, fast) = (f.listing.start(), f.listing.start());
    let _ = a.update(Msg::Listed(tab, fast, Ok(("/etc".into(), entries(&["hosts"])))));
    let _ = a.update(Msg::Listed(tab, slow, Ok(("/var/log".into(), entries(&["messages"])))));
    let f = &a.tabs[0].files;
    assert_eq!((f.cwd.as_str(), f.entries[0].name.as_str()), ("/etc", "hosts"));
    assert!(!f.listing.pending());
}

#[test]
fn coller_au_clavier_passe_par_le_meme_chemin_que_le_menu() {
    let mut a = app();
    connected(&mut a);
    let (input, mut typed) = tokio::sync::mpsc::unbounded_channel();
    let (_out, output) = tokio::sync::mpsc::unbounded_channel();
    a.tabs[0].term = Some(iced_term::Terminal::new_remote(77, Default::default(), input, output));
    let _ = a.update(Msg::Terminal(iced_term::Event::BackendCall(77, iced_term::BackendCommand::Paste("toto".into()))));
    let RemoteInput::Data(sent) = typed.try_recv().unwrap() else { panic!("saisie attendue") };
    assert_eq!(sent, b"toto");
    assert_eq!(a.tabs[0].line.line(), None, "pas d'abréviation sur un texte collé");
}

#[test]
fn echap_ferme_une_seule_chose_a_la_fois() {
    let mut a = app();
    let tab = connected(&mut a);
    // Le dialogue de fermeture d'abord, même par-dessus une fiche ; il garde le clavier.
    running(&mut a.tabs[0].files, upload_of("/opt", &["gros.bin"]));
    let _ = a.update(Msg::NewSession);
    let _ = a.update(Msg::CloseTab(0));
    assert_eq!(a.closing, Some(Closing::Tab(tab)));
    let _ = a.update(Msg::Key(key("t"), Modifiers::CTRL, false));
    escape(&mut a, true);
    assert!(a.closing.is_none() && a.editor.is_some());
    // Fiche vide : fermée. Fiche commencée : gardée, avec un mot d'explication.
    escape(&mut a, false);
    assert!(a.editor.is_none());
    let _ = a.update(Msg::NewSession);
    let _ = a.update(Msg::Editor(Ed::Host("10.1.2.3".into())));
    escape(&mut a, false);
    assert!(a.editor.is_some());
    assert!(a.toasts.last().unwrap().text.starts_with("Fiche modifiée"));
    let _ = a.update(Msg::Editor(Ed::Cancel));

    // Commande favorite : pareil ; ✕ abandonne.
    let id = snippet(&mut a, "Arrêt", "reboot", "", "F9");
    a.snippet_form.as_mut().unwrap().content = iced::widget::text_editor::Content::with_text("reboot -f");
    escape(&mut a, false);
    assert!(a.snippets_open);
    let _ = a.update(Msg::CloseSnippets);
    assert!(!a.snippets_open);

    // Préférences : F9 n'y prépare aucune commande, Suppr n'y vise aucun fichier.
    a.tabs[0].files.entries = entries(&["a"]);
    a.tabs[0].files.selected = vec!["a".into()];
    let _ = a.update(Msg::OpenPrefs);
    let _ = a.update(Msg::Key(Key::Named(Named::F9), Modifiers::empty(), false));
    let _ = a.update(Msg::Key(Key::Named(Named::Delete), Modifiers::empty(), false));
    assert!(a.snippet_confirm.is_none() && !a.tabs[0].files.confirm_delete);
    escape(&mut a, false);
    assert!(!a.prefs_open);

    // Commande à confirmer, puis demande sudo, puis case « Renommer ».
    let _ = a.update(Msg::Key(Key::Named(Named::F9), Modifiers::empty(), false));
    assert_eq!(a.snippet_confirm, Some((id, 0)));
    a.tabs[0].files.sudo_ask = Some(Pending::Mkdir("/etc/x".into()));
    let _ = a.update(Msg::RenameStart);
    assert!(a.tabs[0].files.rename.is_some());
    // Dans un champ, Échap arrive déjà pris : il ne ferme que la case de saisie.
    escape(&mut a, true);
    assert!(a.tabs[0].files.rename.is_none() && a.snippet_confirm.is_some());
    escape(&mut a, false);
    assert!(a.snippet_confirm.is_none() && a.tabs[0].files.sudo_ask.is_some());
    escape(&mut a, false);
    assert!(a.tabs[0].files.sudo_ask.is_none());
}

#[tokio::test(flavor = "multi_thread")]
async fn connexion_annulee_puis_reponse_en_retard() {
    let mut a = app();
    let tab = connected(&mut a);
    a.tabs[0].files.conn = Conn::Connecting;
    let _ = a.view();
    assert!(a.tabs[0].files.connect_task.is_some());
    let _ = a.update(Msg::CancelConnect);
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)) && a.tabs[0].files.connect_task.is_none());
    let late = testutil::fake_target().await.0;
    let _ = a.update(Msg::Connected(tab, Ok(late)));
    assert!(matches!(a.tabs[0].files.conn, Conn::Failed(_)), "connexion annulée : la réponse est ignorée");
    let _ = a.view();
}

#[test]
fn assistant_cle_propre_a_chaque_fiche() {
    let mut a = app();
    let relay = add_session(&mut a, AuthMethod::Password, "");
    let id = add_session(&mut a, AuthMethod::Password, "");
    a.store.sessions[1].jump = Some(relay);
    let _ = a.update(Msg::EditSession(id));
    let _ = a.update(Msg::KeyAssistPw("secret".into()));
    // Relais à mot de passe : on le dit, au lieu d'essayer un mot de passe vide.
    let _ = a.update(Msg::KeyAssistRun);
    assert!(matches!(&a.key_assist.result, Some(Err(e)) if e.contains("relais")) && a.key_assist.task.is_none());
    let _ = a.update(Msg::NewSession);
    assert!(a.key_assist.password.is_empty() && a.key_assist.result.is_none());
}

#[test]
fn fermer_avec_une_fiche_commencee_demande_confirmation() {
    let mut a = app();
    let _ = a.update(Msg::NewSession);
    let _ = a.update(Msg::Editor(Ed::Host("10.1.2.3".into())));
    let _ = a.update(Msg::CloseWindow);
    assert_eq!(a.closing, Some(Closing::Window));
    assert!(a.closing_risks()[0].contains("fiche modifiée"));
    let _ = a.update(Msg::CloseConfirm(false));
    assert!(a.editor.is_some());
}

#[test]
fn historique_l_effacement_se_reconfirme() {
    let mut a = app();
    let _ = a.update(Msg::OpenHistory);
    let _ = a.update(Msg::HistoryClear);
    assert!(a.history_confirm_clear);
    let _ = a.update(Msg::CloseHistory);
    let _ = a.update(Msg::OpenHistory);
    assert!(!a.history_confirm_clear, "un clic oublié ne compte plus");
}

/// Windows ignore la casse : les deux fichiers s'écriraient l'un sur l'autre.
#[cfg(windows)]
#[test]
fn recuperer_deux_noms_qui_ne_different_que_par_la_casse() {
    let mut a = app();
    connected(&mut a);
    a.tabs[0].files.entries = entries(&["README", "readme"]);
    a.tabs[0].files.local_dir = testutil::temp_dir("casse");
    std::fs::write(a.tabs[0].files.local_dir.join("README"), "").unwrap();
    let _ = a.update(Msg::DownloadInto(vec!["README".into(), "readme".into()]));
    let all = &a.tabs[0].files.overwrite.as_ref().unwrap().all;
    let names: Vec<_> = all.iter().map(|p| p.local.file_name().unwrap()).collect();
    assert_eq!(names, ["README", "readme~2"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn glisser_un_fichier_illisible_vers_l_explorateur() {
    let mut a = app();
    let tab = on_target(&mut a).await;
    let Work::Download(items) = download_of("secret") else { unreachable!() };
    let f = &mut a.tabs[0].files;
    let job = running(f, Work::DragOut { items, released: false });
    let _ = a.update(Msg::MouseUp);
    assert!(matches!(a.tabs[0].files.jobs[0].work, Work::DragOut { released: true, .. }));
    let _ = a.update(Msg::Transfer(tab, job, Transfer::Denied(Denied { dir: "/etc".into(), user: "u".into(), owner: "root".into() })));
    let f = &a.tabs[0].files;
    assert!(f.status.contains("lecture refusée") && f.denied.is_none() && f.jobs.is_empty(), "{}", f.status);
}

// ------------------------------------------------------------ filtre, clavier, réouverture, commande

#[test]
fn filtre_de_la_liste() {
    let mut a = app();
    let tab = connected(&mut a);
    a.tabs[0].files.cwd = "/etc".into();
    a.tabs[0].files.entries = entries(&["Hosts", "passwd", "ssh", "sshd_config"]);
    a.tabs[0].files.selected = vec!["passwd".into(), "ssh".into()];
    let _ = a.update(Msg::Filter(Pane::Remote, "SSH".into()));
    let _ = a.view();
    assert_eq!(a.tabs[0].files.selected, ["ssh"], "un fichier caché n'est plus choisi");
    let _ = a.on_shortcut(Shortcut::SelectAll);
    assert_eq!(a.tabs[0].files.selected, ["ssh", "sshd_config"], "Ctrl+A : seulement ce qu'on voit");
    // Relu sur place (transfert fini) : filtre et sélection restent.
    let n = a.tabs[0].files.listing.start();
    let _ = a.update(Msg::Listed(tab, n, Ok(("/etc".into(), entries(&["ssh", "neuf"])))));
    assert_eq!((a.tabs[0].files.selected.as_slice(), a.tabs[0].files.filter[0].as_str()), (&["ssh".to_string()][..], "SSH"));
    // Une question en attente passe avant : Échap y répond d'abord.
    let _ = a.update(Msg::DeleteAsk);
    escape(&mut a, false);
    assert!(!a.tabs[0].files.confirm_delete && !a.tabs[0].files.filter[0].is_empty());
    escape(&mut a, false);
    assert!(a.tabs[0].files.filter[0].is_empty(), "Échap montre tout");
    // Plage avec Maj : les lignes cachées n'en font pas partie.
    a.tabs[0].files.entries = entries(&["a.log", "b.txt", "c.log"]);
    let _ = a.update(Msg::Filter(Pane::Remote, "log".into()));
    let _ = a.update(Msg::RowPress(Pane::Remote, "a.log".into()));
    let _ = a.update(Msg::Modifiers(Modifiers::SHIFT));
    let _ = a.update(Msg::RowPress(Pane::Remote, "c.log".into()));
    assert_eq!(a.tabs[0].files.selected, ["a.log", "c.log"]);
    // Autre dossier : plus de filtre.
    let n = a.tabs[0].files.listing.start();
    let _ = a.update(Msg::Listed(tab, n, Ok(("/var".into(), entries(&["lib"])))));
    assert!(a.tabs[0].files.filter[0].is_empty() && a.tabs[0].files.selected.is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn fichiers_au_clavier() {
    let mut a = app();
    let tab = on_target(&mut a).await;
    let press = |a: &mut App, k: Named| drop(a.update(Msg::Key(Key::Named(k), Modifiers::empty(), false)));
    let f = &mut a.tabs[0].files;
    f.cwd = "/etc".into();
    f.entries = entries(&["a", "b", "ssh"]);
    f.entries[2].is_dir = true;
    let sel = |a: &App| a.tabs[0].files.selected.join(",");
    press(&mut a, Named::ArrowDown);
    assert_eq!(sel(&a), "a");
    press(&mut a, Named::ArrowUp);
    assert_eq!(sel(&a), "a", "déjà en haut");
    for _ in 0..5 {
        press(&mut a, Named::ArrowDown);
    }
    assert_eq!(sel(&a), "ssh", "s'arrête en bas");

    // Une question porte sur la sélection : les touches n'y changent rien.
    let _ = a.update(Msg::DeleteAsk);
    press(&mut a, Named::ArrowUp);
    press(&mut a, Named::Enter);
    assert_eq!(sel(&a), "ssh");
    assert!(!a.tabs[0].files.listing.pending());
    let _ = a.update(Msg::CancelInline);

    press(&mut a, Named::Enter);
    assert!(a.tabs[0].files.listing.pending(), "dossier ouvert");
    let n = a.tabs[0].files.listing.start();
    let _ = a.update(Msg::Listed(tab, n, Ok(("/etc/ssh".into(), entries(&["cles"])))));
    assert_eq!(sel(&a), "");
    press(&mut a, Named::Enter);
    assert!(!a.tabs[0].files.listing.pending() && a.tabs[0].files.jobs.is_empty(), "deuxième Entrée : rien n'est choisi");
    press(&mut a, Named::Backspace);
    assert!(a.tabs[0].files.listing.pending(), "dossier parent");
    let n = a.tabs[0].files.listing.start();
    let _ = a.update(Msg::Listed(tab, n, Ok(("/etc".into(), entries(&["a", "b", "ssh"])))));
    assert_eq!(sel(&a), "ssh", "on revient sur le dossier quitté");
    // Le terminal ou un champ a pris la touche : rien.
    let _ = a.update(Msg::Key(Key::Named(Named::ArrowUp), Modifiers::empty(), true));
    assert_eq!(sel(&a), "ssh");
}

#[test]
fn onglets_retenus_puis_rouverts() {
    let mut a = app();
    connected(&mut a);
    connected(&mut a);
    let ids: Vec<u64> = a.store.sessions.iter().map(|s| s.id).collect();
    let _ = a.update(Msg::OpenLocalTerm);
    assert_eq!(a.store.layout.open_tabs, ids, "sans le terminal local");
    let _ = a.update(Msg::CloseTab(0));
    assert_eq!(a.store.layout.open_tabs, [ids[1]]);

    // Démarrage suivant ; une des sessions a été supprimée.
    let mut store = std::mem::take(&mut a.store);
    store.layout.open_tabs = vec![ids[0], 42, ids[1], ids[1]];
    let mut a = App::with_store(store);
    assert_eq!(a.reopen, [ids[0], ids[1], ids[1]]);
    let _ = a.view();
    assert!(a.tabs.is_empty(), "rien ne s'ouvre sans demander");
    let _ = a.update(Msg::ReopenTabs);
    assert_eq!(a.tabs.iter().map(|t| t.session.id).collect::<Vec<_>>(), [ids[0], ids[1], ids[1]]);
    assert!(a.reopen.is_empty());
}

#[test]
fn commande_a_chaque_connexion() {
    let mut a = app();
    let id = add_session(&mut a, AuthMethod::Password, "");
    let _ = a.update(Msg::EditSession(id));
    let _ = a.view();
    let _ = a.update(Msg::Editor(Ed::OnConnect(" cd /opt && ls ".into())));
    let _ = a.update(Msg::Editor(Ed::Save));
    let _ = a.update(Msg::Connect(id));
    for _ in 0..2 {
        let (input, mut typed) = tokio::sync::mpsc::unbounded_channel();
        let (_shell, output) = tokio::sync::mpsc::unbounded_channel();
        let _ = a.update(Msg::ShellOpened(a.tabs[0].id, Ok(ShellIo(Arc::new(Mutex::new(Some((input, output))))))));
        let sent = std::iter::from_fn(|| typed.try_recv().ok()).find_map(|x| if let RemoteInput::Data(b) = x { Some(b) } else { None });
        assert_eq!(sent.as_deref(), Some(&b"cd /opt && ls\r"[..]), "une fois par shell, reconnexion comprise");
    }
}

/// Un tunnel à moitié rempli bloque « Enregistrer » : il reste visible même options repliées.
#[test]
fn options_avancees_repliees_sauf_tunnel_incomplet() {
    let mut a = app();
    let _ = a.update(Msg::NewSession);
    let _ = a.update(Msg::Editor(Ed::Host("carte".into())));
    let shown = |a: &App| iced_test::simulator(a.view()).find("Tunnels").is_ok();
    assert!(!shown(&a));
    let _ = a.update(Msg::Editor(Ed::Advanced(true)));
    assert!(shown(&a));
    let _ = a.update(Msg::Editor(Ed::Tunnel(TunnelEd::Add)));
    let _ = a.update(Msg::Editor(Ed::Advanced(false)));
    assert!(shown(&a));
    let _ = a.update(Msg::Editor(Ed::Cancel));
    let _ = a.update(Msg::NewSession);
    assert!(!shown(&a), "chaque fiche s'ouvre repliée");
}

#[test]
fn accueil_recentes_puis_favoris_sans_doublon() {
    let mut a = app();
    for (id, favorite) in [(1, true), (2, false), (3, true)] {
        let mut s = Session::new(id);
        (s.host, s.favorite) = (format!("carte{id}"), favorite);
        a.store.sessions.push(s);
    }
    a.store.layout.recent = vec![1, 2, 99]; // 99 : supprimée depuis
    let ids = |a: &App| {
        let (r, f) = a.home_sessions();
        (r.iter().map(|s| s.id).collect::<Vec<_>>(), f.iter().map(|s| s.id).collect::<Vec<_>>())
    };
    assert_eq!(ids(&a), (vec![1, 2], vec![3]));
    let _ = a.update(Msg::Connect(2));
    assert_eq!(ids(&a), (vec![2, 1], vec![3]), "la dernière ouverte passe en tête");
}
