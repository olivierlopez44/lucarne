//! Coupe un texte trop long avec « … » pour qu'il tienne dans une largeur
//! donnée, en mesurant les vraies largeurs de glyphes des polices de l'appli
//! (iced 0.14 ne sait pas le faire tout seul).

use std::sync::OnceLock;

use crate::style;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Face {
    Ui,
    Mono,
}

struct Metrics {
    face: ttf_parser::Face<'static>,
    per_em: f32,
    fallback: f32,
}

fn metrics(f: Face) -> &'static Metrics {
    static UI: OnceLock<Metrics> = OnceLock::new();
    static MONO: OnceLock<Metrics> = OnceLock::new();
    let (cell, bytes) = match f {
        Face::Ui => (&UI, style::INTER_BYTES),
        Face::Mono => (&MONO, style::MONO_BYTES),
    };
    cell.get_or_init(|| {
        let face = ttf_parser::Face::parse(bytes, 0).expect("police intégrée");
        let per_em = face.units_per_em() as f32;
        let fallback = face
            .glyph_index('M')
            .and_then(|g| face.glyph_hor_advance(g))
            .unwrap_or(per_em as u16) as f32;
        Metrics { face, per_em, fallback }
    })
}

fn advance(m: &Metrics, c: char) -> f32 {
    m.face.glyph_index(c).and_then(|g| m.face.glyph_hor_advance(g)).map(|a| a as f32).unwrap_or(m.fallback)
}

/// Largeur en pixels logiques d'un texte d'une ligne.
pub fn width(s: &str, f: Face, size: f32) -> f32 {
    let m = metrics(f);
    // Petite marge : le crénage et le gras (UI_MEDIUM) élargissent un peu.
    s.chars().map(|c| advance(m, c)).sum::<f32>() * size / m.per_em * 1.03
}

/// Coupe à droite : « Un très long nom… ».
pub fn end(s: &str, f: Face, size: f32, max: f32) -> String {
    middle(s, f, size, max, 0)
}

/// Coupe au milieu en gardant les `tail` derniers caractères (pour qu'on
/// voie l'extension d'un fichier) : « Mission.Impossible.The…1080p.mkv ».
pub fn middle(s: &str, f: Face, size: f32, max: f32, tail: usize) -> String {
    if max <= 0.0 || width(s, f, size) <= max {
        return s.to_string();
    }
    let m = metrics(f);
    let k = size / m.per_em * 1.03;
    let dots = advance(m, '…') * k;
    let chars: Vec<char> = s.chars().collect();
    let tail = tail.min(chars.len() / 2);
    let tail_part: String = chars[chars.len() - tail..].iter().collect();
    let mut budget = max - dots - width(&tail_part, f, size);
    if budget <= 0.0 {
        // Même la fin ne tient pas : on coupe simplement à droite.
        return if tail > 0 { end(s, f, size, max) } else { "…".into() };
    }
    let mut head = String::new();
    for c in &chars[..chars.len() - tail] {
        let w = advance(m, *c) * k;
        if w > budget {
            break;
        }
        budget -= w;
        head.push(*c);
    }
    format!("{}…{}", head.trim_end(), tail_part)
}

/// Nom de fichier : garde l'extension et un peu avant.
pub fn file_name(s: &str, f: Face, size: f32, max: f32) -> String {
    let ext = s.rfind('.').filter(|i| *i > 0).map(|i| s.chars().count() - s[..i].chars().count()).unwrap_or(0);
    let tail = if (2..=6).contains(&ext) { ext + 4 } else { 6 };
    middle(s, f, size, max, tail)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn court_inchange() {
        assert_eq!(end("bgbw64", Face::Ui, 13.0, 300.0), "bgbw64");
        assert_eq!(file_name("a.txt", Face::Ui, 13.0, 300.0), "a.txt");
    }

    #[test]
    fn long_coupe_et_tient() {
        let s = "Mission.Impossible.The.Final.Reckoning.2025.VFF.1080p.BluRay.mHD.x264.mkv";
        let out = file_name(s, Face::Ui, 13.0, 220.0);
        assert!(out.contains('…'), "{out}");
        assert!(out.ends_with("x264.mkv"), "extension visible : {out}");
        assert!(out.starts_with("Mission."), "{out}");
        assert!(width(&out, Face::Ui, 13.0) <= 220.0 + 0.5, "{out}");
        // Plus de place → plus de texte gardé.
        assert!(file_name(s, Face::Ui, 13.0, 320.0).len() > out.len());
    }

    #[test]
    fn mono_et_texte_sans_point() {
        let s = "Eyeshield.21.INTEGRALE.MULTI.1080p.WEBRip.x265.AAC-AnimesForAll";
        let out = end(s, Face::Mono, 11.5, 120.0);
        assert!(out.ends_with('…') && width(&out, Face::Mono, 11.5) <= 120.5, "{out}");
        // Chasse fixe : tous les caractères ont la même largeur.
        assert!((width("iiii", Face::Mono, 12.0) - width("MMMM", Face::Mono, 12.0)).abs() < 0.01);
    }

    #[test]
    fn largeurs_extremes() {
        assert_eq!(end("abcdef", Face::Ui, 13.0, 0.0), "abcdef", "largeur inconnue : rien coupé");
        assert_eq!(end("abcdef", Face::Ui, 13.0, 3.0), "…");
        let out = file_name("rapport-final.pdf", Face::Ui, 13.0, 40.0);
        assert!(width(&out, Face::Ui, 13.0) <= 40.5, "{out}");
        // Accents et caractères absents de la police : pas de panique.
        let out = end("données_été_日本語_testé_très_long", Face::Ui, 13.0, 80.0);
        assert!(out.ends_with('…'));
    }
}
