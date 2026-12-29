//! Ventanas, pestañas y divisiones que se restauran al abrir.
//! Se guardan las carpetas, nunca los comandos: no se vuelve a ejecutar nada.

use std::fmt::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum Tree {
    Pane(PathBuf),
    Split { vertical: bool, ratio: f32, a: Box<Tree>, b: Box<Tree> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct TabState {
    pub root: Tree,
    /// Panel con el foco, por orden de aparición.
    pub focus: usize,
    /// Nombre puesto a mano.
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct WindowState {
    /// x, y, ancho y alto en puntos; `None` si estaba a pantalla completa.
    pub frame: Option<[f64; 4]>,
    pub font: f32,
    pub sidebar: bool,
    /// Ancho de la barra lateral en puntos; `None` en sesiones antiguas.
    pub side_width: Option<f32>,
    pub active: usize,
    pub focused: bool,
    pub tabs: Vec<TabState>,
}

const HEADER: &str = "brisa-session 1";

pub fn encode(windows: &[WindowState]) -> String {
    let mut s = format!("{HEADER}\n");
    for w in windows {
        let f = w.frame.unwrap_or_default();
        let _ = writeln!(
            s, "window {} {} {} {} {} {} {} {}",
            f[0], f[1], f[2], f[3], w.font, w.sidebar as u8, w.active, w.focused as u8,
        );
        if let Some(width) = w.side_width {
            let _ = writeln!(s, "side {width}");
        }
        for t in &w.tabs {
            let _ = writeln!(s, "tab {}", t.focus);
            if let Some(name) = &t.name {
                let _ = writeln!(s, "name {}", name.replace(char::is_control, " "));
            }
            encode_tree(&t.root, &mut s);
        }
    }
    s
}

fn encode_tree(t: &Tree, s: &mut String) {
    match t {
        Tree::Pane(dir) => {
            // Una ruta que no cabe en una línea de texto vuelve a la carpeta personal.
            let dir = dir.to_str().filter(|d| !d.contains(['\n', '\r'])).unwrap_or("");
            let _ = writeln!(s, "pane {dir}");
        },
        Tree::Split { vertical, ratio, a, b } => {
            let _ = writeln!(s, "split {} {ratio}", *vertical as u8);
            encode_tree(a, s);
            encode_tree(b, s);
        },
    }
}

/// `None` si el archivo no es válido: se abre una ventana normal.
pub fn decode(s: &str) -> Option<Vec<WindowState>> {
    let mut lines = s.lines().peekable();
    if lines.next()? != HEADER {
        return None;
    }
    let mut out = Vec::new();
    while let Some(line) = lines.next() {
        let n = line.strip_prefix("window ")?.split(' ').map(|n| n.parse::<f64>().ok().filter(|n| n.is_finite()));
        let [x, y, w, h, font, sidebar, active, focused] = n.collect::<Option<Vec<_>>>()?.try_into().ok()?;
        let side_width = match lines.next_if(|l| l.starts_with("side ")) {
            Some(l) => Some(l[5..].parse::<f32>().ok().filter(|n| n.is_finite())?),
            None => None,
        };
        let mut tabs = Vec::new();
        while let Some(t) = lines.next_if(|l| l.starts_with("tab ")) {
            let name = lines.next_if(|l| l.starts_with("name ")).map(|l| l[5..].to_owned());
            let root = decode_tree(&mut lines, 0)?;
            tabs.push(TabState { root, focus: t[4..].parse().ok()?, name });
        }
        if tabs.is_empty() {
            return None;
        }
        out.push(WindowState {
            frame: (w >= 100.0 && h >= 100.0).then_some([x, y, w, h]),
            font: (font as f32).clamp(7.0, 40.0),
            sidebar: sidebar != 0.0,
            side_width,
            active: (active as usize).min(tabs.len() - 1),
            focused: focused != 0.0,
            tabs,
        });
    }
    Some(out)
}

fn decode_tree<'a>(lines: &mut impl Iterator<Item = &'a str>, depth: u32) -> Option<Tree> {
    let (kind, arg) = lines.next()?.split_once(' ')?;
    match kind {
        "pane" => Some(Tree::Pane(arg.into())),
        "split" if depth < 32 => {
            let (v, ratio) = arg.split_once(' ')?;
            let ratio = ratio.parse::<f32>().ok().filter(|r| r.is_finite())?.clamp(0.1, 0.9);
            let a = decode_tree(lines, depth + 1)?.into();
            let b = decode_tree(lines, depth + 1)?.into();
            Some(Tree::Split { vertical: v == "1", ratio, a, b })
        },
        _ => None,
    }
}

/// Archivo de datos de la app. Las pruebas nunca tocan los reales: usan
/// `BRISA_SUPPORT` o ninguno.
pub fn support(name: &str) -> Option<PathBuf> {
    let dir = if cfg!(feature = "selftest") {
        PathBuf::from(std::env::var_os("BRISA_SUPPORT")?)
    } else {
        PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/Brisa")
    };
    Some(dir.join(name))
}

pub fn load() -> Vec<WindowState> {
    support("session").and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| decode(&s)).unwrap_or_default()
}

pub fn store(text: &str) {
    if let Some(p) = support("session") {
        replace(&p, text);
    }
}

/// Escribe aparte y renombra: un corte a medias no estropea el archivo.
pub fn replace(p: &Path, text: &str) {
    let tmp = p.with_extension(format!("tmp{}", std::process::id()));
    let done = p.parent().map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&tmp, text))
        .and_then(|()| std::fs::rename(&tmp, p));
    if let Err(e) = done {
        eprintln!("brisa: no se pudo guardar {}: {e}", p.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let pane = |p: &str| Tree::Pane(p.into());
        let split = |v, r, a, b| Tree::Split { vertical: v, ratio: r, a: Box::new(a), b: Box::new(b) };
        let w = WindowState {
            frame: Some([-10.5, 20.0, 900.0, 600.0]),
            font: 14.0,
            sidebar: true,
            side_width: Some(300.0),
            active: 1,
            focused: true,
            tabs: vec![
                TabState { root: pane("/tmp/con espacios/ñ"), focus: 0, name: Some("servidor · ñ".into()) },
                TabState { root: split(true, 0.25, pane("/a"), split(false, 0.5, pane(""), pane("/c"))), focus: 2, name: None },
            ],
        };
        let all = vec![w.clone(), WindowState { frame: None, focused: false, side_width: None, ..w }];
        assert_eq!(decode(&encode(&all)), Some(all));
        assert_eq!(decode(&encode(&[])), Some(vec![]));
    }

    #[test]
    fn rejects_garbage() {
        let bad = [
            "", "otra cosa", "brisa-session 1\nwindow 1 2", "brisa-session 1\nwindow 0 0 9 9 13 1 0 1",
            "brisa-session 1\nwindow 0 0 900 600 13 1 0 1\ntab 0\nsplit 1 0.5\npane /a",
            "brisa-session 1\nwindow 0 0 900 600 13 1 0 1\ntab 0\nsplit 1 NaN\npane /a\npane /b",
        ];
        for b in bad {
            assert_eq!(decode(b), None, "{b}");
        }
        let deep = format!("brisa-session 1\nwindow 0 0 900 600 13 1 0 1\ntab 0\n{}", "split 1 0.5\n".repeat(9999));
        assert_eq!(decode(&deep), None);
    }
}
