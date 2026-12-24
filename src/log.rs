//! Journal de session : enregistre la sortie du terminal en texte lisible,
//! une ligne horodatée par ligne affichée, sans les codes de couleur ANSI.

use std::io::Write;
use std::path::{Path, PathBuf};

/// Convertit le flux brut du terminal en lignes de texte.
pub struct LogWriter<W: Write> {
    out: W,
    line: String,
    esc: Esc,
    /// Retour chariot reçu : la ligne sera réécrite (barre de progression)
    /// sauf si un saut de ligne suit.
    pending_cr: bool,
    utf8: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
enum Esc {
    None,
    /// ESC reçu, et ses octets intermédiaires (ESC ( B)
    Start,
    /// ESC [ … (CSI) jusqu'à un octet final 0x40–0x7E
    Csi,
    /// ESC ] … (OSC), ESC P … (DCS) : texte à ignorer jusqu'à BEL ou ESC \
    Osc,
}

impl<W: Write> LogWriter<W> {
    pub fn new(out: W) -> Self {
        Self { out, line: String::new(), esc: Esc::None, pending_cr: false, utf8: vec![] }
    }

    /// Écrit une ligne d'information (début, reconnexion, fin).
    pub fn note(&mut self, now: &str, text: &str) -> std::io::Result<()> {
        writeln!(self.out, "[{now}] ── {text} ──")?;
        self.out.flush()
    }

    /// Ajoute des octets reçus de la cible. `now` horodate les lignes terminées.
    pub fn feed(&mut self, bytes: &[u8], now: &str) -> std::io::Result<()> {
        for &b in bytes {
            match self.esc {
                Esc::Start => {
                    self.esc = match b {
                        b'[' => Esc::Csi,
                        b']' | b'P' | b'X' | b'^' | b'_' => Esc::Osc,
                        0x1b | b' '..=b'/' => Esc::Start, // l'octet final suit
                        _ => Esc::None, // séquence à deux octets (ESC =, ESC 7, ESC \…)
                    };
                    continue;
                }
                Esc::Csi => {
                    match b {
                        0x1b => self.esc = Esc::Start,
                        0x40..=0x7e => self.esc = Esc::None,
                        _ => {}
                    }
                    continue;
                }
                Esc::Osc => {
                    match b {
                        0x07 => self.esc = Esc::None,
                        // ESC \ le termine ; toute autre séquence l'interrompt
                        // (titre coupé, fichier binaire affiché).
                        0x1b => self.esc = Esc::Start,
                        _ => {}
                    }
                    continue;
                }
                Esc::None => {}
            }
            match b {
                0x1b => self.esc = Esc::Start,
                b'\n' => {
                    self.pending_cr = false;
                    self.flush_line(now)?;
                }
                b'\r' => self.pending_cr = true,
                0x08 => {
                    self.line.pop();
                }
                0x07 | 0x00 => {}
                b if b < 0x20 && b != b'\t' => {}
                b => {
                    if self.pending_cr {
                        // « \r » seul : la ligne est réécrite, on garde la dernière version.
                        self.line.clear();
                        self.pending_cr = false;
                    }
                    self.utf8.push(b);
                    match std::str::from_utf8(&self.utf8) {
                        Ok(s) => {
                            self.line.push_str(s);
                            self.utf8.clear();
                        }
                        Err(e) if e.error_len().is_some() => {
                            self.line.push_str(&String::from_utf8_lossy(&self.utf8));
                            self.utf8.clear();
                        }
                        Err(_) => {} // caractère multi-octets incomplet
                    }
                }
            }
        }
        Ok(())
    }

    fn flush_line(&mut self, now: &str) -> std::io::Result<()> {
        writeln!(self.out, "[{now}] {}", self.line.trim_end())?;
        self.line.clear();
        self.out.flush()
    }

    /// Termine le journal (écrit la ligne en cours, s'il y en a une).
    pub fn finish(&mut self, now: &str) -> std::io::Result<()> {
        if !self.line.trim().is_empty() {
            self.flush_line(now)?;
        }
        self.out.flush()
    }

    #[cfg(test)]
    fn into_inner(self) -> W {
        self.out
    }
}

/// Crée `dir/<stamp>.log`, ou `<stamp>-2.log`… : deux onglets ouverts à la même
/// seconde n'écrivent pas dans le même fichier. Sous Unix, lisible par
/// l'utilisateur seul : un terminal affiche parfois des secrets.
pub fn create(dir: &Path, stamp: &str) -> std::io::Result<(std::fs::File, PathBuf)> {
    std::fs::create_dir_all(dir)?;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    let mut path = dir.join(format!("{stamp}.log"));
    let mut n = 1;
    loop {
        match o.open(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
            r => return r.map(|f| (f, path)),
        }
        path = dir.join(format!("{stamp}-{n}.log"));
    }
}

/// Nom de fichier sûr (Windows compris) à partir du nom d'une session.
pub fn safe_name(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| if c.is_alphanumeric() || " -_.".contains(c) { c } else { '_' })
        .collect();
    let out = out.trim().trim_matches('.').to_string();
    if out.is_empty() { "session".into() } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(chunks: &[&[u8]]) -> String {
        let mut w = LogWriter::new(Vec::new());
        for c in chunks {
            w.feed(c, "T").unwrap();
        }
        w.finish("T").unwrap();
        String::from_utf8(w.into_inner()).unwrap()
    }

    #[test]
    fn lignes_horodatees() {
        assert_eq!(run(&[b"un\r\ndeux\r\n"]), "[T] un\n[T] deux\n");
    }

    #[test]
    fn couleurs_et_titres_retires() {
        let s = run(&[b"\x1b[1;32mOK\x1b[0m fini\x1b]0;titre\x07 !\r\n"]);
        assert_eq!(s, "[T] OK fini !\n");
        let s = run(&[b"a\x1b]2;titre\x1b\\b\n"]);
        assert_eq!(s, "[T] ab\n", "OSC terminé par ESC \\");
    }

    #[test]
    fn autres_sequences_retirees() {
        assert_eq!(run(&[b"\x1b[1mgras\x1b(B\x1b[m fini\n"]), "[T] gras fini\n", "tput sgr0");
        assert_eq!(run(&[b"a\x1bP1$r0m\x1b\\b\x1b7c\n"]), "[T] abc\n", "DCS");
        // Titre jamais terminé : la suite du journal n'est pas avalée.
        assert_eq!(run(&[b"\x1b]0;titre\x1b[0m$ ls\nun\n"]), "[T] $ ls\n[T] un\n");
    }

    #[test]
    fn deux_journaux_a_la_meme_seconde() {
        let d = std::env::temp_dir().join(format!("lucarne-log2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let names: Vec<_> = (0..3).map(|_| create(&d, "12h").unwrap().1.file_name().unwrap().to_owned()).collect();
        assert_eq!(names, ["12h.log", "12h-2.log", "12h-3.log"]);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn sequence_coupee_entre_deux_paquets() {
        assert_eq!(run(&[b"x\x1b[3", b"1my\n"]), "[T] xy\n");
    }

    #[test]
    fn barre_de_progression_et_effacement() {
        // « 10% » puis « 100% » sur la même ligne, puis un retour arrière.
        assert_eq!(run(&[b" 10%\r100%\rfini\n"]), "[T] fini\n");
        assert_eq!(run(&[b"lsx\x08 -l\n"]), "[T] ls -l\n");
    }

    #[test]
    fn utf8_coupe_en_deux() {
        let e = "é".as_bytes();
        assert_eq!(run(&[b"caf", &e[..1], &e[1..], b"\n"]), "[T] café\n");
    }

    #[test]
    fn ligne_inachevee_ecrite_a_la_fin() {
        assert_eq!(run(&[b"   "]), "", "ligne vide : rien");
        assert_eq!(run(&[b"$ reboot"]), "[T] $ reboot\n");
    }

    #[test]
    fn noms_de_fichiers_surs() {
        assert_eq!(safe_name("Passerelle / labo:2"), "Passerelle _ labo_2");
        assert_eq!(safe_name("..."), "session");
        assert_eq!(safe_name("Carte-12 V2"), "Carte-12 V2");
    }
}
