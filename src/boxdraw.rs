//! Caracteres de caja y bloque dibujados a píxel, para que encajen sin
//! huecos entre celdas sea cual sea la fuente.

/// Máscara de `w * h` bytes, o `None` si el carácter debe salir de la fuente.
pub fn draw(c: char, w: usize, h: usize) -> Option<Vec<u8>> {
    let mut m = Mask { w, h, px: vec![0; w * h] };
    match c as u32 {
        0x2580..=0x259f => m.block(c as u32),
        0x256d..=0x2570 => m.rounded(c),
        0x2500..=0x257f => m.lines(c)?,
        _ => return None,
    }
    Some(m.px)
}

struct Mask {
    w: usize,
    h: usize,
    px: Vec<u8>,
}

impl Mask {
    fn fill(&mut self, x0: usize, y0: usize, x1: usize, y1: usize, v: u8) {
        for y in y0..y1.min(self.h) {
            for x in x0..x1.min(self.w) {
                self.px[y * self.w + x] = v;
            }
        }
    }

    fn block(&mut self, c: u32) {
        let (w, h) = (self.w, self.h);
        let frac = |total: usize, n: usize| ((total * n) as f32 / 8.0).round() as usize;
        match c {
            0x2580 => self.fill(0, 0, w, h / 2, 255),
            0x2581..=0x2588 => self.fill(0, h - frac(h, (c - 0x2580) as usize), w, h, 255),
            0x2589..=0x258f => self.fill(0, 0, frac(w, (0x2590 - c) as usize), h, 255),
            0x2590 => self.fill(w / 2, 0, w, h, 255),
            0x2591..=0x2593 => self.fill(0, 0, w, h, (64 * (c - 0x2590)) as u8),
            0x2594 => self.fill(0, 0, w, frac(h, 1).max(1), 255),
            0x2595 => self.fill(w - frac(w, 1).max(1), 0, w, h, 255),
            _ => {
                // Bits: 1 sup-izq, 2 sup-der, 4 inf-izq, 8 inf-der.
                const Q: [u8; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];
                let q = Q[(c - 0x2596) as usize];
                for (bit, x, y) in [(1, 0, 0), (2, 1, 0), (4, 0, 1), (8, 1, 1)] {
                    if q & bit != 0 {
                        let (x0, x1) = if x == 0 { (0, w / 2) } else { (w / 2, w) };
                        let (y0, y1) = if y == 0 { (0, h / 2) } else { (h / 2, h) };
                        self.fill(x0, y0, x1, y1, 255);
                    }
                }
            },
        }
    }

    fn thin(&self) -> usize {
        (self.w / 8).max(1)
    }

    /// Brazos (arriba, derecha, abajo, izquierda): 0 nada, 1 fino, 2 grueso, 3 doble.
    fn lines(&mut self, c: char) -> Option<()> {
        let arms: [u8; 4] = match c {
            '─' => [0, 1, 0, 1], '━' => [0, 2, 0, 2], '│' => [1, 0, 1, 0], '┃' => [2, 0, 2, 0],
            '┌' => [0, 1, 1, 0], '┐' => [0, 0, 1, 1], '└' => [1, 1, 0, 0], '┘' => [1, 0, 0, 1],
            '├' => [1, 1, 1, 0], '┤' => [1, 0, 1, 1], '┬' => [0, 1, 1, 1], '┴' => [1, 1, 0, 1],
            '┼' => [1, 1, 1, 1],
            '┏' => [0, 2, 2, 0], '┓' => [0, 0, 2, 2], '┗' => [2, 2, 0, 0], '┛' => [2, 0, 0, 2],
            '┣' => [2, 2, 2, 0], '┫' => [2, 0, 2, 2], '┳' => [0, 2, 2, 2], '┻' => [2, 2, 0, 2],
            '╋' => [2, 2, 2, 2],
            '┡' => [2, 2, 1, 0], '┩' => [2, 0, 1, 2], '╇' => [2, 2, 1, 2], '┢' => [1, 2, 2, 0],
            '┪' => [1, 0, 2, 2], '╈' => [1, 2, 2, 2],
            '═' => [0, 3, 0, 3], '║' => [3, 0, 3, 0], '╔' => [0, 3, 3, 0], '╗' => [0, 0, 3, 3],
            '╚' => [3, 3, 0, 0], '╝' => [3, 0, 0, 3], '╠' => [3, 3, 3, 0], '╣' => [3, 0, 3, 3],
            '╦' => [0, 3, 3, 3], '╩' => [3, 3, 0, 3], '╬' => [3, 3, 3, 3],
            '╴' => [0, 0, 0, 1], '╵' => [1, 0, 0, 0], '╶' => [0, 1, 0, 0], '╷' => [0, 0, 1, 0],
            '╸' => [0, 0, 0, 2], '╹' => [2, 0, 0, 0], '╺' => [0, 2, 0, 0], '╻' => [0, 0, 2, 0],
            '╼' => [0, 2, 0, 1], '╾' => [0, 1, 0, 2],
            _ => return None,
        };
        let (w, h, t) = (self.w, self.h, self.thin());
        let double = arms.contains(&3);
        let max = arms.iter().copied().max().unwrap_or(1) as usize;
        for (i, &a) in arms.iter().enumerate() {
            if a == 0 {
                continue;
            }
            // Se trabaja en el eje del brazo: `len` a lo largo, `wid` a lo ancho.
            let vertical = i % 2 == 0;
            let (len, wid) = if vertical { (h, w) } else { (w, h) };
            let toward_end = i == 1 || i == 2;
            let mut put = |start: isize, off: isize, th: usize| {
                // `start`: desplazamiento desde el centro, positivo hacia el brazo.
                let c0 = (len as isize - t as isize) / 2;
                let (a0, a1) = if toward_end {
                    ((c0 + start).max(0) as usize, len)
                } else {
                    (0, (c0 + t as isize - start).clamp(0, len as isize) as usize)
                };
                let b0 = ((wid as isize - th as isize) / 2 + off).max(0) as usize;
                if vertical {
                    self.fill(b0, a0, b0 + th, a1, 255);
                } else {
                    self.fill(a0, b0, a1, b0 + th, 255);
                }
            };
            if double {
                let gap = t as isize * 3 / 2;
                // Vecinos perpendiculares en cada lado (-, +).
                let (neg, pos) = if vertical { (arms[3], arms[1]) } else { (arms[0], arms[2]) };
                for (off, side, other) in [(-gap, neg, pos), (gap, pos, neg)] {
                    let start = if side != 0 { gap } else if other != 0 { -gap } else { 0 };
                    put(start, off, t);
                }
            } else {
                let half = if max == 2 { t as isize / 2 } else { 0 };
                put(-half, 0, t * a as usize);
            }
        }
        Some(())
    }

    fn rounded(&mut self, c: char) {
        let (w, h, t) = (self.w, self.h, self.thin());
        let cx = ((w - t) / 2) as f32 + t as f32 / 2.0;
        let cy = ((h - t) / 2) as f32 + t as f32 / 2.0;
        let (right, down) = match c {
            '╭' => (true, true),
            '╮' => (false, true),
            '╯' => (false, false),
            _ => (true, false),
        };
        let r = cx.min(cy).min(w as f32 - cx) - 0.5;
        for y in 0..h {
            for x in 0..w {
                // Se refleja todo al caso ╭ (derecha + abajo).
                let dx = (x as f32 + 0.5 - cx) * if right { 1.0 } else { -1.0 };
                let dy = (y as f32 + 0.5 - cy) * if down { 1.0 } else { -1.0 };
                let d = if dx < r && dy < r {
                    ((dx - r).hypot(dy - r) - r).abs()
                } else if dy >= r {
                    dx.abs()
                } else {
                    dy.abs()
                };
                let v = (t as f32 / 2.0 + 0.5 - d).clamp(0.0, 1.0);
                self.px[y * w + x] = (v * 255.0) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Las líneas deben llegar a los bordes con el mismo grosor y posición.
    #[test]
    fn edges_connect() {
        let (w, h) = (17, 37);
        let col = |c, x: usize| -> Vec<u8> {
            let m = draw(c, w, h).unwrap();
            (0..h).map(|y| m[y * w + x]).collect()
        };
        let row = |c, y: usize| draw(c, w, h).unwrap()[y * w..(y + 1) * w].to_vec();
        for (l, r) in [('─', '╮'), ('╭', '─'), ('┌', '┐'), ('╔', '═'), ('═', '╗'), ('┏', '━'), ('╠', '╣')] {
            assert_eq!(col(l, w - 1), col(r, 0), "{l}{r}");
        }
        for (u, d) in [('╭', '│'), ('│', '╰'), ('╔', '║'), ('║', '╚'), ('┃', '┗'), ('┬', '┴')] {
            assert_eq!(row(u, h - 1), row(d, 0), "{u}{d}");
        }
    }

    #[test]
    fn blocks() {
        assert!(draw('█', 9, 20).unwrap().iter().all(|&v| v == 255));
        let (a, b) = (draw('▀', 9, 21).unwrap(), draw('▄', 9, 21).unwrap());
        assert_eq!(a[0], 255);
        assert_eq!(b[9 * 20], 255);
        assert!(draw('a', 9, 20).is_none());
    }
}
