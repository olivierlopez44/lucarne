//! Écran VNC en mémoire et décodage des rectangles reçus. Rien de ce
//! qu'annonce le serveur n'est cru : tailles et positions sont bornées.

use super::Problem;
use flate2::{Decompress, FlushDecompress};
use iced::widget::image::Handle;
use tokio::io::{AsyncRead, AsyncReadExt};

pub(super) const RAW: i32 = 0;
pub(super) const COPY_RECT: i32 = 1;
pub(super) const HEXTILE: i32 = 5;
pub(super) const ZLIB: i32 = 6;
pub(super) const TIGHT: i32 = 7;
pub(super) const ZRLE: i32 = 16;
pub(super) const DESKTOP_SIZE: i32 = -223;

/// 8K et un peu plus : 256 Mo en mémoire.
const MAX_PIXELS: usize = 64 << 20;

type Rgb = [u8; 3];

#[derive(Default)]
pub(super) struct Changed {
    pub(super) drawn: bool,
    pub(super) resized: bool,
}

#[derive(Clone, Copy, Debug)]
struct Rect {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

pub(super) struct Screen {
    w: usize,
    h: usize,
    /// RVBA, sans bourrage.
    px: Vec<u8>,
    // Flux compressés continus d'un rectangle à l'autre.
    zrle: Decompress,
    zlib: Decompress,
    tight: [Decompress; 4],
}

impl Screen {
    pub(super) fn new(w: u16, h: u16) -> Result<Self, String> {
        let z = || Decompress::new(true);
        let mut s = Self { w: 0, h: 0, px: vec![], zrle: z(), zlib: z(), tight: [z(), z(), z(), z()] };
        s.resize(w as usize, h as usize)?;
        Ok(s)
    }

    pub(super) fn size(&self) -> (u16, u16) {
        (self.w as u16, self.h as u16)
    }

    pub(super) fn image(&self) -> Handle {
        Handle::from_rgba(self.w as u32, self.h as u32, self.px.clone())
    }

    fn resize(&mut self, w: usize, h: usize) -> Result<(), String> {
        if w == 0 || h == 0 || w * h > MAX_PIXELS {
            return Err(format!("taille d'écran refusée : {w} × {h}"));
        }
        (self.w, self.h) = (w, h);
        self.px = [0, 0, 0, 255].repeat(w * h);
        Ok(())
    }

    /// Lit une mise à jour (après son type et son octet de bourrage).
    pub(super) async fn update<R: AsyncRead + Unpin>(&mut self, r: &mut R) -> Result<Changed, Problem> {
        let mut changed = Changed::default();
        for _ in 0..r.read_u16().await? {
            let x = r.read_u16().await? as usize;
            let y = r.read_u16().await? as usize;
            let w = r.read_u16().await? as usize;
            let h = r.read_u16().await? as usize;
            let encoding = r.read_i32().await?;
            let rect = Rect { x, y, w, h };
            if encoding == DESKTOP_SIZE {
                self.resize(w, h)?;
                changed = Changed { drawn: false, resized: true };
                continue;
            }
            if x + w > self.w || y + h > self.h {
                return Err(bad("rectangle hors de l'écran"));
            }
            if w == 0 || h == 0 {
                continue;
            }
            match encoding {
                RAW => {
                    let mut row = vec![0; w * 4];
                    for y in y..y + h {
                        r.read_exact(&mut row).await?;
                        self.row(x, y, &row);
                    }
                }
                COPY_RECT => {
                    let (sx, sy) = (r.read_u16().await? as usize, r.read_u16().await? as usize);
                    self.copy(rect, sx, sy)?;
                }
                HEXTILE => self.hextile(r, rect).await?,
                ZLIB => {
                    let data = blob(r, w * h * 4).await?;
                    let raw = inflate(&mut self.zlib, &data, w * h * 4)?;
                    if raw.len() != w * h * 4 {
                        return Err(bad("rectangle Zlib incomplet"));
                    }
                    raw.chunks_exact(w * 4).enumerate().for_each(|(i, row)| self.row(x, y + i, row));
                }
                TIGHT => self.tight(r, rect).await?,
                ZRLE => {
                    // Au pire, 4 octets par point et une palette par carreau.
                    let max = w * h * 4 + w.div_ceil(64) * h.div_ceil(64) * 400;
                    let data = blob(r, max).await?;
                    let raw = inflate(&mut self.zrle, &data, max)?;
                    self.zrle_tiles(&raw, rect).ok_or_else(|| bad("rectangle ZRLE invalide"))?;
                }
                e => return Err(bad(&format!("encodage {e} non demandé"))),
            }
            changed.drawn = true;
        }
        Ok(changed)
    }

    // Les appelants ont vérifié que tout tient dans l'écran.

    fn set(&mut self, x: usize, y: usize, [r, g, b]: Rgb) {
        let i = (y * self.w + x) * 4;
        self.px[i..i + 4].copy_from_slice(&[r, g, b, 255]);
    }

    fn fill(&mut self, r: Rect, c: Rgb) {
        for y in r.y..r.y + r.h {
            for x in r.x..r.x + r.w {
                self.set(x, y, c);
            }
        }
    }

    /// Ligne de points sur 4 octets (le dernier est ignoré).
    fn row(&mut self, x: usize, y: usize, row: &[u8]) {
        let i = (y * self.w + x) * 4;
        let line = &mut self.px[i..i + row.len()];
        line.copy_from_slice(row);
        line.iter_mut().skip(3).step_by(4).for_each(|a| *a = 255);
    }

    fn copy(&mut self, r: Rect, sx: usize, sy: usize) -> Result<(), Problem> {
        if sx + r.w > self.w || sy + r.h > self.h {
            return Err(bad("copie hors de l'écran"));
        }
        // Zones qui se recouvrent : on part du bas quand on descend.
        for i in 0..r.h {
            let i = if sy < r.y { r.h - 1 - i } else { i };
            let from = ((sy + i) * self.w + sx) * 4;
            self.px.copy_within(from..from + r.w * 4, ((r.y + i) * self.w + r.x) * 4);
        }
        Ok(())
    }

    async fn hextile<R: AsyncRead + Unpin>(&mut self, r: &mut R, rect: Rect) -> Result<(), Problem> {
        let (mut bg, mut fg) = ([0; 3], [0; 3]);
        for t in tiles(rect, 16) {
            let kind = r.read_u8().await?;
            if kind & 1 != 0 {
                let mut row = vec![0; t.w * 4];
                for y in t.y..t.y + t.h {
                    r.read_exact(&mut row).await?;
                    self.row(t.x, y, &row);
                }
                continue;
            }
            if kind & 2 != 0 {
                bg = pixel(r).await?;
            }
            if kind & 4 != 0 {
                fg = pixel(r).await?;
            }
            self.fill(t, bg);
            if kind & 8 != 0 {
                for _ in 0..r.read_u8().await? {
                    let c = if kind & 16 != 0 { pixel(r).await? } else { fg };
                    let (xy, wh) = (r.read_u8().await? as usize, r.read_u8().await? as usize);
                    let s = Rect { x: xy >> 4, y: xy & 15, w: (wh >> 4) + 1, h: (wh & 15) + 1 };
                    if s.x + s.w > t.w || s.y + s.h > t.h {
                        return Err(bad("carreau Hextile invalide"));
                    }
                    self.fill(Rect { x: t.x + s.x, y: t.y + s.y, ..s }, c);
                }
            }
        }
        Ok(())
    }

    fn zrle_tiles(&mut self, data: &[u8], rect: Rect) -> Option<()> {
        let mut d = Bytes(data);
        for t in tiles(rect, 64) {
            let kind = d.u8()?;
            let n = match kind {
                0..=16 => kind as usize,
                128 => 0,
                130..=255 => kind as usize - 128,
                _ => return None,
            };
            let points = t.w * t.h;
            let at = |i: usize| (t.x + i % t.w, t.y + i / t.w);
            if kind == 0 {
                for i in 0..points {
                    let (x, y) = at(i);
                    self.set(x, y, d.rgb()?);
                }
                continue;
            }
            let mut palette = Vec::with_capacity(n);
            for _ in 0..n {
                palette.push(d.rgb()?);
            }
            if kind == 1 {
                self.fill(t, palette[0]);
            } else if kind <= 16 {
                let bits = if n == 2 { 1 } else if n <= 4 { 2 } else { 4 };
                for y in 0..t.h {
                    let row = d.take((t.w * bits).div_ceil(8))?;
                    for x in 0..t.w {
                        let v = row[x * bits / 8] >> (8 - bits - x * bits % 8) & ((1 << bits) - 1);
                        self.set(t.x + x, t.y + y, *palette.get(v as usize)?);
                    }
                }
            } else {
                let mut i = 0;
                while i < points {
                    let (c, run) = if kind == 128 {
                        (d.rgb()?, d.run()?)
                    } else {
                        let v = d.u8()?;
                        (*palette.get(v as usize & 127)?, if v & 128 != 0 { d.run()? } else { 1 })
                    };
                    if run > points - i {
                        return None;
                    }
                    for i in i..i + run {
                        let (x, y) = at(i);
                        self.set(x, y, c);
                    }
                    i += run;
                }
            }
        }
        Some(())
    }

    async fn tight<R: AsyncRead + Unpin>(&mut self, r: &mut R, rect: Rect) -> Result<(), Problem> {
        let control = r.read_u8().await?;
        for (i, z) in self.tight.iter_mut().enumerate() {
            if control >> i & 1 != 0 {
                z.reset(true);
            }
        }
        match control >> 4 {
            8 => {
                let mut c = [0; 3];
                r.read_exact(&mut c).await?;
                self.fill(rect, c);
            }
            9 => {
                let n = compact(r).await?;
                let data = exact(r, n).await?;
                self.jpeg(&data, rect)?;
            }
            kind @ 0..=7 => {
                let filter = if kind & 4 != 0 { r.read_u8().await? } else { 0 };
                let mut palette: Vec<Rgb> = vec![];
                if filter == 1 {
                    let n = r.read_u8().await? as usize + 1;
                    palette = exact(r, n * 3).await?.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
                }
                let line = match (filter, palette.len()) {
                    (1, ..=2) => rect.w.div_ceil(8),
                    (1, _) => rect.w,
                    (0 | 2, _) => rect.w * 3,
                    _ => return Err(bad("filtre Tight inconnu")),
                };
                let size = line * rect.h;
                // Trop court pour être compressé.
                let raw = if size < 12 {
                    exact(r, size).await?
                } else {
                    let n = compact(r).await?;
                    let data = exact(r, n).await?;
                    inflate(&mut self.tight[kind as usize & 3], &data, size)?
                };
                if raw.len() != size {
                    return Err(bad("rectangle Tight incomplet"));
                }
                self.tight_pixels(&raw, line, filter, &palette, rect).ok_or_else(|| bad("couleur Tight hors palette"))?;
            }
            _ => return Err(bad("compression Tight inconnue")),
        }
        Ok(())
    }

    fn tight_pixels(&mut self, raw: &[u8], line: usize, filter: u8, palette: &[Rgb], t: Rect) -> Option<()> {
        let mut above = vec![[0u8; 3]; t.w];
        for (y, row) in raw.chunks_exact(line).enumerate() {
            let (mut left, mut corner) = ([0u8; 3], [0u8; 3]);
            for (x, above) in above.iter_mut().enumerate() {
                let c = match filter {
                    1 if palette.len() <= 2 => *palette.get((row[x / 8] >> (7 - x % 8) & 1) as usize)?,
                    1 => *palette.get(row[x] as usize)?,
                    _ => {
                        let d = [row[x * 3], row[x * 3 + 1], row[x * 3 + 2]];
                        if filter == 0 {
                            d
                        } else {
                            // Dégradé : écart avec une valeur prédite par les voisins.
                            std::array::from_fn(|i| {
                                let p = left[i] as i16 + above[i] as i16 - corner[i] as i16;
                                d[i].wrapping_add(p.clamp(0, 255) as u8)
                            })
                        }
                    }
                };
                (corner, left) = (*above, c);
                *above = c;
                self.set(t.x + x, t.y + y, c);
            }
        }
        Some(())
    }

    fn jpeg(&mut self, data: &[u8], t: Rect) -> Result<(), Problem> {
        use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};
        let options = DecoderOptions::default().set_max_width(t.w).set_max_height(t.h).jpeg_set_out_colorspace(ColorSpace::RGBA);
        let mut d = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
        let px = d.decode().map_err(|e| bad(&format!("image JPEG illisible : {e}")))?;
        if d.dimensions() != Some((t.w, t.h)) || px.len() != t.w * t.h * 4 {
            return Err(bad("image JPEG d'une autre taille"));
        }
        px.chunks_exact(t.w * 4).enumerate().for_each(|(i, row)| self.row(t.x, t.y + i, row));
        Ok(())
    }
}

fn bad(why: &str) -> Problem {
    Problem::Other(format!("réponse VNC invalide : {why}"))
}

/// Carreaux d'un rectangle, de gauche à droite puis de haut en bas.
fn tiles(r: Rect, side: usize) -> impl Iterator<Item = Rect> {
    (0..r.h).step_by(side).flat_map(move |y| (0..r.w).step_by(side).map(move |x| Rect { x: r.x + x, y: r.y + y, w: side.min(r.w - x), h: side.min(r.h - y) }))
}

async fn pixel<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<Rgb> {
    let mut p = [0; 4];
    r.read_exact(&mut p).await?;
    Ok([p[0], p[1], p[2]])
}

async fn exact<R: AsyncRead + Unpin>(r: &mut R, n: usize) -> std::io::Result<Vec<u8>> {
    let mut v = vec![0; n];
    r.read_exact(&mut v).await?;
    Ok(v)
}

/// Bloc compressé précédé de sa longueur ; `max` : taille une fois décompressé.
async fn blob<R: AsyncRead + Unpin>(r: &mut R, max: usize) -> Result<Vec<u8>, Problem> {
    let n = r.read_u32().await? as usize;
    // Ce qui ne se compresse pas grossit un peu.
    if n > max + max / 100 + 1024 {
        return Err(bad("bloc compressé trop long"));
    }
    Ok(exact(r, n).await?)
}

/// Longueur Tight : 7, 7 puis 8 bits.
async fn compact<R: AsyncRead + Unpin>(r: &mut R) -> std::io::Result<usize> {
    let a = r.read_u8().await? as usize;
    if a < 128 {
        return Ok(a);
    }
    let b = r.read_u8().await? as usize;
    if b < 128 {
        return Ok(a & 127 | b << 7);
    }
    Ok(a & 127 | (b & 127) << 7 | (r.read_u8().await? as usize) << 14)
}

/// Décompresse la suite d'un flux ; erreur au-delà de `max` octets.
fn inflate(z: &mut Decompress, mut data: &[u8], max: usize) -> Result<Vec<u8>, Problem> {
    let mut out = Vec::with_capacity(max.min(data.len() * 4) + 64);
    loop {
        let (before_in, before_out) = (z.total_in(), z.total_out());
        z.decompress_vec(data, &mut out, FlushDecompress::Sync).map_err(|_| bad("compression illisible"))?;
        data = &data[(z.total_in() - before_in) as usize..];
        if out.len() > max {
            return Err(bad("bloc décompressé trop long"));
        }
        if out.len() == out.capacity() {
            out.reserve(out.len().min(max) + 64);
        } else if data.is_empty() || (z.total_in(), z.total_out()) == (before_in, before_out) {
            return Ok(out);
        }
    }
}

/// Lecture d'un bloc décompressé ; `None` s'il est trop court.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.0.split_at_checked(n)?;
        self.0 = b;
        Some(a)
    }
    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }
    fn rgb(&mut self) -> Option<Rgb> {
        self.take(3).map(|b| [b[0], b[1], b[2]])
    }
    /// Longueur d'une suite : 1 + la somme des octets, jusqu'au premier < 255.
    fn run(&mut self) -> Option<usize> {
        let mut n = 1;
        loop {
            let b = self.u8()?;
            n += b as usize;
            if b != 255 {
                return Some(n);
            }
        }
    }
}
