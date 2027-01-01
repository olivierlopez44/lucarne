//! Performances de la cible : barre sous le terminal et vue détaillée.

use super::*;
use iced::widget::{Space, button, column, container, row, scrollable, text};

use lucarne::monitor::{self as mon, Monitor, ProcSort};

fn level_color(pct: f32) -> iced::Color {
    if pct >= 85.0 {
        st::c().danger
    } else if pct >= 60.0 {
        st::c().star
    } else {
        st::c().accent
    }
}

/// Jauge horizontale fine.
fn meter<'a>(pct: f32, color: iced::Color, width: Length, height: f32) -> Element<'a, Msg> {
    let filled = (pct.clamp(0.0, 100.0) * 10.0).round() as u16;
    let mut r = row![];
    if filled > 0 {
        r = r.push(container(Space::new()).width(Length::FillPortion(filled)).height(height).style(st::bg_round(color, height / 2.0)));
    }
    if filled < 1000 {
        r = r.push(Space::new().width(Length::FillPortion(1000 - filled)).height(height));
    }
    container(r.width(Length::Fill)).width(width).style(st::bg_round(st::c().border, height / 2.0)).clip(true).into()
}

/// Texte sur une ligne, coupé proprement s'il dépasse sa colonne.
fn cell<'a>(t: text::Text<'a>, w: Length) -> Element<'a, Msg> {
    container(t.wrapping(Wrapping::None)).width(w).clip(true).into()
}

/// Petite courbe en bâtons (historique CPU), chacun de largeur `bar`.
fn sparkline<'a>(hist: &std::collections::VecDeque<f32>, n: usize, height: f32, bar: Length) -> Element<'a, Msg> {
    let mut r = row![].spacing(1).align_y(Alignment::End).height(height);
    for _ in hist.len()..n {
        r = r.push(Space::new().width(bar).height(1));
    }
    for v in hist.iter().rev().take(n).rev() {
        let h = (v / 100.0 * height).max(1.0);
        r = r.push(container(Space::new()).width(bar).height(h).style(st::bg(st::alpha(level_color(*v), 0.85))));
    }
    r.into()
}

fn mon_chip<'a>(ico: char, label: &'a str, value: String, pct: Option<f32>) -> Element<'a, Msg> {
    let mut r = row![icon(ico).size(12).color(st::c().muted)].spacing(5).align_y(Alignment::Center);
    if let Some(p) = pct {
        r = r.push(meter(p, level_color(p), Length::Fixed(26.0), 4.0));
    }
    hint(r.push(text(value).size(11).font(st::MONO).wrapping(Wrapping::None)), label).into()
}

const CHIP_GAP: f32 = 12.0;

/// Trop étroit : retire les mesures de plus haut rang plutôt que d'en couper
/// une en deux. Elles restent dans la vue détaillée.
fn drop_to_fit<T>(chips: &mut Vec<(u8, f32, T)>, room: f32) {
    while chips.len() > 1 && chips.iter().map(|c| c.1 + CHIP_GAP).sum::<f32>() - CHIP_GAP > room {
        let last = (0..chips.len()).max_by_key(|&i| chips[i].0).unwrap();
        chips.remove(last);
    }
}

/// Barre résumée sous le terminal ; un clic ouvre (ou ferme) le détail.
pub(super) fn mon_bar(m: &Monitor, open: bool) -> Element<'_, Msg> {
    let content: Element<Msg> = match (&m.stats, &m.error) {
        (Some(s), _) => {
            let bar = iced::widget::responsive(move |size| {
                let chars = |t: &str| crate::fit::width(t, crate::fit::Face::Mono, 11.0);
                // (rang, largeur, mesure) ; largeurs de `mon_chip` : icône 12, jauge 26, espaces de 5.
                let n = m.cpu_history.len().min(16);
                let cpu = s.cpu.map(|c| format!("{c:.0} %")).unwrap_or_else(|| "…".into());
                let mem = format!("{}/{}", mon::kib(s.mem_used_k), mon::kib(s.mem_total_k));
                let net = format!("↓{} ↑{}", mon::rate(s.rx_bps), mon::rate(s.tx_bps));
                let mut chips = vec![
                    (5, n as f32 * 3.0, sparkline(&m.cpu_history, n, 14.0, 2.0.into())),
                    (0, 48.0 + chars(&cpu), mon_chip(ic::CPU, "Processeur (tous les cœurs)", cpu, s.cpu)),
                    (1, 48.0 + chars(&mem), mon_chip(ic::MEMORY, "Mémoire utilisée / totale", mem, Some(s.mem_percent()))),
                ];
                if let Some(d) = s.main_disk() {
                    let disk = format!("{} {:.0} %", d.mount, d.percent());
                    chips.push((4, 48.0 + chars(&disk), mon_chip(ic::HARD_DRIVE, "Disque principal", disk, Some(d.percent()))));
                }
                chips.push((3, 17.0 + chars(&net), mon_chip(ic::NETWORK, "Réseau : reçu / envoyé (hors lo)", net, None)));
                if let Some(t) = s.max_temp() {
                    let c = if t >= 80.0 { st::c().danger } else if t >= 65.0 { st::c().star } else { st::c().text };
                    let temp = format!("{t:.0} °C");
                    let chip = row![icon(ic::THERMO).size(12).color(st::c().muted), text(temp.clone()).size(11).font(st::MONO).color(c).wrapping(Wrapping::None)];
                    chips.push((2, 16.0 + chars(&temp), chip.spacing(4).align_y(Alignment::Center).into()));
                }
                drop_to_fit(&mut chips, size.width);
                row(chips.into_iter().map(|c| c.2)).spacing(CHIP_GAP).align_y(Alignment::Center).height(Length::Fill).into()
            });
            container(bar).height(18).into()
        }
        (None, Some(e)) => text(format!("Performances indisponibles : {e}")).size(11).color(st::c().faint).into(),
        (None, None) => text("Lecture des performances…").size(11).color(st::c().faint).into(),
    };
    let stale = m.error.is_some() && m.stats.is_some();
    button(
        row![
            container(content).width(Length::Fill).clip(true),
            if stale { Element::from(hint(icon(ic::WIFI_OFF).size(12).color(st::c().star), "Dernier relevé en échec")) } else { Space::new().into() },
            icon(if open { ic::CHEVRON_DOWN } else { ic::CHEVRON_UP }).size(12).color(st::c().muted),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .style(st::ghost)
    .padding([5, 8])
    .width(Length::Fill)
    .on_press(Msg::MonOpen(!open))
    .into()
}

fn mon_card<'a>(title: &'static str, extra: Element<'a, Msg>, body: Element<'a, Msg>) -> Element<'a, Msg> {
    container(
        column![row![st::caption(title), Space::new().width(Length::Fill), extra].align_y(Alignment::Center), body].spacing(10),
    )
    .padding(12)
    .width(Length::Fill)
    .style(st::card)
    .into()
}

fn bar_line<'a>(label: String, label_w: f32, pct: f32, value: String) -> Element<'a, Msg> {
    let label = crate::fit::end(&label, crate::fit::Face::Mono, 11.5, label_w);
    row![
        cell(text(label).size(11.5).font(st::MONO), Length::Fixed(label_w)),
        meter(pct, level_color(pct), Length::Fill, 6.0),
        text(value).size(11.5).font(st::MONO).wrapping(Wrapping::None),
    ]
    .spacing(10)
    .align_y(Alignment::Center)
    .into()
}

/// Vue détaillée, façon htop / btop.
pub(super) fn mon_detail(m: &Monitor) -> Element<'_, Msg> {
    let Some(s) = &m.stats else {
        return container(text(m.error.as_deref().unwrap_or("Lecture des performances…")).size(12.5).color(st::c().muted))
            .center(Length::Fill)
            .into();
    };
    let head = row![
        column![
            text(if s.host.is_empty() { "Cible".to_string() } else { s.host.clone() }).size(16).font(st::UI_SEMI),
            text(format!("Linux {} · allumée depuis {}", s.kernel, mon::uptime(s.uptime))).size(11.5).color(st::c().muted),
        ]
        .spacing(2)
        .width(Length::Fill),
        column![
            text(format!("charge  {:.2}  {:.2}  {:.2}", s.load[0], s.load[1], s.load[2])).size(11.5).font(st::MONO),
            text(format!("{} processus, {} actifs", s.tasks, s.running)).size(11).color(st::c().faint),
        ]
        .spacing(2)
        .align_x(iced::alignment::Horizontal::Right),
        hint(button(icon(ic::X).size(14)).style(st::ghost).padding(6).on_press(Msg::MonOpen(false)), "Retour au terminal"),
    ]
    .spacing(14)
    .align_y(Alignment::Center);

    // CPU : total + courbe, puis un trait par cœur sur deux colonnes.
    let mut cores = column![].spacing(6);
    for pair in s.cores.chunks(2).enumerate() {
        let (i, c) = pair;
        let mut r = row![].spacing(18);
        for (k, v) in c.iter().enumerate() {
            r = r.push(container(bar_line(format!("cœur {}", i * 2 + k), 56.0, *v, format!("{v:.0} %"))).width(Length::Fill));
        }
        if c.len() == 1 {
            r = r.push(Space::new().width(Length::Fill));
        }
        cores = cores.push(r);
    }
    let cpu_total = s.cpu.unwrap_or(0.0);
    let cpu = mon_card(
        "Processeur",
        text(s.cpu.map(|c| format!("{c:.0} %")).unwrap_or_else(|| "…".into())).size(13).font(st::MONO).color(level_color(cpu_total)).into(),
        column![sparkline(&m.cpu_history, mon::HISTORY, 36.0, Length::Fill), cores].spacing(10).into(),
    );

    // Mémoire.
    let used_pct = s.mem_percent();
    let cache_pct = if s.mem_total_k == 0 { 0.0 } else { s.mem_cache_k as f32 * 100.0 / s.mem_total_k as f32 };
    let mut memb = column![
        bar_line("utilisée".into(), 64.0, used_pct, format!("{} / {}", mon::kib(s.mem_used_k), mon::kib(s.mem_total_k))),
        bar_line("cache".into(), 64.0, cache_pct, mon::kib(s.mem_cache_k)),
    ]
    .spacing(6);
    if s.swap_total_k > 0 {
        let p = s.swap_used_k as f32 * 100.0 / s.swap_total_k as f32;
        memb = memb.push(bar_line("swap".into(), 64.0, p, format!("{} / {}", mon::kib(s.swap_used_k), mon::kib(s.swap_total_k))));
    } else {
        memb = memb.push(text("pas de swap").size(11).color(st::c().faint));
    }
    let memory = mon_card("Mémoire", text(format!("{used_pct:.0} %")).size(13).font(st::MONO).color(level_color(used_pct)).into(), memb.into());

    // Disques (sans les systèmes virtuels).
    let mut disks = column![].spacing(6);
    for d in s.disks.iter().filter(|d| !d.is_virtual()) {
        let p = d.percent();
        disks = disks.push(
            column![
                row![
                    cell(text(crate::fit::middle(&d.mount, crate::fit::Face::Mono, 11.5, 190.0, 12)).size(11.5).font(st::MONO), Length::Fill),
                    text(format!("{:.0} %", p)).size(11.5).font(st::MONO).color(level_color(p)),
                ]
                .spacing(8),
                meter(p, level_color(p), Length::Fill, 5.0),
                row![
                    cell(text(&d.fs).size(10.5).font(st::MONO).color(st::c().faint), Length::Fill),
                    text(format!("{} / {}", mon::kib(d.used_k), mon::kib(d.used_k + d.avail_k))).size(10.5).font(st::MONO).color(st::c().faint),
                ]
                .spacing(8),
            ]
            .spacing(3),
        );
    }
    let disks = mon_card("Disques", Space::new().into(), disks.into());

    // Réseau.
    let mut net = column![].spacing(7);
    for n in s.net.iter().filter(|n| n.iface != "lo" || n.rx_bps > 0.0) {
        let dim = n.iface == "lo" || (n.rx_total == 0 && n.tx_total == 0);
        let c = if dim { st::c().faint } else { st::c().text };
        net = net.push(
            column![
                row![
                    cell(text(&n.iface).size(11.5).font(st::MONO).color(c), Length::Fill),
                    text(format!("↓ {}", mon::rate(n.rx_bps))).size(11.5).font(st::MONO).color(c),
                    text(format!("↑ {}", mon::rate(n.tx_bps))).size(11.5).font(st::MONO).color(c),
                ]
                .spacing(10),
                text(format!("total ↓ {}  ↑ {}", mon::kib(n.rx_total / 1024), mon::kib(n.tx_total / 1024))).size(10).color(st::c().faint),
            ]
            .spacing(1),
        );
    }
    let network = mon_card("Réseau", Space::new().into(), net.into());

    let mut side = column![memory, disks, network].spacing(10);
    if !s.temps.is_empty() {
        // Noms de capteurs libres (« cpu-thermal », « nvme_composite »…) : la place du plus long, sans manger la jauge.
        let w = s.temps.iter().map(|(n, _)| crate::fit::width(n, crate::fit::Face::Mono, 11.5).ceil()).fold(64.0, f32::max).min(120.0);
        let mut t = column![].spacing(6);
        for (n, v) in &s.temps {
            t = t.push(bar_line(n.clone(), w, (*v / 100.0 * 100.0).min(100.0), format!("{v:.1} °C")));
        }
        side = side.push(mon_card("Températures", Space::new().into(), t.into()));
    }

    // Processus, triables.
    let head_btn = |label: &'static str, key: ProcSort, w: Length| {
        let on = m.sort == key;
        button(text(label).size(10.5).font(st::UI_SEMI).color(if on { st::c().accent } else { st::c().faint }))
            .style(st::ghost)
            .padding([2, 0])
            .width(w)
            .on_press(Msg::MonSort(key))
    };
    let mut procs = column![row![
        head_btn("PID", ProcSort::Pid, Length::Fixed(48.0)),
        head_btn("NOM", ProcSort::Name, Length::Fill),
        text("É").size(10.5).font(st::UI_SEMI).color(st::c().faint).width(18),
        head_btn("CPU%", ProcSort::Cpu, Length::Fixed(50.0)),
        head_btn("MÉM", ProcSort::Mem, Length::Fixed(60.0)),
        text("THR").size(10.5).font(st::UI_SEMI).color(st::c().faint).width(30),
    ]
    .spacing(4)
    .padding([0, 4])
    .align_y(Alignment::Center)]
    .spacing(1);
    for p in s.procs.iter().take(60) {
        let cc = if p.cpu >= 50.0 { st::c().danger } else if p.cpu >= 10.0 { st::c().star } else { st::c().text };
        procs = procs.push(
            row![
                text(p.pid.to_string()).size(11.5).font(st::MONO).color(st::c().muted).width(48),
                cell(text(&p.comm).size(11.5).font(st::MONO), Length::Fill),
                text(p.state.to_string()).size(11.5).font(st::MONO).color(if p.state == 'R' { st::c().success } else { st::c().faint }).width(18),
                text(format!("{:.1}", p.cpu)).size(11.5).font(st::MONO).color(cc).width(50),
                text(mon::kib(p.rss_k)).size(11.5).font(st::MONO).width(60),
                text(p.threads.to_string()).size(11.5).font(st::MONO).color(st::c().faint).width(30),
            ]
            .spacing(4)
            .padding([2, 4]),
        );
    }
    let proc_note = if s.procs.is_empty() { "premier relevé…" } else { "" };
    let processes = mon_card("Processus", text(proc_note).size(11).color(st::c().faint).into(), procs.into());

    let body = row![column![cpu, processes].spacing(10).width(Length::FillPortion(3)), side.width(Length::FillPortion(2))].spacing(10);
    container(scrollable(column![head, body].spacing(12).padding(Padding { right: 10.0, ..Padding::ZERO })).direction(thin_scroll()).height(Length::Fill))
        .padding([4, 0])
        .height(Length::Fill)
        .into()
}

#[cfg(test)]
mod tests {
    #[test]
    fn barre_etroite_retire_des_mesures_entieres() {
        let ranks = |room| {
            let mut c = vec![(2, 50.0, ()), (0, 50.0, ()), (1, 50.0, ())];
            super::drop_to_fit(&mut c, room);
            c.iter().map(|c| c.0).collect::<Vec<_>>()
        };
        assert_eq!(ranks(174.0), [2, 0, 1]); // 3 × 50 + 2 × 12 : tout juste
        assert_eq!(ranks(173.0), [0, 1]);
        assert_eq!(ranks(10.0), [0]);
    }
}
