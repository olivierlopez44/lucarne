//! Suivi des performances de la cible (CPU, mémoire, disques, réseau,
//! températures, processus), à la façon de la barre de MobaXterm et de htop.
//!
//! Tout passe par **un seul** script shell lancé sur la connexion SSH déjà
//! ouverte, qui ne lit que `/proc`, `/sys` et `df` : ça marche sur BusyBox,
//! sans rien installer sur la cible. Les pourcentages et débits se calculent
//! côté PC à partir de deux relevés successifs.

use std::collections::{HashMap, VecDeque};

/// Taille d'une page mémoire supposée pour la colonne RSS (quasi toujours 4 Kio
/// sur ARM et x86 ; `getconf` n'existe pas toujours sous BusyBox).
pub const PAGE_KIB: u64 = 4;

/// Nombre de points gardés pour la petite courbe CPU.
pub const HISTORY: usize = 60;

/// Script envoyé à la cible. `procs` ajoute la liste des processus (vue détaillée).
pub fn script(procs: bool) -> String {
    let mut s = String::from(
        "export LC_ALL=C\n\
         echo @stat; grep '^cpu' /proc/stat\n\
         echo @mem; cat /proc/meminfo\n\
         echo @load; cat /proc/loadavg\n\
         echo @up; cat /proc/uptime\n\
         echo @net; cat /proc/net/dev\n\
         echo @df; df -kP 2>/dev/null || df -k 2>/dev/null\n\
         echo @temp; for z in /sys/class/thermal/thermal_zone*; do \
           [ -r \"$z/temp\" ] || continue; read -r t < \"$z/temp\"; n=${z##*/}; \
           [ -r \"$z/type\" ] && read -r n < \"$z/type\"; echo \"$n $t\"; done\n\
         echo @host; uname -n; uname -r\n",
    );
    if procs {
        // `read` est intégré au shell : pas un seul processus lancé par entrée.
        s.push_str(
            "echo @ps; for d in /proc/[0-9]*; do read -r l < \"$d/stat\" 2>/dev/null && echo \"$l\"; done\n",
        );
    }
    s.push_str("echo @end\n");
    s
}

// ---------------------------------------------------------------------------
// Relevé brut

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct CpuTimes {
    pub total: u64,
    pub idle: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct MemInfo {
    pub total_k: u64,
    pub available_k: u64,
    pub free_k: u64,
    pub buffers_k: u64,
    pub cached_k: u64,
    pub swap_total_k: u64,
    pub swap_free_k: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Disk {
    pub fs: String,
    pub size_k: u64,
    pub used_k: u64,
    pub avail_k: u64,
    pub mount: String,
}

impl Disk {
    pub fn percent(&self) -> f32 {
        let denom = self.used_k + self.avail_k;
        if denom == 0 { 0.0 } else { self.used_k as f32 * 100.0 / denom as f32 }
    }
    /// Systèmes « virtuels » (tmpfs, devtmpfs…) masqués du résumé.
    pub fn is_virtual(&self) -> bool {
        matches!(self.fs.as_str(), "tmpfs" | "devtmpfs" | "none" | "overlay" | "shm" | "udev" | "run" | "cgroup")
            || self.fs.starts_with("tmpfs")
            || self.mount.starts_with("/dev")
            || self.mount.starts_with("/sys")
            || self.mount.starts_with("/proc")
            || self.mount.starts_with("/run")
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ProcRaw {
    pub pid: u32,
    pub comm: String,
    pub state: char,
    pub ticks: u64,
    pub threads: u32,
    pub rss_pages: u64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Raw {
    /// [0] = toutes les CPU, puis une entrée par cœur.
    pub cpu: Vec<CpuTimes>,
    pub mem: MemInfo,
    pub load: [f32; 3],
    pub running: u32,
    pub tasks: u32,
    pub uptime: f64,
    /// (interface, octets reçus, octets envoyés)
    pub net: Vec<(String, u64, u64)>,
    pub disks: Vec<Disk>,
    /// (nom, millièmes de °C)
    pub temps: Vec<(String, i64)>,
    pub host: String,
    pub kernel: String,
    pub procs: Option<Vec<ProcRaw>>,
}

/// Découpe la sortie du script en sections `@nom`.
fn sections(out: &str) -> HashMap<&str, Vec<&str>> {
    let mut map: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut cur = "";
    for line in out.lines() {
        if let Some(name) = line.strip_prefix('@')
            && !name.contains(' ') {
                cur = name.trim();
                map.entry(cur).or_default();
                continue;
            }
        if !cur.is_empty() {
            map.entry(cur).or_default().push(line);
        }
    }
    map
}

fn num<T: std::str::FromStr + Default>(s: Option<&str>) -> T {
    s.and_then(|x| x.parse().ok()).unwrap_or_default()
}

pub fn parse_cpu_line(line: &str) -> Option<CpuTimes> {
    let mut it = line.split_whitespace();
    if !it.next()?.starts_with("cpu") {
        return None;
    }
    let v: Vec<u64> = it.take(8).map(|x| x.parse().unwrap_or(0)).collect();
    if v.len() < 4 {
        return None;
    }
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some(CpuTimes { total: v.iter().sum(), idle })
}

pub fn parse_meminfo(lines: &[&str]) -> MemInfo {
    let mut m = MemInfo::default();
    let mut has_available = false;
    for l in lines {
        let mut it = l.split_whitespace();
        let key = it.next().unwrap_or("").trim_end_matches(':');
        let v: u64 = num(it.next());
        match key {
            "MemTotal" => m.total_k = v,
            "MemFree" => m.free_k = v,
            "MemAvailable" => {
                m.available_k = v;
                has_available = true;
            }
            "Buffers" => m.buffers_k = v,
            "Cached" => m.cached_k = v,
            "SwapTotal" => m.swap_total_k = v,
            "SwapFree" => m.swap_free_k = v,
            _ => {}
        }
    }
    // Vieux noyaux (< 3.14) : pas de MemAvailable.
    if !has_available {
        m.available_k = m.free_k + m.buffers_k + m.cached_k;
    }
    m
}

pub fn parse_net(lines: &[&str]) -> Vec<(String, u64, u64)> {
    lines
        .iter()
        .filter_map(|l| {
            let (name, rest) = l.split_once(':')?;
            let v: Vec<u64> = rest.split_whitespace().map(|x| x.parse().unwrap_or(0)).collect();
            (v.len() >= 9).then(|| (name.trim().to_string(), v[0], v[8]))
        })
        .collect()
}

pub fn parse_df(lines: &[&str]) -> Vec<Disk> {
    let mut out = vec![];
    let mut pending: Option<String> = None;
    for l in lines.iter().skip(1) {
        let f: Vec<&str> = l.split_whitespace().collect();
        // df sans -P coupe les noms longs sur deux lignes.
        if f.len() == 1 {
            pending = Some(f[0].to_string());
            continue;
        }
        let (fs, f) = match pending.take() {
            Some(name) if f.len() == 5 => (name, f),
            _ if f.len() >= 6 => (f[0].to_string(), f[1..].to_vec()),
            _ => continue,
        };
        let Ok(size_k) = f[0].parse() else { continue };
        out.push(Disk {
            fs,
            size_k,
            used_k: num(Some(f[1])),
            avail_k: num(Some(f[2])),
            mount: f[4..].join(" "),
        });
    }
    out
}

/// Une ligne de `/proc/<pid>/stat`. Le nom est entre parenthèses et peut
/// contenir des espaces ou des parenthèses : on coupe sur la **dernière** `)`.
pub fn parse_proc_stat(line: &str) -> Option<ProcRaw> {
    let open = line.find('(')?;
    let close = line.rfind(')')?;
    let pid = line[..open].trim().parse().ok()?;
    let comm = line[open + 1..close].to_string();
    let f: Vec<&str> = line[close + 1..].split_whitespace().collect();
    // f[0] = état (champ 3) ; utime = champ 14 → f[11] ; stime f[12] ;
    // threads = champ 20 → f[17] ; rss = champ 24 → f[21].
    if f.len() < 22 {
        return None;
    }
    Some(ProcRaw {
        pid,
        comm,
        state: f[0].chars().next().unwrap_or('?'),
        ticks: num::<u64>(Some(f[11])) + num::<u64>(Some(f[12])),
        threads: num(Some(f[17])),
        rss_pages: num(Some(f[21])),
    })
}

pub fn parse(out: &str) -> Result<Raw, String> {
    let s = sections(out);
    if !s.contains_key("end") {
        return Err("relevé incomplet".into());
    }
    let get = |k: &str| s.get(k).cloned().unwrap_or_default();
    let cpu: Vec<CpuTimes> = get("stat").iter().filter_map(|l| parse_cpu_line(l)).collect();
    if cpu.is_empty() {
        return Err("/proc/stat illisible".into());
    }
    let load_line = get("load").first().copied().unwrap_or("");
    let lf: Vec<&str> = load_line.split_whitespace().collect();
    let (running, tasks) = lf
        .get(3)
        .and_then(|x| x.split_once('/'))
        .map(|(a, b)| (num(Some(a)), num(Some(b))))
        .unwrap_or((0, 0));
    let host = get("host");
    Ok(Raw {
        cpu,
        mem: parse_meminfo(&get("mem")),
        load: [num(lf.first().copied()), num(lf.get(1).copied()), num(lf.get(2).copied())],
        running,
        tasks,
        uptime: num(get("up").first().and_then(|l| l.split_whitespace().next())),
        net: parse_net(&get("net")),
        disks: parse_df(&get("df")),
        temps: get("temp")
            .iter()
            .filter_map(|l| {
                let (n, t) = l.rsplit_once(' ')?;
                Some((n.to_string(), t.trim().parse().ok()?))
            })
            .collect(),
        host: host.first().unwrap_or(&"").trim().to_string(),
        kernel: host.get(1).unwrap_or(&"").trim().to_string(),
        procs: s.get("ps").map(|v| v.iter().filter_map(|l| parse_proc_stat(l)).collect()),
    })
}

// ---------------------------------------------------------------------------
// Valeurs calculées

#[derive(Debug, Clone, PartialEq)]
pub struct NetRate {
    pub iface: String,
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub rx_total: u64,
    pub tx_total: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub comm: String,
    pub state: char,
    /// En % d'un cœur (comme htop : 200 % = deux cœurs pleins).
    pub cpu: f32,
    pub rss_k: u64,
    pub threads: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProcSort {
    #[default]
    Cpu,
    Mem,
    Pid,
    Name,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stats {
    /// None au premier relevé (il en faut deux pour un pourcentage).
    pub cpu: Option<f32>,
    pub cores: Vec<f32>,
    pub mem_total_k: u64,
    pub mem_used_k: u64,
    pub mem_cache_k: u64,
    pub swap_total_k: u64,
    pub swap_used_k: u64,
    pub load: [f32; 3],
    pub running: u32,
    pub tasks: u32,
    pub uptime: f64,
    pub net: Vec<NetRate>,
    pub rx_bps: f64,
    pub tx_bps: f64,
    pub disks: Vec<Disk>,
    pub temps: Vec<(String, f32)>,
    pub host: String,
    pub kernel: String,
    pub procs: Vec<Proc>,
}

impl Stats {
    pub fn mem_percent(&self) -> f32 {
        if self.mem_total_k == 0 { 0.0 } else { self.mem_used_k as f32 * 100.0 / self.mem_total_k as f32 }
    }
    /// Disque montré dans la barre : la racine, sinon le plus grand réel.
    pub fn main_disk(&self) -> Option<&Disk> {
        self.disks
            .iter()
            .find(|d| d.mount == "/")
            .or_else(|| self.disks.iter().filter(|d| !d.is_virtual()).max_by_key(|d| d.size_k))
    }
    pub fn max_temp(&self) -> Option<f32> {
        self.temps.iter().map(|t| t.1).fold(None, |m, t| Some(m.map_or(t, |m: f32| m.max(t))))
    }
    pub fn sort_procs(&mut self, by: ProcSort) {
        match by {
            ProcSort::Cpu => self.procs.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.rss_k.cmp(&a.rss_k))),
            ProcSort::Mem => self.procs.sort_by_key(|p| std::cmp::Reverse(p.rss_k)),
            ProcSort::Pid => self.procs.sort_by_key(|p| p.pid),
            ProcSort::Name => self.procs.sort_by_key(|a| a.comm.to_lowercase()),
        }
    }
}

fn busy_percent(prev: CpuTimes, cur: CpuTimes) -> f32 {
    let dt = cur.total.saturating_sub(prev.total);
    if dt == 0 {
        return 0.0;
    }
    let di = cur.idle.saturating_sub(prev.idle).min(dt);
    ((dt - di) as f32 * 100.0 / dt as f32).clamp(0.0, 100.0)
}

/// Calcule les statistiques à partir du relevé courant et du précédent.
pub fn compute(prev: Option<&Raw>, cur: &Raw) -> Stats {
    let m = &cur.mem;
    let used = m.total_k.saturating_sub(m.available_k);
    let mut st = Stats {
        mem_total_k: m.total_k,
        mem_used_k: used,
        mem_cache_k: (m.buffers_k + m.cached_k).min(m.total_k.saturating_sub(used)),
        swap_total_k: m.swap_total_k,
        swap_used_k: m.swap_total_k.saturating_sub(m.swap_free_k),
        load: cur.load,
        running: cur.running,
        tasks: cur.tasks,
        uptime: cur.uptime,
        disks: cur.disks.clone(),
        temps: cur.temps.iter().map(|(n, t)| (n.clone(), *t as f32 / 1000.0)).collect(),
        host: cur.host.clone(),
        kernel: cur.kernel.clone(),
        ..Default::default()
    };
    let elapsed = prev.map(|p| cur.uptime - p.uptime).filter(|e| *e > 0.05);
    st.net = cur
        .net
        .iter()
        .map(|(n, rx, tx)| {
            let before = prev.and_then(|p| p.net.iter().find(|x| &x.0 == n));
            let rate = |now: u64, then: Option<u64>| match (then, elapsed) {
                (Some(t), Some(e)) => now.saturating_sub(t) as f64 / e,
                _ => 0.0,
            };
            NetRate {
                iface: n.clone(),
                rx_bps: rate(*rx, before.map(|b| b.1)),
                tx_bps: rate(*tx, before.map(|b| b.2)),
                rx_total: *rx,
                tx_total: *tx,
            }
        })
        .collect();
    for n in st.net.iter().filter(|n| n.iface != "lo") {
        st.rx_bps += n.rx_bps;
        st.tx_bps += n.tx_bps;
    }
    let Some(p) = prev else { return st };
    if p.cpu.len() == cur.cpu.len() {
        st.cpu = Some(busy_percent(p.cpu[0], cur.cpu[0]));
        st.cores = p.cpu[1..].iter().zip(&cur.cpu[1..]).map(|(a, b)| busy_percent(*a, *b)).collect();
    }
    if let Some(procs) = &cur.procs {
        let ncores = (cur.cpu.len().saturating_sub(1)).max(1) as f64;
        // Durée écoulée en « ticks d'un cœur », mesurée par la cible elle-même.
        let span = cur.cpu[0].total.saturating_sub(p.cpu[0].total) as f64 / ncores;
        let before: HashMap<u32, u64> =
            p.procs.as_ref().map(|v| v.iter().map(|x| (x.pid, x.ticks)).collect()).unwrap_or_default();
        st.procs = procs
            .iter()
            .map(|x| {
                let d = before.get(&x.pid).map(|b| x.ticks.saturating_sub(*b)).unwrap_or(0);
                Proc {
                    pid: x.pid,
                    comm: x.comm.clone(),
                    state: x.state,
                    cpu: if span > 0.0 { (d as f64 * 100.0 / span) as f32 } else { 0.0 },
                    rss_k: x.rss_pages * PAGE_KIB,
                    threads: x.threads,
                }
            })
            .collect();
    }
    st
}

// ---------------------------------------------------------------------------
// État par onglet

#[derive(Debug, Default)]
pub struct Monitor {
    prev: Option<Raw>,
    pub stats: Option<Stats>,
    pub cpu_history: VecDeque<f32>,
    /// Un relevé est en cours : on n'en lance pas un deuxième.
    pub busy: bool,
    pub error: Option<String>,
    pub sort: ProcSort,
}

impl Monitor {
    pub fn feed(&mut self, out: &str) {
        self.busy = false;
        match parse(out) {
            Ok(raw) => {
                // Si la liste des processus apparaît/disparaît, on garde
                // l'ancienne pour le calcul (premier relevé détaillé).
                let mut st = compute(self.prev.as_ref(), &raw);
                st.sort_procs(self.sort);
                if let Some(c) = st.cpu {
                    self.cpu_history.push_back(c);
                    while self.cpu_history.len() > HISTORY {
                        self.cpu_history.pop_front();
                    }
                }
                self.stats = Some(st);
                self.prev = Some(raw);
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }
    pub fn fail(&mut self, e: String) {
        self.busy = false;
        self.error = Some(e);
    }
    pub fn set_sort(&mut self, s: ProcSort) {
        self.sort = s;
        if let Some(st) = self.stats.as_mut() {
            st.sort_procs(s);
        }
    }
    /// Après une reconnexion (reboot de la cible) : on repart de zéro.
    pub fn reset(&mut self) {
        *self = Monitor { sort: self.sort, ..Default::default() };
    }
}

// ---------------------------------------------------------------------------
// Affichage

pub fn rate(bps: f64) -> String {
    match bps {
        b if b < 1024.0 => format!("{b:.0}o/s"),
        b if b < 1024.0 * 1024.0 => format!("{:.1}Ko/s", b / 1024.0),
        b => format!("{:.1}Mo/s", b / 1024.0 / 1024.0),
    }
}

pub fn kib(k: u64) -> String {
    match k {
        k if k < 1024 => format!("{k} Ko"),
        k if k < 1024 * 1024 => format!("{:.0} Mo", k as f64 / 1024.0),
        k => format!("{:.1} Go", k as f64 / 1024.0 / 1024.0),
    }
}

pub fn uptime(secs: f64) -> String {
    let s = secs as u64;
    let (d, h, m) = (s / 86400, s / 3600 % 24, s / 60 % 60);
    if d > 0 { format!("{d} j {h} h") } else if h > 0 { format!("{h} h {m:02}") } else { format!("{m} min") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(user: u64, idle: u64, ticks_init: u64, rx: u64, up: f64) -> String {
        format!(
            "@stat\n\
             cpu  {u} 0 0 {i} 0 0 0 0 0 0\n\
             cpu0 {u0} 0 0 {i0} 0 0 0 0 0 0\n\
             cpu1 {u1} 0 0 {i1} 0 0 0 0 0 0\n\
             @mem\nMemTotal:        1024000 kB\nMemFree:          200000 kB\nMemAvailable:     624000 kB\n\
             Buffers:           10000 kB\nCached:           300000 kB\nSwapTotal:        100000 kB\nSwapFree:          75000 kB\n\
             @load\n0.52 0.40 0.31 2/87 1234\n\
             @up\n{up} 100.00\n\
             @net\nInter-|   Receive                                                |  Transmit\n \
             face |bytes    packets errs drop fifo frame compressed multicast|bytes    packets errs drop fifo colls carrier compressed\n    \
             lo: 999 1 0 0 0 0 0 0 999 1 0 0 0 0 0 0\n  eth0: {rx} 10 0 0 0 0 0 0 2048 5 0 0 0 0 0 0\n\
             @df\nFilesystem     1024-blocks    Used Available Capacity Mounted on\n\
             /dev/mmcblk0p2     7000000 4200000   2800000      60% /\n\
             tmpfs               100000      10     99990       1% /run\n\
             /dev/mmcblk0p1       65536   20000     45536      31% /boot efi\n\
             @temp\ncpu-thermal 54500\ngpu thermal 48000\n\
             @host\ncarte-1\n5.15.71\n\
             @ps\n\
             1 (init) S 0 1 1 0 -1 4194560 100 0 0 0 {t1} 20 0 0 20 0 1 0 5 1000000 300 18446744073709551615\n\
             42 (my app (v2)) R 1 42 42 0 -1 4194560 100 0 0 0 {t2} 0 0 0 20 0 3 0 5 1000000 2500 18446744073709551615\n\
             @end\n",
            u = user,
            i = idle,
            u0 = user / 2,
            i0 = idle / 2,
            u1 = user - user / 2,
            i1 = idle - idle / 2,
            t1 = ticks_init,
            t2 = ticks_init * 2,
        )
    }

    #[test]
    fn premier_releve_sans_pourcentage() {
        let mut m = Monitor::default();
        m.feed(&sample(100, 900, 10, 1000, 50.0));
        let st = m.stats.as_ref().unwrap();
        assert_eq!(st.cpu, None, "il faut deux relevés");
        assert_eq!(st.mem_total_k, 1024000);
        assert_eq!(st.mem_used_k, 400000, "total - disponible");
        assert_eq!(st.swap_used_k, 25000);
        assert_eq!(st.load, [0.52, 0.40, 0.31]);
        assert_eq!((st.running, st.tasks), (2, 87));
        assert_eq!(st.host, "carte-1");
        assert_eq!(st.kernel, "5.15.71");
        assert_eq!(st.max_temp(), Some(54.5));
        assert_eq!(st.temps[1].0, "gpu thermal", "nom avec espace");
        assert!(m.cpu_history.is_empty());
    }

    #[test]
    fn deuxieme_releve_cpu_reseau_processus() {
        let mut m = Monitor::default();
        m.feed(&sample(100, 900, 10, 1000, 50.0));
        // +100 actifs, +100 inactifs → 50 % ; +4096 octets en 2 s → 2 Ko/s.
        m.feed(&sample(200, 1000, 20, 1000 + 4096, 52.0));
        let st = m.stats.as_ref().unwrap();
        assert_eq!(st.cpu, Some(50.0));
        assert_eq!(st.cores, vec![50.0, 50.0]);
        assert_eq!(st.rx_bps, 2048.0, "lo exclu du total");
        assert_eq!(st.tx_bps, 0.0);
        assert_eq!(m.cpu_history.len(), 1);
        // 200 ticks au total sur 2 cœurs = 100 ticks d'un cœur ;
        // « my app (v2) » a pris 20 ticks → 20 %, init 10 ticks → 10 %.
        assert_eq!(st.procs[0].comm, "my app (v2)", "trié par CPU, parenthèses dans le nom");
        assert_eq!(st.procs[0].cpu, 20.0);
        assert_eq!(st.procs[0].threads, 3);
        assert_eq!(st.procs[0].rss_k, 2500 * PAGE_KIB);
        assert_eq!(st.procs[0].state, 'R');
        assert_eq!(st.procs[1].cpu, 10.0);
    }

    #[test]
    fn tri_des_processus() {
        let mut m = Monitor::default();
        m.feed(&sample(100, 900, 10, 0, 1.0));
        m.feed(&sample(200, 1000, 20, 0, 3.0));
        m.set_sort(ProcSort::Pid);
        assert_eq!(m.stats.as_ref().unwrap().procs[0].pid, 1);
        m.set_sort(ProcSort::Mem);
        assert_eq!(m.stats.as_ref().unwrap().procs[0].pid, 42);
        m.set_sort(ProcSort::Name);
        assert_eq!(m.stats.as_ref().unwrap().procs[0].comm, "init");
    }

    #[test]
    fn disques() {
        let raw = parse(&sample(1, 1, 1, 1, 1.0)).unwrap();
        assert_eq!(raw.disks.len(), 3);
        assert_eq!(raw.disks[2].mount, "/boot efi", "point de montage avec espace");
        let st = compute(None, &raw);
        let root = st.main_disk().unwrap();
        assert_eq!(root.mount, "/");
        assert_eq!(root.percent(), 60.0);
        assert!(raw.disks[1].is_virtual());
        // df sans -P : nom long sur sa propre ligne.
        let d = parse_df(&["Filesystem 1K-blocks Used Available Use% Mounted on", "/dev/mapper/tres-long-nom", "1000 500 500 50% /data"]);
        assert_eq!(d[0].fs, "/dev/mapper/tres-long-nom");
        assert_eq!(d[0].mount, "/data");
    }

    #[test]
    fn noyau_ancien_sans_memavailable() {
        let m = parse_meminfo(&["MemTotal: 1000 kB", "MemFree: 100 kB", "Buffers: 50 kB", "Cached: 250 kB"]);
        assert_eq!(m.available_k, 400);
    }

    #[test]
    fn releves_casses() {
        assert!(parse("").is_err());
        assert!(parse("@stat\n@end\n").is_err(), "sans /proc/stat");
        // Relevé tronqué (connexion coupée) : pas de @end.
        let s = sample(1, 1, 1, 1, 1.0);
        assert!(parse(&s[..s.len() / 2]).is_err());
        let mut m = Monitor { busy: true, ..Default::default() };
        m.feed("n'importe quoi");
        assert!(!m.busy && m.error.is_some());
        assert!(parse_proc_stat("12 (trop court) S 1 2").is_none());
    }

    #[test]
    fn compteurs_qui_reculent() {
        // Reboot de la cible entre deux relevés : pas de valeurs absurdes.
        let mut m = Monitor::default();
        m.feed(&sample(5000, 9000, 900, 900000, 5000.0));
        m.feed(&sample(10, 10, 1, 10, 3.0));
        let st = m.stats.as_ref().unwrap();
        assert!(st.cpu.unwrap() <= 100.0);
        assert_eq!(st.rx_bps, 0.0);
        assert!(st.procs.iter().all(|p| p.cpu == 0.0));
    }

    #[test]
    fn formats() {
        assert_eq!(rate(500.0), "500o/s");
        assert_eq!(rate(2048.0), "2.0Ko/s");
        assert_eq!(rate(3.0 * 1024.0 * 1024.0), "3.0Mo/s");
        assert_eq!(kib(512), "512 Ko");
        assert_eq!(kib(400000), "391 Mo");
        assert_eq!(kib(2 * 1024 * 1024), "2.0 Go");
        assert_eq!(uptime(300.0), "5 min");
        assert_eq!(uptime(3.0 * 3600.0 + 120.0), "3 h 02");
        assert_eq!(uptime(2.0 * 86400.0 + 3600.0), "2 j 1 h");
    }

    /// Le script tourne vraiment avec sh et BusyBox sur cette machine, et
    /// sa sortie se relit (Linux : il lit /proc et /sys).
    #[cfg(unix)]
    #[test]
    fn script_reel() {
        for prog in ["sh", "/opt/lucarne-bb/busybox"] {
            let mut cmd = std::process::Command::new(prog);
            if prog.ends_with("busybox") {
                if !std::path::Path::new(prog).exists() {
                    continue;
                }
                cmd.arg("sh");
            }
            let out = cmd.arg("-c").arg(script(true)).output().expect("lancement du script");
            let text = String::from_utf8_lossy(&out.stdout);
            let raw = parse(&text).unwrap_or_else(|e| panic!("{prog}: {e}\n{text}"));
            assert!(raw.mem.total_k > 0, "{prog}");
            assert!(raw.cpu.len() >= 2, "{prog}: cpu + au moins un cœur");
            assert!(raw.uptime > 0.0, "{prog}");
            assert!(raw.net.iter().any(|n| n.0 == "lo"), "{prog}");
            assert!(raw.procs.as_ref().is_some_and(|p| p.iter().any(|x| x.pid == 1)), "{prog}: processus 1");
            assert!(!raw.host.is_empty(), "{prog}");
        }
    }
}
