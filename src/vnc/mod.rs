//! Client VNC (protocole RFB 3.3 à 3.8) : connexion, mot de passe, TLS, puis
//! écran, clavier et souris. Le décodage des images est dans `decode`.
//! Protocole : https://github.com/rfbproto/rfbproto/blob/master/rfbproto.rst

mod anon;
mod decode;
pub(crate) mod tls;

use decode::Screen;
use iced::futures::{SinkExt, Stream};
use iced::widget::image::Handle;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::time::Instant;

pub const PORT: u16 = 5900;
const HANDSHAKE: Duration = Duration::from_secs(15);
/// 30 images par seconde au plus.
const FRAME: Duration = Duration::from_millis(33);
/// Texte de la cible gardé au plus (nom, erreur, presse-papiers).
const MAX_TEXT: usize = 1 << 20;

/// Réglages VNC d'une session (l'adresse et l'utilisateur sont ceux de la session).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Accepté par l'utilisateur : ce serveur ne chiffre pas.
    #[serde(default)]
    pub plain: bool,
    /// Accepté par l'utilisateur : ce serveur chiffre, mais sans certificat.
    #[serde(default)]
    pub anon: bool,
    /// Empreinte SHA-256 du certificat accepté au premier contact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cert: Option<String>,
}

#[derive(Clone)]
pub struct Params {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub settings: Settings,
}

/// Ce qui empêche la connexion ; les quatre premiers attendent une réponse.
/// Commun au VNC et au RDP, comme [`Input`] et [`Event`].
#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// Mot de passe à saisir, ou refusé (réponse du serveur).
    Password(Option<String>),
    /// Certificat jamais vu, ou différent de celui accepté.
    Certificate { fingerprint: String, changed: bool },
    /// Chiffré, mais rien ne prouve l'identité du serveur : à accepter explicitement.
    Anonymous(String),
    /// Rien n'est chiffré : à accepter explicitement.
    Plain(String),
    /// Session fermée par le serveur (RDP) : se reconnecter tout seul en rouvrirait une.
    Ended(String),
    Other(String),
}

impl From<std::io::Error> for Problem {
    fn from(e: std::io::Error) -> Self {
        Problem::Other(match e.kind() {
            std::io::ErrorKind::UnexpectedEof => "le serveur a fermé la connexion".into(),
            std::io::ErrorKind::ConnectionRefused => "rien n'écoute sur ce port (serveur arrêté ?)".into(),
            _ => e.to_string(),
        })
    }
}

impl From<String> for Problem {
    fn from(e: String) -> Self {
        Problem::Other(e)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// Touche enfoncée ou relâchée : keysym X11 (VNC), ou code clavier PC (RDP).
    Key(bool, u32),
    /// Verr Maj sur ce PC, avant la touche qui suit (RDP).
    Caps(bool),
    /// Place disponible à l'écran (RDP).
    Area(crate::rdp::Area),
    /// Boutons enfoncés (masque RFB) et position.
    Pointer(u8, u16, u16),
    Clipboard(String),
    /// Image affichée : on peut demander la suivante.
    Next,
    /// Tout redemander (l'écran a changé de taille).
    Full,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Safety {
    #[default]
    Plain,
    /// TLS sans certificat : protégé de l'écoute, pas d'un intermédiaire.
    Anonymous,
    /// TLS, avec le certificat accepté.
    Tls,
}

#[derive(Debug, Clone)]
pub enum Event {
    Open { name: String, safety: Safety, input: UnboundedSender<Input> },
    /// Écran complet. La suivante n'arrive qu'après [`Input::Next`].
    Frame(Handle),
    Clipboard(String),
    Closed(Problem),
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

struct Link {
    io: Box<dyn Io>,
    safety: Safety,
    name: String,
    size: (u16, u16),
}

/// Se connecte et suit l'écran tant que le flux est lu.
pub fn session(p: Params) -> impl Stream<Item = Event> {
    iced::stream::channel(8, async move |mut out: Out| {
        let why = match connect(&p).await {
            Ok(link) => run(link, &mut out).await,
            Err(why) => why,
        };
        let _ = out.send(Event::Closed(why)).await;
    })
}

type Out = iced::futures::channel::mpsc::Sender<Event>;

// ---------------------------------------------------------------- connexion

pub(crate) async fn dial(host: &str, port: u16) -> std::io::Result<tokio::net::TcpStream> {
    let s = tokio::net::TcpStream::connect((host, port)).await?;
    s.set_nodelay(true)?;
    // Câble débranché : sans cela, un écran immobile resterait affiché sans fin.
    let alive = socket2::TcpKeepalive::new().with_time(Duration::from_secs(10)).with_interval(Duration::from_secs(3)).with_retries(3);
    socket2::SockRef::from(&s).set_tcp_keepalive(&alive)?;
    Ok(s)
}

async fn connect(p: &Params) -> Result<Link, Problem> {
    let work = async {
        handshake(Box::new(dial(&p.host, p.port).await?), p).await
    };
    tokio::time::timeout(HANDSHAKE, work).await.unwrap_or_else(|_| Err("pas de réponse du serveur VNC".to_string().into()))
}

const NONE: u8 = 1;
const VNC_AUTH: u8 = 2;
const VENCRYPT: u8 = 19;
const TLS_NONE: u32 = 257;
const TLS_VNC: u32 = 258;
const TLS_PLAIN: u32 = 259;
const X509_NONE: u32 = 260;
const X509_VNC: u32 = 261;
const X509_PLAIN: u32 = 262;

#[derive(Clone, Copy, PartialEq)]
enum Auth {
    None,
    Vnc,
    Plain,
}

async fn handshake(mut io: Box<dyn Io>, p: &Params) -> Result<Link, Problem> {
    let mut v = [0; 12];
    io.read_exact(&mut v).await?;
    let minor = std::str::from_utf8(&v[8..11]).ok().and_then(|m| m.parse::<u32>().ok());
    let Some(minor) = minor.filter(|_| v.starts_with(b"RFB ")) else {
        return Err("ce port ne répond pas en VNC".to_string().into());
    };
    let minor = match minor {
        8.. => 8,
        7 => 7,
        _ => 3,
    };
    io.write_all(format!("RFB 003.00{minor}\n").as_bytes()).await?;

    // 3.3 : le serveur impose. Ensuite, il propose une liste.
    let offered = if minor == 3 {
        vec![io.read_u32().await? as u8]
    } else {
        let mut l = vec![0; io.read_u8().await? as usize];
        io.read_exact(&mut l).await?;
        l
    };
    if offered.is_empty() || offered == [0] {
        return Err(format!("refus du serveur : {}", text(&mut io).await?).into());
    }

    let (safety, auth) = if minor != 3 && offered.contains(&VENCRYPT) {
        io.write_all(&[VENCRYPT]).await?;
        let (secure, safety, auth) = vencrypt(io, p).await?;
        io = secure;
        (safety, auth)
    } else {
        // Le certificat accepté l'a été pour ne pas revenir en clair en silence.
        if p.settings.cert.is_some() {
            return Err(Problem::Plain("Ce serveur chiffrait la connexion jusqu'ici, et ne le propose plus. Si tu n'as rien changé dessus, méfiance.".into()));
        }
        let Some(kind) = [NONE, VNC_AUTH].into_iter().find(|t| offered.contains(t)) else {
            return Err(format!("ce serveur demande une authentification que Lucarne ne connaît pas (types {offered:?})").into());
        };
        if !p.settings.plain {
            return Err(Problem::Plain("Ce serveur ne chiffre pas la connexion : l'écran et tout ce que tu tapes circulent en clair sur le réseau.".into()));
        }
        if kind == VNC_AUTH && p.password.is_empty() {
            return Err(Problem::Password(None));
        }
        if minor != 3 {
            io.write_all(&[kind]).await?;
        }
        (Safety::Plain, if kind == VNC_AUTH { Auth::Vnc } else { Auth::None })
    };

    match auth {
        Auth::None => {}
        Auth::Vnc => {
            let mut challenge = [0; 16];
            io.read_exact(&mut challenge).await?;
            io.write_all(&answer(&p.password, challenge)).await?;
        }
        Auth::Plain => {
            let mut b = vec![];
            b.extend((p.user.len() as u32).to_be_bytes());
            b.extend((p.password.len() as u32).to_be_bytes());
            b.extend(p.user.as_bytes());
            b.extend(p.password.as_bytes());
            io.write_all(&b).await?;
        }
    }
    // Avant la 3.8, pas de résultat quand il n'y a rien à vérifier.
    if (minor == 8 || safety != Safety::Plain || auth != Auth::None) && io.read_u32().await? != 0 {
        let why = if minor == 8 { text(&mut io).await.unwrap_or_default() } else { String::new() };
        return Err(match auth {
            Auth::None => format!("refus du serveur : {why}").into(),
            _ => Problem::Password(Some(why)),
        });
    }

    // Écran partagé : les autres clients restent connectés.
    io.write_all(&[1]).await?;
    let size = (io.read_u16().await?, io.read_u16().await?);
    let mut format = [0; 16];
    io.read_exact(&mut format).await?;
    let name = text(&mut io).await?;
    Ok(Link { io, safety, name, size })
}

/// Négocie TLS (VeNCrypt 0.2), avec certificat si le serveur en a un.
async fn vencrypt(mut io: Box<dyn Io>, p: &Params) -> Result<(Box<dyn Io>, Safety, Auth), Problem> {
    let version = (io.read_u8().await?, io.read_u8().await?);
    if version < (0, 2) {
        return Err(format!("version de VeNCrypt non gérée : {}.{}", version.0, version.1).into());
    }
    io.write_all(&[0, 2]).await?;
    if io.read_u8().await? != 0 {
        return Err("le serveur refuse VeNCrypt 0.2".to_string().into());
    }
    let mut types = vec![];
    for _ in 0..io.read_u8().await? {
        types.push(io.read_u32().await?);
    }
    let order = if p.user.is_empty() { [X509_NONE, X509_VNC, X509_PLAIN, TLS_NONE, TLS_VNC, TLS_PLAIN] } else { [X509_PLAIN, X509_NONE, X509_VNC, TLS_PLAIN, TLS_NONE, TLS_VNC] };
    let Some(kind) = order.into_iter().find(|t| types.contains(t)) else {
        return Err(format!("ce serveur demande une sécurité que Lucarne ne connaît pas (types {types:?})").into());
    };
    let anonymous = [TLS_NONE, TLS_VNC, TLS_PLAIN].contains(&kind);
    if anonymous && p.settings.cert.is_some() {
        return Err(Problem::Anonymous("Ce serveur présentait un certificat jusqu'ici, et ne le fait plus. Si tu n'as rien changé dessus, méfiance.".into()));
    }
    // Qui accepte le clair accepte ce mode, plus sûr.
    if anonymous && !p.settings.anon && !p.settings.plain {
        return Err(Problem::Anonymous("Ce serveur chiffre la connexion, mais n'a pas de certificat. L'écran et le clavier sont protégés de l'écoute ; en revanche, rien ne prouve que c'est bien ta machine qui répond.".into()));
    }
    io.write_all(&kind.to_be_bytes()).await?;
    if io.read_u8().await? != 1 {
        return Err("le serveur n'a pas pu démarrer TLS (certificat absent ou illisible de son côté ?)".to_string().into());
    }
    let (io, safety): (Box<dyn Io>, _) = if anonymous {
        let io = anon::connect(io).await.map_err(|e| format!("échec de TLS : {e}"))?;
        (Box::new(io), Safety::Anonymous)
    } else {
        (Box::new(tls::connect(io, &p.host, p.settings.cert.as_deref()).await?), Safety::Tls)
    };
    // Le mot de passe n'est demandé qu'une fois le certificat accepté.
    let auth = match kind {
        X509_NONE | TLS_NONE => Auth::None,
        X509_VNC | TLS_VNC => Auth::Vnc,
        _ if p.user.is_empty() => return Err("ce serveur demande aussi un nom d'utilisateur : ajoute-le dans la fiche".to_string().into()),
        _ => Auth::Plain,
    };
    if auth != Auth::None && p.password.is_empty() {
        return Err(Problem::Password(None));
    }
    Ok((io, safety, auth))
}

/// Réponse au défi de l'authentification VNC : DES, avec les 8 premiers octets
/// du mot de passe, bits de chaque octet inversés.
fn answer(password: &str, mut challenge: [u8; 16]) -> [u8; 16] {
    use des::cipher::{BlockCipherEncrypt, KeyInit};
    let mut key = [0u8; 8];
    for (k, b) in key.iter_mut().zip(password.bytes()) {
        *k = b.reverse_bits();
    }
    let des = des::Des::new(&key.into());
    for block in challenge.chunks_exact_mut(8) {
        let mut b: [u8; 8] = block.try_into().unwrap();
        des.encrypt_block((&mut b).into());
        block.copy_from_slice(&b);
    }
    challenge
}

/// Texte précédé de sa longueur. Au-delà de `MAX_TEXT`, la suite est jetée.
async fn text<R: AsyncRead + Unpin + ?Sized>(io: &mut R) -> std::io::Result<String> {
    let len = io.read_u32().await? as usize;
    let mut buf = vec![];
    io.take(len.min(MAX_TEXT) as u64).read_to_end(&mut buf).await?;
    if len > MAX_TEXT {
        tokio::io::copy(&mut io.take((len - MAX_TEXT) as u64), &mut tokio::io::sink()).await?;
    }
    // Le protocole dit Latin-1, beaucoup de serveurs envoient de l'UTF-8.
    Ok(String::from_utf8(buf).unwrap_or_else(|e| e.into_bytes().into_iter().map(char::from).collect()))
}

// ---------------------------------------------------------------- écran

/// Ordre de préférence. ZRLE est sans perte (TigerVNC, x11vnc) ; les serveurs
/// Qt n'ont que Tight/JPEG, Zlib ou Hextile.
const ENCODINGS: [i32; 8] = [decode::ZRLE, decode::TIGHT, decode::ZLIB, decode::HEXTILE, decode::COPY_RECT, decode::RAW, decode::DESKTOP_SIZE, JPEG_QUALITY];
/// Niveau 8 sur 9. Sans niveau annoncé, un serveur n'a pas le droit au JPEG.
const JPEG_QUALITY: i32 = -24;

async fn run(link: Link, out: &mut Out) -> Problem {
    let (reader, writer) = tokio::io::split(link.io);
    let mut screen = match Screen::new(link.size.0, link.size.1) {
        Ok(s) => s,
        Err(e) => return Problem::Other(e),
    };
    let size = Arc::new(AtomicU32::new(pack(link.size)));
    let (input, rx) = unbounded_channel();
    if out.send(Event::Open { name: link.name, safety: link.safety, input: input.clone() }).await.is_err() {
        return Problem::Other(String::new());
    }
    let _ = input.send(Input::Full);
    tokio::select! {
        r = read_loop(BufReader::with_capacity(64 * 1024, reader), &mut screen, &size, &input, out) => r,
        e = write_loop(writer, rx, &size) => e.into(),
    }
}

fn pack((w, h): (u16, u16)) -> u32 {
    (w as u32) << 16 | h as u32
}

async fn read_loop<R: AsyncRead + Unpin>(mut r: R, screen: &mut Screen, size: &AtomicU32, input: &UnboundedSender<Input>, out: &mut Out) -> Problem {
    let mut last = Instant::now();
    loop {
        let step = async {
            match r.read_u8().await? {
                0 => {
                    r.read_u8().await?;
                    let changed = screen.update(&mut r).await?;
                    size.store(pack(screen.size()), Ordering::Relaxed);
                    if changed.resized {
                        // Rien à montrer tant que le contenu n'est pas arrivé.
                        let _ = input.send(Input::Full);
                    }
                    if changed.drawn {
                        tokio::time::sleep_until(last + FRAME).await;
                        last = Instant::now();
                        let _ = out.send(Event::Frame(screen.image())).await;
                    } else if !changed.resized {
                        let _ = input.send(Input::Next);
                    }
                }
                // Palette : sans objet, on demande des couleurs directes.
                1 => {
                    let mut head = [0; 5];
                    r.read_exact(&mut head).await?;
                    let n = u16::from_be_bytes([head[3], head[4]]) as u64 * 6;
                    tokio::io::copy(&mut (&mut r).take(n), &mut tokio::io::sink()).await?;
                }
                // Sonnerie.
                2 => {}
                3 => {
                    r.read_exact(&mut [0; 3]).await?;
                    let t = text(&mut r).await?;
                    let _ = out.send(Event::Clipboard(t)).await;
                }
                n => return Err(Problem::Other(format!("message VNC inconnu ({n})"))),
            }
            Ok(())
        };
        if let Err(e) = step.await {
            return e;
        }
    }
}

/// Tout ce qui attend d'être envoyé ; rien quand l'onglet est fermé.
pub(crate) async fn batch(rx: &mut UnboundedReceiver<Input>) -> Option<Vec<Input>> {
    let mut todo = vec![rx.recv().await?];
    while let Ok(x) = rx.try_recv() {
        // Une souris rapide : seule la dernière position compte.
        if let (Some(Input::Pointer(a, ..)), Input::Pointer(c, ..)) = (todo.last(), &x)
            && a == c
        {
            todo.pop();
        }
        todo.push(x);
    }
    Some(todo)
}

async fn write_loop<W: AsyncWrite + Unpin>(mut w: W, mut rx: UnboundedReceiver<Input>, size: &AtomicU32) -> std::io::Error {
    let mut b = vec![0, 0, 0, 0];
    // 32 bits, couleurs sur 24, petit-boutiste : octets R, V, B, vide.
    b.extend([32, 24, 0, 1, 0, 255, 0, 255, 0, 255, 0, 8, 16, 0, 0, 0]);
    b.extend([2, 0]);
    b.extend((ENCODINGS.len() as u16).to_be_bytes());
    ENCODINGS.iter().for_each(|e| b.extend(e.to_be_bytes()));
    loop {
        if let Err(e) = async { w.write_all(&b).await?; w.flush().await }.await {
            return e;
        }
        b.clear();
        // L'onglet est fermé : le flux va être lâché.
        let Some(todo) = batch(&mut rx).await else { return std::future::pending().await };
        for x in todo {
            encode(x, size.load(Ordering::Relaxed), &mut b);
        }
    }
}

fn encode(x: Input, size: u32, b: &mut Vec<u8>) {
    match x {
        Input::Key(down, sym) => {
            b.extend([4, down as u8, 0, 0]);
            b.extend(sym.to_be_bytes());
        }
        Input::Pointer(mask, x, y) => {
            b.extend([5, mask]);
            b.extend(x.to_be_bytes());
            b.extend(y.to_be_bytes());
        }
        Input::Clipboard(t) => {
            // shortcut: Latin-1 seulement (« € » devient « ? »), passer au presse-papiers étendu si besoin.
            let t: Vec<u8> = t.replace("\r\n", "\n").chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect();
            b.extend([6, 0, 0, 0]);
            b.extend((t.len() as u32).to_be_bytes());
            b.extend(t);
        }
        Input::Next | Input::Full => {
            b.extend([3, (x == Input::Next) as u8, 0, 0, 0, 0]);
            b.extend(size.to_be_bytes());
        }
        // RDP seulement.
        Input::Caps(_) | Input::Area(_) => {}
    }
}

#[cfg(test)]
mod tests;
