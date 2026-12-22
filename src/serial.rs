//! Port série : réglages, liste des ports, et fil qui relie un port au
//! terminal (réouverture automatique quand l'adaptateur USB revient).

use iced_term::RemoteInput;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender, error::TryRecvError};

/// Délai entre deux essais d'ouverture.
const RETRY: Duration = Duration::from_secs(1);
/// Attente maximale d'une lecture ou d'une écriture : c'est aussi le retard
/// maximal ajouté à une frappe.
const TURN: Duration = Duration::from_millis(20);

pub const BAUDS: [u32; 10] = [9600, 19200, 38400, 57600, 115200, 230400, 460800, 921600, 1_500_000, 3_000_000];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Parity {
    #[default]
    None,
    Even,
    Odd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Flow {
    #[default]
    None,
    Hardware,
    Software,
}

impl std::fmt::Display for Parity {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Parity::None => "Aucune",
            Parity::Even => "Paire",
            Parity::Odd => "Impaire",
        })
    }
}

impl std::fmt::Display for Flow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Flow::None => "Aucun",
            Flow::Hardware => "Matériel (RTS/CTS)",
            Flow::Software => "Logiciel (XON/XOFF)",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `COM3`, `/dev/ttyUSB0`…
    pub port: String,
    pub baud: u32,
    /// 7 ou 8.
    pub data_bits: u8,
    pub parity: Parity,
    /// 1 ou 2.
    pub stop_bits: u8,
    pub flow: Flow,
}

impl Default for Settings {
    /// 115200 8N1 sans contrôle de flux : le réglage habituel d'une console de boot.
    fn default() -> Self {
        Self { port: String::new(), baud: 115_200, data_bits: 8, parity: Parity::None, stop_bits: 1, flow: Flow::None }
    }
}

impl std::fmt::Display for Settings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let p = match self.parity {
            Parity::None => 'N',
            Parity::Even => 'E',
            Parity::Odd => 'O',
        };
        write!(f, "{} · {} {}{p}{}", self.port, self.baud, self.data_bits, self.stop_bits)
    }
}

/// Port présent sur le PC.
#[derive(Debug, Clone, PartialEq)]
pub struct Port {
    pub name: String,
    /// Nom de l'adaptateur USB, s'il est connu.
    pub detail: String,
}

/// Ports présents sur le PC (appel bloquant).
pub fn ports() -> Vec<Port> {
    let mut v: Vec<Port> = serialport::available_ports()
        .unwrap_or_default()
        .into_iter()
        .map(|p| Port {
            name: p.port_name,
            detail: match p.port_type {
                serialport::SerialPortType::UsbPort(u) => u.product.unwrap_or_else(|| format!("USB {:04x}:{:04x}", u.vid, u.pid)),
                _ => String::new(),
            },
        })
        .collect();
    // COM2 avant COM10.
    v.sort_by(|a, b| (a.name.len(), &a.name).cmp(&(b.name.len(), &b.name)));
    v
}

/// Port ouvert.
struct Live {
    port: Box<dyn serialport::SerialPort>,
    checked: Instant,
}

impl Read for Live {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let r = self.port.read(buf);
        // Certains pilotes Windows répondent « rien à lire » pour un
        // adaptateur débranché : on interroge le port de temps en temps.
        if r.is_err() && self.checked.elapsed() > Duration::from_secs(1) {
            self.checked = Instant::now();
            self.port.bytes_to_read()?;
        }
        r
    }
}

impl Write for Live {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.port.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.port.flush()
    }
}

fn open(s: &Settings) -> Result<Live, String> {
    use serialport::{DataBits, ErrorKind as K, FlowControl, Parity as P, StopBits};
    let b = serialport::new(s.port.trim(), s.baud)
        .data_bits(if s.data_bits == 7 { DataBits::Seven } else { DataBits::Eight })
        .parity(match s.parity {
            Parity::None => P::None,
            Parity::Even => P::Even,
            Parity::Odd => P::Odd,
        })
        .stop_bits(if s.stop_bits == 2 { StopBits::Two } else { StopBits::One })
        .flow_control(match s.flow {
            Flow::None => FlowControl::None,
            Flow::Hardware => FlowControl::Hardware,
            Flow::Software => FlowControl::Software,
        })
        .timeout(TURN);
    #[allow(unused_mut)]
    let mut port = b.open().map_err(|e| match e.kind() {
        K::NoDevice => "port absent, ou déjà ouvert par un autre programme".to_string(),
        K::Io(ErrorKind::PermissionDenied) if cfg!(unix) => {
            "accès refusé : ajoute ton compte au groupe « dialout », puis rouvre ta session".to_string()
        }
        _ => e.to_string(),
    })?;
    // Linux lève DTR et RTS à l'ouverture, pas Windows. Une carte à USB
    // intégré (Arduino, Pico…) n'envoie rien tant que DTR est bas.
    #[cfg(windows)]
    {
        let _ = port.write_data_terminal_ready(true);
        if s.flow != Flow::Hardware {
            let _ = port.write_request_to_send(true);
        }
    }
    Ok(Live { port, checked: Instant::now() })
}

/// Ce qui arrive au port, pour l'interface.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Open,
    /// Port absent, occupé ou débranché ; un nouvel essai suit.
    Lost(String),
}

const RUN: u8 = 0;
/// Port rendu aux autres programmes.
const PAUSED: u8 = 1;
/// Réglages changés : fermer puis rouvrir.
const REOPEN: u8 = 2;
const STOP: u8 = 3;

/// Commande du fil d'un port ; la lâcher ferme le port.
pub struct Link {
    state: Arc<AtomicU8>,
    settings: Arc<Mutex<Settings>>,
}

impl Link {
    /// Libère le port (pour un outil de flash, par exemple), ou le reprend.
    pub fn pause(&self, on: bool) {
        self.state.store(if on { PAUSED } else { REOPEN }, Ordering::SeqCst);
    }

    pub fn paused(&self) -> bool {
        self.state.load(Ordering::SeqCst) == PAUSED
    }

    /// Nouveaux réglages, appliqués tout de suite si le port est ouvert.
    pub fn set(&self, s: Settings) {
        *self.settings.lock().unwrap() = s;
        if !self.paused() {
            self.pause(false);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.state.store(STOP, Ordering::SeqCst);
    }
}

/// Saisie vers le port et octets reçus, à brancher sur un terminal.
pub type Pipes = (UnboundedSender<RemoteInput>, UnboundedReceiver<Vec<u8>>);

/// Démarre le fil d'un port. Le terminal garde les mêmes tuyaux d'un bout à
/// l'autre : débrancher la carte n'efface pas ce qui est affiché.
pub fn start(s: Settings) -> (Link, Pipes, UnboundedReceiver<Event>) {
    let link = Link { state: Arc::new(AtomicU8::new(RUN)), settings: Arc::new(Mutex::new(s)) };
    let (in_tx, in_rx) = mpsc::unbounded_channel();
    let (out_tx, out_rx) = mpsc::unbounded_channel();
    let (ev_tx, ev_rx) = mpsc::unbounded_channel();
    let (state, settings) = (link.state.clone(), link.settings.clone());
    std::thread::spawn(move || {
        let open = || {
            let s = settings.lock().unwrap().clone();
            open(&s)
        };
        run(open, &state, in_rx, out_tx, ev_tx);
    });
    (link, (in_tx, out_rx), ev_rx)
}

fn run<P: Read + Write>(
    mut open: impl FnMut() -> Result<P, String>,
    state: &AtomicU8,
    mut input: UnboundedReceiver<RemoteInput>,
    out: UnboundedSender<Vec<u8>>,
    events: UnboundedSender<Event>,
) {
    let mut port: Option<P> = None;
    let mut pending = VecDeque::new();
    let mut retry_at = Instant::now();
    let mut buf = [0u8; 4096];
    loop {
        match state.load(Ordering::SeqCst) {
            STOP => return,
            s @ (PAUSED | REOPEN) => {
                port = None;
                retry_at = Instant::now();
                if s == REOPEN {
                    // Sans écraser un arrêt ou une pause demandés entre-temps.
                    let _ = state.compare_exchange(REOPEN, RUN, Ordering::SeqCst, Ordering::SeqCst);
                }
            }
            _ => {}
        }
        // Port fermé : ce qui est tapé est perdu, pas gardé pour plus tard
        // (une commande partirait au milieu du démarrage suivant).
        if port.is_none() {
            pending.clear();
        }
        loop {
            match input.try_recv() {
                Ok(RemoteInput::Data(b)) if port.is_some() => pending.extend(b),
                Ok(_) => {}
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        let Some(p) = &mut port else {
            if state.load(Ordering::SeqCst) != RUN || Instant::now() < retry_at {
                std::thread::sleep(TURN);
                continue;
            }
            match open() {
                Ok(p) => {
                    port = Some(p);
                    let _ = events.send(Event::Open);
                }
                Err(e) => {
                    retry_at = Instant::now() + RETRY;
                    let _ = events.send(Event::Lost(e));
                }
            }
            continue;
        };
        match exchange(p, &mut pending, &mut buf) {
            Ok(0) => {}
            Ok(n) => {
                if out.send(buf[..n].to_vec()).is_err() {
                    return;
                }
            }
            Err(e) => {
                port = None;
                retry_at = Instant::now() + RETRY;
                let _ = events.send(Event::Lost(format!("port débranché ({e})")));
            }
        }
    }
}

/// Envoie un peu de ce qui attend, puis lit ce qui est arrivé (0 : rien).
/// Par petits morceaux, pour continuer à lire pendant un long collage.
fn exchange<P: Read + Write>(p: &mut P, pending: &mut VecDeque<u8>, buf: &mut [u8]) -> std::io::Result<usize> {
    let quiet = |e: &std::io::Error| matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted);
    if !pending.is_empty() {
        let chunk = pending.as_slices().0;
        match p.write(&chunk[..chunk.len().min(256)]) {
            Ok(n) => drop(pending.drain(..n)),
            Err(e) if quiet(&e) => {}
            Err(e) => return Err(e),
        }
    }
    match p.read(buf) {
        Ok(0) => Err(ErrorKind::UnexpectedEof.into()),
        Err(e) if quiet(&e) => Ok(0),
        r => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Port simulé : renvoie en écho ce qu'on lui écrit, `!` le débranche.
    struct Echo {
        data: VecDeque<u8>,
        dead: bool,
    }
    impl Read for Echo {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.dead {
                return Err(ErrorKind::BrokenPipe.into());
            }
            if self.data.is_empty() {
                std::thread::sleep(Duration::from_millis(2));
                return Err(ErrorKind::TimedOut.into());
            }
            self.data.read(buf)
        }
    }
    impl Write for Echo {
        /// Comme un port lent : 3 octets à la fois.
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            let n = buf.len().min(3);
            self.dead |= buf[..n].contains(&b'!');
            self.data.extend(&buf[..n]);
            Ok(n)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn wait<T>(rx: &mut UnboundedReceiver<T>) -> T {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            match rx.try_recv() {
                Ok(v) => return v,
                Err(e) => assert!(Instant::now() < end, "rien reçu : {e}"),
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn receive(rx: &mut UnboundedReceiver<Vec<u8>>, n: usize) -> Vec<u8> {
        let mut got = vec![];
        while got.len() < n {
            got.extend(wait(rx));
        }
        got
    }

    #[test]
    fn debranche_repris_libere_puis_ferme() {
        let state = Arc::new(AtomicU8::new(RUN));
        let (tx, in_rx) = mpsc::unbounded_channel();
        let (out_tx, mut out) = mpsc::unbounded_channel();
        let (ev_tx, mut ev) = mpsc::unbounded_channel();
        let st = state.clone();
        let mut tries = 0;
        let open = move || {
            tries += 1;
            // Absent au premier essai.
            if tries == 1 { Err("absent".to_string()) } else { Ok(Echo { data: VecDeque::new(), dead: false }) }
        };
        let th = std::thread::spawn(move || run(open, &st, in_rx, out_tx, ev_tx));
        let send = |s: &str| tx.send(RemoteInput::Data(s.as_bytes().to_vec())).unwrap();

        assert_eq!(wait(&mut ev), Event::Lost("absent".into()));
        send("perdu");
        assert_eq!(wait(&mut ev), Event::Open, "réessayé tout seul");
        let long = "0123456789".repeat(200);
        send(&long);
        assert_eq!(receive(&mut out, long.len()), long.as_bytes(), "entier, dans l'ordre, et rien d'avant l'ouverture");

        send("!");
        assert!(matches!(wait(&mut ev), Event::Lost(e) if e.contains("débranché")));
        assert_eq!(wait(&mut ev), Event::Open, "rebranché : repris tout seul, mêmes tuyaux");
        while out.try_recv().is_ok() {}

        state.store(PAUSED, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(100));
        send("x");
        std::thread::sleep(Duration::from_millis(100));
        assert!(out.try_recv().is_err() && ev.try_recv().is_err(), "libéré : aucun essai de reprise");
        state.store(REOPEN, Ordering::SeqCst);
        assert_eq!(wait(&mut ev), Event::Open);
        send("ok");
        assert_eq!(receive(&mut out, 2), b"ok");

        drop(tx);
        th.join().unwrap();
    }

    #[test]
    fn lacher_le_lien_arrete_le_fil() {
        let (link, (_tx, mut out), mut ev) = start(Settings { port: "/n/existe/pas".into(), ..Default::default() });
        assert!(matches!(wait(&mut ev), Event::Lost(_)));
        drop(link);
        let end = Instant::now() + Duration::from_secs(5);
        while !matches!(out.try_recv(), Err(TryRecvError::Disconnected)) {
            assert!(Instant::now() < end, "le fil tourne encore");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn reglages_lisibles_et_fichier_partiel() {
        let s: Settings = toml::from_str("port = \"COM3\"\nparity = \"Even\"\n").unwrap();
        assert_eq!(s.to_string(), "COM3 · 115200 8E1");
        assert_eq!(toml::from_str::<Settings>(&toml::to_string(&s).unwrap()).unwrap(), s);
    }

    /// Port du système (pseudo-terminal), débranché puis rebranché : le lien
    /// joue le rôle de `/dev/ttyUSB0`, qui disparaît puis revient.
    #[test]
    #[cfg(unix)]
    fn vrai_port_par_pseudo_terminal() {
        use serialport::{SerialPort, TTYPort};
        let dev = std::env::temp_dir().join(format!("lucarne-tty-{}", std::process::id()));
        let _ = std::fs::remove_file(&dev);
        let plug = || {
            // L'autre bout est refermé aussitôt : encore ouvert, il ferait refuser l'ouverture exclusive.
            let (mut board, slave) = TTYPort::pair().unwrap();
            board.set_timeout(Duration::from_secs(5)).unwrap();
            std::os::unix::fs::symlink(slave.name().unwrap(), &dev).unwrap();
            board
        };
        let talk = |board: &mut TTYPort, tx: &UnboundedSender<RemoteInput>, out: &mut UnboundedReceiver<Vec<u8>>| {
            board.write_all(b"U-Boot 2024.01\r\n").unwrap();
            assert_eq!(receive(out, 16), b"U-Boot 2024.01\r\n");
            tx.send(RemoteInput::Data(b"reset\r".to_vec())).unwrap();
            let mut got = [0; 6];
            board.read_exact(&mut got).unwrap();
            assert_eq!(&got, b"reset\r");
        };

        let mut board = plug();
        let (link, (tx, mut out), mut ev) = start(Settings { port: dev.display().to_string(), ..Default::default() });
        assert_eq!(wait(&mut ev), Event::Open);
        talk(&mut board, &tx, &mut out);

        std::fs::remove_file(&dev).unwrap();
        drop(board);
        assert!(matches!(wait(&mut ev), Event::Lost(_)), "débranché");
        let mut board = plug();
        while wait(&mut ev) != Event::Open {}
        talk(&mut board, &tx, &mut out);

        drop(link);
        std::fs::remove_file(&dev).unwrap();
    }
}
