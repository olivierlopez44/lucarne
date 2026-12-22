//! Tunnels : un port du PC relié à un port vu depuis la cible (`ssh -L`).

use super::*;
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;
use tokio::net::TcpListener;

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Tunnel {
    /// Port ouvert sur le PC, pour ce PC seulement (127.0.0.1).
    pub port: u16,
    /// Machine à joindre, vue depuis la cible (vide = la cible elle-même).
    #[serde(default)]
    pub host: String,
    pub dest: u16,
}

impl Tunnel {
    fn host(&self) -> &str {
        if self.host.trim().is_empty() { "127.0.0.1" } else { self.host.trim() }
    }

    pub fn is_complete(&self) -> bool {
        self.port != 0 && self.dest != 0
    }

    /// Adresse à utiliser sur le PC.
    pub fn address(&self) -> String {
        format!("localhost:{}", self.port)
    }
}

impl std::fmt::Display for Tunnel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} → {}:{}", self.port, self.host(), self.dest)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub enum TunnelState {
    #[default]
    Opening,
    Open,
    Error(String),
}

/// Ouvre le tunnel et le garde ouvert tant que le flux est lu. Port occupé :
/// nouvel essai toutes les 2 s.
pub fn tunnel(remote: Arc<Remote>, t: Tunnel) -> impl Stream<Item = TunnelState> {
    iced::stream::channel(8, async move |mut out: iced::futures::channel::mpsc::Sender<TunnelState>| {
        let listener = loop {
            match TcpListener::bind(("127.0.0.1", t.port)).await {
                Ok(l) => break l,
                Err(e) => {
                    let _ = out.send(TunnelState::Error(bind_error(t.port, &e))).await;
                    tokio::time::sleep(Duration::from_secs(2)).await;
                }
            }
        };
        let _ = out.send(TunnelState::Open).await;
        // Lâcher ce groupe (flux abandonné) coupe aussi les connexions en cours.
        let mut conns = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                Some(_) = conns.join_next() => {}
                accepted = listener.accept() => match accepted {
                    Ok((sock, from)) => {
                        let (remote, t, mut out) = (remote.clone(), t.clone(), out.clone());
                        conns.spawn(async move {
                            let state = match remote.handle.channel_open_direct_tcpip(t.host(), t.dest.into(), "127.0.0.1", from.port().into()).await {
                                Ok(ch) => {
                                    let _ = out.send(TunnelState::Open).await;
                                    let (mut sock, mut ch) = (sock, ch.into_stream());
                                    let _ = tokio::io::copy_bidirectional(&mut sock, &mut ch).await;
                                    return;
                                }
                                Err(e) => TunnelState::Error(open_error(&t, &e)),
                            };
                            let _ = out.send(state).await;
                        });
                    }
                    // Plus de descripteurs, connexion déjà partie… : on souffle.
                    Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
                },
            }
        }
    })
}

fn bind_error(port: u16, e: &std::io::Error) -> String {
    match e.kind() {
        ErrorKind::AddrInUse => format!("le port {port} est déjà utilisé sur ce PC"),
        ErrorKind::PermissionDenied => format!("le système refuse le port {port} : prends-en un autre (au-dessus de 1024)"),
        _ => format!("port {port} : {e}"),
    }
}

fn open_error(t: &Tunnel, e: &russh::Error) -> String {
    use russh::ChannelOpenFailure::*;
    match e {
        russh::Error::ChannelOpenFailure(AdministrativelyProhibited) => "la cible interdit les tunnels (AllowTcpForwarding)".into(),
        russh::Error::ChannelOpenFailure(ConnectFailed) => format!("rien ne répond sur {}:{} côté cible", t.host(), t.dest),
        e => format!("tunnel refusé par la cible : {e}"),
    }
}
