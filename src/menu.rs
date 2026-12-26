//! Listas que se abren al pulsar las etiquetas de carpeta, rama y Node.
//! Elegir algo ejecuta la orden en la shell, a la vista, como si se escribiera.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::gpu::Rect;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Chip {
    Node,
    Folder,
    Branch,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub label: String,
    pub detail: &'static str,
    /// Lo que ya está activo.
    pub current: bool,
    pub cmd: String,
}

pub struct Menu {
    pub pane: u64,
    pub chip: Chip,
    pub anchor: Rect,
    /// Distingue la respuesta de este menú de la de otro ya cerrado.
    pub seq: u64,
    /// `None` mientras se carga; `Err` explica por qué no hay lista.
    pub items: Option<Result<Vec<Item>, String>>,
    pub query: String,
    pub selected: usize,
    /// Primera fila visible.
    pub top: usize,
}

pub const ROWS: usize = 10;

impl Menu {
    /// Filas que encajan con el filtro; primero las que empiezan igual.
    pub fn visible(&self) -> Vec<&Item> {
        let Some(Ok(items)) = &self.items else { return Vec::new() };
        let q = self.query.to_lowercase();
        // Las carpetas ocultas solo salen al buscar un punto.
        let hidden = |i: &Item| self.chip == Chip::Folder && i.label.starts_with('.') && i.label != ".." && !q.starts_with('.');
        let hits = items.iter().filter(|i| !hidden(i) && i.label.to_lowercase().contains(&q));
        let (mut a, b): (Vec<_>, Vec<_>) = hits.partition(|i| i.label.to_lowercase().starts_with(&q));
        a.extend(b);
        a
    }

    pub fn message(&self) -> &str {
        match &self.items {
            None => "Cargando…",
            Some(Err(e)) => e,
            Some(Ok(_)) => "Sin resultados",
        }
    }

    pub fn step(&mut self, by: isize) {
        let n = self.visible().len();
        if n > 0 {
            self.selected = (self.selected as isize + by).rem_euclid(n as isize) as usize;
            self.top = self.top.clamp((self.selected + 1).saturating_sub(ROWS), self.selected);
        }
    }

    pub fn scroll(&mut self, by: isize) {
        let max = self.visible().len().saturating_sub(ROWS);
        self.top = self.top.saturating_add_signed(by).min(max);
    }

    pub fn filter(&mut self, edit: impl FnOnce(&mut String)) {
        edit(&mut self.query);
        (self.selected, self.top) = (0, 0);
    }
}

/// Se llama desde un hilo aparte: el disco o git pueden tardar.
pub fn load(chip: Chip, cwd: &Path, node: &str) -> Result<Vec<Item>, String> {
    match chip {
        Chip::Folder => folders(cwd),
        Chip::Branch => branches(cwd),
        Chip::Node => nodes(node),
    }
}

fn folders(cwd: &Path) -> Result<Vec<Item>, String> {
    let dir = std::fs::read_dir(cwd).map_err(|_| "No se puede leer esta carpeta".to_owned())?;
    // `is_dir` sigue los enlaces: un enlace a una carpeta también vale.
    let mut names: Vec<String> = dir.flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| !n.contains(char::is_control))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    let item = |label: String, detail, cmd| Item { label, detail, current: false, cmd };
    let mut out = Vec::new();
    if cwd.parent().is_some() {
        out.push(item("..".into(), "subir", "cd ..".into()));
    }
    out.extend(names.into_iter().map(|n| {
        // `cd -x` sería una opción y `cd +1`, una entrada de la pila.
        let cmd = if n.starts_with(['-', '+']) { format!("cd {}", quote(&format!("./{n}"))) } else { format!("cd {}", quote(&n)) };
        item(n, "", cmd)
    }));
    Ok(out)
}

fn branches(cwd: &Path) -> Result<Vec<Item>, String> {
    // Desde Finder el PATH es mínimo: se prefiere el git de Homebrew si está.
    let git = ["/opt/homebrew/bin/git", "/usr/local/bin/git"].into_iter().find(|p| Path::new(p).exists());
    let out = Command::new(git.unwrap_or("/usr/bin/git"))
        .current_dir(cwd)
        .args(["for-each-ref", "--sort=-committerdate", "--format=%(HEAD)%(refname)", "refs/heads", "refs/remotes"])
        .output()
        .map_err(|_| "No se encuentra git".to_owned())?;
    if !out.status.success() {
        return Err("git no ha podido listar las ramas".into());
    }
    let items = parse_branches(&String::from_utf8_lossy(&out.stdout));
    if items.is_empty() { Err("Todavía no hay ramas con commits".into()) } else { Ok(items) }
}

/// Primero las locales, de la más reciente a la más antigua; luego las que solo
/// están en un remoto, que `git switch` crea en local.
fn parse_branches(text: &str) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    for (prefix, detail) in [("refs/heads/", ""), ("refs/remotes/", "remota")] {
        for l in text.lines() {
            let Some(name) = l.get(1..).and_then(|r| r.strip_prefix(prefix)) else { continue };
            let name = if detail.is_empty() { Some(name) } else { name.split_once('/').map(|n| n.1) };
            let Some(name) = name.filter(|n| *n != "HEAD" || detail.is_empty()) else { continue };
            if !out.iter().any(|i| i.label == name) {
                out.push(Item { label: name.into(), detail, current: l.starts_with('*'), cmd: format!("git switch {}", quote(name)) });
            }
        }
    }
    out
}

fn nodes(current: &str) -> Result<Vec<Item>, String> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let fnm = [
        var("FNM_DIR"),
        Some(home.join(".local/share/fnm")),
        Some(home.join("Library/Application Support/fnm")),
        Some(home.join(".fnm")),
    ];
    let nvm = var("NVM_DIR").unwrap_or_else(|| home.join(".nvm")).join("versions/node");
    let mut found = Vec::new();
    for (tool, dir) in fnm.into_iter().flatten().map(|d| ("fnm", d.join("node-versions"))).chain([("nvm", nvm)]) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            if let Some(v) = version(&name).filter(|v| !found.iter().any(|(o, _, _)| o == v)) {
                found.push((v, tool, name));
            }
        }
    }
    if found.is_empty() {
        return Err("Para cambiar de versión hace falta fnm o nvm".into());
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    Ok(found.into_iter().map(|(_, tool, name)| Item {
        current: name == current,
        detail: tool,
        cmd: format!("{tool} use {name}"),
        label: name,
    }).collect())
}

/// `v22.11.0` -> [22, 11, 0]; cualquier otra cosa no es una versión.
fn version(s: &str) -> Option<[u32; 3]> {
    let n: Option<Vec<u32>> = s.strip_prefix('v')?.split('.').map(|p| p.parse().ok()).collect();
    n?.try_into().ok()
}

/// Entre comillas solo si hace falta.
fn quote(s: &str) -> String {
    let plain = |c: char| c.is_alphanumeric() || "-_./+@%,:".contains(c);
    if s.chars().all(plain) { s.into() } else { format!("'{}'", s.replace('\'', r"'\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn branch_list() {
        let t = "*refs/heads/main\n refs/remotes/origin/HEAD\n refs/remotes/origin/main\n refs/remotes/origin/feat/x\n refs/heads/a;b\n";
        let b = parse_branches(t);
        let got: Vec<_> = b.iter().map(|i| (i.label.as_str(), i.detail, i.current, i.cmd.as_str())).collect();
        assert_eq!(got, [
            ("main", "", true, "git switch main"),
            ("a;b", "", false, "git switch 'a;b'"),
            ("feat/x", "remota", false, "git switch feat/x"),
        ]);
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("src"), "src");
        assert_eq!(quote("a b"), "'a b'");
        assert_eq!(quote("$(x)'"), r"'$(x)'\'''");
        assert_eq!(quote("~x"), "'~x'");
        assert_eq!(version("v22.11.0"), Some([22, 11, 0]));
        assert_eq!(version("v22; rm"), None);
    }

    #[test]
    fn filtering() {
        let item = |l: &str| Item { label: l.into(), detail: "", current: false, cmd: String::new() };
        let items = ["..", ".git", "mis-src", "src"].map(item).to_vec();
        let mut m = Menu {
            pane: 0, chip: Chip::Folder, anchor: Rect::new(0.0, 0.0, 0.0, 0.0), seq: 0,
            items: Some(Ok(items)), query: String::new(), selected: 0, top: 0,
        };
        let names = |m: &Menu| m.visible().iter().map(|i| i.label.clone()).collect::<Vec<_>>();
        assert_eq!(names(&m), ["..", "mis-src", "src"]);
        m.step(-1);
        assert_eq!(m.selected, 2);
        m.filter(|q| q.push_str("SRC"));
        assert_eq!((names(&m), m.selected), (vec!["src".into(), "mis-src".into()], 0));
        m.filter(|q| *q = ".g".into());
        assert_eq!(names(&m), [".git"]);
    }
}
