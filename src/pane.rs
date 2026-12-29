//! Un panel: PTY + emulador + dibujo de la rejilla.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::cell::{Cell as StdCell, RefCell};
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};

use alacritty_terminal::Term;
use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop as PtyLoop, EventLoopSender, Msg};
use alacritty_terminal::grid::{Dimensions, GridCell, Row as GridRow, Scroll};
use alacritty_terminal::index::{Column, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{Config as TermConfig, TermMode};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::{Color, CursorShape, CursorStyle, NamedColor};
use winit::event_loop::EventLoopProxy;

use crate::find::Find;
use crate::menu::Chip;
use crate::UserEvent;
use crate::config::Config;
use crate::font::{BOLD, Fonts, ITALIC, Metrics};
use crate::gpu::{Quads, Rect};
use crate::shell::{self, Mark, Shell, duration};
use crate::theme::{self, alpha};
use crate::tint::{self, Tint};

/// Aviso pendiente de ver en un panel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Alert {
    Done,
    Failed,
    /// Claude espera una respuesta.
    Wait,
}

/// Título con el que nos avisan los ganchos de Claude Code.
pub const CLAUDE_HOOK: &str = "brisa-claude;";

/// Lo que se puede hacer con un bloque.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Act {
    Command,
    Output,
    Repeat,
}

/// Órdenes ejecutadas, por el identificador de su bloque.
type Commands = Arc<Mutex<VecDeque<(String, String)>>>;

#[derive(Clone)]
pub struct Listener {
    id: u64,
    proxy: EventLoopProxy<UserEvent>,
    /// Hay un redibujado pendiente: evita inundar el hilo principal.
    pending: Arc<AtomicBool>,
    shell: Arc<Mutex<Shell>>,
    token: Arc<str>,
    commands: Commands,
}

impl EventListener for Listener {
    fn send_event(&self, event: Event) {
        let event = match event {
            Event::MouseCursorDirty | Event::CursorBlinkingChange => return,
            Event::Wakeup if self.pending.swap(true, Ordering::AcqRel) => return,
            Event::Title(t) if t.starts_with(CLAUDE_HOOK) => {
                let what = match &t[CLAUDE_HOOK.len()..] {
                    "done" => Alert::Done,
                    "wait" => Alert::Wait,
                    _ => return,
                };
                let _ = self.proxy.send_event(UserEvent::Claude { pane: self.id, what });
                return;
            },
            Event::Title(t) => {
                if let Some(cmd) = shell::command(&t, &self.token) {
                    let mut all = self.commands.lock().unwrap();
                    if all.len() >= 2000 {
                        all.pop_front();
                    }
                    all.push_back((self.shell.lock().unwrap().id.clone(), cmd));
                    return;
                }
                let own = self.shell.lock().unwrap().update(&t, &self.token);
                Event::Title(own.unwrap_or(t))
            },
            e => e,
        };
        let _ = self.proxy.send_event(UserEvent::Term { pane: self.id, event });
    }
}

struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// Shells abiertas, para saber si hay algo en marcha sin pasar por la app.
static OPEN: Mutex<Vec<(u32, Arc<Mutex<Shell>>)>> = Mutex::new(Vec::new());

pub fn any_busy() -> bool {
    OPEN.lock().unwrap().iter().any(|(pid, sh)| is_busy(*pid, sh))
}

fn is_busy(pid: u32, sh: &Mutex<Shell>) -> bool {
    {
        // La integración también ve lo que corre dentro de la propia shell.
        let sh = sh.lock().unwrap();
        if !sh.id.is_empty() && !sh.at_prompt {
            return true;
        }
    }
    // Sin ella: ¿el primer plano de la terminal lo tiene otro grupo de procesos?
    unsafe {
        let mut info: libc::proc_bsdinfo = std::mem::zeroed();
        let size = size_of_val(&info) as i32;
        let ok = libc::proc_pidinfo(pid as i32, libc::PROC_PIDTBSDINFO, 0, (&raw mut info).cast(), size) == size;
        ok && info.e_tpgid != 0 && info.e_tpgid != pid
    }
}

struct Row {
    line: i32,
    y: f32,
}

/// Un comando con su salida.
struct Block {
    top: f32,
    bottom: f32,
    /// (código de salida, ms); `None` si sigue en marcha.
    result: Option<(i32, u64)>,
    /// Última fila de la línea de contexto.
    head: Option<Row>,
    /// Su última línea.
    last: i32,
}

/// Dónde se dibujó cada fila en el último frame (en píxeles de la ventana).
#[derive(Default)]
struct View {
    rows: Vec<Row>,
    blocks: Vec<Block>,
    /// Filas de la línea de edición y su panel.
    live: Vec<Row>,
    panel: Option<Rect>,
    /// Borde inferior de la zona de bloques, y superior si se ve el principio.
    bottom: f32,
    top: Option<f32>,
    chips: Vec<(Chip, Rect)>,
    /// Última línea que se muestra como salida.
    end: i32,
    /// Botones del bloque bajo el ratón, y su identificador.
    acts: Vec<(Act, Rect)>,
    act_id: String,
}

impl View {
    fn block_at(&self, area: Rect, pos: (f32, f32)) -> Option<usize> {
        let hit = |b: &Block| pos.1 >= b.top && pos.1 < b.bottom.min(self.bottom);
        area.contains(pos).then(|| self.blocks.iter().position(hit))?
    }
}

pub struct Pane {
    pub term: Arc<FairMutex<Term<Listener>>>,
    pub title: String,
    pub rect: Rect,
    pub size: WindowSize,
    pub scroll_acc: f32,
    pub shell: Arc<Mutex<Shell>>,
    /// Posición del cursor en la ventana, para colocar el IME.
    pub cursor_px: StdCell<(f32, f32)>,
    /// Píxeles desplazados desde el final.
    scroll: StdCell<f32>,
    view: RefCell<View>,
    pub find: RefCell<Option<Find>>,
    pub alert: Option<Alert>,
    commands: Commands,
    /// Lo último que se ha copiado, mientras el ratón siga en ese bloque.
    copied: RefCell<Option<(String, Act)>>,
    colors: bool,
    tx: EventLoopSender,
    pending: Arc<AtomicBool>,
    pid: u32,
}

/// Contexto de dibujo de un panel.
pub struct Look<'a> {
    pub px: u16,
    pub scale: f32,
    pub focused: bool,
    pub preedit: &'a str,
    pub mouse: (f32, f32),
}

impl Pane {
    pub fn spawn(
        id: u64,
        cfg: &Config,
        cwd: Option<PathBuf>,
        rect: Rect,
        m: Metrics,
        scale: f32,
        proxy: EventLoopProxy<UserEvent>,
    ) -> io::Result<Self> {
        let size = grid_size(rect, m, scale);
        let shell = cfg.shell.clone().or_else(|| std::env::var("SHELL").ok()).unwrap_or_else(|| "/bin/zsh".into());
        let mut env = HashMap::from([
            ("TERM".to_owned(), "xterm-256color".to_owned()),
            ("COLORTERM".to_owned(), "truecolor".to_owned()),
            ("TERM_PROGRAM".to_owned(), "Brisa".to_owned()),
            ("TERM_PROGRAM_VERSION".to_owned(), env!("CARGO_PKG_VERSION").to_owned()),
        ]);
        // Desde Finder no hay locale, y sin él fallan los acentos.
        if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|k| std::env::var_os(k).is_none()) {
            env.insert("LANG".into(), "en_US.UTF-8".into());
        }
        if cfg.blocks && Path::new(&shell).file_name().is_some_and(|n| n == "zsh") {
            match install_zsh_integration() {
                Ok(dir) => {
                    if let Ok(old) = std::env::var("ZDOTDIR") {
                        env.insert("BRISA_ZDOTDIR".into(), old);
                    }
                    env.insert("ZDOTDIR".into(), dir.to_string_lossy().into_owned());
                },
                Err(e) => eprintln!("brisa: sin integración con zsh: {e}"),
            }
        }
        // Impide que la salida de un programa se haga pasar por la integración.
        let token: Arc<str> = std::fs::File::open("/dev/urandom")
            .and_then(|mut f| {
                let mut b = [0u8; 16];
                f.read_exact(&mut b).map(|()| b.iter().map(|b| format!("{b:02x}")).collect::<String>())
            })?
            .into();
        env.insert("BRISA_TOKEN".into(), token.to_string());
        if cfg.suggestions {
            env.insert("BRISA_SUGGEST".into(), "1".into());
        }
        if cfg.colors {
            env.insert("BRISA_COLORS".into(), tint::export());
            // El `ls` de macOS ya sabe distinguir carpetas, enlaces y ejecutables.
            for (k, v) in [("CLICOLOR", "1"), ("LSCOLORS", "exfxbxdxcxegedabagacad")] {
                if std::env::var_os(k).is_none() {
                    env.insert(k.into(), v.into());
                }
            }
        }
        let wants = [(cfg.claude_usage, "usage"), (cfg.notify_after > 0, "notify")];
        let wants: Vec<_> = wants.iter().filter(|w| w.0).map(|w| w.1).collect();
        env.insert("BRISA_CLAUDE".into(), wants.join(" "));
        if !wants.is_empty() && let Ok(exe) = std::env::current_exe() {
            env.insert("BRISA_BIN".into(), exe.to_string_lossy().into_owned());
        }
        let title = Path::new(&shell).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let opts = tty::Options {
            shell: Some(tty::Shell::new(shell, vec!["-l".into()])),
            working_directory: cwd.filter(|d| d.is_dir()).or_else(|| std::env::var_os("HOME").map(Into::into)),
            env,
            ..Default::default()
        };
        let pty = tty::new(&opts, size, id)?;
        let pid = pty.child().id();
        let pending = Arc::new(AtomicBool::new(false));
        let state = Arc::new(Mutex::new(Shell::default()));
        let commands = Commands::default();
        let listener = Listener { id, proxy, pending: pending.clone(), shell: state.clone(), token, commands: commands.clone() };
        let shape = match cfg.cursor.as_str() {
            "block" => CursorShape::Block,
            "underline" => CursorShape::Underline,
            _ => CursorShape::Beam,
        };
        let conf = TermConfig {
            scrolling_history: cfg.scrollback,
            default_cursor_style: CursorStyle { shape, blinking: false },
            ..Default::default()
        };
        let dims = Size { cols: size.num_cols.into(), rows: size.num_lines.into() };
        let term = Arc::new(FairMutex::new(Term::new(conf, &dims, listener.clone())));
        let pty_loop = PtyLoop::new(term.clone(), listener, pty, false, false)?;
        let tx = pty_loop.channel();
        pty_loop.spawn();
        OPEN.lock().unwrap().push((pid, state.clone()));
        Ok(Self {
            term,
            title,
            rect,
            size,
            scroll_acc: 0.0,
            shell: state,
            cursor_px: StdCell::default(),
            scroll: StdCell::default(),
            view: RefCell::default(),
            tx,
            pending,
            find: RefCell::default(),
            alert: None,
            commands,
            copied: RefCell::default(),
            colors: cfg.colors,
            pid,
        })
    }

    pub fn write(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        let bytes = bytes.into();
        if !bytes.is_empty() {
            let _ = self.tx.send(Msg::Input(bytes));
        }
    }

    /// Entrada del usuario: vuelve al final y quita la selección.
    pub fn input(&self, bytes: impl Into<Cow<'static, [u8]>>) {
        self.scroll.set(0.0);
        self.term.lock().selection = None;
        self.write(bytes);
    }

    /// Etiqueta de contexto bajo el ratón.
    pub fn chip_at(&self, pos: (f32, f32)) -> Option<(Chip, Rect)> {
        self.view.borrow().chips.iter().find(|c| c.1.contains(pos)).copied()
    }

    /// Texto de la fila en pantalla de la coincidencia actual.
    #[cfg(feature = "selftest")]
    pub fn find_visible(&self) -> Option<String> {
        let f = self.find.borrow();
        let f = f.as_ref()?;
        let at = f.matches.get(f.current)?.0;
        let v = self.view.borrow();
        let row = v.rows.iter().find(|r| r.line == at.line.0)?;
        let seen = row.y >= self.rect.y && (v.bottom == 0.0 || row.y < v.bottom);
        let t = self.term.lock();
        seen.then(|| (0..t.columns()).map(|c| t.grid()[at.line][Column(c)].c).collect::<String>().trim_end().to_owned())
    }

    #[cfg(feature = "selftest")]
    pub fn chip(&self, want: Chip) -> Option<Rect> {
        self.view.borrow().chips.iter().find(|c| c.0 == want).map(|c| c.1)
    }

    /// Ejecuta una orden en el prompt sin perder lo que hubiera escrito.
    pub fn run(&self, cmd: &str) {
        if self.shell.lock().unwrap().at_prompt {
            self.input(format!("\x1b[9001~{cmd}\r").into_bytes());
        }
    }

    /// Repite una orden. Va como texto pegado: puede tener varias líneas o tabuladores.
    fn repeat(&self, cmd: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        if self.shell.lock().unwrap().at_prompt {
            self.input([b"\x1b[9001~", &paste_bytes(cmd, bracketed)[..], b"\r"].concat());
        }
    }

    /// Bloque y botón bajo el ratón, para saber cuándo redibujar.
    pub fn hover(&self, pos: (f32, f32)) -> (Option<usize>, Option<Act>) {
        (self.view.borrow().block_at(self.rect, pos), self.act_at(pos))
    }

    pub fn act_at(&self, pos: (f32, f32)) -> Option<Act> {
        self.view.borrow().acts.iter().find(|a| a.1.contains(pos)).map(|a| a.0)
    }

    /// Hace lo que dice un botón de bloque; devuelve el texto que hay que copiar.
    pub fn act(&self, act: Act) -> Option<String> {
        let id = self.view.borrow().act_id.clone();
        let text = match act {
            Act::Output => {
                // La salida puede haberse movido desde el último frame: se busca por marca.
                let t = self.term.lock();
                let is_head = |l: &i32| Mark::of(&t.grid()[Line(*l)][Column(0)]).is_some_and(|k| k.id == id);
                let head = (t.topmost_line().0..=t.bottommost_line().0).rev().find(is_head)?;
                let (a, b) = output(&t, head)?;
                t.bounds_to_string(Point::new(Line(a), Column(0)), Point::new(Line(b), t.last_column()))
            },
            _ => self.command(&id)?,
        };
        if act == Act::Repeat {
            self.repeat(&text);
            return None;
        }
        self.copied.replace(Some((id, act)));
        Some(text)
    }

    fn command(&self, id: &str) -> Option<String> {
        self.commands.lock().unwrap().iter().rev().find(|c| c.0 == id).map(|c| c.1.clone())
    }

    /// Centro de la parte visible de un bloque, contando desde el último.
    #[cfg(feature = "selftest")]
    pub fn block_center(&self, i: usize) -> (f32, f32) {
        let v = self.view.borrow();
        let b = &v.blocks[i];
        (self.rect.x + 60.0, (b.top.max(self.rect.y) + b.bottom.min(v.bottom)) / 2.0)
    }

    #[cfg(feature = "selftest")]
    pub fn acts(&self) -> Vec<(Act, Rect)> {
        self.view.borrow().acts.clone()
    }

    pub fn paste(&self, text: &str) {
        let bracketed = self.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        self.input(paste_bytes(text, bracketed));
    }

    pub fn resize(&mut self, rect: Rect, m: Metrics, scale: f32) {
        self.rect = rect;
        let n = grid_size(rect, m, scale);
        let o = self.size;
        if (n.num_cols, n.num_lines, n.cell_width, n.cell_height)
            == (o.num_cols, o.num_lines, o.cell_width, o.cell_height)
        {
            return;
        }
        self.size = n;
        if let Some(f) = &mut *self.find.borrow_mut() {
            f.dirty = true;
        }
        self.term.lock().resize(Size { cols: n.num_cols.into(), rows: n.num_lines.into() });
        let _ = self.tx.send(Msg::Resize(n));
    }

    /// Lo que se está ejecutando, si hay algo.
    pub fn running(&self) -> Option<String> {
        if !is_busy(self.pid, &self.shell) {
            return None;
        }
        let cmd = self.shell.lock().unwrap().cmd.clone();
        Some(if cmd.is_empty() { self.title.clone() } else { cmd })
    }

    /// Directorio actual de la shell.
    pub fn cwd(&self) -> Option<PathBuf> {
        unsafe {
            let mut info: libc::proc_vnodepathinfo = std::mem::zeroed();
            let size = size_of_val(&info) as i32;
            let ptr = (&raw mut info).cast();
            if libc::proc_pidinfo(self.pid as i32, libc::PROC_PIDVNODEPATHINFO, 0, ptr, size) != size {
                return None;
            }
            let path = std::ffi::CStr::from_ptr(info.pvi_cdir.vip_path.as_ptr().cast());
            Some(PathBuf::from(path.to_str().ok()?)).filter(|p| p.is_absolute())
        }
    }

    /// Punto de la rejilla más cercano a un píxel de la ventana.
    fn point_at(&self, (x, y): (f32, f32), scale: f32) -> (Point, Side) {
        let (cw, ch) = (self.size.cell_width as f32, self.size.cell_height as f32);
        let cx = ((x - self.rect.x - pad(scale).0) / cw).clamp(0.0, self.size.num_cols as f32 - 0.01);
        let v = self.view.borrow();
        let gap = |r: &Row| if y < r.y { r.y - y } else { (y - r.y - ch).max(0.0) };
        let line = v.rows.iter().chain(&v.live).min_by(|a, b| gap(a).total_cmp(&gap(b))).map_or(0, |r| r.line);
        (Point::new(Line(line), Column(cx as usize)), if cx.fract() < 0.5 { Side::Left } else { Side::Right })
    }

    /// Celda (columna, fila) para informar del ratón a la aplicación.
    pub fn cell_at(&self, pos: (f32, f32), scale: f32) -> (usize, usize) {
        let (p, _) = self.point_at(pos, scale);
        (p.column.0, p.line.0.max(0) as usize)
    }

    pub fn select_start(&self, pos: (f32, f32), scale: f32, ty: SelectionType) {
        let (p, side) = self.point_at(pos, scale);
        self.term.lock().selection = Some(Selection::new(ty, p, side));
    }

    pub fn select_update(&self, pos: (f32, f32), scale: f32) {
        let ch = self.size.cell_height as f32;
        if pos.1 < self.rect.y {
            self.scroll_by(ch);
        } else if pos.1 > self.rect.y + self.rect.h {
            self.scroll_by(-ch);
        }
        let (p, side) = self.point_at(pos, scale);
        let mut t = self.term.lock();
        // Las filas dibujadas pueden ser anteriores a un cambio de tamaño.
        let p = Point::new(p.line.clamp(t.topmost_line(), t.bottommost_line()), p.column.min(t.last_column()));
        if let Some(s) = t.selection.as_mut() {
            s.update(p, side);
        }
    }

    pub fn selection(&self) -> Option<String> {
        self.term.lock().selection_to_string().filter(|s| !s.is_empty())
    }

    /// Clic simple en la zona de entrada: lleva el cursor de zsh a esa letra.
    pub fn click_input(&self, pos: (f32, f32), scale: f32) {
        let (p, side) = self.point_at(pos, scale);
        if !self.view.borrow().live.iter().any(|r| r.line == p.line.0) {
            return;
        }
        let keys = {
            let t = self.term.lock();
            let cur = t.grid().cursor.point;
            if cur.line != p.line || !t.selection.as_ref().is_none_or(|s| s.is_empty()) {
                return;
            }
            let row = &t.grid()[p.line];
            // La sugerencia en gris no es texto escrito.
            let typed = |c: &usize| !row[Column(*c)].is_empty() && row[Column(*c)].fg != Color::Indexed(theme::GHOST);
            let used = (0..t.columns()).rev().find(typed).map_or(0, |c| c + 1);
            let to = (p.column.0 + (side == Side::Right) as usize).min(used.max(cur.column.0));
            // Cada carácter ancho ocupa dos celdas, pero es una sola pulsación.
            let steps = |a: usize, b: usize| {
                (a..b).filter(|&c| !row[Column(c)].flags.contains(Flags::WIDE_CHAR_SPACER)).count()
            };
            if to < cur.column.0 { b"\x1b[D".repeat(steps(to, cur.column.0)) } else { b"\x1b[C".repeat(steps(cur.column.0, to)) }
        };
        self.write(keys);
    }

    /// URL bajo el ratón (OSC 8 o detectada en el texto de la fila).
    pub fn url_at(&self, pos: (f32, f32), scale: f32) -> Option<String> {
        let (p, _) = self.point_at(pos, scale);
        let t = self.term.lock();
        if p.line < t.topmost_line() || p.line > t.bottommost_line() || p.column > t.last_column() {
            return None;
        }
        let r = &t.grid()[p.line];
        let web = |s: &str| s.starts_with("https://") || s.starts_with("http://");
        if let Some(h) = r[p.column].hyperlink().filter(|h| web(h.uri())) {
            return Some(h.uri().to_owned());
        }
        let chars: Vec<char> = (0..t.columns()).map(|c| r[Column(c)].c).collect();
        url_in(&chars, p.column.0)
    }

    /// Desplaza el historial (positivo = hacia arriba); se acota al dibujar.
    pub fn scroll_by(&self, px: f32) {
        self.scroll.set((self.scroll.get() + px).max(0.0));
    }

    /// Lleva arriba el bloque anterior (-1) o siguiente (+1).
    pub fn jump_block(&self, dir: i32, m: Metrics, scale: f32) {
        let t = self.term.lock();
        let sh = self.shell.lock().unwrap();
        // Maquetación completa sin recorte: posiciones de todos los bloques.
        let all = self.compute(&t, &sh, m, scale, 0.0, f32::INFINITY);
        let (now, top) = (self.scroll.get(), self.rect.y);
        let mut offsets = all.blocks.iter().map(|b| top - b.top);
        // Los bloques van de abajo arriba, así que sus desplazamientos crecen.
        let target = if dir < 0 { offsets.find(|&o| o > now + 1.0) } else { offsets.rfind(|&o| o < now - 1.0) };
        self.scroll.set(target.unwrap_or(if dir < 0 { now } else { 0.0 }).max(0.0));
    }

    /// Borra todo salvo el prompt (o la línea actual). Se mueve la rejilla junto
    /// con el cursor, y zsh, que usa movimientos relativos, no se entera.
    pub fn clear(&self) {
        let mut t = self.term.lock();
        if t.mode().contains(TermMode::ALT_SCREEN) {
            return;
        }
        let sh = self.shell.lock().unwrap();
        let cur = t.grid().cursor.point.line.0;
        let is_live = |l: &i32| Mark::of(&t.grid()[Line(*l)][Column(0)]).is_some_and(|k| k.id == sh.id);
        let keep = if sh.at_prompt { (0..=cur).rev().find(is_live).unwrap_or(cur) } else { cur };
        t.selection = None;
        let screen = Line(0)..Line(t.screen_lines() as i32);
        t.grid_mut().scroll_up(&screen, keep as usize);
        t.grid_mut().cursor.point.line -= keep;
        t.grid_mut().clear_history();
        if let Some(f) = &mut *self.find.borrow_mut() {
            (f.dirty, f.history) = (true, 0);
        }
        self.scroll.set(0.0);
    }

    /// Coloca las filas de abajo arriba: panel de entrada, y encima los bloques.
    /// `reach` es cuánto por encima del panel se sigue maquetando.
    fn compute(&self, t: &Term<Listener>, sh: &Shell, m: Metrics, s: f32, scroll: f32, reach: f32) -> View {
        let (r, ch, py) = (self.rect, m.ch, pad(s).1);
        let mut v = View::default();
        let grid = t.grid();
        let (first, last) = (t.topmost_line().0, t.bottommost_line().0);
        if t.mode().contains(TermMode::ALT_SCREEN) {
            v.end = last;
            v.rows = (0..=last).map(|l| Row { line: l, y: r.y + py + l as f32 * ch }).collect();
            return v;
        }
        let clear = |l: i32| grid[Line(l)].is_clear();
        let mark = |l: i32| Mark::of(&grid[Line(l)][Column(0)]);
        let cur = grid.cursor.point.line.0;
        let mut end = (cur + 1..=last).rev().find(|&l| !clear(l)).unwrap_or(cur);

        let is_live = |l: i32| mark(l).is_some_and(|k| k.id == sh.id);
        let live = if sh.at_prompt { (first.max(cur - 300)..=cur).rev().find(|&l| is_live(l)) } else { None };
        let mut result = None;
        let mut bottom = r.y + r.h;
        if let Some(ctx) = live {
            result = mark(ctx).and_then(|k| k.result);
            let rows = end - ctx;
            let chrome = (62.0 * s).round();
            let max = (((r.h * 0.7 - chrome) / ch) as i32).max(1);
            // Si no cabe todo (listas de completado), se sigue al cursor.
            let from = if cur - ctx <= max { ctx + 1 } else { cur - max + 1 };
            let n = rows.clamp(1, max);
            bottom -= chrome + n as f32 * ch;
            let y0 = bottom + (46.0 * s).round();
            v.panel = Some(Rect::new(r.x, bottom, r.w, r.y + r.h - bottom));
            v.live = (0..n).map(|i| Row { line: from + i, y: y0 + i as f32 * ch }).filter(|r| r.line <= last).collect();
            // zsh puede dejar copias del prompt al redimensionar: se ocultan.
            end = (first.max(ctx - 60)..=ctx).find(|&l| is_live(l)).unwrap_or(ctx) - 1;
            while end >= first && clear(end) {
                end -= 1;
            }
        }

        v.end = end;
        let (above, below) = ((13.0 * s).round(), (13.0 * s).round());
        let mut low = bottom + scroll;
        let mut y = low - if live.is_some() { below } else { py };
        let limit = r.y - reach;
        let mut head = None;
        let mut l = end;
        let mut from = end;
        while l >= first && y > limit {
            y -= ch;
            if y < bottom && y > limit - ch {
                v.rows.push(Row { line: l, y });
            }
            if let Some(k) = mark(l) {
                head.get_or_insert(Row { line: l, y });
                if l == first || mark(l - 1).is_none_or(|p| p.id != k.id) {
                    let top = y - above;
                    v.blocks.push(Block { top, bottom: low, result, head: head.take(), last: from });
                    from = l - 1;
                    result = k.result;
                    low = top;
                    y = top - below;
                }
            }
            l -= 1;
        }
        if l >= first && low > limit {
            // Bloque cortado por el borde superior.
            v.blocks.push(Block { top: limit - 1.0, bottom: low, result, head, last: from });
        }
        v.top = if l < first { Some(y) } else { None };
        v.bottom = bottom;
        v
    }

    pub fn draw(&self, q: &mut Quads, f: &mut Fonts, look: &Look) {
        // Antes de leer: lo que llegue después pedirá otro frame.
        let news = self.pending.swap(false, Ordering::AcqRel);
        let mut find = self.find.borrow_mut();
        let (m, s) = (f.metrics(look.px), look.scale);
        let ox = self.rect.x + pad(s).0;
        let mut term = self.term.lock();
        let sh = self.shell.lock().unwrap().clone();

        // Con el historial a la vista, `display_offset` = 1 sirve de sensor: el
        // emulador lo aumenta con cada línea nueva y así la vista no se mueve.
        let grown = term.grid().display_offset().saturating_sub(1);
        let mut scroll = self.scroll.get();
        term.scroll_display(Scroll::Bottom);
        if scroll > 0.0 {
            scroll += grown as f32 * m.ch;
        }
        if scroll > 0.0 || find.is_some() {
            term.scroll_display(Scroll::Delta(1));
        }
        let mut v = self.compute(&term, &sh, m, s, scroll, 0.0);
        if let Some(fd) = &mut *find {
            // Con el historial vacío el sensor no mide, pero entonces crece el historial.
            let history = term.history_size();
            fd.shift(grown.max(history.saturating_sub(fd.history)));
            fd.history = history;
            if fd.dirty || news {
                fd.run(&term, v.end);
            }
            if std::mem::take(&mut fd.jump)
                && let Some(&(at, _)) = fd.matches.get(fd.current)
            {
                let all = self.compute(&term, &sh, m, s, 0.0, f32::INFINITY);
                if let Some(row) = all.rows.iter().find(|r| r.line == at.line.0) {
                    let (top, y) = (self.rect.y + find_height(s), row.y + scroll);
                    if y < top || y + m.ch > all.bottom {
                        scroll = ((top + all.bottom) / 2.0 - row.y).max(0.0);
                    }
                }
                if !term.mode().contains(TermMode::ALT_SCREEN) {
                    v = self.compute(&term, &sh, m, s, scroll, 0.0);
                } else {
                    scroll = 0.0;
                }
            }
        }
        if let Some(top) = v.top.filter(|&t| scroll > 0.0 && t > self.rect.y) {
            scroll = (scroll - (top - self.rect.y)).max(0.0);
            v = self.compute(&term, &sh, m, s, scroll, 0.0);
        }
        self.scroll.set(scroll);

        let rc = term.renderable_content();
        let colors = rc.colors;
        let default_bg = theme::lookup(NamedColor::Background as usize, colors);
        let mut cur = rc.cursor;
        let typing = find.as_ref().is_some_and(|f| f.typing);
        // Lo que se compone (tildes) va al buscador si es quien tiene el teclado.
        let (preedit, composing) = if typing { ("", look.preedit) } else { (look.preedit, "") };
        let focused = look.focused && !typing;
        if !preedit.is_empty() && cur.shape == CursorShape::Block {
            cur.shape = CursorShape::Beam;
        }
        let ctx = Ctx {
            m,
            px: look.px,
            ox,
            colors,
            default_bg,
            selection: rc.selection,
            find: find.as_ref(),
            block_cursor: (focused && cur.shape == CursorShape::Block).then_some(cur.point),
        };

        // Bloques.
        q.clip(Rect::new(self.rect.x, self.rect.y, self.rect.w, v.bottom.max(self.rect.y) - self.rect.y));
        if v.blocks.is_empty() && v.panel.is_none() {
            q.clip(self.rect);
        }
        if default_bg != theme::BG {
            q.rect(self.rect, default_bg);
        }
        for b in &v.blocks {
            let area = Rect::new(self.rect.x, b.top, self.rect.w, b.bottom - b.top);
            // 130 = Ctrl+C: interrumpir no es un fallo.
            if b.result.is_some_and(|(code, _)| code != 0 && code != 130) {
                q.rect(area, theme::ERROR_BG);
                q.rect(Rect::new(area.x, area.y, (5.0 * s).round(), area.h), theme::ERROR);
            }
            q.rect(Rect::new(area.x, area.y, area.w, m.line), theme::LINE);
        }
        let grid = term.grid();
        let mut fg = Quads::default();
        let tints = if self.colors && !sh.id.is_empty() && !term.mode().contains(TermMode::ALT_SCREEN) {
            tint_rows(&term, &v.rows)
        } else {
            HashMap::new()
        };
        for row in &v.rows {
            let tint = tints.get(&row.line).map_or(&[][..], |t| t);
            draw_row(q, &mut fg, f, &ctx, &grid[Line(row.line)], row, tint);
        }
        q.0.append(&mut fg.0);
        // Duración, a continuación del contexto de cada bloque.
        for b in &v.blocks {
            let (Some((_, ms)), Some(h)) = (b.result, &b.head) else { continue };
            let row = &grid[Line(h.line)];
            let used = (0..term.columns()).rev().find(|&c| !row[Column(c)].is_empty()).map_or(0, |c| c + 1);
            let text = format!("({})", duration(ms));
            if used + 1 + text.len() <= term.columns() {
                q.mono(f, &text, (ox + (used + 1) as f32 * m.cw, h.y + m.baseline), look.px, 0, theme::MUTED);
            }
        }

        self.draw_acts(q, f, &term, &sh, &mut v, find.is_some(), look);

        // Panel de entrada.
        q.clip(self.rect);
        if let Some(p) = v.panel {
            q.rect(p, theme::INPUT);
            q.rect(Rect::new(p.x, p.y, p.w, m.line), theme::LINE);
            v.chips = self.draw_chips(q, f, &sh, (ox, p.y + (12.0 * s).round()), look);
            for row in &v.live {
                draw_row(q, &mut fg, f, &ctx, &grid[Line(row.line)], row, &[]);
            }
            q.0.append(&mut fg.0);
            if let [only] = &v.live[..]
                && grid[Line(only.line)].is_clear()
                && preedit.is_empty()
            {
                q.mono(f, "Escribe un comando", (ox, only.y + m.baseline), look.px, 0, theme::FAINT);
            }
        }

        // Cursor y texto en composición (tildes muertas, IME).
        let at = v.live.iter().chain(&v.rows).find(|r| r.line == cur.point.line.0);
        if let Some(row) = at.filter(|_| cur.shape != CursorShape::Hidden || !preedit.is_empty()) {
            let color = theme::lookup(NamedColor::Cursor as usize, colors);
            let (x, y) = (ox + cur.point.column.0 as f32 * m.cw, row.y);
            self.cursor_px.set((x, y));
            if !preedit.is_empty() {
                let w = preedit.chars().count() as f32 * m.cw;
                q.rect(Rect::new(x, y, w, m.ch), theme::CARD);
                q.mono(f, preedit, (x, y + m.baseline), look.px, 0, theme::FG);
                q.rect(Rect::new(x, y + m.ch - m.line, w, m.line), color);
            } else if !focused {
                q.shape(Rect::new(x, y, m.cw, m.ch), alpha(color, 150), 0.0, m.line);
            } else {
                match cur.shape {
                    CursorShape::Beam => q.rect(Rect::new(x, y, s.round() * 2.0, m.ch), color),
                    CursorShape::Underline => {
                        let t = m.line * 2.0;
                        q.rect(Rect::new(x, y + m.ch - t, m.cw, t), color);
                    },
                    CursorShape::HollowBlock => q.shape(Rect::new(x, y, m.cw, m.ch), color, 0.0, m.line),
                    _ => {},
                }
            }
        }

        // Indicador de scroll, solo mientras se consulta el historial.
        if scroll > 0.0 {
            let area = v.bottom - self.rect.y;
            let total = (term.history_size() as f32 * m.ch + area).max(scroll + area);
            let h = (area * area / total).max(24.0 * s).min(area);
            let y = self.rect.y + (area - h) * (1.0 - scroll / (total - area).max(1.0));
            let w = 4.0 * s;
            q.shape(Rect::new(self.rect.x + self.rect.w - w - 3.0 * s, y, w, h), alpha(theme::MUTED, 140), w / 2.0, 0.0);
        }
        drop(term);
        if let Some(fd) = &*find {
            self.draw_find(q, f, fd, composing, look);
        }
        self.view.replace(v);
    }

    /// Botones del bloque bajo el ratón: copiar la orden, copiar la salida y repetir.
    #[allow(clippy::too_many_arguments)]
    fn draw_acts(&self, q: &mut Quads, f: &mut Fonts, t: &Term<Listener>, sh: &Shell, v: &mut View, finding: bool, look: &Look) {
        let s = look.scale;
        let block = v.block_at(self.rect, look.mouse).map(|i| &v.blocks[i]);
        // El que sigue en marcha es de la aplicación que lo ocupa.
        let found = block.and_then(|b| Some((b, header(t, b.last)?))).filter(|(_, (id, _))| *id != sh.id);
        let Some((b, (id, head))) = found else {
            self.copied.replace(None);
            return;
        };
        self.copied.borrow_mut().take_if(|c| c.0 != id);
        let command = self.command(&id).is_some();
        let list = [
            (Act::Command, "terminal", "Copiar orden", command),
            (Act::Output, "doc.on.doc", "Copiar salida", output(t, head).is_some()),
            (Act::Repeat, "arrow.clockwise", "Repetir orden", command && sh.at_prompt),
        ];
        let list: Vec<_> = list.into_iter().filter(|a| a.3).collect();
        let (d, gap) = ((24.0 * s).round(), (3.0 * s).round());
        let (w, h) = (list.len() as f32 * d + 2.0 * gap, d + 2.0 * gap);
        let top = self.rect.y + if finding { find_height(s) } else { 0.0 };
        let y = (b.top.max(top) + 6.0 * s).round();
        if list.is_empty() || y + h > b.bottom.min(v.bottom) {
            return;
        }
        let card = Rect::new((self.rect.x + self.rect.w - w - 12.0 * s).round(), y, w, h);
        q.shape(card, theme::HOVER, 7.0 * s, 0.0);
        q.shape(card, theme::CHIP_EDGE, 7.0 * s, s.round());
        for (i, (act, icon, name, _)) in list.into_iter().enumerate() {
            let r = Rect::new(card.x + gap + i as f32 * d, y + gap, d, d);
            let done = self.copied.borrow().as_ref().is_some_and(|c| c.1 == act);
            if r.contains(look.mouse) {
                q.shape(r, theme::ICON_ON, 5.0 * s, 0.0);
                let (text, px) = (if done { "Copiado" } else { name }, (11.0 * s) as u16);
                let tw = crate::gpu::label_width(f, text, px, 0);
                let tip = Rect::new((card.x - tw - 22.0 * s).round(), y, (tw + 16.0 * s).round(), h);
                q.shape(tip, theme::HOVER, 7.0 * s, 0.0);
                q.shape(tip, theme::CHIP_EDGE, 7.0 * s, s.round());
                q.label(f, text, (tip.x + 8.0 * s, (y + h / 2.0 + px as f32 * 0.35).round()), px, 0, tw + 1.0, theme::FG);
            }
            let (icon, color) = if done { ("checkmark", theme::LIME) } else { (icon, theme::FG) };
            q.icon(f, icon, (11.0 * s) as u16, (r.x + d / 2.0, r.y + d / 2.0), color);
            v.acts.push((act, r));
        }
        v.act_id = id;
    }

    /// Abre el buscador, o le devuelve el teclado. Parte de lo seleccionado.
    pub fn open_find(&self) {
        let text = self.selection().filter(|s| !s.is_empty() && s.len() < 200 && !s.contains('\n'));
        let mut f = self.find.borrow_mut();
        let history = self.term.lock().history_size();
        let f = f.get_or_insert_with(|| Find { history, ..Default::default() });
        f.typing = true;
        if let Some(t) = text {
            f.edit(|q| *q = t);
        }
    }

    /// Tarjeta del buscador y sus botones: anterior, siguiente y cerrar.
    fn find_rects(&self, s: f32) -> (Rect, [Rect; 3]) {
        let r = self.rect;
        let (w, h) = ((340.0 * s).min(r.w - 16.0 * s).max(0.0).round(), (34.0 * s).round());
        let card = Rect::new((r.x + r.w - w - 12.0 * s).round(), (r.y + 8.0 * s).round(), w, h);
        let b = 24.0 * s;
        let button = |i: f32| Rect::new(card.x + w - 6.0 * s - b * (3.0 - i), card.y + (h - b) / 2.0, b, b);
        (card, [button(0.0), button(1.0), button(2.0)])
    }

    pub fn over_find(&self, pos: (f32, f32), s: f32) -> bool {
        self.find.borrow().is_some() && self.find_rects(s).0.contains(pos)
    }

    /// Clic en el panel: `true` si era para el buscador.
    pub fn click_find(&self, pos: (f32, f32), s: f32) -> bool {
        let mut find = self.find.borrow_mut();
        let Some(f) = &mut *find else { return false };
        let (card, buttons) = self.find_rects(s);
        f.typing = card.contains(pos);
        match buttons.iter().position(|b| b.contains(pos)) {
            Some(0) => f.step(-1),
            Some(1) => f.step(1),
            Some(_) => *find = None,
            None => return f.typing,
        }
        true
    }

    fn draw_find(&self, q: &mut Quads, f: &mut Fonts, fd: &Find, composing: &str, look: &Look) {
        let s = look.scale;
        let (card, buttons) = self.find_rects(s);
        let (px, small, line) = ((13.0 * s) as u16, (11.0 * s) as u16, s.round());
        let base = |px: u16| (card.y + card.h / 2.0 + px as f32 * 0.35).round();
        q.clip(self.rect);
        q.shape(card, theme::HOVER, 8.0 * s, 0.0);
        q.shape(card, if fd.typing { theme::ACCENT } else { theme::CARD_EDGE }, 8.0 * s, line);
        q.icon(f, "magnifyingglass", (11.0 * s) as u16, (card.x + 16.0 * s, card.y + card.h / 2.0), theme::MUTED);
        for (r, name) in buttons.iter().zip(["chevron.up", "chevron.down", "xmark"]) {
            if r.contains(look.mouse) {
                q.shape(*r, theme::ICON_ON, 5.0 * s, 0.0);
            }
            q.icon(f, name, (10.0 * s) as u16, (r.x + r.w / 2.0, r.y + r.h / 2.0), theme::FG);
        }
        let (count, color) = match fd.matches.len() {
            _ if fd.query.is_empty() => (String::new(), theme::MUTED),
            0 => ("nada".into(), theme::ERROR),
            n => (format!("{}/{n}", fd.current + 1), theme::MUTED),
        };
        let cw = crate::gpu::label_width(f, &count, small, 0);
        q.label(f, &count, (buttons[0].x - cw - 6.0 * s, base(small)), small, 0, cw + 1.0, color);
        let x = card.x + 28.0 * s;
        let room = buttons[0].x - cw - 14.0 * s - x;
        let text = format!("{}{composing}", fd.query);
        if text.is_empty() {
            q.label(f, "Buscar en la salida…", (x, base(px)), px, 0, room, theme::FAINT);
        }
        q.label(f, &text, (x, base(px)), px, 0, room, theme::FG);
        if fd.typing && look.focused {
            let cx = x + crate::gpu::label_width(f, &text, px, 0).min(room);
            q.rect(Rect::new(cx.round(), card.y + 9.0 * s, line, card.h - 18.0 * s), theme::ACCENT);
        }
    }

    /// Etiquetas de contexto: Node, carpeta y rama.
    fn draw_chips(&self, q: &mut Quads, f: &mut Fonts, sh: &Shell, (x0, y): (f32, f32), look: &Look) -> Vec<(Chip, Rect)> {
        let s = look.scale;
        let mut out = Vec::new();
        let (px, icon, h) = ((12.0 * s) as u16, (10.5 * s) as u16, (21.0 * s).round());
        let m = f.metrics(px);
        let right = self.rect.x + self.rect.w - 10.0 * s;
        let mut x = x0;
        let chips = [
            (Chip::Node, "hexagon", &sh.node, theme::LIME),
            (Chip::Folder, "folder", &sh.cwd, theme::LILAC),
            (Chip::Branch, "arrow.triangle.branch", &sh.branch, theme::LIME),
        ];
        for (chip, name, text, color) in chips.into_iter().filter(|c| !c.2.is_empty()) {
            let extra = 30.0 * s;
            let mut room = ((right - x - extra) / m.cw) as usize;
            if chip == Chip::Folder && !sh.branch.is_empty() {
                // Hueco para la rama, sin dejar la carpeta en menos de 12 letras.
                let branch = sh.branch.chars().count() + ((extra + 8.0 * s) / m.cw).ceil() as usize;
                room = room.min(room.saturating_sub(branch).max(12));
            }
            if room < 4 {
                break;
            }
            let text = tail(text, room);
            let w = extra + text.chars().count() as f32 * m.cw;
            let r = Rect::new(x, y, w, h);
            let hover = r.contains(look.mouse);
            q.shape(r, if hover { theme::ICON } else { theme::CHIP }, 4.0 * s, 0.0);
            q.shape(r, if hover { theme::CARD_EDGE } else { theme::CHIP_EDGE }, 4.0 * s, s.round());
            q.icon(f, name, icon, (x + 13.0 * s, y + h / 2.0), color);
            let base = (y + (h - m.ch) / 2.0 + m.baseline).round();
            q.mono(f, &text, ((x + 23.0 * s).round(), base), px, BOLD, color);
            out.push((chip, r));
            x = (x + w + 8.0 * s).round();
        }
        out
    }
}

/// Cabecera del bloque al que pertenece una línea: identificador y su última fila.
fn header(t: &Term<Listener>, line: i32) -> Option<(String, i32)> {
    (t.topmost_line().0..=line).rev().find_map(|l| Some((Mark::of(&t.grid()[Line(l)][Column(0)])?.id, l)))
}

/// Primera y última línea de la salida del bloque cuya cabecera acaba en `head`.
fn output(t: &Term<Listener>, head: i32) -> Option<(i32, i32)> {
    /// Una orden de varias líneas puede tener huecos sin marca.
    const GAP: i32 = 50;
    let row = |l: i32| &t.grid()[Line(l)];
    let bottom = t.bottommost_line().0;
    let next = (head + 1..=bottom).find(|&l| Mark::of(&row(l)[Column(0)]).is_some()).unwrap_or(bottom + 1);
    let last = (head + 1..next).rev().find(|&l| !row(l).is_clear())?;
    let (mut cmd, mut l) = (head, head + 1);
    while l <= last && l - cmd <= GAP {
        if row(l).into_iter().any(shell::is_command) {
            cmd = l;
        }
        l += 1;
    }
    (cmd < last).then_some((cmd + 1, last))
}

/// Lo común a todas las filas de un frame.
struct Ctx<'a> {
    m: Metrics,
    px: u16,
    ox: f32,
    colors: &'a Colors,
    default_bg: theme::Rgba,
    selection: Option<SelectionRange>,
    block_cursor: Option<Point>,
    find: Option<&'a Find>,
}

/// Tintas por línea de la rejilla para las filas visibles que son salida.
fn tint_rows(t: &Term<Listener>, rows: &[Row]) -> HashMap<i32, Vec<Tint>> {
    /// Una línea lógica enorme (JSON minificado) solo se mira en parte.
    const REACH: i32 = 40;
    let mut out = HashMap::new();
    let (Some(from), Some(to)) = (rows.iter().map(|r| r.line).min(), rows.iter().map(|r| r.line).max()) else { return out };
    let (grid, cols) = (t.grid(), t.columns());
    let (first, last) = (t.topmost_line().0, t.bottommost_line().0);
    let is_mark = |l: i32| Mark::of(&grid[Line(l)][Column(0)]).is_some();
    let wraps = |l: i32| grid[Line(l)][Column(cols - 1)].flags.contains(Flags::WRAPLINE);
    let read = |a: i32, b: i32| {
        let (mut text, mut at) = (Vec::new(), Vec::new());
        for l in a..=b {
            for (c, cell) in (&grid[Line(l)]).into_iter().enumerate() {
                if !cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                    text.push(cell.c);
                    at.push((l, c));
                }
            }
        }
        (text, at)
    };
    // Se empieza en la cabecera del bloque de la primera fila, que dice qué orden es.
    let head = (first..=from).rev().find(|&l| is_mark(l));
    let mut l = head.unwrap_or(from);
    if head.is_none() {
        while l > first && l > from - REACH && wraps(l - 1) {
            l -= 1;
        }
    }
    let (mut own, mut in_head) = (false, false);
    while l <= to {
        if is_mark(l) {
            in_head = true;
            l += 1;
            continue;
        }
        let mut end = l;
        while end < last && end < l + REACH && wraps(end) {
            end += 1;
        }
        if in_head {
            // La línea de la orden: ya la ha coloreado zsh.
            own = tint::draws_itself(&read(l, end).0.iter().collect::<String>());
            in_head = false;
        } else if !own && end >= from {
            let (text, at) = read(l, end);
            for (tint, (line, col)) in tint::line(&text).into_iter().zip(at) {
                out.entry(line).or_insert_with(|| vec![Tint::default(); cols])[col] = tint;
            }
        }
        l = end + 1;
    }
    out
}

fn draw_row(q: &mut Quads, fg: &mut Quads, f: &mut Fonts, c: &Ctx, cells: &GridRow<Cell>, row: &Row, tint: &[Tint]) {
    let (m, y) = (c.m, row.y);
    let mut run: Option<(Rect, theme::Rgba)> = None;
    let mut hits = c.find.into_iter().flat_map(|f| f.on_line(row.line)).peekable();
    for (col, cell) in cells.into_iter().enumerate() {
        let flags = cell.flags;
        if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
            continue;
        }
        let point = Point::new(Line(row.line), Column(col));
        let x = c.ox + col as f32 * m.cw;
        let width = if flags.contains(Flags::WIDE_CHAR) { 2.0 * m.cw } else { m.cw };

        let mut fc = theme::resolve(cell.fg, c.colors);
        let mut bc = theme::resolve(cell.bg, c.colors);
        let mut has_bg = cell.bg != Color::Named(NamedColor::Background);
        // Solo se tiñe lo que el programa ha dejado sin ningún estilo.
        let styled = Flags::BOLD | Flags::DIM | Flags::INVERSE | Flags::HIDDEN;
        if let Some(t) = tint.get(col)
            && !has_bg
            && cell.fg == Color::Named(NamedColor::Foreground)
            && !flags.intersects(styled)
        {
            fc = t.fg.unwrap_or(fc);
            if let Some(bg) = t.bg {
                (bc, has_bg) = (bg, true);
            }
        }
        if flags.contains(Flags::DIM) {
            fc = theme::dim(fc);
        }
        if flags.contains(Flags::INVERSE) {
            std::mem::swap(&mut fc, &mut bc);
            has_bg = true;
        }
        while hits.next_if(|h| h.2 < point).is_some() {}
        if let Some(h) = hits.peek().filter(|h| h.1 <= point) {
            let current = c.find.is_some_and(|f| f.current == h.0);
            (bc, fc) = if current { (theme::AMBER, theme::BAR) } else { (theme::MATCH, theme::FG) };
            has_bg = true;
        }
        if c.selection.is_some_and(|s| s.contains(point)) {
            bc = theme::SELECTION;
            has_bg = true;
        }
        if c.block_cursor == Some(point) {
            (bc, fc) = (theme::lookup(NamedColor::Cursor as usize, c.colors), c.default_bg);
            has_bg = true;
        }

        // Fondos contiguos del mismo color en un solo quad.
        match &mut run {
            Some((r, color)) if has_bg && *color == bc && r.x + r.w == x => r.w += width,
            _ => {
                if let Some((r, color)) = run.take() {
                    q.rect(r, color);
                }
                if has_bg {
                    run = Some((Rect::new(x, y, width, m.ch), bc));
                }
            },
        }

        if flags.intersects(Flags::ALL_UNDERLINES) {
            let uc = cell.underline_color().map_or(fc, |u| theme::resolve(u, c.colors));
            let uy = y + (m.baseline + 2.0 * m.line).min(m.ch - m.line);
            fg.rect(Rect::new(x, uy, width, m.line), uc);
        }
        if flags.contains(Flags::STRIKEOUT) {
            fg.rect(Rect::new(x, y + (m.baseline * 0.68).round(), width, m.line), fc);
        }
        if flags.contains(Flags::HIDDEN) {
            continue;
        }
        let style = if flags.contains(Flags::BOLD) { BOLD } else { 0 }
            | if flags.contains(Flags::ITALIC) { ITALIC } else { 0 };
        match cell.zerowidth() {
            Some(z) if !z.is_empty() => {
                let text: String = std::iter::once(cell.c).chain(z.iter().copied()).collect();
                let g = f.cluster(text, style, c.px);
                fg.glyph(g, x, y + m.baseline, fc);
            },
            _ if !matches!(cell.c, ' ' | '\t' | '\0') => {
                let g = f.char(cell.c, style, c.px);
                fg.glyph(g, x, y + m.baseline, fc);
            },
            _ => {},
        }
    }
    if let Some((r, color)) = run {
        q.rect(r, color);
    }
}

/// Recorta por la izquierda: en una ruta importa el final.
pub fn tail(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max { s.to_owned() } else { std::iter::once('…').chain(s.chars().skip(n + 1 - max)).collect() }
}

impl Drop for Pane {
    fn drop(&mut self) {
        OPEN.lock().unwrap().retain(|(pid, _)| *pid != self.pid);
        let _ = self.tx.send(Msg::Shutdown);
    }
}

fn find_height(s: f32) -> f32 {
    (46.0 * s).round()
}

fn pad(scale: f32) -> (f32, f32) {
    ((14.0 * scale).round(), (8.0 * scale).round())
}

fn grid_size(r: Rect, m: Metrics, scale: f32) -> WindowSize {
    let p = pad(scale);
    let n = |len: f32, pad: f32, cell: f32, min: f32| ((len - 2.0 * pad) / cell).floor().clamp(min, 2000.0) as u16;
    WindowSize {
        num_cols: n(r.w, p.0, m.cw, 2.0),
        num_lines: n(r.h, p.1, m.ch, 1.0),
        cell_width: m.cw as u16,
        cell_height: m.ch as u16,
    }
}

fn paste_bytes(text: &str, bracketed: bool) -> Vec<u8> {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed {
        // Sin ESC ni C1: el texto pegado no puede cerrar el modo bracketed.
        let clean: String = text.chars().filter(|c| !matches!(c, '\x1b' | '\u{80}'..='\u{9f}')).collect();
        format!("\x1b[200~{clean}\x1b[201~").into_bytes()
    } else {
        text.into_bytes()
    }
}

pub fn url_in(chars: &[char], col: usize) -> Option<String> {
    let stop = |c: &char| c.is_whitespace() || c.is_control() || "\"'<>`|│".contains(*c);
    let start = chars[..col].iter().rposition(&stop).map_or(0, |i| i + 1);
    let end = chars[col..].iter().position(stop).map_or(chars.len(), |i| col + i);
    if start >= end {
        return None;
    }
    let word: String = chars[start..end].iter().collect();
    let from = word.find("https://").or_else(|| word.find("http://"))?;
    let mut url = word[from..].trim_end_matches(['.', ',', ';', ':', '!', '?']);
    for (open, close) in [('(', ')'), ('[', ']')] {
        while url.ends_with(close) && url.matches(close).count() > url.matches(open).count() {
            url = &url[..url.len() - 1];
        }
    }
    Some(url.to_owned())
}

fn install_zsh_integration() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("sin HOME"))?;
    let dir = PathBuf::from(home).join("Library/Application Support/Brisa/zsh");
    let file = dir.join(".zshenv");
    let script = include_str!("../assets/zshenv.zsh");
    if std::fs::read_to_string(&file).ok().as_deref() != Some(script) {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(&file, script)?;
    }
    Ok(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_cannot_escape_brackets() {
        assert_eq!(paste_bytes("a\nb\x1b[201~c", true), b"\x1b[200~a\rb[201~c\x1b[201~");
        assert_eq!(paste_bytes("a\r\nb", false), b"a\rb");
    }

    #[test]
    fn finds_urls() {
        let l: Vec<char> = "ver (https://a.com/x_(y)). fin".chars().collect();
        assert_eq!(url_in(&l, 10).as_deref(), Some("https://a.com/x_(y)"));
        assert_eq!(url_in(&l, 1), None);
        assert_eq!(url_in(&l, 3), None);
    }

    #[test]
    fn tails() {
        assert_eq!(tail("~/abc", 5), "~/abc");
        assert_eq!(tail("~/abcdef", 5), "…cdef");
    }
}
