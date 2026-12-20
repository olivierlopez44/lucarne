//! Débit d'un transfert : vitesse instantanée (moyenne glissante sur
//! quelques secondes), vitesse moyenne et temps restant.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// Fenêtre de la moyenne glissante.
const WINDOW: Duration = Duration::from_secs(3);

#[derive(Debug, Clone)]
pub struct Rate {
    /// Transfert suivi (libellé affiché) : un autre libellé = nouveau transfert.
    pub label: String,
    start: Instant,
    samples: VecDeque<(Instant, u64)>,
    done: u64,
    total: u64,
}

impl Rate {
    pub fn new(label: &str, now: Instant) -> Self {
        Self { label: label.to_string(), start: now, samples: VecDeque::from([(now, 0)]), done: 0, total: 0 }
    }

    /// Nouvelle progression. Renvoie faux si elle ne peut pas appartenir à ce
    /// transfert (compteur qui recule) : l'appelant en recrée un.
    pub fn feed(&mut self, done: u64, total: u64, now: Instant) -> bool {
        if done < self.done {
            return false;
        }
        self.done = done;
        self.total = total;
        self.samples.push_back((now, done));
        while self.samples.len() > 2 && self.samples.front().is_some_and(|(t, _)| now.duration_since(*t) > WINDOW) {
            self.samples.pop_front();
        }
        true
    }

    /// Octets par seconde sur la fenêtre récente.
    pub fn speed(&self) -> Option<f64> {
        let ((t0, d0), (t1, d1)) = (self.samples.front()?, self.samples.back()?);
        let secs = t1.duration_since(*t0).as_secs_f64();
        (secs >= 0.2).then(|| (d1 - d0) as f64 / secs)
    }

    /// Octets par seconde depuis le début (pour le message de fin).
    pub fn average(&self, now: Instant) -> Option<f64> {
        let secs = now.duration_since(self.start).as_secs_f64();
        (secs >= 0.5 && self.done > 0).then(|| self.done as f64 / secs)
    }

    /// Temps restant estimé avec la vitesse récente.
    pub fn eta(&self) -> Option<Duration> {
        let s = self.speed().filter(|s| *s > 0.0)?;
        Some(Duration::from_secs_f64(self.total.saturating_sub(self.done) as f64 / s))
    }
}

/// « 12.3 Mo/s ».
pub fn fmt_speed(bytes_per_sec: f64) -> String {
    format!("{}/s", crate::remote::human_size(bytes_per_sec as u64))
}

/// « 8 s », « 2 min 05 », « 1 h 12 ».
pub fn fmt_eta(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min {:02}", s / 60, s % 60),
        _ => format!("{} h {:02}", s / 3600, (s % 3600) / 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vitesse_moyenne_et_temps_restant() {
        let t0 = Instant::now();
        let mut r = Rate::new("↓ a", t0);
        let ms = |n| t0 + Duration::from_millis(n);
        assert!(r.speed().is_none(), "pas de vitesse sans mesure");
        // 10 Mo/s réguliers pendant 1 s, sur 40 Mo.
        for i in 1..=10 {
            assert!(r.feed(i * 1_000_000, 40_000_000, ms(i * 100)));
        }
        let v = r.speed().unwrap();
        assert!((v - 10_000_000.0).abs() < 1.0, "{v}");
        let eta = r.eta().unwrap().as_secs_f64();
        assert!((eta - 3.0).abs() < 0.01, "{eta}");
        assert!((r.average(ms(1000)).unwrap() - 10_000_000.0).abs() < 1.0);
        // Le compteur recule : c'est un autre transfert.
        assert!(!r.feed(10, 40_000_000, ms(1100)));
    }

    #[test]
    fn fenetre_glissante_suit_un_ralentissement() {
        let t0 = Instant::now();
        let mut r = Rate::new("x", t0);
        let s = |n| t0 + Duration::from_secs(n);
        // 10 s rapides (10 Mo/s), puis 5 s lentes (1 Mo/s).
        let mut done = 0;
        for i in 1..=10 {
            done += 10_000_000;
            r.feed(done, u64::MAX, s(i));
        }
        for i in 11..=15 {
            done += 1_000_000;
            r.feed(done, u64::MAX, s(i));
        }
        let v = r.speed().unwrap();
        assert!(v < 1_500_000.0, "la vitesse récente oublie le début : {v}");
    }

    #[test]
    fn formats() {
        assert_eq!(fmt_speed(12.3 * 1024.0 * 1024.0), "12.3 Mo/s");
        assert_eq!(fmt_eta(Duration::from_secs(8)), "8 s");
        assert_eq!(fmt_eta(Duration::from_secs(125)), "2 min 05");
        assert_eq!(fmt_eta(Duration::from_secs(4320)), "1 h 12");
    }
}
