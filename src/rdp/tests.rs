//! Face au serveur d'IronRDP, dans le même programme.

use super::*;
use iced::futures::StreamExt;
use ironrdp::cliprdr::backend::{CliprdrBackendFactory, ClipboardMessage};
use ironrdp::displaycontrol::pdu::DisplayControlMonitorLayout;
use ironrdp_server::*;
use std::num::{NonZeroU16, NonZeroUsize};
use std::path::Path;
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

/// Donnée par `openssl x509 -fingerprint -sha256`.
const FINGERPRINT: &str = "1A:90:3F:20:D6:C5:01:E2:66:EA:22:E2:BC:C1:CF:49:FB:46:B7:6E:4E:09:99:87:08:83:2F:2A:A8:BA:67:DB";
const COLOR: [u8; 4] = [200, 40, 90, 255];
const AREA: Area = Area { width: 320, height: 240, scale: 100 };

/// Ce que la « machine » a reçu, et de quoi lui envoyer des ordres.
#[derive(Clone, Default)]
struct Machine {
    log: Arc<Mutex<Vec<String>>>,
    size: Arc<Mutex<(u16, u16)>>,
    /// Taille demandée, pas encore appliquée.
    asked: Arc<Mutex<Option<(u16, u16)>>>,
    events: Arc<Mutex<Option<UnboundedSender<ServerEvent>>>>,
}

impl Machine {
    fn log(&self, s: String) {
        self.log.lock().unwrap().push(s);
    }

    fn order(&self, e: ServerEvent) {
        self.events.lock().unwrap().as_ref().unwrap().send(e).unwrap();
    }

    /// Attend une ligne du journal.
    async fn saw(&self, want: &str) {
        for _ in 0..200 {
            if self.log.lock().unwrap().iter().any(|l| l == want) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("« {want} » jamais vu : {:?}", self.log.lock().unwrap());
    }
}

impl RdpServerInputHandler for Machine {
    fn keyboard(&mut self, e: KeyboardEvent) {
        self.log(format!("{e:?}"));
    }
    fn mouse(&mut self, e: MouseEvent) {
        self.log(format!("{e:?}"));
    }
}

struct Paint(Machine, bool);

#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Paint {
    async fn next_update(&mut self) -> ServerResult<Option<DisplayUpdate>> {
        loop {
            if let Some((w, h)) = self.0.asked.lock().unwrap().take() {
                *self.0.size.lock().unwrap() = (w, h);
                return Ok(Some(DisplayUpdate::Resize(DesktopSize { width: w, height: h })));
            }
            if !std::mem::replace(&mut self.1, true) {
                let (w, h) = *self.0.size.lock().unwrap();
                return Ok(Some(DisplayUpdate::Bitmap(BitmapUpdate {
                    x: 0,
                    y: 0,
                    width: NonZeroU16::new(w).unwrap(),
                    height: NonZeroU16::new(h).unwrap(),
                    format: ironrdp_server::PixelFormat::RgbA32,
                    data: COLOR.repeat(w as usize * h as usize).into(),
                    stride: NonZeroUsize::new(w as usize * 4).unwrap(),
                })));
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

#[async_trait::async_trait]
impl RdpServerDisplay for Machine {
    async fn size(&mut self) -> DesktopSize {
        let (width, height) = *self.size.lock().unwrap();
        DesktopSize { width, height }
    }
    async fn request_initial_size(&mut self, client: DesktopSize) -> DesktopSize {
        *self.size.lock().unwrap() = (client.width, client.height);
        client
    }
    async fn updates(&mut self, _: DisplayContext) -> ServerResult<Box<dyn RdpServerDisplayUpdates>> {
        Ok(Box::new(Paint(self.clone(), false)))
    }
    fn request_layout(&mut self, l: DisplayControlMonitorLayout) {
        let (w, h) = l.monitors()[0].dimensions();
        *self.asked.lock().unwrap() = Some((w as u16, h as u16));
    }
}

/// Presse-papiers de la machine : contient « là-bas », et note ce qu'on lui propose.
struct Board(Machine);

impl std::fmt::Debug for Board {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Board")
    }
}

ironrdp::core::impl_as_any!(Board);

impl CliprdrBackend for Board {
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }
    fn on_ready(&mut self) {
        self.0.log("presse-papiers prêt".into());
    }
    fn on_request_format_list(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    fn on_remote_copy(&mut self, f: &[ClipboardFormat]) {
        if !f.is_empty() {
            self.0.order(ServerEvent::Clipboard(ClipboardMessage::SendInitiatePaste(f[0].id())));
        }
    }
    fn on_format_data_request(&mut self, _: FormatDataRequest) {
        self.0.order(ServerEvent::Clipboard(ClipboardMessage::SendFormatData(FormatDataResponse::new_unicode_string("là-bas €"))));
    }
    fn on_format_data_response(&mut self, r: FormatDataResponse<'_>) {
        self.0.log(format!("collé : {:?}", r.to_unicode_string().unwrap()));
    }
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

impl CliprdrBackendFactory for Machine {
    fn build_cliprdr_backend(&self) -> Box<dyn CliprdrBackend> {
        Box::new(Board(self.clone()))
    }
}

impl ServerEventSender for Machine {
    fn set_sender(&mut self, s: UnboundedSender<ServerEvent>) {
        *self.events.lock().unwrap() = Some(s);
    }
}

impl CliprdrServerFactory for Machine {}

type Events = UnboundedReceiver<Event>;

/// Fait avancer la session toute seule, comme iced.
fn start(p: Params) -> Events {
    let (tx, rx) = unbounded_channel();
    tokio::spawn(async move {
        let mut s = Box::pin(session(p));
        while let Some(e) = s.next().await {
            let _ = tx.send(e);
        }
    });
    rx
}

/// Lance `client` contre un serveur, avec ou sans NLA. Compte : `olivier` / `cible`.
async fn with<T>(nla: bool, change: impl Fn(&mut Params), client: impl AsyncFnOnce(Events, Machine) -> T) -> T {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut p = Params {
        host: "127.0.0.1".into(),
        port: l.local_addr().unwrap().port(),
        user: "olivier".into(),
        password: "cible".into(),
        settings: Settings { cert: Some(FINGERPRINT.into()) },
        area: AREA,
    };
    change(&mut p);
    let m = Machine::default();
    let id = TlsIdentityCtx::init_from_paths(Path::new("tests/support/vnc/cert.pem"), Path::new("tests/support/vnc/cle.pem")).unwrap();
    let b = RdpServer::builder().with_addr(([127, 0, 0, 1], 0));
    let tls = id.make_acceptor().unwrap();
    let b = if nla { b.with_hybrid(tls, id.pub_key.clone()) } else { b.with_tls(tls) };
    let mut server = b
        .with_input_handler(m.clone())
        .with_display_handler(m.clone())
        .with_cliprdr_factory(Some(Box::new(m.clone())))
        .with_honor_client_desktop_size(Some(DesktopSize { width: 8192, height: 8192 }))
        .build();
    if nla {
        server.set_credentials(Some(Credentials { username: "olivier".into(), password: "cible".into(), domain: None }));
    }
    let serve = async {
        loop {
            let (s, _) = l.accept().await.unwrap();
            let _ = server.run_connection(s).await;
        }
    };
    tokio::select! {
        r = client(start(p), m) => r,
        () = serve => unreachable!(),
    }
}

async fn next(s: &mut Events) -> Event {
    timeout(Duration::from_secs(20), s.recv()).await.expect("rien reçu en 20 s").expect("flux terminé")
}

async fn problem(nla: bool, change: impl Fn(&mut Params)) -> Problem {
    with(nla, change, async |mut s, _| match next(&mut s).await {
        Event::Closed(p) => p,
        e => panic!("refus attendu : {e:?}"),
    })
    .await
}

async fn opens(nla: bool, change: impl Fn(&mut Params)) {
    with(nla, change, async |mut s, _| match next(&mut s).await {
        Event::Open { safety: Safety::Tls, .. } => {}
        e => panic!("ouverture attendue : {e:?}"),
    })
    .await
}

#[tokio::test]
async fn certificat_puis_mot_de_passe() {
    let unknown = Problem::Certificate { fingerprint: FINGERPRINT.into(), changed: false };
    assert_eq!(problem(true, |p| (p.settings.cert, p.password) = (None, String::new())).await, unknown, "avant tout mot de passe");
    assert_eq!(problem(false, |p| p.settings.cert = None).await, unknown);
    assert_eq!(problem(true, |p| p.settings.cert = Some("00".into())).await, Problem::Certificate { fingerprint: FINGERPRINT.into(), changed: true });
    assert_eq!(problem(true, |p| p.password.clear()).await, Problem::Password(None));
    assert!(matches!(problem(true, |p| p.user.clear()).await, Problem::Other(m) if m.contains("utilisateur")));
    for bad in [|p: &mut Params| p.password = "faux".into(), |p: &mut Params| p.user = "autre".into()] {
        let p = problem(true, bad).await;
        assert!(matches!(p, Problem::Password(Some(_))), "{p:?}");
    }
    opens(true, |_| ()).await;
    opens(true, |p| p.user = ".\\olivier".into()).await;
    // Sans NLA, c'est la page de connexion du serveur qui demande le compte.
    opens(false, |p| (p.user, p.password) = Default::default()).await;
}

#[tokio::test]
async fn autre_chose_que_rdp() {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let p = Params { host: "127.0.0.1".into(), port, user: String::new(), password: String::new(), settings: Settings::default(), area: AREA };
    let serve = async {
        let (mut s, _) = l.accept().await.unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut s, b"SSH-2.0-dropbear\r\n").await.unwrap();
        s
    };
    let (e, _s) = tokio::join!(async { next(&mut start(p)).await }, serve);
    assert!(matches!(e, Event::Closed(Problem::Other(_))), "{e:?}");
}

/// Prochaine image ; toute l'image doit être de la couleur du serveur, opaque.
async fn frame(s: &mut Events, input: &UnboundedSender<Input>) -> (u32, u32) {
    loop {
        match next(s).await {
            Event::Frame(Handle::Rgba { width, height, pixels, .. }) => {
                let _ = input.send(Input::Next);
                assert_eq!(pixels.len(), (width * height * 4) as usize);
                // Image pas encore complète : la suivante le sera.
                if pixels.chunks(4).all(|p| p[3] == 255 && p.iter().zip(COLOR).all(|(a, b)| a.abs_diff(b) < 6)) {
                    return (width, height);
                }
            }
            e => panic!("image attendue : {e:?}"),
        }
    }
}

#[tokio::test]
async fn image_clavier_souris_presse_papiers_et_taille() {
    with(true, |_| (), async |mut s, m| {
        let Event::Open { input, .. } = next(&mut s).await else { panic!() };
        assert_eq!(frame(&mut s, &input).await, (320, 240), "taille demandée par le PC");

        for i in [
            Input::Pointer(0, 10, 20),
            Input::Pointer(1, 10, 20),
            Input::Pointer(0, 10, 20),
            Input::Pointer(16, 10, 20),
            Input::Caps(true),
            Input::Key(true, 0x1e),
            Input::Key(false, 0x1e),
            Input::Key(true, 0xe038),
        ] {
            input.send(i).unwrap();
        }
        m.saw("Pressed { code: 56, extended: true, extended1: false }").await;
        let log = m.log.lock().unwrap().join("\n");
        for want in ["Synchronize", "Move { x: 10, y: 20 }", "Pressed { code: 58, extended: false, extended1: false }", "Released { code: 58, extended: false, extended1: false }", "Pressed { code: 30, extended: false, extended1: false }", "Released { code: 30, extended: false, extended1: false }"] {
            assert!(log.contains(want), "{want} absent de :\n{log}");
        }
        assert!(log.contains("button: Left, pressed: true") && log.contains("-120"), "clic et molette :\n{log}");

        m.saw("presse-papiers prêt").await;
        input.send(Input::Clipboard("d'ici\nété €".into())).unwrap();
        m.saw(r#"collé : "d'ici\r\nété €""#).await;
        m.order(ServerEvent::Clipboard(ClipboardMessage::SendInitiateCopy(vec![TEXT])));
        let e = next(&mut s).await;
        assert!(matches!(&e, Event::Clipboard(t) if t == "là-bas €"), "{e:?}");

        // Fenêtre tirée : seule la dernière taille est demandée.
        for w in [500, 600] {
            input.send(Input::Area(Area { width: w, height: 400, ..AREA })).unwrap();
        }
        assert_eq!(frame(&mut s, &input).await, (600, 400));
        input.send(Input::Key(true, 0x30)).unwrap();
        m.saw("Pressed { code: 48, extended: false, extended1: false }").await;

        // Quelqu'un prend la session : on ne la lui reprend pas tout seul.
        m.order(ServerEvent::EvictedByOtherConnection);
        let e = next(&mut s).await;
        assert!(matches!(&e, Event::Closed(Problem::Ended(m)) if m.contains("quelqu'un")), "{e:?}");
    })
    .await;
}

#[test]
fn fin_de_session_ou_coupure() {
    let why = |c| ended(GracefulDisconnectReason::ServerInitiated, Some(ErrorInfo::ProtocolIndependentCode(c)));
    assert!(matches!(why(Code::LogoffByUser), Problem::Ended(_)));
    assert!(matches!(why(Code::ServerReboot), Problem::Other(_)), "il revient : on se reconnecte");
    assert!(matches!(ended(GracefulDisconnectReason::ServerInitiated, None), Problem::Ended(_)));
}

#[test]
fn verr_maj_suit_le_pc() {
    let mut h = Held::default();
    let mut go = |i| {
        let mut out = vec![];
        h.encode(i, &mut out);
        out.len()
    };
    assert_eq!(go(Input::Caps(false)), 0, "déjà bon");
    assert_eq!(go(Input::Caps(true)), 2, "appui et relâchement");
    // Touche tenue : les répétitions ne rebasculent pas.
    assert_eq!([go(Input::Key(true, CAPS_LOCK)), go(Input::Key(true, CAPS_LOCK)), go(Input::Key(false, CAPS_LOCK))], [1; 3]);
    assert_eq!(go(Input::Caps(false)), 0);
}

#[test]
fn taille_et_clavier() {
    assert_eq!(Area::new(801.0, 600.0, 1.25), Area { width: 1000, height: 750, scale: 125 });
    assert_eq!(Area::new(801.0, 50.0, 0.7), Area { width: 560, height: 200, scale: 100 }, "largeur paire, tailles permises");
    assert_eq!((layout_of("fr_FR.UTF-8"), layout_of("fr_BE"), layout_of("C"), layout_of("")), (0x40c, 0x80c, 0, 0));
    #[cfg(windows)]
    assert_ne!(keyboard_layout(), 0);
}
