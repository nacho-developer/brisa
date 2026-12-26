//! Búsqueda de texto en la salida de un panel (⌘F).

use alacritty_terminal::event::EventListener;
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::Term;
use alacritty_terminal::term::cell::Flags;

#[derive(Default)]
pub struct Find {
    pub query: String,
    /// El teclado escribe en el buscador y no en la shell.
    pub typing: bool,
    /// Coincidencias (primera y última celda), de arriba abajo.
    pub matches: Vec<(Point, Point)>,
    pub current: usize,
    /// Hay que volver a buscar, o llevar la vista a la coincidencia actual.
    pub dirty: bool,
    pub jump: bool,
    /// Líneas de historial en la última búsqueda.
    pub history: usize,
    /// Celda de la coincidencia actual, para seguirla cuando cambia la lista.
    pub at: Option<Point>,
}

impl Find {
    pub fn edit(&mut self, f: impl FnOnce(&mut String)) {
        f(&mut self.query);
        (self.dirty, self.jump) = (true, true);
    }

    /// Hacia arriba (-1) o hacia abajo (+1), dando la vuelta.
    pub fn step(&mut self, by: isize) {
        let n = self.matches.len();
        if n > 0 {
            self.current = (self.current as isize + by).rem_euclid(n as isize) as usize;
            self.at = Some(self.matches[self.current].0);
            self.jump = true;
        }
    }

    /// El contenido ha subido `n` líneas.
    pub fn shift(&mut self, n: usize) {
        let n = n as i32;
        for p in self.matches.iter_mut().flat_map(|m| [&mut m.0, &mut m.1]).chain(&mut self.at) {
            p.line -= n;
        }
    }

    /// Repite la búsqueda hasta la línea `end` y conserva la coincidencia actual;
    /// si ya no está, pasa a la anterior más cercana.
    pub fn run<T: EventListener>(&mut self, t: &Term<T>, end: i32) {
        self.dirty = false;
        search(t, end, &self.query, &mut self.matches);
        let last = self.matches.len().saturating_sub(1);
        self.current = match self.at {
            Some(at) => self.matches.partition_point(|m| m.0 <= at).saturating_sub(1),
            None => last,
        };
        // Sin resultados no se olvida el sitio: puede bastar con borrar una letra.
        if let Some(m) = self.matches.get(self.current) {
            self.at = Some(m.0);
        }
        if self.query.is_empty() {
            self.at = None;
        }
    }

    /// Coincidencias que tocan una línea, con su índice.
    pub fn on_line(&self, line: i32) -> impl Iterator<Item = (usize, Point, Point)> + '_ {
        let from = self.matches.partition_point(|m| m.1.line.0 < line);
        self.matches[from..].iter().enumerate().take_while(move |(_, m)| m.0.line.0 <= line).map(move |(i, m)| (from + i, m.0, m.1))
    }
}

fn fold(c: char) -> char {
    if c.is_ascii() { c.to_ascii_lowercase() } else { c.to_lowercase().next().unwrap_or(c) }
}

/// Sin distinguir mayúsculas; une las líneas partidas por el ancho.
fn search<T: EventListener>(t: &Term<T>, end: i32, query: &str, out: &mut Vec<(Point, Point)>) {
    out.clear();
    let needle: Vec<char> = query.chars().map(fold).collect();
    let Some(&first) = needle.first() else { return };
    let (grid, last) = (t.grid(), t.last_column());
    let mut text: Vec<char> = Vec::new();
    let mut at: Vec<Point> = Vec::new();
    for l in t.topmost_line().0..=end.min(t.bottommost_line().0) {
        let row = &grid[Line(l)];
        let wraps = row[last].flags.contains(Flags::WRAPLINE);
        if !row.is_clear() {
            for c in 0..=last.0 {
                let cell = &row[Column(c)];
                if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    text.push(fold(cell.c));
                    at.push(Point::new(Line(l), Column(c)));
                }
            }
        }
        if wraps && l < end {
            continue;
        }
        let mut i = 0;
        while i + needle.len() <= text.len() {
            if text[i] == first && text[i..i + needle.len()] == needle[..] {
                out.push((at[i], at[i + needle.len() - 1]));
                i += needle.len();
            } else {
                i += 1;
            }
        }
        text.clear();
        at.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alacritty_terminal::event::VoidListener;
    use alacritty_terminal::term::test::TermSize;
    use alacritty_terminal::term::Config;
    use alacritty_terminal::vte::ansi::Processor;

    fn term(text: &str) -> Term<VoidListener> {
        let mut t = Term::new(Config::default(), &TermSize::new(10, 4), VoidListener);
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new().advance(&mut t, text.as_bytes());
        t
    }

    fn at(l: i32, c: usize) -> Point {
        Point::new(Line(l), Column(c))
    }

    #[test]
    fn matches_across_wraps_and_case() {
        let t = term("Ñandú ñ\r\nabcdefghERROR x\r\n日本 error");
        let mut f = Find::default();
        f.edit(|q| q.push_str("error"));
        f.run(&t, 99);
        assert_eq!(f.matches, [(at(1, 8), at(2, 2)), (at(3, 5), at(3, 9))]);
        assert_eq!(f.current, 1);
        assert_eq!(f.on_line(2).map(|m| m.0).collect::<Vec<_>>(), [0]);
        f.edit(|q| *q = "ñ".into());
        f.run(&t, 99);
        assert_eq!(f.matches.len(), 2);
        f.edit(|q| *q = "本".into());
        f.run(&t, 99);
        assert_eq!(f.matches, [(at(3, 2), at(3, 2))]);
    }

    #[test]
    fn keeps_the_current_match() {
        let mut t = term("a1\r\na2\r\na3");
        let mut f = Find::default();
        f.edit(|q| q.push('a'));
        f.run(&t, 99);
        f.step(-1);
        assert_eq!((f.current, f.at), (1, Some(at(1, 0))));
        // Dos líneas nuevas: una hace subir el contenido.
        Processor::<alacritty_terminal::vte::ansi::StdSyncHandler>::new().advance(&mut t, b"\r\na4\r\na5");
        f.shift(1);
        f.run(&t, 99);
        assert_eq!((f.matches.len(), f.current, f.at), (5, 1, Some(at(0, 0))));
        f.step(-1);
        f.step(-1);
        assert_eq!(f.current, 4);
    }
}
