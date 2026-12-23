//! Client RDP (Bureau à distance de Windows, xrdp, GNOME), bâti sur IronRDP.
//! L'onglet, les questions et les images sont ceux du VNC (`vnc`).
//! Protocole : https://learn.microsoft.com/openspecs/windows_protocols/ms-rdpbcgr

use crate::vnc::{Event, Input, Problem, Safety, batch, dial, tls};
use iced::futures::{SinkExt, Stream};
use iced::widget::image::Handle;
use ironrdp::cliprdr::backend::CliprdrBackend;
use ironrdp::cliprdr::pdu::*;
use ironrdp::cliprdr::{CliprdrClient, CliprdrSvcMessages};
use ironrdp::connector::connection_activation::{ConnectionActivationFactory, ConnectionActivationState};
use ironrdp::connector::sspi::{credssp::NStatusCode, generator::NetworkRequest};
use ironrdp::connector::credssp::{CredsspAuth, CredsspSequence};
use ironrdp::connector::{self, ClientConnector, ConnectionOutcome, ConnectionResult, ConnectorError, ConnectorErrorKind, ConnectorResult};
use ironrdp::core::WriteBuf;
use ironrdp::displaycontrol::{client::DisplayControlClient, pdu::MonitorLayoutEntry};
use ironrdp::dvc::DrdynvcClient;
use ironrdp::graphics::image_processing::PixelFormat;
use ironrdp::pdu::input::MousePdu;
use ironrdp::pdu::input::fast_path::{FastPathInputEvent, KeyboardFlags, SynchronizeFlags};
use ironrdp::pdu::input::mouse::PointerFlags;
use ironrdp::pdu::rdp::server_error_info::{ErrorInfo, ProtocolIndependentCode as Code};
use ironrdp::session::image::DecodedImage;
use ironrdp::session::{ActiveStage, ActiveStageBuilder, ActiveStageOutput, GracefulDisconnectReason};
use ironrdp_tokio::{FramedWrite, NetworkClient, TokioFramed, connect_begin, mark_as_upgraded, perform_credssp_with_context, single_sequence_step};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::{Instant, sleep_until, timeout};
use tokio_rustls::client::TlsStream;

pub const PORT: u16 = 3389;
/// Ouvrir une session Windows peut être long.
const HANDSHAKE: Duration = Duration::from_secs(30);
/// 30 images par seconde au plus.
const FRAME: Duration = Duration::from_millis(33);
/// Fenêtre en cours de redimensionnement : on attend qu'elle se pose.
const SETTLE: Duration = Duration::from_millis(400);
/// Presse-papiers de la cible accepté au plus.
const MAX_CLIPBOARD: usize = 64 << 20;
const CAPS_LOCK: u32 = 0x3a;

/// Réglages RDP d'une session (l'adresse et l'utilisateur sont ceux de la session).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Empreinte SHA-256 du certificat accepté au premier contact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert: Option<String>,
}

/// Taille de l'écran distant, en points réels, et échelle du texte en %.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub width: u16,
    pub height: u16,
    pub scale: u32,
}

impl Area {
    /// `scale` : points réels par point de l'interface.
    pub fn new(width: f32, height: f32, scale: f32) -> Self {
        // Largeur paire, entre 200 et 8192 : imposé par le protocole.
        let (w, h) = MonitorLayoutEntry::adjust_display_size((width * scale) as u32, (height * scale) as u32);
        Self { width: w as u16, height: h as u16, scale: MonitorLayoutEntry::adjust_desktop_scale_factor((scale * 100.0).round() as u32) }
    }
}

#[derive(Clone)]
pub struct Params {
    pub host: String,
    pub port: u16,
    /// `nom`, `DOMAINE\nom` ou `nom@domaine`.
    pub user: String,
    pub password: String,
    pub settings: Settings,
    pub area: Area,
}

/// Se connecte et suit l'écran tant que le flux est lu.
pub fn session(p: Params) -> impl Stream<Item = Event> {
    iced::stream::channel(8, async move |mut out: Out| {
        let (clip, clip_rx) = unbounded_channel();
        let why = match timeout(HANDSHAKE, connect(&p, Clip(clip))).await {
            Ok(Ok((framed, link))) => run(framed, link, clip_rx, &mut out).await,
            Ok(Err(why)) => why,
            Err(_) => Problem::Other("pas de réponse du serveur RDP".into()),
        };
        let _ = out.send(Event::Closed(why)).await;
    })
}

type Out = iced::futures::channel::mpsc::Sender<Event>;
type Link = TokioFramed<TlsStream<TcpStream>>;

// ---------------------------------------------------------------- connexion

async fn connect(p: &Params, clip: Clip) -> Result<(Link, ConnectionResult), Problem> {
    let tcp = dial(&p.host, p.port).await?;
    let local = tcp.local_addr()?;
    let mut framed = TokioFramed::new(tcp);
    let mut c = ClientConnector::new(config(p), local)
        .with_static_channel(DrdynvcClient::new().with_dynamic_channel(DisplayControlClient::new(|_| Ok(vec![]))))
        .with_static_channel(CliprdrClient::new(Box::new(clip)));
    let ready = connect_begin(&mut framed, &mut c).await.map_err(|e| explain(&e, false))?;

    // Le mot de passe ne part, et n'est demandé, qu'une fois le certificat accepté.
    let tls = tls::connect(framed.into_inner_no_leftover(), &p.host, p.settings.cert.as_deref()).await?;
    let key = public_key(&tls).ok_or_else(|| "certificat du serveur illisible".to_string())?;
    mark_as_upgraded(ready, &mut c);
    // NLA : l'identité est vérifiée avant l'ouverture de l'écran. Sans elle, le serveur affiche sa page de connexion.
    let nla = c.should_perform_credssp();
    if nla && p.user.is_empty() {
        return Err("ce serveur demande un nom d'utilisateur : ajoute-le dans la fiche".to_string().into());
    }
    if nla && p.password.is_empty() {
        return Err(Problem::Password(None));
    }
    // `connect_finalize` d'IronRDP, déroulé : son futur ne peut pas changer de fil (limite de rustc).
    let mut framed = TokioFramed::new(tls);
    let mut buf = WriteBuf::new();
    if nla {
        let login = async {
            let (seq, first) = CredsspSequence::init_for_connector(&c, p.host.clone().into(), key, CredsspAuth::Ntlm)?;
            let seq = perform_credssp_with_context(&mut framed, &mut NoKerberos, &mut buf, seq, first).await?;
            c.complete_credssp(seq)
        };
        login.await.map_err(|e| explain(&e, true))?;
    }
    loop {
        single_sequence_step(&mut framed, &mut c, &mut buf).await.map_err(|e| explain(&e, false))?;
        match c.state.take_outcome() {
            Some(ConnectionOutcome::Connected(r)) => return Ok((framed, r)),
            Some(ConnectionOutcome::Redirected(_)) => return Err(redirected()),
            None => {}
        }
    }
}

fn redirected() -> Problem {
    Problem::Ended("le serveur renvoie vers une autre machine (ferme de serveurs) : Lucarne ne le gère pas".into())
}

/// Seul NTLM est utilisé : rien n'est demandé à un contrôleur de domaine.
struct NoKerberos;

impl NetworkClient for NoKerberos {
    async fn send(&mut self, _: &NetworkRequest) -> ConnectorResult<Vec<u8>> {
        Err(ConnectorError::new("Kerberos", ConnectorErrorKind::General))
    }
}

fn public_key(tls: &TlsStream<TcpStream>) -> Option<Vec<u8>> {
    use x509_cert::der::Decode;
    let cert = x509_cert::Certificate::from_der(tls.get_ref().1.peer_certificates()?.first()?).ok()?;
    Some(cert.tbs_certificate().subject_public_key_info().subject_public_key.as_bytes()?.to_vec())
}

fn config(p: &Params) -> connector::Config {
    use ironrdp::pdu::{gcc, rdp::capability_sets as caps, rdp::client_info as info};
    // `.\nom` désigne un compte de la machine distante : pas de domaine.
    let (domain, username) = p.user.split_once('\\').map_or((None, p.user.as_str()), |(d, u)| (Some(d).filter(|d| *d != "."), u));
    #[expect(deprecated, reason = "tous les champs sont à nommer")]
    connector::Config {
        credentials: connector::Credentials::UsernamePassword { username: username.into(), password: p.password.clone() },
        domain: domain.map(str::to_string),
        enable_tls: true,
        enable_credssp: true,
        enable_standard_rdp_security: false,
        autologon: !p.password.is_empty(),
        desktop_size: connector::DesktopSize { width: p.area.width, height: p.area.height },
        desktop_scale_factor: p.area.scale,
        // Sans une valeur permise ici, Windows ignore l'échelle.
        device_scale_factor: Some(100),
        desktop_physical_size: None,
        desktop_orientation: None,
        monitor_layout: None,
        monitor_extended_layout: None,
        keyboard_type: gcc::KeyboardType::IBM_ENHANCED,
        keyboard_subtype: 0,
        keyboard_layout: keyboard_layout(),
        keyboard_functional_keys_count: 12,
        ime_file_name: String::new(),
        relative_mouse_input: false,
        connection_type: gcc::ConnectionType::Lan,
        rdp_version: gcc::RdpVersion::V5_PLUS,
        bitmap: None,
        compression_type: None,
        performance_flags: info::PerformanceFlags::default(),
        // shortcut: le curseur reste une flèche, dessiner `PointerBitmap` pour avoir celui de la cible.
        enable_server_pointer: false,
        pointer_software_rendering: false,
        enable_audio_playback: false,
        enable_audio_capture: false,
        audio_playback_mode: None,
        redirect_multiple_audio_devices: false,
        multitransport_flags: None,
        support_dyn_vc_gfx_protocol: false,
        client_build: 0,
        client_name: "Lucarne".into(),
        client_dir: String::new(),
        dig_product_id: String::new(),
        platform: if cfg!(windows) { caps::MajorPlatformType::WINDOWS } else { caps::MajorPlatformType::UNIX },
        hardware_id: None,
        request_data: None,
        license_cache: None,
        timezone_info: info::TimezoneInfo::default(),
        dynamic_time_zone: None,
        alternate_shell: String::new(),
        work_dir: String::new(),
        remote_application_mode: false,
        rail_support_level: caps::RailSupportLevel::empty(),
    }
}

/// Disposition du clavier : le serveur traduit lui-même les touches.
#[cfg(windows)]
fn keyboard_layout() -> u32 {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetKeyboardLayoutNameW(name: *mut u16) -> i32;
    }
    let mut name = [0u16; 9];
    // Sûr : la fonction écrit 8 chiffres hexadécimaux et un zéro.
    if unsafe { GetKeyboardLayoutNameW(name.as_mut_ptr()) } == 0 {
        return 0;
    }
    u32::from_str_radix(&String::from_utf16_lossy(&name[..8]), 16).unwrap_or(0)
}

#[cfg(not(windows))]
fn keyboard_layout() -> u32 {
    let lang = ["LC_ALL", "LC_CTYPE", "LANG"].iter().find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()));
    layout_of(&lang.unwrap_or_default())
}

/// shortcut: déduite de la langue (0 : celle du serveur), lire le réglage de X11 ou de Wayland si ça ne suffit pas.
#[cfg(any(not(windows), test))]
fn layout_of(lang: &str) -> u32 {
    match lang.get(..5).unwrap_or_default() {
        "fr_BE" => 0x080c,
        "fr_CA" => 0x1009,
        "fr_CH" => 0x100c,
        "de_CH" => 0x0807,
        "en_GB" => 0x0809,
        "en_US" => 0x0409,
        l if l.starts_with("fr_") => 0x040c,
        l if l.starts_with("de_") => 0x0407,
        l if l.starts_with("es_") => 0x040a,
        l if l.starts_with("it_") => 0x0410,
        _ => 0,
    }
}

/// Erreur de connexion, en français quand la cause est connue.
fn explain(e: &ConnectorError, nla: bool) -> Problem {
    use ironrdp::pdu::nego::FailureCode;
    let refused = |why: &str| Problem::Password(Some(why.into()));
    match e.kind() {
        ConnectorErrorKind::AccessDenied => return refused("ce compte n'a pas le droit d'ouvrir une session à distance"),
        ConnectorErrorKind::Credssp(s) => {
            return match s.nstatus {
                Some(NStatusCode::LOGON_FAILURE | NStatusCode::WRONG_PASSWORD | NStatusCode::NO_SUCH_USER) => refused("utilisateur ou mot de passe incorrect"),
                Some(NStatusCode::PASSWORD_EXPIRED | NStatusCode::PASSWORD_MUST_CHANGE) => refused("il a expiré, change-le d'abord sur la machine"),
                Some(NStatusCode::ACCOUNT_LOCKED_OUT) => refused("compte verrouillé après trop d'essais"),
                Some(NStatusCode::ACCOUNT_DISABLED) => refused("compte désactivé"),
                Some(NStatusCode::ACCOUNT_RESTRICTION) => refused("compte limité (mot de passe vide ?)"),
                Some(NStatusCode::LOGON_TYPE_NOT_GRANTED) => refused("ce compte n'a pas le droit d'ouvrir une session à distance"),
                Some(c) => refused(c.name().unwrap_or("raison inconnue")),
                None => refused(&s.description),
            };
        }
        ConnectorErrorKind::Negotiation(f) => {
            return Problem::Other(match f.code() {
                FailureCode::SSL_NOT_ALLOWED_BY_SERVER | FailureCode::SSL_CERT_NOT_ON_SERVER => "ce serveur ne propose que l'ancien chiffrement de RDP, trop faible : active TLS de son côté".into(),
                FailureCode::ENTRA_AUTH_REQUIRED_BY_SERVER => "ce serveur demande une connexion Microsoft Entra, que Lucarne ne gère pas".into(),
                _ => format!("refus du serveur : {f}"),
            });
        }
        _ => {}
    }
    let mut cause: Option<&dyn std::error::Error> = std::error::Error::source(e);
    while let Some(c) = cause {
        if let Some(io) = c.downcast_ref::<std::io::Error>() {
            // Certains serveurs raccrochent sans rien dire quand le mot de passe est faux.
            if nla && matches!(io.kind(), std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::ConnectionReset) {
                return refused("le serveur a fermé la connexion");
            }
            return std::io::Error::new(io.kind(), io.to_string()).into();
        }
        cause = c.source();
    }
    Problem::Other(e.report().to_string())
}

/// Le serveur ferme la session.
fn ended(reason: GracefulDisconnectReason, info: Option<ErrorInfo>) -> Problem {
    Problem::Ended(match info {
        // Il revient bientôt : on guette son retour.
        Some(ErrorInfo::ProtocolIndependentCode(Code::ServerShutdown | Code::ServerReboot)) => return Problem::Other("la machine s'arrête ou redémarre".into()),
        Some(ErrorInfo::ProtocolIndependentCode(Code::DisconnectedByOtherconnection)) => "quelqu'un d'autre s'est connecté à cette session".into(),
        Some(ErrorInfo::ProtocolIndependentCode(Code::LogoffByUser | Code::RpcInitiatedLogoff)) => "session fermée".into(),
        Some(ErrorInfo::ProtocolIndependentCode(Code::RpcInitiatedDisconnect | Code::RpcInitiatedDisconnectByuser)) => "session déconnectée depuis la machine distante".into(),
        Some(ErrorInfo::ProtocolIndependentCode(Code::IdleTimeout | Code::LogonTimeout)) => "durée de session dépassée".into(),
        _ => match reason {
            GracefulDisconnectReason::Other(e) => e,
            _ => "le serveur a mis fin à la session".into(),
        },
    })
}

fn failed(e: impl std::fmt::Display) -> Problem {
    Problem::Other(format!("données RDP illisibles : {e}"))
}

// ---------------------------------------------------------------- écran

struct Live {
    framed: Link,
    stage: ActiveStage,
    image: DecodedImage,
    activation: ConnectionActivationFactory,
    /// À montrer.
    dirty: bool,
    held: Held,
    /// Texte du PC proposé à la cible.
    offered: Option<String>,
}

async fn run(framed: Link, r: ConnectionResult, mut clip: UnboundedReceiver<ClipEvent>, out: &mut Out) -> Problem {
    let mut live = Live {
        framed,
        image: DecodedImage::new(PixelFormat::RgbA32, r.desktop_size.width, r.desktop_size.height),
        stage: ActiveStageBuilder {
            static_channels: r.static_channels,
            user_channel_id: r.user_channel_id,
            io_channel_id: r.io_channel_id,
            message_channel_id: r.message_channel_id,
            share_id: r.share_id,
            compression_type: r.compression_type,
            enable_server_pointer: r.enable_server_pointer,
            pointer_software_rendering: r.pointer_software_rendering,
        }
        .build(),
        activation: r.activation_factory,
        dirty: false,
        held: Held::default(),
        offered: None,
    };
    let (input, mut rx) = unbounded_channel();
    if out.send(Event::Open { name: String::new(), safety: Safety::Tls, input }).await.is_err() {
        return Problem::Other(String::new());
    }
    // Verr Num toujours actif là-bas : le pavé envoie des chiffres, ou les flèches à part (voir `scancode`).
    if let Err(e) = live.input(&[FastPathInputEvent::SyncEvent(SynchronizeFlags::NUM_LOCK)]).await {
        return e;
    }

    let mut ready = true;
    let mut last = Instant::now() - FRAME;
    let mut resize: Option<(Area, Instant)> = None;
    loop {
        let step = tokio::select! {
            pdu = live.framed.read_pdu() => match pdu {
                Ok((action, data)) => {
                    let at = live.framed.last_read_at();
                    match live.stage.process(&mut live.image, action, &data, at) {
                        Ok(l) => live.answer(l).await,
                        Err(e) => Err(failed(e.report())),
                    }
                }
                Err(e) => Err(e.into()),
            },
            Some(todo) = batch(&mut rx) => {
                let mut events = vec![];
                for i in todo {
                    match i {
                        Input::Next => ready = true,
                        Input::Area(a) => resize = Some((a, Instant::now() + SETTLE)),
                        Input::Clipboard(t) => {
                            live.offered = Some(t);
                            let _ = live.clipboard(ClipEvent::Announce, out).await;
                        }
                        i => live.held.encode(i, &mut events),
                    }
                }
                live.input(&events).await
            }
            Some(e) = clip.recv() => live.clipboard(e, out).await,
            _ = sleep_until(last + FRAME), if live.dirty && ready => {
                (ready, live.dirty, last) = (false, false, Instant::now());
                let i = &live.image;
                let _ = out.send(Event::Frame(Handle::from_rgba(i.width().into(), i.height().into(), i.data().to_vec()))).await;
                Ok(())
            }
            _ = async { sleep_until(resize.unwrap().1).await }, if resize.is_some() => live.resize(resize.take().unwrap().0).await,
        };
        if let Err(e) = step {
            return e;
        }
    }
}

impl Live {
    async fn input(&mut self, events: &[FastPathInputEvent]) -> Result<(), Problem> {
        let l = self.stage.process_fastpath_input(&mut self.image, events).map_err(failed)?;
        self.answer(l).await
    }

    async fn write(&mut self, frame: &[u8]) -> Result<(), Problem> {
        if !frame.is_empty() {
            self.framed.write_all(frame).await?;
        }
        Ok(())
    }

    async fn answer(&mut self, l: Vec<ActiveStageOutput>) -> Result<(), Problem> {
        for o in l {
            match o {
                ActiveStageOutput::ResponseFrame(f) => self.write(&f).await?,
                ActiveStageOutput::GraphicsUpdate(_) => self.dirty = true,
                ActiveStageOutput::DeactivateAll => timeout(HANDSHAKE, self.reactivate()).await.map_err(|_| "le serveur ne répond plus".to_string())??,
                ActiveStageOutput::Terminate(why) => return Err(ended(why, self.stage.take_server_error_info())),
                ActiveStageOutput::ServerRedirection(_) => return Err(redirected()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Le serveur change la taille de l'écran : il renégocie, puis renvoie tout.
    async fn reactivate(&mut self) -> Result<(), Problem> {
        let mut seq = self.activation.create();
        let mut buf = WriteBuf::new();
        loop {
            single_sequence_step(&mut self.framed, &mut seq, &mut buf).await.map_err(|e| explain(&e, false))?;
            match seq.connection_activation_state() {
                ConnectionActivationState::Finalized { desktop_size, share_id, enable_server_pointer, pointer_software_rendering, static_channel_chunk_size, .. } => {
                    self.image = DecodedImage::new(PixelFormat::RgbA32, desktop_size.width, desktop_size.height);
                    self.dirty = false;
                    let ok = self.stage.reactivate(seq.io_channel_id(), seq.user_channel_id(), share_id, enable_server_pointer, pointer_software_rendering, static_channel_chunk_size);
                    return if ok { Ok(()) } else { Err(failed("taille de canal")) };
                }
                ConnectionActivationState::Redirected { .. } => return Err(redirected()),
                _ => {}
            }
        }
    }

    async fn resize(&mut self, a: Area) -> Result<(), Problem> {
        if (a.width, a.height) == (self.image.width(), self.image.height()) {
            return Ok(());
        }
        // Aucun canal pour cela : le serveur garde sa taille, l'image est mise à l'échelle.
        match self.stage.encode_resize(a.width.into(), a.height.into(), Some(a.scale), None) {
            Some(f) => {
                let f = f.map_err(failed)?;
                self.write(&f).await
            }
            None => Ok(()),
        }
    }

    async fn clipboard(&mut self, e: ClipEvent, out: &mut Out) -> Result<(), Problem> {
        let Some(c) = self.stage.get_svc_processor_mut::<CliprdrClient>() else { return Ok(()) };
        let l: CliprdrSvcMessages<_> = match e {
            ClipEvent::Text(t) => {
                let _ = out.send(Event::Clipboard(t)).await;
                return Ok(());
            }
            // Avant la réponse du canal, `Opened` s'en charge.
            ClipEvent::Announce if !c.is_ready() => return Ok(()),
            ClipEvent::Opened | ClipEvent::Announce => c.initiate_copy(self.offered.as_ref().map(|_| TEXT).as_slice()),
            ClipEvent::Copied => c.initiate_paste(TEXT.id()),
            ClipEvent::Wanted(f) => c.submit_format_data(match &self.offered {
                Some(t) if f == TEXT.id() => FormatDataResponse::new_unicode_string(&t.replace("\r\n", "\n").replace('\n', "\r\n")),
                _ => FormatDataResponse::new_error(),
            }),
        }
        .map_err(failed)?;
        let f = self.stage.process_svc_processor_messages(l).map_err(failed)?;
        self.write(&f).await
    }
}

// ---------------------------------------------------------------- clavier et souris

#[derive(Default)]
struct Held {
    buttons: u8,
    /// Verr Maj côté cible, et touche encore enfoncée (ses répétitions ne comptent pas).
    caps: bool,
    caps_down: bool,
}

impl Held {
    fn encode(&mut self, i: Input, out: &mut Vec<FastPathInputEvent>) {
        let mut key = |down: bool, code: u32| {
            let mut flags = if down { KeyboardFlags::empty() } else { KeyboardFlags::RELEASE };
            flags.set(KeyboardFlags::EXTENDED, code > 0xff);
            out.push(FastPathInputEvent::KeyboardEvent(flags, code as u8));
        };
        match i {
            Input::Key(down, code) => {
                if code == CAPS_LOCK {
                    self.caps ^= down && !self.caps_down;
                    self.caps_down = down;
                }
                key(down, code);
            }
            Input::Caps(on) if on != self.caps => {
                self.caps = on;
                key(true, CAPS_LOCK);
                key(false, CAPS_LOCK);
            }
            Input::Pointer(mask, x, y) => {
                let mut mouse = |flags, units| out.push(FastPathInputEvent::MouseEvent(MousePdu { flags, number_of_wheel_rotation_units: units, x_position: x, y_position: y }));
                let changed = mask ^ self.buttons;
                if changed == 0 {
                    mouse(PointerFlags::MOVE, 0);
                }
                for (bit, b) in [(1, PointerFlags::LEFT_BUTTON), (2, PointerFlags::MIDDLE_BUTTON_OR_WHEEL), (4, PointerFlags::RIGHT_BUTTON)] {
                    if changed & bit != 0 {
                        mouse(if mask & bit != 0 { b | PointerFlags::DOWN } else { b }, 0);
                    }
                }
                // Molette : un « bouton » par cran, comme en VNC.
                for (bit, axis, units) in [(8, PointerFlags::VERTICAL_WHEEL, 120), (16, PointerFlags::VERTICAL_WHEEL, -120), (32, PointerFlags::HORIZONTAL_WHEEL, -120), (64, PointerFlags::HORIZONTAL_WHEEL, 120)] {
                    if mask & bit != 0 {
                        mouse(axis, units);
                    }
                }
                self.buttons = mask & 7;
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- presse-papiers (texte seulement)

const TEXT: ClipboardFormat = ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT);

#[derive(Debug)]
enum ClipEvent {
    /// Le canal s'ouvre et attend une première annonce, même vide.
    Opened,
    /// Dire à la cible que le PC a un texte.
    Announce,
    /// Un texte a été copié sur la cible.
    Copied,
    /// La cible colle : elle demande le texte annoncé.
    Wanted(ClipboardFormatId),
    Text(String),
}

#[derive(Debug)]
struct Clip(UnboundedSender<ClipEvent>);

ironrdp::core::impl_as_any!(Clip);

impl CliprdrBackend for Clip {
    fn max_message_size(&self) -> Option<usize> {
        Some(MAX_CLIPBOARD)
    }
    fn temporary_directory(&self) -> &str {
        ""
    }
    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::empty()
    }
    fn on_request_format_list(&mut self) {
        let _ = self.0.send(ClipEvent::Opened);
    }
    fn on_remote_copy(&mut self, formats: &[ClipboardFormat]) {
        if formats.iter().any(|f| f.id() == TEXT.id()) {
            let _ = self.0.send(ClipEvent::Copied);
        }
    }
    fn on_format_data_request(&mut self, r: FormatDataRequest) {
        let _ = self.0.send(ClipEvent::Wanted(r.format));
    }
    fn on_format_data_response(&mut self, r: FormatDataResponse<'_>) {
        if let Some(t) = r.to_unicode_string().ok().filter(|t| !r.is_error() && !t.is_empty()) {
            let _ = self.0.send(ClipEvent::Text(if cfg!(windows) { t } else { t.replace("\r\n", "\n") }));
        }
    }
    fn on_ready(&mut self) {}
    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}
    // Pas de fichiers.
    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}
    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}
    fn on_lock(&mut self, _: LockDataId) {}
    fn on_unlock(&mut self, _: LockDataId) {}
}

#[cfg(test)]
mod tests;
