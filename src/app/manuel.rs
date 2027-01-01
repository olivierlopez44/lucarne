//! Films du manuel (`docs/manuel`) : la vraie interface, dessinée sans fenêtre
//! avec des données de démonstration, image par image. À relancer quand
//! l'interface change :
//!
//! ```text
//! cargo test --bin lucarne manuel -- --ignored
//! ```
//!
//! Chaque film écrit ses images et un `<film>.js` (textes, curseur, zoom) que
//! lit `docs/manuel/index.html`. `captures` refait les images du README.

use super::*;
use crate::style::ic;
use iced::Vector;
use iced_test::Simulator;
use iced_test::selector::Candidate;
use lucarne::monitor::ProcSort;
use lucarne::snippets::Snippet;
use serde_json::{Value, json};
use std::sync::RwLock;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const SIZE: Size = Size::new(1200.0, 740.0);
/// Mardi 22 décembre 2026, 10 h : les dates affichées ne bougent pas d'une fois à l'autre.
pub(crate) const NOW: i64 = 1_797_930_000;
/// Le thème est commun à toute l'appli : le film en clair passe seul.
static THEME: RwLock<()> = RwLock::new(());

struct Film {
    name: &'static str,
    size: Size,
    a: App,
    at: Point,
    zoom: f32,
    /// Centre du zoom ; sinon le curseur.
    look: Option<Point>,
    /// Molette donnée à l'endroit du curseur avant chaque image (une fiche plus haute que la fenêtre).
    wheel: Option<(Point, f32)>,
    steps: Vec<Value>,
    last: Option<image::RgbImage>,
    /// Bouts des terminaux, gardés ouverts : ce qui est écrit s'affiche.
    out: Vec<UnboundedSender<Vec<u8>>>,
    keep: Vec<UnboundedReceiver<RemoteInput>>,
}

impl Film {
    fn new(name: &'static str) -> Self {
        static FONTS: std::sync::Once = std::sync::Once::new();
        let mut a = app();
        FONTS.call_once(|| {
            // Sûr : avant la création du premier moteur de rendu.
            unsafe { std::env::set_var("ICED_TEST_BACKEND", "tiny-skia") };
            let fonts = [style::INTER_BYTES, style::MONO_BYTES, style::MONO_BOLD_BYTES, style::MONO_ITALIC_BYTES, style::MONO_BOLD_ITALIC_BYTES, style::ICONS_BYTES];
            let settings = iced::Settings { fonts: fonts.into_iter().map(Into::into).chain([500, 600].map(|w| style::inter(w).into())).collect(), ..Default::default() };
            let _: Simulator<'_, Msg> = Simulator::with_size(settings.into(), SIZE, iced::widget::Space::new());
        });
        a.window_size = SIZE;
        a.store = demo();
        let old = dir().join(format!("{name}.js"));
        let _ = std::fs::remove_file(old);
        Self { name, size: SIZE, a, at: Point::new(700.0, 420.0), zoom: 1.0, look: None, wheel: None, steps: vec![], last: None, out: vec![], keep: vec![] }
    }

    fn sim(&self) -> Simulator<'_, Msg> {
        let settings = iced::Settings { default_font: style::UI, ..Default::default() };
        let mut s = Simulator::with_size(settings.into(), self.size, self.a.view());
        if let Some((at, y)) = self.wheel {
            s.point_at(at);
            s.simulate([
                Event::Mouse(iced::mouse::Event::CursorMoved { position: at }),
                Event::Mouse(iced::mouse::Event::WheelScrolled { delta: iced::mouse::ScrollDelta::Pixels { x: 0.0, y: -y } }),
            ]);
        }
        s.point_at(self.at);
        s
    }

    /// Joue des événements de souris sur l'interface, et traite ses messages.
    fn play(&mut self, events: &[iced::mouse::Event]) {
        let mut s = self.sim();
        s.simulate(events.iter().cloned().map(Event::Mouse));
        for m in s.into_messages().collect::<Vec<_>>() {
            let _ = self.a.update(m);
        }
    }

    /// Centre du `n`-ième texte affiché (icônes comprises).
    fn pos(&self, what: &str, n: usize) -> Point {
        let mut seen = 0;
        let mut s = self.sim();
        let found = s.find(move |c: Candidate<'_>| {
            let (text, at) = match c {
                Candidate::Text { content, visible_bounds, .. } => (content.to_string(), visible_bounds?),
                Candidate::TextInput { state, visible_bounds, .. } => (state.text().to_string(), visible_bounds?),
                _ => return None,
            };
            if text != what {
                return None;
            }
            seen += 1;
            (seen == n + 1).then(|| at.center())
        });
        found.unwrap_or_else(|_| panic!("{} : « {what} » ({n}) introuvable", self.name))
    }

    fn icon(&self, c: char, n: usize) -> Point {
        self.pos(&c.to_string(), n)
    }

    /// L'interface telle qu'elle est, curseur en `self.at`.
    fn render(&mut self, name: &str) -> image::RgbImage {
        // Chaque image part d'une interface neuve : pas de sortie de survol, ni de liste qui arrive.
        self.a.hovered_session = None;
        if self.a.active.is_some() {
            let f = self.f();
            (f.hovered, f.local_hovered) = (None, None);
            f.listing.cancel();
            f.local_listing.cancel();
        }
        // Le terminal annonce sa taille au premier passage, et le survol change l'affichage.
        for _ in 0..2 {
            self.play(&[iced::mouse::Event::CursorMoved { position: self.at }]);
        }
        let tmp = std::env::temp_dir().join(format!("lucarne-ui-{}", std::process::id()));
        self.sim().snapshot(&style::theme()).unwrap().matches_image(tmp.join(name)).unwrap();
        image::open(tmp.join(format!("{name}-tiny-skia.png"))).unwrap().into_rgb8()
    }

    /// Une image du film, curseur en `self.at`.
    fn shot(&mut self, text: &str) -> &mut Value {
        let name = format!("{}-{}", self.name, self.steps.len() + 1);
        let png = self.render(&name);
        save(&png, self.last.as_ref(), &dir().join(format!("{name}.png")));
        self.last = Some(png);
        let part = |p: Point| [(p.x / SIZE.width * 1000.0).round() / 10.0, (p.y / SIZE.height * 1000.0).round() / 10.0];
        self.steps.push(json!({ "texte": text, "curseur": part(self.at), "zoom": (self.zoom as f64 * 100.0).round() / 100.0, "centre": part(self.look.unwrap_or(self.at)) }));
        self.steps.last_mut().unwrap()
    }

    /// Une image où le curseur va sur `at`, puis le clic.
    fn click(&mut self, text: &str, at: Point) {
        use iced::mouse::{Button::Left, Event::*};
        self.at = at;
        self.shot(text)["clic"] = true.into();
        self.play(&[CursorMoved { position: at }, ButtonPressed(Left), ButtonReleased(Left)]);
        let _ = self.a.update(Msg::MouseUp);
    }

    /// Image de passage : même texte que la précédente, `ms` à l'écran.
    fn quick(&mut self, ms: u32) {
        let text = self.steps.last().map(|s| s["texte"].as_str().unwrap_or_default().to_string()).unwrap_or_default();
        self.shot(&text)["ms"] = ms.into();
    }

    fn focus(&mut self, zoom: f32, x: f32, y: f32) {
        self.zoom = zoom;
        self.look = Some(Point::new(x, y));
    }

    fn wide(&mut self) {
        self.zoom = 1.0;
        self.look = None;
    }

    fn end(self) {
        let js = format!("FILMS[{:?}] = {};\n", self.name, serde_json::to_string_pretty(&self.steps).unwrap());
        std::fs::write(dir().join(format!("{}.js", self.name)), js).unwrap();
        // Images d'une version plus longue du film.
        for n in self.steps.len() + 1.. {
            if std::fs::remove_file(dir().join(format!("{}-{n}.png", self.name))).is_err() {
                break;
            }
        }
    }

    // ---------------------------------------------------------- mise en scène

    fn session(&self, name: &str) -> u64 {
        self.a.store.sessions.iter().find(|s| s.name == name).unwrap().id
    }

    fn tab(&mut self) -> &mut Tab {
        let i = self.a.active.unwrap();
        &mut self.a.tabs[i]
    }

    fn f(&mut self) -> &mut Files {
        &mut self.tab().files
    }

    /// Ouvre une session et la donne pour connectée, avec ses fichiers et son shell.
    async fn connect(&mut self, name: &str) {
        let id = self.session(name);
        let _ = self.a.update(Msg::Connect(id));
        self.ready().await;
    }

    async fn ready(&mut self) {
        let user = self.tab().session.user.clone();
        let host = self.tab().session.name.to_lowercase().replace(' ', "-");
        self.f().conn = Conn::Ready(testutil::fake_target().await.0);
        self.remote_dir("/opt/passerelle", remote_files());
        self.local_dir();
        self.shell();
        self.type_out(&format!("BusyBox v1.36.1 (2026-11-03) built-in shell (ash)\r\n\r\n{}", prompt(&user, &host)));
        let t = self.tab();
        for n in 0..40 {
            t.mon.feed(&sample(n, true));
        }
    }

    fn remote_dir(&mut self, path: &str, list: Vec<Entry>) {
        let f = self.f();
        (f.cwd, f.path_input) = (path.into(), path.into());
        f.entries = list;
        remote::sort_entries(&mut f.entries, Default::default(), false);
    }

    fn local_dir(&mut self) {
        let f = self.f();
        (f.local_dir, f.local_input) = ("C:\\Projets\\passerelle".into(), "C:\\Projets\\passerelle".into());
        f.local_entries = local_files();
        f.local_listing.cancel();
        remote::sort_entries(&mut f.local_entries, Default::default(), false);
    }

    fn shell(&mut self) {
        let (input, keep) = unbounded_channel();
        let (out, output) = unbounded_channel();
        let id = self.tab().id;
        let _ = self.a.update(Msg::ShellOpened(id, Ok(ShellIo(Arc::new(Mutex::new(Some((input, output))))))));
        self.out.push(out);
        self.keep.push(keep);
        // Taille réelle du terminal avant d'écrire dedans.
        for _ in 0..2 {
            self.play(&[iced::mouse::Event::CursorMoved { position: self.at }]);
        }
    }

    /// Affiche du texte dans le terminal ouvert en `n`-ième.
    fn type_in(&mut self, n: usize, text: &str) {
        self.out[n].send(text.as_bytes().to_vec()).unwrap();
        std::thread::sleep(Duration::from_millis(150));
        let term = self.a.tabs[n].term.as_mut().unwrap();
        term.handle(iced_term::Command::ProxyToBackend(iced_term::BackendCommand::ProcessAlacrittyEvent(iced_term::AlacrittyEvent::Wakeup)));
    }

    fn type_out(&mut self, text: &str) {
        self.type_in(self.a.active.unwrap(), text);
    }

    /// Avancement du transfert `n` de la liste, à `mo` Mo/s.
    fn progress(&mut self, n: usize, part: f32, total: u64, mo: f64) {
        let run = self.f().jobs[n].run.as_mut().unwrap();
        run.progress = part;
        let (now, done) = (Instant::now(), (total as f32 * part) as u64);
        run.rate = lucarne::rate::Rate::new(now - Duration::from_secs_f64(done as f64 / (mo * 1024.0 * 1024.0)));
        run.rate.feed(done, total, now);
    }

    fn finish(&mut self, message: &str) {
        let id = self.tab().id;
        let job = self.f().jobs[0].id;
        self.f().jobs[0].run.as_mut().unwrap().rate = lucarne::rate::Rate::new(Instant::now());
        let _ = self.a.update(Msg::Transfer(id, job, Transfer::Finished(Ok(message.into()))));
    }

    /// Clic droit sur un fichier de la cible : le menu s'ouvre sous le curseur.
    fn menu(&mut self, text: &str, name: &str) {
        self.at = self.pos(name, 0);
        self.shot(text)["clic"] = true.into();
        let _ = self.a.update(Msg::FileMenuOpen(Pane::Remote, name.into()));
        self.a.file_menu.as_mut().unwrap().at = self.at;
    }
}

/// PNG à 255 couleurs, bien plus léger. Sauf pour la première image, ce qui
/// n'a pas changé reste transparent : la page empile les images.
fn save(img: &image::RgbImage, old: Option<&image::RgbImage>, file: &std::path::Path) {
    use std::collections::HashMap;
    let changed = |x, y| old.is_none_or(|o| o.get_pixel(x, y) != img.get_pixel(x, y));
    let mut count: HashMap<[u8; 3], u32> = HashMap::new();
    for (_, _, p) in img.enumerate_pixels().filter(|(x, y, _)| changed(*x, *y)) {
        *count.entry(p.0).or_default() += 1;
    }
    let mut colors: Vec<_> = count.into_iter().collect();
    colors.sort_by_key(|&(c, n)| (std::cmp::Reverse(n), c));
    // D'abord une couleur par famille (8 niveaux par canal), sinon les teintes rares, comme celles du logo, disparaissent.
    let mut seen = std::collections::HashSet::new();
    let (mut palette, rest): (Vec<_>, Vec<_>) = colors.iter().map(|c| c.0).partition(|c| seen.insert(c.map(|v| v >> 5)));
    palette.extend(rest);
    palette.truncate(255);
    let far = |a: &[u8; 3], b: &[u8; 3]| (0..3).map(|i| a[i].abs_diff(b[i]) as u32).map(|d| d * d).sum::<u32>();
    // 0 : transparent.
    let index: HashMap<[u8; 3], u8> = colors.iter().map(|(c, _)| (*c, 1 + (0..palette.len()).min_by_key(|&i| far(c, &palette[i])).unwrap() as u8)).collect();
    let data: Vec<u8> = img.enumerate_pixels().map(|(x, y, p)| if changed(x, y) { index[&p.0] } else { 0 }).collect();
    let mut e = png::Encoder::new(std::fs::File::create(file).unwrap(), img.width(), img.height());
    e.set_color(png::ColorType::Indexed);
    e.set_palette([[0; 3]].iter().chain(&palette).flatten().copied().collect::<Vec<u8>>());
    e.set_trns(vec![0]);
    e.set_compression(png::Compression::High);
    e.set_filter(png::Filter::NoFilter);
    e.write_header().unwrap().write_image_data(&data).unwrap();
}

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/manuel/films")
}

fn prompt(user: &str, host: &str) -> String {
    format!("\x1b[32m{user}@{host}\x1b[0m:\x1b[34m/opt/passerelle\x1b[0m{} ", if user == "root" { '#' } else { '$' })
}

fn demo() -> Store {
    let mut store = Store::default();
    store.layout.sidebar_width = 230.0;
    store.layout.files_width = 440.0;
    store.layout.local_height = 270.0;
    store.layout.recent = vec![2, 5];
    let list = [
        ("Passerelle", "192.168.1.50", "root", "Banc d'essai", true),
        ("Automate", "192.168.1.70", "admin", "Banc d'essai", false),
        ("Capteur nord", "192.168.1.61", "root", "Banc d'essai", false),
        ("Capteur sud", "192.168.1.62", "root", "Banc d'essai", false),
        ("Écran tactile", "192.168.1.80", "root", "Labo", false),
    ];
    for (i, (name, host, user, group, favorite)) in list.into_iter().enumerate() {
        let mut s = Session::new(i as u64 + 1);
        (s.name, s.host, s.user, s.group, s.favorite) = (name.into(), host.into(), user.into(), group.into(), favorite);
        s.key_path = "~/.ssh/id_ed25519".into();
        store.sessions.push(s);
    }
    for (i, (name, command, key, abbrev)) in
        [("Journal", "logread -f", "F6", "jj"), ("Relancer", "/etc/init.d/S90passerelle restart", "F7", "rs"), ("Redémarrer", "reboot", "F9", "rb")].into_iter().enumerate()
    {
        store.snippets.push(Snippet { id: i as u64 + 1, name: name.into(), command: command.into(), abbrev: abbrev.into(), key: key.into(), scope: Default::default(), enter: true, confirm: false });
    }
    store
}

fn files(list: &[(&str, u64, u32, i64)]) -> Vec<Entry> {
    list.iter()
        .map(|&(name, size, mode, hours)| Entry {
            name: name.trim_end_matches('/').into(),
            is_dir: name.ends_with('/'),
            size,
            mode: Some(mode),
            mtime: Some(NOW - hours * 3437),
            ..Default::default()
        })
        .collect()
}

fn remote_files() -> Vec<Entry> {
    files(&[
        ("conf/", 0, 0o755, 31),
        ("journaux/", 0, 0o755, 2),
        ("scripts/", 0, 0o755, 200),
        ("config.toml", 1843, 0o640, 5),
        ("demarrage.sh", 912, 0o755, 400),
        ("LISEZMOI.md", 3072, 0o644, 700),
        ("mesures.db", 18_874_368, 0o644, 1),
        ("passerelle", 4_404_019, 0o755, 5),
        ("passerelle.log", 88_064, 0o644, 0),
    ])
}

fn local_files() -> Vec<Entry> {
    files(&[
        ("docs/", 0, 0o755, 300),
        ("src/", 0, 0o755, 4),
        ("Cargo.toml", 684, 0o644, 90),
        ("firmware-1.4.2.img", 33_554_432, 0o644, 6),
        ("releve.csv", 58_163, 0o644, 27),
    ])
}

/// Relevé de performances numéro `n` d'une carte à quatre cœurs.
fn sample(n: u64, procs: bool) -> String {
    let sum = |c: u64| (0..=n).map(|i| 12 + (i * (7 + c * 3) + c * 11) % 30).sum::<u64>();
    let (busy, all) = ((0..4).map(sum).sum::<u64>(), (n + 1) * 100);
    let mut s = format!("@stat\ncpu  {busy} 0 0 {} 0 0 0 0 0 0\n", all * 4 - busy);
    for c in 0..4 {
        s += &format!("cpu{c} {} 0 0 {} 0 0 0 0 0 0\n", sum(c), all - sum(c));
    }
    s += "@mem\nMemTotal: 1014784 kB\nMemFree: 402000 kB\nMemAvailable: 689000 kB\nBuffers: 21000 kB\nCached: 281000 kB\nSwapTotal: 262144 kB\nSwapFree: 250000 kB\n";
    s += &format!("@load\n0.52 0.40 0.31 2/87 1234\n@up\n{} 100.00\n@net\nInter-|   Receive  |  Transmit\n face |bytes    packets\n", 273_600 + n * 2);
    s += &format!("  eth0: {} 10 0 0 0 0 0 0 {} 5 0 0 0 0 0 0\n  can0: {} 10 0 0 0 0 0 0 {} 5 0 0 0 0 0 0\n", n * 91_000, n * 32_000, n * 4000, n * 900);
    s += "@df\nFilesystem 1024-blocks Used Available Capacity Mounted on\n/dev/mmcblk0p2 7000000 2940000 4060000 42% /\n/dev/mmcblk0p1 65536 20000 45536 31% /boot\n/dev/mmcblk0p3 22000000 3300000 18700000 15% /data\n";
    s += "@temp\ncpu-thermal 54500\ngpu-thermal 48000\n@host\npasserelle\n6.6.32\n";
    if procs {
        s += "@ps\n";
        for (pid, name, state, cpu, threads, pages) in
            [(1, "init", 'S', 0, 1, 300), (212, "dropbear", 'S', 1, 1, 520), (340, "mosquitto", 'S', 3, 2, 1900), (412, "passerelle", 'R', 21, 6, 9800), (430, "can-relais", 'S', 6, 2, 1400), (501, "nginx", 'S', 2, 1, 2600), (777, "logread", 'S', 0, 1, 210), (90, "kworker/0:1", 'I', 0, 1, 0)]
        {
            s += &format!("{pid} ({name}) {state} 0 1 1 0 -1 4194560 100 0 0 0 {} 0 0 0 20 0 {threads} 0 5 1000000 {pages} 18446744073709551615\n", n * cpu);
        }
    }
    s + "@end\n"
}

// ------------------------------------------------------------------- films

/// Déclare un film : un test ignoré, lancé à la demande.
macro_rules! film {
    ($name:ident, |$f:ident| $body:block) => {
        #[tokio::test(flavor = "multi_thread")]
        #[ignore = "écrit les images de docs/manuel"]
        #[allow(clippy::await_holding_lock)]
        async fn $name() {
            let _dark = THEME.read().unwrap_or_else(|e| e.into_inner());
            let mut $f = Film::new(stringify!($name));
            $body
            $f.end();
        }
    };
}

film!(glisser, |v| {
    v.connect("Passerelle").await;
    v.wide();
    v.at = Point::new(820.0, 420.0);
    v.shot("En haut, les fichiers de la cible. En bas, ceux du PC.");
    let from = v.pos("firmware-1.4.2.img", 0);
    v.click("Attrape un fichier du PC…", from);
    let to = v.pos("mesures.db", 0) + Vector::new(20.0, 0.0);
    let id = v.tab().id;
    v.at = to;
    // La vignette est dessinée par la page, collée au curseur : ici, hors de la fenêtre.
    v.a.dnd = Some(Dnd { tab: id, src: Pane::Local, names: vec!["firmware-1.4.2.img".into()], collapse_to: None, origin: Some(from), pos: Point::new(5000.0, 0.0), active: true });
    v.shot("… et lâche-le sur la cible. La zone d'arrivée s'allume.")["glisse"] = "firmware-1.4.2.img".into();
    v.play(&[iced::mouse::Event::CursorMoved { position: to }]);
    let _ = v.a.update(Msg::MouseUp);
    v.progress(0, 0.12, 33_554_432, 11.4);
    v.focus(1.5, 420.0, 400.0);
    v.shot("La progression, la vitesse et le temps restant s'affichent.")["ms"] = 900.into();
    for p in [0.38, 0.67, 0.93] {
        v.progress(0, p, 33_554_432, 11.8);
        v.quick(700);
    }
    v.finish("firmware-1.4.2.img envoyé (32.0 Mo) · MD5 vérifié ✓");
    let mut list = remote_files();
    list.extend(files(&[("firmware-1.4.2.img", 33_554_432, 0o644, 0)]));
    v.remote_dir("/opt/passerelle", list);
    v.wide();
    v.shot("Fini : le fichier est sur la cible, et son MD5 a été comparé.");
});

film!(connecter, |v| {
    v.a.store.sessions.remove(0);
    let at = v.icon(ic::PLUS, 0);
    v.click("Clique sur + pour créer une session.", at);
    v.focus(1.35, 715.0, 330.0);
    for ed in [Ed::Name("Passerelle".into()), Ed::Group("Banc d'essai".into()), Ed::Favorite(true)] {
        let _ = v.a.update(Msg::Editor(ed));
    }
    v.at = v.pos("Hôte", 0) + Vector::new(120.0, 28.0);
    v.shot("Donne-lui un nom et, si tu veux, un groupe.");
    let _ = v.a.update(Msg::Editor(Ed::Host("192.168.1.50".into())));
    let at = v.pos("Mot de passe", 0);
    v.click("Tape l'adresse, puis choisis : clé SSH ou mot de passe.", at);
    v.wheel = Some((Point::new(715.0, 400.0), 3000.0));
    v.focus(1.35, 715.0, 480.0);
    let at = v.pos("Enregistrer", 0);
    v.click("Enregistre. Le mot de passe, lui, n'est jamais écrit sur le disque.", at);
    v.wheel = None;
    v.wide();
    // Sur l'icône : au survol, des boutons prennent la place du nom.
    let at = Point::new(30.0, v.pos("Passerelle", 0).y);
    v.click("La session est dans la liste : un clic l'ouvre.", at);
    v.local_dir();
    let _ = v.a.update(Msg::Secret("motdepasse".into()));
    v.focus(1.35, 400.0, 250.0);
    let at = v.pos("Connecter", 0);
    v.click("Tape le mot de passe de la cible.", at);
    let kp = russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[9; 32]);
    let key = russh::keys::PrivateKey::from(kp).public_key().clone();
    let id = v.tab().id;
    let _ = v.a.update(Msg::Connected(id, Err(ConnectError::UnknownHost { host: "192.168.1.50".into(), port: 22, fingerprint: "SHA256:q7Jm0vXc2RrY5tLw8ZkPfN1sBhUeDgA4oKxTiM9yVQE".into(), key })));
    let at = v.pos("Faire confiance et se connecter", 0);
    v.click("La première fois, vérifie l'empreinte de la cible, puis accepte.", at);
    v.ready().await;
    v.wide();
    v.at = Point::new(900.0, 400.0);
    v.shot("Connecté : fichiers au centre, terminal à droite, par la même connexion.");
});

film!(cle, |v| {
    let id = v.session("Automate");
    v.a.store.sessions[1].key_path.clear();
    let _ = v.a.update(Msg::EditSession(id));
    let _ = v.a.update(Msg::KeyAssistPw("motdepasse".into()));
    v.wheel = Some((Point::new(715.0, 400.0), 250.0));
    let at = v.pos("Créer et installer", 0);
    v.focus(1.5, at.x - 150.0, at.y);
    v.click("Dans la fiche, tape une fois le mot de passe de la cible.", at);
    v.quick(1200);
    let _ = v.a.update(Msg::KeyAssistDone(Ok("~/.ssh/lucarne_ed25519".into())));
    v.shot("Clé créée, installée et vérifiée : plus jamais de mot de passe à taper.");
});

film!(recuperer, |v| {
    v.connect("Passerelle").await;
    v.focus(1.35, 450.0, 330.0);
    let at = v.pos("journaux", 0);
    v.click("Clique sur un élément de la cible, fichier ou dossier.", at);
    let _ = v.a.update(Msg::Modifiers(Modifiers::CTRL));
    let at = v.pos("mesures.db", 0);
    v.click("Ctrl+clic en ajoute d'autres. Maj+clic prend toute une plage.", at);
    let _ = v.a.update(Msg::Modifiers(Modifiers::empty()));
    let at = v.icon(ic::DOWNLOAD, 0);
    v.click("Clique sur Récupérer, ou glisse le tout vers « Ce PC ».", at);
    v.progress(0, 0.31, 19_300_000, 9.6);
    v.shot("Le dossier arrive entier, avec ses sous-dossiers.")["ms"] = 900.into();
    v.progress(0, 0.78, 19_300_000, 10.1);
    v.quick(800);
    v.finish("14 fichiers récupérés (18.4 Mo)");
    let mut list = local_files();
    list.extend(files(&[("journaux/", 0, 0o755, 0), ("mesures.db", 18_874_368, 0o644, 0)]));
    v.f().local_entries = list;
    remote::sort_entries(&mut v.f().local_entries, Default::default(), false);
    v.wide();
    v.shot("Tout est dans le dossier du PC affiché en bas.");
});

film!(explorateur, |v| {
    v.connect("Passerelle").await;
    v.at = Point::new(450.0, 330.0);
    v.a.hovering_file = true;
    v.shot("Glisse des fichiers ou des dossiers depuis l'Explorateur Windows : la zone de dépôt s'affiche.");
});

film!(menu, |v| {
    v.connect("Passerelle").await;
    v.focus(1.4, 480.0, 380.0);
    v.menu("Clic droit sur un fichier : tout ce qu'on peut en faire.", "demarrage.sh");
    let at = v.pos("Droits…", 0);
    v.click("Récupérer, modifier, renommer, changer les droits, copier le chemin, supprimer.", at);
    v.at = v.pos("OK", 0);
    v.shot("Les droits s'écrivent en octal (755) ou en symboles (u+x), sur un ou plusieurs fichiers.");
});

film!(copier, |v| {
    let mut s = Session::new(9);
    (s.name, s.host, s.user, s.key_path) = ("PC de build".into(), "10.0.0.12".into(), "dev".into(), "~/.ssh/id_ed25519".into());
    v.a.store.sessions.push(s);
    v.connect("Passerelle").await;
    v.remote_dir("/tmp", files(&[("journal.txt", 5120, 0o644, 3)]));
    v.connect("PC de build").await;
    v.remote_dir("/home/dev/buildroot/output/images", files(&[("bzImage", 9_437_184, 0o644, 0), ("rootfs.ext4", 125_829_120, 0o644, 0), ("rootfs.tar", 88_080_384, 0o644, 0), ("update.img", 73_400_320, 0o644, 0)]));
    v.focus(1.35, 480.0, 280.0);
    v.menu("Deux onglets connectés : le PC de build et la carte. Clic droit sur l'image…", "update.img");
    let at = v.pos("Envoyer vers Passerelle", 0);
    v.click("… puis « Envoyer vers Passerelle ». À droite, le dossier d'arrivée.", at);
    v.progress(0, 0.35, 73_400_320, 10.8);
    v.at = Point::new(850.0, 420.0);
    v.a.toasts.clear();
    v.shot("L'onglet de la carte s'affiche. Rien n'est écrit sur ton PC.");
    v.progress(0, 0.8, 73_400_320, 11.0);
    v.quick(900);
    v.finish("update.img copié depuis PC de build (70.0 Mo) · MD5 vérifié ✓");
    v.f().entries.push(Entry { name: "update.img".into(), size: 73_400_320, mtime: Some(NOW), ..Default::default() });
    v.wide();
    v.shot("Le fichier est arrivé et vérifié. Reste à lancer la mise à jour, par exemple avec une commande favorite.");
});

film!(editer, |v| {
    v.connect("Passerelle").await;
    v.focus(1.4, 480.0, 340.0);
    v.menu("Clic droit sur le fichier à modifier…", "config.toml");
    let at = v.pos("Modifier sur le PC", 0);
    v.click("… puis « Modifier sur le PC ». Il s'ouvre dans ton éditeur.", at);
    let edit = RemoteEdit {
        remote_path: "/opt/passerelle/config.toml".into(),
        local: "config.toml".into(),
        stamp: None,
        unsent: false,
        abandon: false,
        uploading: false,
        saves: 0,
        base_md5: None,
        sent_md5: None,
        conflict: None,
    };
    v.f().jobs.clear();
    v.f().edits.push(edit);
    v.at = Point::new(850.0, 480.0);
    v.shot("Le fichier est suivi tant qu'il est dans cette liste.");
    v.f().edits[0].uploading = true;
    v.shot("Enregistre dans ton éditeur : il repart tout seul sur la cible.");
    (v.f().edits[0].uploading, v.f().edits[0].saves) = (false, 1);
    v.a.notify("config.toml enregistré sur la cible · MD5 vérifié ✓".into());
    v.wide();
    v.shot("Arrivé et vérifié. Recommence autant de fois que tu veux.");
    v.a.toasts.clear();
    (v.f().edits[0].conflict, v.f().edits[0].unsent) = (Some("x".into()), true);
    v.focus(1.4, 480.0, 340.0);
    v.at = v.pos("Ouvrir leur version", 0);
    v.shot("Si quelqu'un l'a changé entre-temps, rien n'est écrasé : c'est toi qui choisis.");
});

film!(sudo, |v| {
    v.connect("Automate").await;
    v.remote_dir("/etc", files(&[("init.d/", 0, 0o755, 900), ("network/", 0, 0o755, 900), ("fstab", 412, 0o644, 900), ("hostname", 9, 0o644, 900), ("mosquitto.conf", 1201, 0o644, 300), ("passwd", 822, 0o644, 900)]));
    let _ = v.a.update(Msg::RowPress(Pane::Local, "releve.csv".into()));
    let _ = v.a.update(Msg::MouseUp);
    v.f().local_entries.insert(2, Entry { name: "automate.conf".into(), size: 734, mtime: Some(NOW), ..Default::default() });
    v.focus(1.35, 450.0, 420.0);
    let at = v.pos("automate.conf", 0);
    v.click("Connecté en « admin », envoie un fichier dans /etc.", at);
    let at = v.pos("Envoyer", 0);
    v.click("Ce dossier appartient à root…", at);
    let (id, job) = (v.tab().id, v.f().jobs[0].id);
    let _ = v.a.update(Msg::Transfer(id, job, Transfer::Denied(Denied { dir: "/etc".into(), user: "admin".into(), owner: "root".into() })));
    v.focus(1.35, 450.0, 280.0);
    let at = v.pos("Passer par sudo", 0);
    v.click("Lucarne explique le refus et propose sudo.", at);
    let _ = v.a.update(Msg::Transfer(id, job, Transfer::SudoPassword));
    let _ = v.a.update(Msg::SudoInput("motdepasse".into()));
    let at = v.pos("Valider", 0);
    v.click("Le mot de passe sudo n'est demandé que s'il le faut, et reste en mémoire.", at);
    v.finish("automate.conf envoyé (734 o) · MD5 vérifié ✓");
    v.f().entries.push(Entry { name: "automate.conf".into(), size: 734, mtime: Some(NOW), ..Default::default() });
    remote::sort_entries(&mut v.f().entries, Default::default(), false);
    v.wide();
    v.shot("L'envoi refusé est rejoué tout seul.");
});

film!(filtrer, |v| {
    v.connect("Passerelle").await;
    v.focus(1.5, 450.0, 280.0);
    v.at = v.icon(ic::SEARCH, 1) + Vector::new(60.0, 0.0);
    v.shot("Au-dessus de chaque liste, un champ « Filtrer ».")["clic"] = true.into();
    for q in ["p", "pas"] {
        let _ = v.a.update(Msg::Filter(Pane::Remote, q.into()));
        v.shot("Seuls les noms qui contiennent ces lettres restent.")["ms"] = 700.into();
    }
    let at = v.pos("passerelle.log", 0);
    v.click("Un fichier caché par le filtre n'est jamais supprimé ni envoyé avec les autres.", at);
    let at = v.icon(ic::X, 1);
    v.click("La croix, ou Échap, montre tout de nouveau.", at);
    v.shot("Flèches, Entrée et Retour arrière marchent aussi dans la liste.");
});

film!(transferts, |v| {
    v.connect("Passerelle").await;
    for (name, dl) in [("firmware-1.4.2.img", false), ("mesures.db", true), ("docs", false), ("passerelle.log", true), ("releve.csv", false)] {
        let _ = v.a.update(if dl { Msg::DownloadInto(vec![name.into()]) } else { Msg::UploadPicked(None, vec![PathBuf::from("C:\\Projets\\passerelle").join(name)]) });
    }
    v.focus(1.45, 450.0, 330.0);
    for (i, p) in [0.18, 0.42, 0.05].into_iter().enumerate() {
        v.progress(i, p, 30_000_000, 5.2 - i as f64);
    }
    v.at = Point::new(850.0, 420.0);
    v.shot("Trois transferts avancent ensemble, les autres attendent leur tour.");
    let at = v.icon(ic::X, 2);
    v.click("La croix d'une ligne n'arrête que ce transfert.", at);
    for (i, p) in [0.55, 0.31, 0.22].into_iter().enumerate() {
        v.progress(i, p, 30_000_000, 5.6 - i as f64);
    }
    v.a.toasts.clear();
    v.shot("Le suivant démarre aussitôt.");
    v.at = v.pos("Tout annuler", 0);
    v.shot("« Tout annuler » vide la liste. Les fichiers déjà arrivés restent, les autres sont intacts.");
});

film!(synchroniser, |v| {
    v.a.store.layout.local_height = 400.0;
    v.connect("Passerelle").await;
    v.focus(1.35, 450.0, 480.0);
    let at = v.icon(ic::FOLDER_SYNC, 0);
    v.click("Ouvre le même dossier des deux côtés, puis clique sur l'icône de synchronisation.", at);
    v.quick(900);
    let id = v.tab().id;
    let change = |rel: &str, size, new| lucarne::remote::Change { rel: rel.into(), local: rel.into(), size, new };
    let plan = lucarne::remote::Plan {
        local: "C:\\Projets\\passerelle".into(),
        remote: "/opt/passerelle".into(),
        new_dirs: vec![],
        changes: vec![change("docs/installation.md", 4210, true), change("src/main.rs", 18_322, false), change("src/mqtt.rs", 9120, false)],
        same: 41,
        extra: 3,
        links: 0,
    };
    let _ = v.a.update(Msg::SyncReady(id, Ok(plan)));
    v.at = Point::new(850.0, 480.0);
    v.shot("« + » : nouveau. « ~ » : modifié. Le reste est déjà identique.");
    let at = v.pos("Envoyer (3)", 0);
    v.click("Seuls ces fichiers partent. Rien n'est jamais supprimé sur la cible.", at);
    v.finish("Dossier synchronisé (3 fichiers, 30.9 Ko) · MD5 vérifié ✓");
    v.wide();
    v.shot("La cible est à jour, et vérifiée.");
});

film!(favoris, |v| {
    v.connect("Passerelle").await;
    let host = prompt("root", "passerelle");
    v.focus(1.4, 900.0, 250.0);
    let at = v.pos("Relancer", 0);
    v.click("Un clic, ou la touche F7, envoie la commande.", at);
    v.type_out(&format!("/etc/init.d/S90passerelle restart\r\nArrêt de passerelle : \x1b[32mOK\x1b[0m\r\nDémarrage de passerelle : \x1b[32mOK\x1b[0m\r\n{host}"));
    v.at = Point::new(900.0, 420.0);
    v.shot("Elle part comme si tu l'avais tapée.");
    v.type_out("jj");
    v.shot("Encore plus court : tape son abréviation, ici « jj »…");
    v.type_out("\x08 \x08\x08 \x08logread -f\r\n10:42:07 \x1b[32mINFO\x1b[0m  can0 : 500 kbit/s\r\n10:42:08 \x1b[33mWARN\x1b[0m  capteur 7 : pas de réponse\r\n10:42:09 \x1b[32mINFO\x1b[0m  12 capteurs actifs\r\n");
    v.shot("… puis Entrée. Lucarne la remplace par la vraie commande.");
    let at = v.pos("Redémarrer", 0);
    v.click("L'éclair rouge signale une commande qui arrête, efface ou reflashe.", at);
    v.at = v.pos("Annuler", 0);
    v.shot("Celle-là demande toujours confirmation.");
});

film!(creer_favori, |v| {
    v.connect("Passerelle").await;
    let at = v.icon(ic::ZAP, 0);
    v.click("L'éclair, en bas à gauche, ouvre tes commandes favorites.", at);
    let _ = v.a.update(Msg::OpenSnippets(Some(2)));
    v.at = Point::new(1000.0, 620.0);
    v.shot("Un nom, une ou plusieurs lignes, une abréviation, une touche. Pour toutes les sessions, un groupe ou une seule.");
});

film!(diffuser, |v| {
    let at = v.icon(ic::LAYERS, 0);
    v.click("Ouvre toutes les cibles d'un groupe d'un seul clic.", at);
    for i in 0..v.a.tabs.len() {
        v.a.active = Some(i);
        v.ready().await;
    }
    let _ = v.a.update(Msg::SelectTab(0));
    let at = v.pos("Diffusion", 0);
    v.click("Active « Diffusion ». Une case apparaît sur chaque onglet.", at);
    let _ = v.a.update(Msg::BroadcastLine("uptime".into()));
    let at = v.pos("Envoyer", 0);
    v.click("Tape la commande une seule fois. Décoche les cibles à épargner.", at);
    let up = ["3 days, 4:10,  load average: 0.52, 0.40, 0.31", "12 days, 1:02,  load average: 0.08, 0.05, 0.01", "3 days, 4:09,  load average: 0.11, 0.09, 0.05", "41 min,  load average: 0.93, 0.71, 0.38"];
    for (i, up) in up.iter().enumerate().take(v.a.tabs.len()) {
        let (user, host) = (v.a.tabs[i].session.user.clone(), v.a.tabs[i].session.name.to_lowercase().replace(' ', "-"));
        v.type_in(i, &format!("uptime\r\n 10:42:0{i} up {up}\r\n{}", prompt(&user, &host)));
    }
    v.at = Point::new(900.0, 450.0);
    v.shot("Elle est partie sur toutes les cibles cochées.");
    v.a.toasts.clear();
    for name in ["Automate", "Capteur nord"] {
        let at = v.pos(name, 1);
        v.click("Chaque onglet garde sa propre réponse.", at);
    }
    v.shot("Chaque onglet garde sa propre réponse.");
});

film!(performances, |v| {
    v.a.store.layout.files_width = 300.0;
    v.connect("Passerelle").await;
    let at = v.icon(ic::CPU, 0);
    v.focus(1.6, 950.0, 640.0);
    v.click("Sous le terminal : processeur, mémoire, disque, réseau, température.", at);
    for n in 40..43 {
        v.tab().mon.feed(&sample(n, true));
    }
    v.wide();
    v.at = Point::new(870.0, 420.0);
    v.shot("Un clic déplie le détail. Le terminal continue de tourner derrière.");
    let at = v.pos("MÉM", 0);
    v.click("Les processus se trient par colonne.", at);
    assert_eq!(v.tab().mon.sort, ProcSort::Mem);
    v.shot("Rien à installer sur la cible : Lucarne lit /proc, même sous BusyBox.");
});

film!(chercher, |v| {
    v.connect("Passerelle").await;
    v.type_out("tail -n 9 passerelle.log\r\n");
    for (i, l) in ["\x1b[32mINFO\x1b[0m  configuration lue", "\x1b[32mINFO\x1b[0m  can0 : 500 kbit/s", "\x1b[33mWARN\x1b[0m  capteur 7 muet", "\x1b[32mINFO\x1b[0m  MQTT connecté", "\x1b[33mWARN\x1b[0m  capteur 9 muet", "\x1b[32mINFO\x1b[0m  nouvel essai", "\x1b[33mWARN\x1b[0m  capteur 7 muet", "\x1b[32mINFO\x1b[0m  12 capteurs actifs"].iter().enumerate() {
        v.type_out(&format!("10:42:{:02} {l}\r\n", i * 3));
    }
    v.type_out(&prompt("root", "passerelle"));
    v.focus(1.5, 940.0, 220.0);
    let at = v.icon(ic::SEARCH, 3);
    v.click("La loupe, ou Ctrl+Maj+F, cherche dans tout l'historique du terminal.", at);
    let _ = v.a.update(Msg::FindQuery("warn".into()));
    v.at = Point::new(940.0, 450.0);
    v.shot("Chaque résultat est surligné, et compté.");
    let _ = v.a.update(Msg::FindStep(iced_term::SearchStep::Older));
    v.shot("Entrée remonte vers les plus anciens. Échap ferme la recherche.");
});

film!(reconnecter, |v| {
    v.connect("Passerelle").await;
    v.at = Point::new(900.0, 420.0);
    v.type_out("reboot\r\n");
    v.shot("La carte redémarre, ou le câble est débranché…");
    for (attempts, ms) in [(1, 1600), (4, 700), (9, 700)] {
        let why = if attempts == 1 { "connexion interrompue" } else { "délai dépassé" };
        v.f().conn = Conn::Lost { attempts, last_try: Instant::now(), in_flight: true, last_error: why.into() };
        v.focus(1.35, 900.0, 250.0);
        v.shot("Lucarne le voit en 10 secondes et réessaie toutes les 2 secondes.")["ms"] = ms.into();
    }
    let id = v.tab().id;
    let again = testutil::fake_target().await.0;
    let _ = v.a.update(Msg::Connected(id, Ok(again)));
    v.f().listing.cancel();
    v.out.clear();
    v.shell();
    v.type_out(&format!("BusyBox v1.36.1 (2026-11-03) built-in shell (ash)\r\n\r\n{}", prompt("root", "passerelle")));
    for n in 0..3 {
        v.tab().mon.feed(&sample(n, false));
    }
    v.wide();
    v.shot("Elle répond de nouveau : terminal et fichiers reviennent, sans rien retaper.");
});

film!(tunnels, |v| {
    let id = v.session("Passerelle");
    let _ = v.a.update(Msg::EditSession(id));
    v.wheel = Some((Point::new(715.0, 400.0), 3000.0));
    let at = v.pos("Options avancées", 0);
    v.focus(1.4, 715.0, at.y);
    v.click("Dans la fiche de la session, déplie les options avancées.", at);
    let at = v.pos("Tunnel", 0);
    v.focus(1.4, 715.0, at.y);
    v.click("Clique sur « + Tunnel ».", at);
    for t in [TunnelEd::Port(0, "8080".into()), TunnelEd::Host(0, "127.0.0.1".into()), TunnelEd::Dest(0, "80".into())] {
        let _ = v.a.update(Msg::Editor(Ed::Tunnel(t)));
    }
    v.shot("Le port 8080 du PC mène au port 80 de la carte.");
    v.wheel = Some((Point::new(715.0, 400.0), 3000.0));
    let at = v.pos("Enregistrer", 0);
    v.click("Enregistre, puis connecte-toi.", at);
    v.wheel = None;
    v.connect("Passerelle").await;
    let _ = start_tunnels(v.tab());
    let id = v.tab().id;
    let _ = v.a.update(Msg::Tunnel(id, 0, remote::TunnelState::Open));
    let name = v.tab().session.tunnels[0].to_string();
    v.at = v.pos(&name, 0);
    v.focus(1.5, 450.0, 200.0);
    v.shot("Vert : c'est ouvert. Un clic copie l'adresse à coller dans ton navigateur.");
});

film!(serie, |v| {
    let _ = v.a.update(Msg::NewSession);
    let port = |name: &str, detail: &str| serial::Port { name: name.into(), detail: detail.into() };
    v.a.serial_ports = vec![port("COM3", "CP2102 USB to UART"), port("COM5", "FT232R USB UART")];
    let _ = v.a.update(Msg::Editor(Ed::Name("Console carte".into())));
    v.focus(1.35, 715.0, 330.0);
    let at = v.pos("Port série", 0);
    v.click("Dans une nouvelle session, choisis « Port série ».", at);
    v.a.serial_ports = vec![port("COM3", "CP2102 USB to UART"), port("COM5", "FT232R USB UART")];
    let at = v.pos("COM3 · CP2102 USB to UART", 0);
    v.click("Les adaptateurs branchés sont proposés. 115200 8N1 convient presque toujours.", at);
    // Port inventé pour la connexion : ne jamais ouvrir un vrai port du PC.
    let real = v.a.editor.as_ref().unwrap().serial.clone().unwrap();
    let _ = v.a.update(Msg::Editor(Ed::Serial(Some(serial::Settings { port: "/n/existe/pas".into(), ..real.clone() }))));
    let _ = v.a.update(Msg::Editor(Ed::Save));
    let id = v.session("Console carte");
    let _ = v.a.update(Msg::Connect(id));
    v.a.store.sessions.last_mut().unwrap().serial = Some(real.clone());
    v.tab().session.serial = Some(real);
    v.f().conn = Conn::SerialOpen;
    v.shell();
    v.type_out("U-Boot 2024.01 (Nov 03 2026 - 09:12:44 +0000)\r\n\r\nCPU:   ARMv7 rev 5 at 792 MHz\r\nDRAM:  1 GiB\r\nMMC:   FSL_SDHC: 0, FSL_SDHC: 1\r\nNet:   eth0\r\nHit any key to stop autoboot:  0\r\n=> ");
    v.wide();
    v.at = Point::new(800.0, 420.0);
    v.shot("La console de démarrage s'affiche. Le clavier va à la carte.");
    v.f().conn = Conn::Lost { attempts: 2, last_try: Instant::now(), in_flight: true, last_error: "port absent".into() };
    v.shot("Débranchée ? L'affichage reste, et le port est rouvert dès qu'il revient.");
    v.f().conn = Conn::SerialOpen;
    let at = v.pos("Libérer le port", 0);
    v.click("« Libérer le port » le prête à un outil de flash, sans fermer l'onglet.", at);
    v.at = v.pos("Reprendre", 0);
    v.shot("« Reprendre » ramène la console.");
});

film!(ecran, |v| {
    let _ = v.a.update(Msg::NewSession);
    let _ = v.a.update(Msg::Editor(Ed::Name("Pupitre".into())));
    let _ = v.a.update(Msg::Editor(Ed::Group("Labo".into())));
    let _ = v.a.update(Msg::Editor(Ed::Host("192.168.1.90".into())));
    v.focus(1.35, 715.0, 330.0);
    let at = v.pos("VNC", 0);
    v.click("Dans une nouvelle session, choisis « VNC » ou « RDP ».", at);
    v.at = Point::new(1050.0, 560.0);
    v.shot("Seule l'adresse est obligatoire.");
    let _ = v.a.update(Msg::Editor(Ed::Save));
    let id = v.session("Pupitre");
    let _ = v.a.update(Msg::Connect(id));
    v.f().conn = Conn::NeedSecret;
    let print = "3F:9A:71:C4:0E:55:B2:8D:19:E7:60:AB:4C:D3:22:F8:91:5B:7E:06:CA:34:88:1D:F0:6B:A9:42:DE:17:73:C5";
    v.tab().vnc.as_mut().unwrap().problem = Some(lucarne::vnc::Problem::Certificate { fingerprint: print.into(), changed: false });
    v.focus(1.35, 715.0, 400.0);
    v.at = v.pos("Faire confiance et se connecter", 0);
    v.shot("Au premier contact, vérifie l'empreinte du certificat.")["clic"] = true.into();
    v.tab().vnc.as_mut().unwrap().problem = Some(lucarne::vnc::Problem::Password(None));
    let _ = v.a.update(Msg::Secret("motdepasse".into()));
    v.at = v.pos("Connecter", 0);
    v.shot("Puis tape le mot de passe : l'écran distant s'ouvre dans l'onglet.");
});

film!(local, |v| {
    let id = v.a.new_id();
    let mut s = Session::new(0);
    (s.name, s.host) = ("Ce PC".into(), "PowerShell 7".into());
    v.a.tabs.push(Tab::local(id, s, "C:\\Projets\\passerelle".into()));
    v.a.active = Some(0);
    v.local_dir();
    v.shell();
    v.type_out("PowerShell 7.5.4\r\n\x1b[32mPS\x1b[0m C:\\Projets\\passerelle> cargo build --release\r\n   \x1b[32;1mCompiling\x1b[0m passerelle v1.4.2\r\n    \x1b[32;1mFinished\x1b[0m `release` profile in 21.4s\r\n\x1b[32mPS\x1b[0m C:\\Projets\\passerelle> ");
    v.at = v.pos("Terminal local", 0);
    v.shot("« Terminal local » ouvre un shell de ton PC, avec tes fichiers à côté.");
});

film!(journal, |v| {
    v.connect("Passerelle").await;
    v.focus(1.5, 940.0, 200.0);
    v.at = v.icon(ic::REC, 0);
    v.shot("Le rond, au-dessus du terminal, enregistre tout ce qui s'affiche.")["clic"] = true.into();
    v.tab().log_path = Some("journal.log".into());
    v.type_out("./demarrage.sh\r\nLecture de config.toml\r\n12 capteurs actifs\r\n");
    v.type_out(&prompt("root", "passerelle"));
    v.at = Point::new(900.0, 380.0);
    v.shot("L'onglet porte la mention REC. Dans le fichier, chaque ligne a son heure.");
});

film!(historique, |v| {
    let item = |h: i64, session: &str, kind: &str, name: &str, path: &str, size, md5: Option<&str>, ok| history::Item {
        when: NOW - h * 1700,
        session: session.into(),
        host: String::new(),
        kind: kind.into(),
        name: name.into(),
        remote_path: path.into(),
        size,
        md5: md5.map(Into::into),
        ok,
        detail: String::new(),
    };
    v.a.history = vec![
        item(0, "Passerelle", "envoi", "firmware-1.4.2.img", "/opt/passerelle/firmware-1.4.2.img", 33_554_432, Some("9b1f0c6e2ad47e53"), true),
        item(1, "Passerelle", "édition", "config.toml", "/opt/passerelle/config.toml", 1843, Some("4e07408562bedb8b"), true),
        item(3, "Automate", "envoi", "automate.conf", "/etc/automate.conf", 734, Some("d4735e3a265e16ee"), true),
        item(4, "Capteur nord", "récupération", "mesures.db", "/data/mesures.db", 18_874_368, None, true),
        item(9, "Capteur sud", "envoi", "passerelle", "/opt/passerelle/passerelle", 4_404_019, None, false),
        item(26, "Passerelle", "synchronisation", "passerelle", "/opt/passerelle", 31_652, None, true),
    ];
    let at = v.icon(ic::HISTORY, 0);
    v.click("L'horloge, en bas à gauche, garde la trace de chaque transfert.", at);
    v.at = Point::new(1100.0, 600.0);
    v.shot("Quel fichier, sur quelle cible, quand, avec quel MD5. Le filtre cherche dans tout.");
});

film!(dossier_ssh, |v| {
    let ssh = testutil::temp_dir("manuel-ssh");
    let key = "AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl";
    std::fs::write(ssh.join("known_hosts"), ["192.168.1.50", "192.168.1.61", "192.168.1.70", "[banc.local]:2222"].map(|h| format!("{h} ssh-ed25519 {key}\n")).concat()).unwrap();
    std::fs::write(ssh.join("config"), "Host passerelle\n  HostName 192.168.1.50\n  User root\n\nHost automate\n  HostName 192.168.1.70\n  User admin\n  ProxyJump passerelle\n").unwrap();
    v.a.ssh_dir = ssh;
    let at = v.icon(ic::KEY, 0);
    v.click("La clé, en bas à gauche, ouvre ton dossier .ssh.", at);
    v.at = Point::new(1100.0, 600.0);
    v.shot("Les machines déjà acceptées, avec leur empreinte.");
    let _ = v.a.update(Msg::Ssh(SshMsg::Open(SshPage::Config)));
    v.shot("Et les raccourcis du fichier config : « ssh passerelle » marche ensuite partout, VS Code compris.");
});

film!(preferences, |v| {
    v.a.store.prefs.log_dir = "D:\\Journaux".into();
    v.a.store.prefs.editor = "code".into();
    v.a.store.prefs.local_shell = "pwsh.exe".into();
    let at = v.icon(ic::SETTINGS, 0);
    v.click("La roue dentée ouvre les préférences.", at);
    v.at = Point::new(1100.0, 600.0);
    v.focus(1.2, 715.0, 370.0);
    v.shot("Éditeur, terminal local, taille du texte, journaux, mises à jour.");
});

/// Seul film qui change de thème : il attend les autres.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "écrit les images de docs/manuel"]
#[allow(clippy::await_holding_lock)]
async fn theme() {
    let _alone = THEME.write().unwrap_or_else(|e| e.into_inner());
    let mut v = Film::new("theme");
    v.connect("Passerelle").await;
    let at = v.icon(ic::SUN, 0);
    v.click("Le soleil, en bas à gauche, passe en thème clair. Le terminal suit.", at);
    v.shot("La lune ramène le thème sombre.")["ms"] = 3000.into();
    let at = v.icon(ic::COLLAPSE, 0);
    v.click("Pour gagner de la place, réduis la barre des sessions…", at);
    v.shot("… il reste une colonne avec tes favoris.");
    v.end();
    style::set_light(false);
}

/// Images du README, dans une fenêtre plus grande. Change aussi de thème.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "écrit les images de docs/captures"]
#[allow(clippy::await_holding_lock)]
async fn captures() {
    let _alone = THEME.write().unwrap_or_else(|e| e.into_inner());
    let new = || {
        let mut v = Film::new("captures");
        v.size = Size::new(1400.0, 820.0);
        v.a.window_size = v.size;
        v.at = Point::new(1000.0, 560.0);
        v
    };
    let save = |v: &mut Film, name: &str| {
        let img = v.render(name);
        save(&img, None, &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("docs/captures").join(format!("{name}.png")));
    };
    let dir = |s: &str| format!("\x1b[34m{s}\x1b[0m");
    let ok = "\x1b[32mOK\x1b[0m";

    let mut v = new();
    v.connect("Passerelle").await;
    let host = prompt("root", "passerelle");
    v.type_out(&format!("uname -a\r\nLinux passerelle 6.6.32 #1 SMP armv7l GNU/Linux\r\n{host}"));
    v.type_out(&format!("ls\r\n{}         {}   LISEZMOI.md  \x1b[32mpasserelle\x1b[0m\r\nconfig.toml  {}    mesures.db   passerelle.log\r\n{host}", dir("conf"), dir("journaux"), dir("scripts")));
    v.type_out(&format!("/etc/init.d/S90passerelle restart\r\nArrêt de passerelle : {ok}\r\nDémarrage de passerelle : {ok}\r\n{host}"));
    v.type_out("tail -n 4 passerelle.log\r\n10:42:07 \x1b[32mINFO\x1b[0m  can0 : 500 kbit/s\r\n10:42:08 \x1b[32mINFO\x1b[0m  MQTT connecté à 192.168.1.10:1883\r\n");
    v.type_out(&format!("10:42:08 \x1b[33mWARN\x1b[0m  capteur 7 : pas de réponse, nouvel essai\r\n10:42:09 \x1b[32mINFO\x1b[0m  12 capteurs actifs\r\n{host}"));
    v.f().selected = vec!["config.toml".into()];
    v.f().local_selected = vec!["firmware-1.4.2.img".into()];
    for n in 40..62 {
        v.tab().mon.feed(&sample(n, true));
    }
    save(&mut v, "principal-sombre");
    let _ = v.a.update(Msg::ToggleTheme);
    save(&mut v, "principal-clair");
    let _ = v.a.update(Msg::ToggleTheme);
    let _ = v.a.update(Msg::MonOpen(true));
    save(&mut v, "performances");
    let _ = v.a.update(Msg::OpenSnippets(Some(2)));
    save(&mut v, "commandes");

    let mut v = new();
    for name in ["Capteur nord", "Capteur sud", "Automate"] {
        v.connect(name).await;
    }
    let _ = v.a.update(Msg::ToggleBroadcast);
    v.type_out(&format!("uptime\r\n 10:51:32 up 12 days,  3:15,  load average: 0.74, 0.61, 0.48\r\n{}", prompt("admin", "automate")));
    let _ = v.a.update(Msg::BroadcastLine("cat /etc/version".into()));
    save(&mut v, "diffusion");
}
