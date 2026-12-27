//! Outils des tests : dossiers temporaires et interpréteurs `sh` / BusyBox.
//! Les scripts envoyés à la cible sont exécutés ici avec le `sh` local, et
//! aussi avec BusyBox s'il est installé (comme sur les cibles Buildroot).

use super::{Auth, ConnectError, ConnectParams, Remote, connect, trust_host};
use russh::server::{self, Session};
use russh::{Channel, ChannelId, MethodKind};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub(crate) fn temp_dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("lucarne-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Fausse cible SSH, qui n'exécute rien : elle joue les cas difficiles à
/// provoquer sur une vraie. Refuse les commandes de plus de 9000 octets, comme
/// Dropbear ; `cat > …` s'arrête au premier paquet (disque plein) ; `sudo -S`
/// refuse le mot de passe et en attend un autre. Le shell renvoie ce qu'on tape ;
/// le compte `questions` n'accepte le mot de passe qu'en réponse à une question ;
/// un dossier contient `reste` et `parti`, supprimé pendant la récupération.
/// Pour les copies vers une autre cible, `image` contient `hello` et `secret` est illisible.
#[derive(Clone, Default)]
struct FakeTarget {
    cmds: Arc<Mutex<Vec<String>>>,
    running: HashMap<ChannelId, String>,
}

impl FakeTarget {
    fn end(ch: ChannelId, code: u32, s: &mut Session) -> Result<(), russh::Error> {
        s.exit_status_request(ch, code)?;
        s.eof(ch)?;
        s.close(ch)
    }
}

impl server::Handler for FakeTarget {
    type Error = russh::Error;
    async fn auth_password(&mut self, user: &str, _: &str) -> Result<server::Auth, russh::Error> {
        Ok(match user {
            "questions" => server::Auth::Reject { proceed_with_methods: Some((&[MethodKind::KeyboardInteractive][..]).into()), partial_success: false },
            _ => server::Auth::Accept,
        })
    }
    async fn auth_keyboard_interactive<'a>(&'a mut self, _: &str, _: &str, answers: Option<server::Response<'a>>) -> Result<server::Auth, russh::Error> {
        Ok(match answers.map(|a| a.map(|b| b.to_vec()).collect::<Vec<_>>()) {
            None => server::Auth::Partial { name: "".into(), instructions: "".into(), prompts: vec![("Password: ".into(), false)].into() },
            Some(a) if a == [b"p"] => server::Auth::Accept,
            Some(_) => server::Auth::reject(),
        })
    }
    async fn shell_request(&mut self, ch: ChannelId, s: &mut Session) -> Result<(), russh::Error> {
        self.running.insert(ch, "shell".into());
        s.channel_success(ch)
    }
    async fn channel_open_session(&mut self, _: Channel<server::Msg>, reply: server::ChannelOpenHandle, _: &mut Session) -> Result<(), russh::Error> {
        reply.accept().await;
        Ok(())
    }
    async fn exec_request(&mut self, ch: ChannelId, cmd: &[u8], s: &mut Session) -> Result<(), russh::Error> {
        if cmd.len() > 9000 {
            return s.channel_failure(ch);
        }
        let cmd = String::from_utf8_lossy(cmd).into_owned();
        self.cmds.lock().unwrap().push(cmd.clone());
        s.channel_success(ch)?;
        if cmd.contains("cat; }") || cmd.contains("sudo -S") {
            self.running.insert(ch, cmd);
            return Ok(());
        }
        if cmd.contains("stat -L -c %s") {
            s.data(ch, b"5\n".to_vec())?;
        } else if cmd.contains("cat -- ") && cmd.contains("/image") {
            s.data(ch, b"hello".to_vec())?;
        } else if cmd.contains("cat -- ") && cmd.contains("/secret") {
            s.extended_data(ch, 1, &b"cat: can't open '/opt/secret': Permission denied\n"[..])?;
            return Self::end(ch, 1, s);
        }
        let gone = |what: &str| format!("{what}: can't open './parti': No such file or directory\n").into_bytes();
        if cmd.contains("find . -type d") {
            s.data(ch, b"#d\n.\n#l\n#f\n0 ./reste\n0 ./parti\n".to_vec())?;
            s.extended_data(ch, 1, gone("stat"))?;
            return Self::end(ch, 1, s);
        }
        if cmd.contains("/parti") {
            s.extended_data(ch, 1, gone("cat"))?;
            return Self::end(ch, 1, s);
        }
        Self::end(ch, 0, s)
    }
    async fn data(&mut self, ch: ChannelId, data: &[u8], s: &mut Session) -> Result<(), russh::Error> {
        match self.running.get(&ch) {
            Some(c) if c == "shell" => s.data(ch, data.to_vec()),
            Some(c) if c.contains("sudo -S") => s.extended_data(ch, 1, &b"Sorry, try again.\n"[..]),
            Some(_) => {
                self.running.remove(&ch);
                s.extended_data(ch, 1, &b"cat: write error: No space left on device\n"[..])?;
                Self::end(ch, 1, s)
            }
            None => Ok(()),
        }
    }
    async fn channel_eof(&mut self, ch: ChannelId, s: &mut Session) -> Result<(), russh::Error> {
        match self.running.remove(&ch) {
            Some(_) => Self::end(ch, 1, s),
            None => Ok(()),
        }
    }
}

/// Connexion à une fausse cible, et les commandes qu'elle a acceptées.
pub(crate) async fn fake_target() -> (Arc<Remote>, Arc<Mutex<Vec<String>>>) {
    fake_target_as("u").await.unwrap()
}

pub(crate) async fn fake_target_as(user: &str) -> Result<(Arc<Remote>, Arc<Mutex<Vec<String>>>), ConnectError> {
    let key = russh::keys::PrivateKey::from(russh::keys::ssh_key::private::Ed25519Keypair::from_seed(&[7; 32]));
    let config = Arc::new(server::Config { keys: vec![key], window_size: 64 * 1024, ..Default::default() });
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let target = FakeTarget::default();
    let cmds = target.cmds.clone();
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            let (config, target) = (config.clone(), target.clone());
            tokio::spawn(async move {
                if let Ok(s) = server::run_stream(config, sock, target).await {
                    let _ = s.await;
                }
            });
        }
    });
    let p = ConnectParams { host: "127.0.0.1".into(), port, user: user.into(), auth: Auth::Password("p".into()), via: None };
    let Err(ConnectError::UnknownHost { key, .. }) = connect(p.clone()).await else { panic!("première connexion attendue") };
    trust_host("127.0.0.1", port, &key).unwrap();
    Ok((connect(p).await?, cmds))
}

/// Un interpréteur de test : `sh` du système, ou BusyBox avec ses applets.
#[cfg(unix)]
#[derive(Clone)]
pub(crate) struct Sh {
    pub(crate) prog: PathBuf,
    pub(crate) path: Option<PathBuf>,
}

#[cfg(unix)]
impl Sh {
    pub(crate) fn cmd(&self) -> std::process::Command {
        let mut c = std::process::Command::new(&self.prog);
        if let Some(p) = &self.path {
            c.env("PATH", p);
        }
        c
    }
}

#[cfg(unix)]
pub(crate) fn shells() -> Vec<(String, Sh)> {
    let mut v = vec![("sh".to_string(), Sh { prog: "sh".into(), path: None })];
    if let Ok(bb) = which("busybox") {
        // Dossier d'applets : ls, stat, mv… viennent alors de BusyBox.
        let applets = std::env::temp_dir().join(format!("lucarne-bb-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&applets);
        for a in ["sh", "ls", "stat", "cat", "mv", "chmod", "chown", "cp", "pwd", "printf", "rm", "mkdir", "dirname", "find", "true", "tar", "df", "tail", "mktemp", "wc", "md5sum", "readlink", "tr"] {
            let _ = std::os::unix::fs::symlink(&bb, applets.join(a));
        }
        v.push(("busybox".to_string(), Sh { prog: applets.join("sh"), path: Some(applets) }));
    }
    v
}

#[cfg(unix)]
pub(crate) fn which(prog: &str) -> Result<PathBuf, ()> {
    std::env::var_os("PATH")
        .and_then(|p| std::env::split_paths(&p).map(|d| d.join(prog)).find(|f| f.exists()))
        .ok_or(())
}

#[cfg(unix)]
pub(crate) fn run_sh(sh: Sh, script: &str, stdin: &[u8]) -> (i32, String, String) {
    use std::io::Write;
    let mut child = sh
        .cmd()
        .arg("-c")
        .arg(script)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    let o = child.wait_with_output().unwrap();
    (o.status.code().unwrap_or(-1), String::from_utf8_lossy(&o.stdout).into(), String::from_utf8_lossy(&o.stderr).into())
}
