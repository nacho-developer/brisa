//! Brisa: una terminal ligera para macOS.

mod boxdraw;
mod config;
mod find;
mod font;
mod gpu;
mod keys;
mod layout;
mod mac;
mod menu;
mod notify;
mod pane;
#[cfg(feature = "selftest")]
mod selftest;
mod session;
mod shell;
mod theme;
mod tint;
mod usage;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event as TermEvent;
use alacritty_terminal::selection::SelectionType;
use alacritty_terminal::term::{ClipboardType, TermMode};
use alacritty_terminal::vte::ansi::Rgb;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, Ime, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::platform::macos::WindowAttributesExtMacOS;
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, Theme, Window, WindowId};

use config::Config;
use font::{BOLD, Fonts};
use gpu::{Gpu, Quads, Rect, Surface};
use layout::{Divider, Node};
use menu::{Chip, Item, Menu, ROWS};
use pane::{Alert, Look, Pane};
use shell::Finished;
use usage::{Limit, Report, Tracker};
use session::{TabState, Tree, WindowState};

/// Medidas en puntos: barra superior, barra lateral, su buscador y cada tarjeta.
const BAR: f32 = 38.0;
/// Límites al arrastrar el borde de la barra lateral.
const SIDE: std::ops::RangeInclusive<f32> = 180.0..=480.0;
const FIND: f32 = 36.0;
const CARD: f32 = 58.0;

#[derive(Debug)]
pub enum UserEvent {
    Term { pane: u64, event: TermEvent },
    /// Han pedido salir y hay algo ejecutándose.
    Quit,
    /// Nuevos datos de uso de Claude.
    Usage,
    /// Un gancho de Claude Code: ha acabado el turno o espera respuesta.
    Claude { pane: u64, what: Alert },
    /// Clic en la notificación de un panel.
    Show(u64),
    /// Ya está la lista de un menú.
    Menu(u64, Result<Vec<Item>, String>),
    #[cfg(feature = "selftest")]
    Test(String),
}

struct Tab {
    root: Node,
    focus: u64,
    /// Nombre puesto a mano.
    name: Option<String>,
    /// Lo que se está escribiendo al cambiarle el nombre.
    edit: Option<String>,
}

impl Tab {
    fn new(root: Node, focus: u64) -> Self {
        Self { root, focus, name: None, edit: None }
    }
}

enum Drag {
    None,
    Select(u64),
    /// Botón enviado a la aplicación de la terminal.
    Report(u64, u8, (usize, usize)),
    Divider(Divider),
    /// Borde de la barra lateral, con la distancia del ratón a él.
    Side(f32),
    /// La pestaña activa: dónde se agarró dentro de ella y dónde se pulsó.
    /// `moving` una vez que el ratón se aleja lo bastante.
    Tab { grab: f32, from: (f32, f32), moving: bool },
}

/// Qué se cierra si se acepta el aviso.
#[derive(Clone)]
enum Target {
    Pane(u64),
    Tab(Vec<u64>),
    Window,
    Quit,
}

struct Dialog {
    target: Target,
    /// Comandos en marcha.
    running: Vec<String>,
}

struct Win {
    window: Window,
    surface: Surface,
    tabs: Vec<Tab>,
    active: usize,
    panes: HashMap<u64, Pane>,
    dividers: Vec<Divider>,
    font_pt: f32,
    scale: f32,
    size: PhysicalSize<u32>,
    mouse: (f32, f32),
    mods: ModifiersState,
    drag: Drag,
    click: (Instant, (f32, f32), u32),
    preedit: String,
    focused: bool,
    occluded: bool,
    fullscreen: bool,
    sidebar: bool,
    /// Ancho elegido para la barra lateral, en puntos.
    side_width: f32,
    side_scroll: f32,
    /// Filtro de pestañas; `Some` mientras el buscador tiene el foco.
    search: Option<String>,
    dialog: Option<Dialog>,
    /// Panel de uso de Claude abierto.
    usage_open: bool,
    menu: Option<Menu>,
    /// Cuándo soltar la memoria de dibujo si sigue oculta.
    release_at: Option<Instant>,
    /// Fracción de fila pendiente al desplazar el menú.
    menu_scroll: f32,
    /// Copia del último informe, para dibujar.
    usage: Option<Arc<Report>>,
}

struct Shared {
    cfg: Config,
    gpu: Gpu,
    fonts: Fonts,
    proxy: EventLoopProxy<UserEvent>,
    next_id: u64,
    quads: Quads,
    /// Hay cambios de sesión sin guardar desde este momento.
    dirty: Option<Instant>,
    tracker: Option<Tracker>,
    usage: Option<Arc<Report>>,
    /// Notificaciones enviadas, y si se finge que Brisa no está delante.
    #[cfg(feature = "selftest")]
    notes: Vec<String>,
    #[cfg(feature = "selftest")]
    blur: bool,
}

impl Shared {
    fn touch(&mut self) {
        self.dirty.get_or_insert_with(Instant::now);
    }
}

struct App {
    sh: Shared,
    wins: HashMap<WindowId, Win>,
    /// Última sesión escrita.
    saved: String,
    /// La sesión ya es definitiva: no se vuelve a guardar.
    sealed: bool,
}

/// Lo que una acción de ventana pide a la aplicación.
enum Action {
    None,
    NewWindow,
    CloseWindow,
    Quit,
}

impl Win {
    fn new(el: &ActiveEventLoop, sh: &mut Shared, cwd: Option<PathBuf>, near: Option<&Win>, state: Option<&WindowState>) -> Result<Self, String> {
        let mut attrs = Window::default_attributes()
            .with_title("Brisa")
            .with_visible(false)
            .with_theme(Some(Theme::Dark))
            .with_inner_size(LogicalSize::new(1080.0, 680.0))
            .with_min_inner_size(LogicalSize::new(480.0, 260.0))
            .with_titlebar_transparent(true)
            .with_title_hidden(true)
            .with_fullsize_content_view(true);
        if let Some(n) = near {
            attrs = attrs.with_inner_size(n.window.inner_size());
            if let Ok(p) = n.window.outer_position() {
                let d = (26.0 * n.scale) as i32;
                attrs = attrs.with_position(PhysicalPosition::new(p.x + d, p.y + d));
            }
        }
        if let Some([x, y, w, h]) = state.and_then(|s| s.frame) {
            attrs = attrs.with_inner_size(LogicalSize::new(w, h));
            // Solo si la barra superior cae en una pantalla conectada.
            let visible = el.available_monitors().any(|m| {
                let p = m.position().to_logical::<f64>(m.scale_factor());
                let s = m.size().to_logical::<f64>(m.scale_factor());
                x + w > p.x + 80.0 && x < p.x + s.width - 80.0 && y >= p.y && y < p.y + s.height - 40.0
            });
            if visible {
                attrs = attrs.with_position(LogicalPosition::new(x, y));
            }
        }
        let window = el.create_window(attrs).map_err(|e| e.to_string())?;
        window.set_ime_allowed(true);
        let surface = sh.gpu.surface();
        mac::attach(&window, &surface.layer);
        let mut w = Win {
            size: window.inner_size(),
            scale: window.scale_factor() as f32,
            font_pt: state.map(|s| s.font).or(near.map(|n| n.font_pt)).unwrap_or(sh.cfg.font_size),
            window,
            surface,
            tabs: Vec::new(),
            active: 0,
            panes: HashMap::new(),
            dividers: Vec::new(),
            mouse: (-1.0, -1.0),
            mods: ModifiersState::empty(),
            drag: Drag::None,
            click: (Instant::now(), (-99.0, -99.0), 0),
            preedit: String::new(),
            focused: true,
            occluded: false,
            fullscreen: false,
            sidebar: state.map(|s| s.sidebar).or(near.map(|n| n.sidebar)).unwrap_or(sh.cfg.sidebar),
            side_width: state.and_then(|s| s.side_width).or(near.map(|n| n.side_width)).unwrap_or(sh.cfg.sidebar_width).clamp(*SIDE.start(), *SIDE.end()),
            side_scroll: 0.0,
            search: None,
            dialog: None,
            usage_open: false,
            menu: None,
            release_at: None,
            menu_scroll: 0.0,
            usage: sh.usage.clone(),
        };
        match state {
            Some(s) => w.restore_tabs(sh, s)?,
            None => w.new_tab(sh, cwd)?,
        }
        w.draw(sh);
        w.window.set_visible(true);
        w.window.request_redraw();
        Ok(w)
    }

    fn restore_tabs(&mut self, sh: &mut Shared, state: &WindowState) -> Result<(), String> {
        for t in &state.tabs {
            let root = self.restore_tree(sh, &t.root)?;
            let leaves = root.leaves();
            let focus = leaves[t.focus.min(leaves.len() - 1)];
            self.tabs.push(Tab { name: t.name.clone(), ..Tab::new(root, focus) });
            // Cada pestaña recibe ya su tamaño, antes de que arranque la shell.
            self.active = self.tabs.len() - 1;
            self.relayout(sh);
        }
        self.active = state.active;
        self.relayout(sh);
        Ok(())
    }

    fn restore_tree(&mut self, sh: &mut Shared, t: &Tree) -> Result<Node, String> {
        Ok(match t {
            Tree::Pane(dir) => Node::Leaf(self.spawn(sh, Some(dir.clone()))?),
            Tree::Split { vertical, ratio, a, b } => {
                let (a, b) = (self.restore_tree(sh, a)?, self.restore_tree(sh, b)?);
                Node::Split { vertical: *vertical, ratio: *ratio, a: a.into(), b: b.into() }
            },
        })
    }

    fn state(&self) -> WindowState {
        let tree = |id: u64| Tree::Pane(self.panes[&id].cwd().unwrap_or_default());
        let tabs = self.tabs.iter().map(|t| TabState {
            root: snapshot(&t.root, &tree),
            focus: t.root.leaves().iter().position(|&l| l == t.focus).unwrap_or(0),
            name: t.name.clone(),
        });
        let frame = self.window.outer_position().ok().filter(|_| !self.fullscreen).map(|p| {
            let (p, s) = (p.to_logical::<f64>(self.scale as f64), self.size.to_logical::<f64>(self.scale as f64));
            [p.x.round(), p.y.round(), s.width.round(), s.height.round()]
        });
        WindowState {
            frame,
            font: self.font_pt,
            sidebar: self.sidebar,
            side_width: Some(self.side_width),
            active: self.active,
            focused: self.focused,
            tabs: tabs.collect(),
        }
    }

    /// Cierra `target`, o pregunta antes si hay algo ejecutándose.
    fn request_close(&mut self, sh: &mut Shared, target: Target) -> Action {
        let ids = match &target {
            Target::Pane(id) => vec![*id],
            Target::Tab(ids) => ids.clone(),
            _ => self.tabs.iter().flat_map(|t| t.root.leaves()).collect(),
        };
        let running: Vec<_> = ids.iter().filter_map(|id| self.panes.get(id)?.running()).collect();
        if running.is_empty() || !sh.cfg.confirm_close {
            return self.close_now(sh, target);
        }
        self.ask(target, running);
        Action::None
    }

    fn request_close_tab(&mut self, sh: &mut Shared, i: usize) -> Action {
        self.request_close(sh, Target::Tab(self.tabs[i].root.leaves()))
    }

    fn ask(&mut self, target: Target, running: Vec<String>) {
        self.drag = Drag::None;
        self.menu = None;
        self.search = None;
        self.preedit.clear();
        self.dialog = Some(Dialog { target, running });
        self.window.set_cursor(CursorIcon::Default);
        self.window.request_redraw();
    }

    fn close_now(&mut self, sh: &mut Shared, target: Target) -> Action {
        let ids = match target {
            Target::Pane(id) => vec![id],
            Target::Tab(ids) => ids,
            Target::Window => return Action::CloseWindow,
            Target::Quit => return Action::Quit,
        };
        if ids.into_iter().any(|id| self.close_pane(sh, id)) { Action::CloseWindow } else { Action::None }
    }

    /// Responde al aviso abierto.
    fn answer(&mut self, sh: &mut Shared, yes: bool) -> Action {
        self.window.request_redraw();
        match self.dialog.take() {
            Some(d) if yes => self.close_now(sh, d.target),
            _ => Action::None,
        }
    }

    fn dialog_key(&mut self, sh: &mut Shared, key: &Key, repeat: bool) -> Action {
        match key {
            Key::Named(NamedKey::Enter) if !repeat => self.answer(sh, true),
            Key::Named(NamedKey::Escape) => self.answer(sh, false),
            _ => Action::None,
        }
    }

    /// Aviso, botón de cancelar y botón de aceptar.
    fn dialog_rects(&self, d: &Dialog) -> (Rect, Rect, Rect) {
        let s = self.scale;
        let lines = d.running.len().min(4) as f32;
        let (w, h) = ((400.0 * s).round(), ((112.0 + 19.0 * lines) * s).round());
        let x = ((self.size.width as f32 - w) / 2.0).round();
        let y = ((self.size.height as f32 - h) * 0.4).round();
        let (bw, bh) = (92.0 * s, 28.0 * s);
        let by = y + h - bh - 16.0 * s;
        let ok = Rect::new(x + w - bw - 16.0 * s, by, bw, bh);
        (Rect::new(x, y, w, h), Rect::new(ok.x - bw - 8.0 * s, by, bw, bh), ok)
    }

    fn build_dialog(&self, q: &mut Quads, f: &mut Fonts, d: &Dialog) {
        let s = self.scale;
        let (card, no, yes) = self.dialog_rects(d);
        q.clip(Rect::new(0.0, 0.0, self.size.width as f32, self.size.height as f32));
        q.rect(Rect::new(0.0, 0.0, self.size.width as f32, self.size.height as f32), [0, 0, 0, 140]);
        q.shape(card, theme::HOVER, 10.0 * s, 0.0);
        q.shape(card, theme::CARD_EDGE, 10.0 * s, s.round());
        let (title, button) = match d.target {
            Target::Pane(_) => ("¿Cerrar este panel?", "Cerrar"),
            Target::Tab(_) => ("¿Cerrar esta pestaña?", "Cerrar"),
            Target::Window => ("¿Cerrar esta ventana?", "Cerrar"),
            Target::Quit => ("¿Salir de Brisa?", "Salir"),
        };
        let (big, px) = ((15.0 * s) as u16, (13.0 * s) as u16);
        let (x, room) = (card.x + 18.0 * s, card.w - 36.0 * s);
        q.label(f, title, (x, card.y + 30.0 * s), big, BOLD, room, theme::FG);
        q.label(f, "Se detendrá lo que está en marcha:", (x, card.y + 52.0 * s), px, 0, room, theme::MUTED);
        // Cuatro líneas como mucho; la última resume el resto.
        let shown = if d.running.len() > 4 { 3 } else { d.running.len() };
        let mut lines = d.running[..shown].to_vec();
        if shown < d.running.len() {
            lines.push(format!("y {} más", d.running.len() - shown));
        }
        for (i, l) in lines.iter().enumerate() {
            q.label(f, l, (x + 10.0 * s, card.y + (73.0 + 19.0 * i as f32) * s), px, 0, room - 10.0 * s, theme::FG);
        }
        for (r, text, bg) in [(no, "Cancelar", theme::CARD), (yes, button, theme::ERROR)] {
            q.shape(r, bg, 6.0 * s, 0.0);
            if r.contains(self.mouse) {
                q.shape(r, theme::alpha(theme::FG, 35), 6.0 * s, 0.0);
            }
            let w = gpu::label_width(f, text, px, 0);
            let color = if bg == theme::ERROR { theme::BAR } else { theme::FG };
            q.label(f, text, (r.x + (r.w - w) / 2.0, (r.y + r.h / 2.0 + px as f32 * 0.35).round()), px, 0, r.w, color);
        }
    }

    fn px(&self) -> u16 {
        (self.font_pt * self.scale).round() as u16
    }

    /// Ancho de la barra lateral en píxeles.
    fn side(&self) -> f32 {
        if self.sidebar { (self.side_width.min(self.side_max()) * self.scale).round() } else { 0.0 }
    }

    /// Ancho máximo en puntos: siempre queda sitio para la terminal.
    fn side_max(&self) -> f32 {
        (self.size.width as f32 / self.scale * 0.6).clamp(*SIDE.start(), *SIDE.end())
    }

    fn set_side(&mut self, sh: &mut Shared, width: f32) {
        let width = width.clamp(*SIDE.start(), self.side_max()).round();
        if width != self.side_width {
            self.side_width = width;
            self.relayout(sh);
        }
    }

    /// El ratón está sobre el borde que cambia el ancho de la barra lateral.
    fn on_side_edge(&self, p: (f32, f32)) -> bool {
        self.sidebar && p.1 >= BAR * self.scale && (p.0 - self.side()).abs() <= 4.0 * self.scale
            && !(self.usage_open && self.usage_panel().contains(p))
    }

    fn body(&self) -> Rect {
        let top = (BAR * self.scale).round();
        let left = self.side();
        Rect::new(left, top, (self.size.width as f32 - left).max(1.0), (self.size.height as f32 - top).max(1.0))
    }

    fn spawn(&mut self, sh: &mut Shared, cwd: Option<PathBuf>) -> Result<u64, String> {
        sh.next_id += 1;
        let id = sh.next_id;
        let m = sh.fonts.metrics(self.px());
        let p = Pane::spawn(id, &sh.cfg, cwd, self.body(), m, self.scale, sh.proxy.clone())
            .map_err(|e| format!("no se pudo abrir la shell: {e}"))?;
        self.panes.insert(id, p);
        Ok(id)
    }

    fn focus_id(&self) -> u64 {
        self.tabs[self.active].focus
    }

    fn pane(&self) -> &Pane {
        &self.panes[&self.focus_id()]
    }

    fn new_tab(&mut self, sh: &mut Shared, cwd: Option<PathBuf>) -> Result<(), String> {
        let id = self.spawn(sh, cwd)?;
        let at = if self.tabs.is_empty() { 0 } else { self.active + 1 };
        self.tabs.insert(at, Tab::new(Node::Leaf(id), id));
        self.active = at;
        self.relayout(sh);
        Ok(())
    }

    fn split(&mut self, sh: &mut Shared, vertical: bool) -> Result<(), String> {
        let (cwd, target) = (self.pane().cwd(), self.focus_id());
        let id = self.spawn(sh, cwd)?;
        let tab = &mut self.tabs[self.active];
        tab.root.split(target, id, vertical);
        tab.focus = id;
        self.relayout(sh);
        Ok(())
    }

    /// Cierra un panel; `true` si la ventana se queda vacía.
    fn close_pane(&mut self, sh: &mut Shared, id: u64) -> bool {
        if self.panes.remove(&id).is_none() {
            return false;
        }
        if let Drag::Select(p) | Drag::Report(p, ..) = self.drag
            && p == id
        {
            self.drag = Drag::None;
        }
        let Some(i) = self.tabs.iter().position(|t| t.root.leaves().contains(&id)) else { return false };
        let tab = self.tabs.remove(i);
        let before = tab.root.leaves().iter().position(|&l| l == id).unwrap_or(0);
        if let Some(root) = tab.root.remove(id) {
            let leaves = root.leaves();
            let focus = if tab.focus == id { leaves[before.saturating_sub(1).min(leaves.len() - 1)] } else { tab.focus };
            self.tabs.insert(i, Tab { root, focus, ..tab });
        } else if i < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        if let Some(Dialog { target: Target::Pane(_) | Target::Tab(_), .. }) = &self.dialog {
            // Lo que se iba a cerrar ha terminado por su cuenta.
            let gone = match &self.dialog.as_ref().unwrap().target {
                Target::Pane(p) => !self.panes.contains_key(p),
                Target::Tab(ids) => !ids.iter().any(|p| self.panes.contains_key(p)),
                _ => false,
            };
            if gone {
                self.dialog = None;
            }
        }
        if self.tabs.is_empty() {
            return true;
        }
        self.relayout(sh);
        false
    }

    fn select_tab(&mut self, sh: &mut Shared, i: usize) {
        if i < self.tabs.len() {
            self.active = i;
            self.search = None;
            self.preedit.clear();
            self.relayout(sh);
        }
    }

    fn relayout(&mut self, sh: &mut Shared) {
        sh.touch();
        self.menu = None;
        if matches!(self.drag, Drag::Tab { .. }) {
            self.drag = Drag::None;
        }
        // Al irse a otra pestaña, el nombre a medio escribir se queda puesto.
        for i in 0..self.tabs.len() {
            if i != self.active {
                self.end_rename(i, true);
            }
        }
        let (body, m, scale) = (self.body(), sh.fonts.metrics(self.px()), self.scale);
        let mut rects = Vec::new();
        self.dividers.clear();
        self.tabs[self.active].root.layout(body, scale.round(), &mut rects, &mut self.dividers);
        for (id, r) in rects {
            if let Some(p) = self.panes.get_mut(&id) {
                p.resize(r, m, scale);
            }
        }
        self.clamp_side(true);
        self.sync_title();
        self.window.request_redraw();
    }

    fn sync_title(&self) {
        self.window.set_title(self.tab_title(self.active));
    }

    /// Lo que se lee en una pestaña: su nombre o, si no tiene, el del panel.
    fn tab_title(&self, i: usize) -> &str {
        let t = &self.tabs[i];
        t.name.as_deref().unwrap_or(&self.panes[&t.focus].title)
    }

    fn renaming(&self) -> bool {
        self.tabs[self.active].edit.is_some()
    }

    fn start_rename(&mut self) {
        self.search = None;
        self.preedit.clear();
        if let Some(f) = &mut *self.pane().find.borrow_mut() {
            f.typing = false;
        }
        let t = &mut self.tabs[self.active];
        t.edit = Some(t.name.clone().unwrap_or_default());
    }

    /// Un nombre vacío devuelve el automático.
    fn end_rename(&mut self, i: usize, keep: bool) {
        let t = &mut self.tabs[i];
        if let Some(name) = t.edit.take().filter(|_| keep) {
            t.name = Some(name.trim().to_owned()).filter(|n| !n.is_empty());
        }
    }

    fn rename_key(&mut self, sh: &mut Shared, key: &Key, text: Option<&str>) {
        match key {
            Key::Named(k @ (NamedKey::Enter | NamedKey::Escape)) => {
                self.end_rename(self.active, *k == NamedKey::Enter);
                self.sync_title();
                sh.touch();
            },
            _ => {
                let Some(e) = &mut self.tabs[self.active].edit else { return };
                match key {
                    Key::Named(NamedKey::Backspace) => drop(e.pop()),
                    _ => {
                        let room = 80usize.saturating_sub(e.chars().count());
                        e.extend(text.unwrap_or("").chars().filter(|c| !c.is_control()).take(room));
                    },
                }
            },
        }
        self.window.request_redraw();
    }

    /// Texto del nombre que se edita, su color y si lleva cursor.
    fn tab_text(&self, i: usize) -> (String, theme::Rgba, bool) {
        match &self.tabs[i].edit {
            Some(e) if e.is_empty() && self.preedit.is_empty() => (self.panes[&self.tabs[i].focus].title.clone(), theme::FAINT, true),
            Some(e) => (format!("{e}{}", self.preedit), theme::FG, true),
            None => (self.tab_title(i).to_owned(), if i == self.active { theme::FG } else { theme::MUTED }, false),
        }
    }

    /// Selecciona la pestaña pulsada y la deja lista para arrastrarla o renombrarla.
    fn press_tab(&mut self, sh: &mut Shared, i: usize, button: MouseButton) {
        let again = self.click.2 == 2 && i == self.active;
        let filtered = self.search.as_ref().is_some_and(|q| !q.is_empty());
        self.select_tab(sh, i);
        if button != MouseButton::Left {
        } else if again {
            self.start_rename();
        } else if !filtered {
            let at = if self.sidebar { self.mouse.1 - self.cards()[i].1.y } else { self.mouse.0 - self.tab_rects().0[i].x };
            self.drag = Drag::Tab { grab: at, from: self.mouse, moving: false };
        }
    }

    /// Posición, en el eje de la lista, de la pestaña que se está arrastrando.
    fn lifted(&self) -> Option<f32> {
        match self.drag {
            Drag::Tab { grab, moving: true, .. } => Some(if self.sidebar { self.mouse.1 } else { self.mouse.0 } - grab),
            _ => None,
        }
    }

    fn drag_tab(&mut self, sh: &mut Shared) {
        let s = self.scale;
        if let Drag::Tab { from, moving, .. } = &mut self.drag {
            *moving |= (from.0 - self.mouse.0).abs().max((from.1 - self.mouse.1).abs()) > 5.0 * s;
        }
        let Some(at) = self.lifted() else { return };
        let (first, step) = if self.sidebar {
            // Junto a los extremos, la lista se desplaza.
            let (top, card) = (self.find_rect().y + self.find_rect().h, CARD * s);
            let bottom = self.usage_rect().map_or(self.size.height as f32, |r| r.y);
            if at < top {
                self.side_scroll -= 12.0 * s;
            } else if at + card > bottom {
                self.side_scroll += 12.0 * s;
            }
            self.clamp_side(false);
            (top + 5.0 * s - self.side_scroll, card)
        } else {
            let (rects, plus) = self.tab_rects_still();
            (rects[0].x, (plus.x - rects[0].x) / rects.len() as f32)
        };
        let to = ((at - first) / step).round().clamp(0.0, self.tabs.len() as f32 - 1.0) as usize;
        if to != self.active {
            let tab = self.tabs.remove(self.active);
            self.tabs.insert(to, tab);
            self.active = to;
            sh.touch();
        }
        self.window.set_cursor(CursorIcon::Grabbing);
        self.window.request_redraw();
    }

    fn move_focus(&mut self, dx: f32, dy: f32) {
        let r = self.pane().rect;
        let step = 8.0 * self.scale;
        let p = (
            r.x + r.w / 2.0 + dx * (r.w / 2.0 + step),
            r.y + r.h / 2.0 + dy * (r.h / 2.0 + step),
        );
        if let Some(id) = self.pane_at(p) {
            self.tabs[self.active].focus = id;
            self.sync_title();
        }
    }

    fn pane_at(&self, p: (f32, f32)) -> Option<u64> {
        let leaves = self.tabs[self.active].root.leaves();
        leaves.into_iter().find(|id| self.panes[id].rect.contains(p))
    }

    /// Rectángulos de las pestañas y del botón «+».
    fn tab_rects(&self) -> (Vec<Rect>, Rect) {
        let (mut rects, plus) = self.tab_rects_still();
        if let Some(x) = self.lifted() {
            let (a, b) = (rects[0].x, rects[rects.len() - 1].x);
            rects[self.active].x = x.clamp(a, b).round();
        }
        (rects, plus)
    }

    /// Sin contar la que se arrastra, que va con el ratón.
    fn tab_rects_still(&self) -> (Vec<Rect>, Rect) {
        let s = self.scale;
        let left = if self.fullscreen { 76.0 } else { 148.0 } * s;
        let (y, h, gap) = (5.0 * s, (BAR - 10.0) * s, 4.0 * s);
        let avail = self.size.width as f32 - left - 44.0 * s;
        let w = (avail / self.tabs.len() as f32 - gap).clamp(24.0 * s, 200.0 * s).floor();
        let rects: Vec<_> = (0..self.tabs.len()).map(|i| Rect::new(left + i as f32 * (w + gap), y, w, h)).collect();
        let end = left + self.tabs.len() as f32 * (w + gap);
        (rects, Rect::new(end, y, h, h))
    }

    fn toggle_rect(&self) -> Rect {
        let s = self.scale;
        Rect::new(if self.fullscreen { 10.0 } else { 82.0 } * s, 6.0 * s, 26.0 * s, (BAR - 12.0) * s)
    }

    /// Botón que abre la carpeta de trabajo en el Finder.
    fn folder_rect(&self) -> Rect {
        let t = self.toggle_rect();
        Rect::new(t.x + t.w + 4.0 * self.scale, t.y, t.w, t.h)
    }

    fn find_rect(&self) -> Rect {
        Rect::new(0.0, (BAR * self.scale).round(), self.side(), (FIND * self.scale).round())
    }

    fn new_rect(&self) -> Rect {
        let (f, d) = (self.find_rect(), 26.0 * self.scale);
        Rect::new(f.x + f.w - d - 7.0 * self.scale, f.y + (f.h - d) / 2.0, d, d)
    }

    /// Color del aviso más urgente de una pestaña.
    fn alert_color(&self, t: &Tab) -> Option<theme::Rgba> {
        let alerts: Vec<_> = t.root.leaves().iter().filter_map(|id| self.panes[id].alert).collect();
        let has = |a| alerts.contains(&a);
        if has(Alert::Wait) {
            Some(theme::AMBER)
        } else if has(Alert::Failed) {
            Some(theme::ERROR)
        } else {
            has(Alert::Done).then_some(theme::LIME)
        }
    }

    /// Tarjetas visibles: (pestaña, rectángulo). La que se arrastra, al final.
    fn cards(&self) -> Vec<(usize, Rect)> {
        if !self.sidebar {
            return Vec::new();
        }
        let (s, top) = (self.scale, self.find_rect().y + self.find_rect().h);
        let needle = self.search.as_deref().unwrap_or("").to_lowercase();
        let hit = |t: &Tab| {
            let p = &self.panes[&t.focus];
            let sh = p.shell.lock().unwrap();
            [t.name.as_ref().unwrap_or(&p.title), &p.title, &sh.cwd, &sh.branch].iter().any(|x| x.to_lowercase().contains(&needle))
        };
        let shown = self.tabs.iter().enumerate().filter(|(_, t)| needle.is_empty() || hit(t));
        let mut out: Vec<_> = shown.enumerate().map(|(row, (i, _))| {
            let y = top + (5.0 + row as f32 * CARD) * s - self.side_scroll;
            (i, Rect::new(6.0 * s, y.round(), self.side() - 12.0 * s, (CARD - 8.0) * s))
        }).collect();
        if let Some(y) = self.lifted().filter(|_| out.len() == self.tabs.len()) {
            let (a, b) = (out[0].1.y, out[out.len() - 1].1.y);
            let mut card = out.remove(self.active);
            card.1.y = y.clamp(a, b).round();
            out.push(card);
        }
        out
    }

    /// Mantiene el scroll lateral en rango; con `follow`, muestra la pestaña activa.
    fn clamp_side(&mut self, follow: bool) {
        let s = self.scale;
        let room = self.size.height as f32 - (BAR + FIND) * s - self.usage_rect().map_or(0.0, |r| r.h);
        if follow {
            let y = self.active as f32 * CARD * s;
            self.side_scroll = self.side_scroll.clamp((y + (CARD + 5.0) * s - room).min(y), y);
        }
        let max = (self.tabs.len() as f32 * CARD + 5.0) * s - room;
        self.side_scroll = self.side_scroll.clamp(0.0, max.max(0.0));
    }

    /// Resumen de uso al pie de la barra lateral.
    fn usage_rect(&self) -> Option<Rect> {
        let r = self.usage.as_ref().filter(|_| self.sidebar)?;
        let limits = r.limits.five_hour.is_some() as u8 + r.limits.seven_day.is_some() as u8;
        let h = ((38.0 + 19.0 * limits.max(1) as f32) * self.scale).round();
        Some(Rect::new(0.0, self.size.height as f32 - h, self.side(), h))
    }

    fn open_menu(&mut self, sh: &mut Shared, pane: u64, chip: Chip, anchor: Rect) {
        sh.next_id += 1;
        let seq = sh.next_id;
        let p = &self.panes[&pane];
        let (cwd, node) = (p.cwd(), p.shell.lock().unwrap().node.clone());
        let proxy = sh.proxy.clone();
        std::thread::spawn(move || {
            let items = match cwd {
                Some(d) => menu::load(chip, &d, &node),
                None => Err("No se puede leer esta carpeta".into()),
            };
            let _ = proxy.send_event(UserEvent::Menu(seq, items));
        });
        self.search = None;
        self.preedit.clear();
        self.menu_scroll = 0.0;
        self.menu = Some(Menu { pane, chip, anchor, seq, items: None, query: String::new(), selected: 0, top: 0 });
    }

    /// Ejecuta la fila `i` del menú abierto.
    fn choose(&mut self, i: usize) {
        let Some(m) = &self.menu else { return };
        let Some(item) = m.visible().get(i).map(|i| (*i).clone()) else { return };
        if let Some(p) = self.panes.get(&m.pane).filter(|_| !item.current) {
            p.run(&item.cmd);
        }
        self.menu = None;
        self.window.request_redraw();
    }

    fn menu_key(&mut self, key: &Key, text: Option<&str>) {
        let Some(m) = &mut self.menu else { return };
        match key {
            Key::Named(NamedKey::Escape) => self.menu = None,
            Key::Named(NamedKey::Enter) => {
                let i = m.selected;
                self.choose(i);
            },
            Key::Named(NamedKey::ArrowDown | NamedKey::Tab) => m.step(1),
            Key::Named(NamedKey::ArrowUp) => m.step(-1),
            Key::Named(NamedKey::Backspace) => m.filter(|q| {
                q.pop();
            }),
            _ => {
                let t: String = text.unwrap_or("").chars().filter(|c| !c.is_control()).collect();
                if !t.is_empty() {
                    m.filter(|q| q.push_str(&t));
                }
            },
        }
        self.window.request_redraw();
    }

    /// Tarjeta del menú, encima de su etiqueta, y las filas a la vista.
    fn menu_rects(&self, m: &Menu) -> (Rect, Vec<Rect>) {
        let s = self.scale;
        let (row, pad, find) = ((26.0 * s).round(), (5.0 * s).round(), (32.0 * s).round());
        let n = m.visible().len().saturating_sub(m.top).min(ROWS);
        let w = (330.0 * s).round().min(self.size.width as f32 - 16.0 * s);
        let h = row * n.max(1) as f32 + 2.0 * pad + find;
        let x = m.anchor.x.min(self.size.width as f32 - w - 8.0 * s);
        // Sin sitio encima (panel bajo), se pega a la barra superior.
        let y = (m.anchor.y - h - 6.0 * s).max(BAR * s + 4.0 * s).round();
        let rows = (0..n).map(|i| Rect::new(x + pad, y + pad + row * i as f32, w - 2.0 * pad, row)).collect();
        (Rect::new(x, y, w, h), rows)
    }

    fn build_menu(&self, q: &mut Quads, f: &mut Fonts, m: &Menu) {
        let s = self.scale;
        let (card, rects) = self.menu_rects(m);
        let (px, small, line) = ((13.0 * s) as u16, (11.0 * s) as u16, s.round());
        let base = |r: Rect, px: u16| (r.y + r.h / 2.0 + px as f32 * 0.35).round();
        q.clip(Rect::new(0.0, 0.0, self.size.width as f32, self.size.height as f32));
        q.shape(card, theme::HOVER, 8.0 * s, 0.0);
        q.shape(card, theme::CARD_EDGE, 8.0 * s, line);
        let (icon, hint) = match m.chip {
            Chip::Folder => ("folder", "Buscar carpeta…"),
            Chip::Branch => ("arrow.triangle.branch", "Buscar rama…"),
            Chip::Node => ("hexagon", "Buscar versión…"),
        };
        let items = m.visible();
        if items.is_empty() {
            let r = Rect::new(card.x, card.y + 5.0 * s, card.w, 26.0 * s);
            q.label(f, m.message(), (card.x + 14.0 * s, base(r, px)), px, 0, card.w - 28.0 * s, theme::MUTED);
        }
        for (i, r) in rects.iter().enumerate() {
            let item = items[m.top + i];
            if m.top + i == m.selected {
                q.shape(*r, theme::ICON_ON, 5.0 * s, 0.0);
            }
            let mark = if item.current { "checkmark" } else { icon };
            let color = if item.current { theme::LIME } else { theme::MUTED };
            q.icon(f, mark, (11.0 * s) as u16, (r.x + 15.0 * s, r.y + r.h / 2.0), color);
            let detail = if item.current { "actual" } else { item.detail };
            let dw = gpu::label_width(f, detail, small, 0);
            q.label(f, detail, (r.x + r.w - 9.0 * s - dw, base(*r, small)), small, 0, dw + 1.0, theme::MUTED);
            q.label(f, &item.label, (r.x + 29.0 * s, base(*r, px)), px, 0, r.w - 48.0 * s - dw, theme::FG);
        }
        // Barra de desplazamiento.
        if items.len() > ROWS {
            let track = rects.len() as f32 * rects[0].h;
            let h = track * ROWS as f32 / items.len() as f32;
            let y = rects[0].y + track * m.top as f32 / items.len() as f32;
            q.shape(Rect::new(card.x + card.w - 4.0 * s, y, 2.0 * s, h), theme::CARD_EDGE, s, 0.0);
        }
        let find = Rect::new(card.x, card.y + card.h - 32.0 * s, card.w, 32.0 * s);
        q.rect(Rect::new(find.x + line, find.y.round(), find.w - 2.0 * line, line), theme::LINE);
        q.icon(f, "magnifyingglass", (11.0 * s) as u16, (find.x + 20.0 * s, find.y + find.h / 2.0), theme::MUTED);
        let (x, room) = (find.x + 34.0 * s, find.w - 48.0 * s);
        let (text, color) = if m.query.is_empty() { (hint, theme::FAINT) } else { (m.query.as_str(), theme::FG) };
        q.label(f, text, (x, base(find, px)), px, 0, room, color);
        let cx = x + gpu::label_width(f, &m.query, px, 0).min(room);
        q.rect(Rect::new(cx.round(), find.y + 8.0 * s, line, 16.0 * s), theme::ACCENT);
    }

    fn toggle_usage(&mut self, sh: &Shared) {
        self.usage_open = self.usage.is_some() && !self.usage_open;
        if let Some(t) = sh.tracker.as_ref().filter(|_| self.usage_open) {
            t.refresh();
        }
    }

    /// Panel con el detalle.
    fn usage_panel(&self) -> Rect {
        let s = self.scale;
        let models = self.usage.as_ref().map_or(0, |r| r.models.len().min(5));
        let (w, h) = ((420.0 * s).round(), ((302.0 + 19.0 * models as f32) * s).round());
        let bottom = self.usage_rect().map_or(self.size.height as f32 - 12.0 * s, |r| r.y - 6.0 * s);
        Rect::new(if self.sidebar { 8.0 * s } else { 12.0 * s }, (bottom - h).max(BAR * s + 4.0 * s).round(), w, h)
    }

    /// Nombre, barra y porcentaje de un límite del plan.
    fn build_limit(&self, q: &mut Quads, f: &mut Fonts, name: &str, l: Limit, r: Rect, detail: bool) {
        let s = self.scale;
        let px = ((if detail { 13.0 } else { 11.0 }) * s) as u16;
        let base = (r.y + r.h / 2.0 + px as f32 * 0.35).round();
        // Pasada la renovación, el dato antiguo ya no vale.
        let fresh = l.resets_at > usage::now();
        let percent = if fresh { l.percent } else { 0.0 };
        let text = match (fresh, detail) {
            (true, true) => format!("{percent:.0} %  ·  se renueva {}", usage::when(l.resets_at)),
            (true, false) => format!("{percent:.0} %"),
            (false, _) => "renovado".into(),
        };
        let (left, right) = ((if detail { 62.0 } else { 52.0 }) * s, (if detail { 178.0 } else { 56.0 }) * s);
        q.label(f, name, (r.x, base), px, 0, left, theme::MUTED);
        let bar = Rect::new(r.x + left, (r.y + r.h / 2.0 - 2.5 * s).round(), r.w - left - right, (5.0 * s).round());
        let color = match percent {
            90.0.. => theme::ERROR,
            75.0.. => theme::AMBER,
            _ => theme::ACCENT,
        };
        q.shape(bar, theme::ICON_ON, 2.0 * s, 0.0);
        if percent > 0.0 {
            let w = (bar.w * percent / 100.0).max(4.0 * s);
            q.shape(Rect { w, ..bar }, color, 2.0 * s, 0.0);
        }
        let w = gpu::label_width(f, &text, px, 0);
        q.label(f, &text, (r.x + r.w - w, base), px, 0, w + 1.0, theme::FG);
    }

    fn build_usage(&self, q: &mut Quads, f: &mut Fonts, u: &Report, r: Rect) {
        let s = self.scale;
        q.rect(r, if self.usage_open || r.contains(self.mouse) { theme::HOVER } else { theme::SIDE });
        q.rect(Rect::new(r.x, r.y, r.w, s.round()), theme::ICON);
        let (px, x) = ((11.0 * s) as u16, r.x + 14.0 * s);
        let base = (r.y + 20.0 * s).round();
        q.label(f, "Claude hoy", (x, base), px, BOLD, 90.0 * s, theme::FG);
        let today = format!("≈ {}", usage::money(u.last(1)));
        let w = gpu::label_width(f, &today, px, BOLD);
        q.label(f, &today, (r.x + r.w - 14.0 * s - w, base), px, BOLD, w + 1.0, theme::FG);
        let mut y = r.y + 28.0 * s;
        for (name, l) in [("5 horas", u.limits.five_hour), ("Semana", u.limits.seven_day)] {
            if let Some(l) = l {
                self.build_limit(q, f, name, l, Rect::new(x, y, r.w - 28.0 * s, 19.0 * s), false);
                y += 19.0 * s;
            }
        }
        if y == r.y + 28.0 * s {
            q.label(f, "Pulsa para ver tus límites", (x, (y + 13.0 * s).round()), px, 0, r.w - 28.0 * s, theme::MUTED);
        }
    }

    fn build_usage_panel(&self, q: &mut Quads, f: &mut Fonts, u: &Report) {
        let s = self.scale;
        let c = self.usage_panel();
        q.clip(Rect::new(0.0, 0.0, self.size.width as f32, self.size.height as f32));
        q.shape(c, theme::HOVER, 10.0 * s, 0.0);
        q.shape(c, theme::CARD_EDGE, 10.0 * s, s.round());
        let (px, small) = ((13.0 * s) as u16, (11.0 * s) as u16);
        let (x, w) = (c.x + 18.0 * s, c.w - 36.0 * s);
        let right = |q: &mut Quads, f: &mut Fonts, t: &str, y: f32, px: u16, color| {
            let tw = gpu::label_width(f, t, px, 0);
            q.label(f, t, (x + w - tw, y.round()), px, 0, tw + 1.0, color);
        };
        q.label(f, "Uso de Claude Code", (x, (c.y + 28.0 * s).round()), (15.0 * s) as u16, BOLD, w, theme::FG);
        let l = &u.limits;
        let age = (usage::now() - l.at) / 60;
        if l.at > 0 && age >= 5 {
            let t = match age {
                0..60 => format!("límites de hace {age} min"),
                60..1440 => format!("límites de hace {} h", age / 60),
                _ => format!("límites de hace {} d", age / 1440),
            };
            right(q, f, &t, c.y + 28.0 * s, small, theme::MUTED);
        }
        let mut y = c.y + 42.0 * s;
        for (name, l) in [("5 horas", l.five_hour), ("Semana", l.seven_day)] {
            match l {
                Some(l) => self.build_limit(q, f, name, l, Rect::new(x, y, w, 23.0 * s), true),
                None => {
                    let base = (y + 16.0 * s).round();
                    q.label(f, name, (x, base), px, 0, w, theme::MUTED);
                    q.label(f, "sin datos", (x + 62.0 * s, base), px, 0, w, theme::FAINT);
                },
            }
            y += 23.0 * s;
        }

        y += 10.0 * s;
        q.rect(Rect::new(x, y.round(), w, s.round()), theme::LINE);
        for (i, (name, v)) in [("Hoy", u.last(1)), ("7 días", u.last(7)), ("30 días", u.last(30))].into_iter().enumerate() {
            let cx = x + w / 3.0 * i as f32;
            q.label(f, name, (cx, (y + 20.0 * s).round()), small, 0, w / 3.0, theme::MUTED);
            q.label(f, &usage::money(v), (cx, (y + 40.0 * s).round()), (16.0 * s) as u16, BOLD, w / 3.0 - 6.0 * s, theme::FG);
        }

        // Un trazo por día; el de hoy, resaltado.
        y += 54.0 * s;
        let (h, max) = (48.0 * s, u.days.iter().copied().fold(0.01, f32::max));
        let step = w / usage::DAYS as f32;
        let mut tip = None;
        for (i, v) in u.days.iter().enumerate() {
            let slot = Rect::new(x + step * i as f32, y, step, h);
            let bh = (h * v / max).max(s.round());
            let color = if i + 1 == usage::DAYS { theme::ACCENT } else { theme::CARD_EDGE };
            let hover = slot.contains(self.mouse);
            if hover {
                tip = Some((usage::DAYS - 1 - i, *v));
            }
            let color = if hover { theme::FG } else { color };
            q.shape(Rect::new((slot.x + 1.0 * s).round(), (y + h - bh).round(), (step - 2.0 * s).round(), bh.round()), color, 2.0 * s, 0.0);
        }
        y += h + 16.0 * s;
        let caption = match tip {
            Some((0, v)) => format!("Hoy: {}", usage::money(v)),
            Some((n, v)) => {
                let tm = usage::local(usage::now() - n as i64 * 86_400);
                format!("{}/{}: {}", tm.tm_mday, tm.tm_mon + 1, usage::money(v))
            },
            None => "Últimos 30 días".into(),
        };
        q.label(f, &caption, (x, y.round()), small, 0, w, theme::MUTED);

        y += 24.0 * s;
        for (name, v) in u.models.iter().take(5) {
            q.label(f, name, (x, y.round()), px, 0, w * 0.6, theme::FG);
            right(q, f, &usage::money(*v), y, px, theme::FG);
            y += 19.0 * s;
        }
        let y = c.y + c.h;
        let note = if u.unpriced.is_empty() {
            "Según el historial de Claude Code en este Mac.".into()
        } else {
            format!("Sin contar {}, de precio desconocido.", u.unpriced.join(", "))
        };
        q.label(f, "Equivalente a precio de API: no es lo que te cobra tu suscripción.", (x, (y - 30.0 * s).round()), small, 0, w, theme::MUTED);
        q.label(f, &note, (x, (y - 14.0 * s).round()), small, 0, w, theme::MUTED);
    }

    fn close_rect(&self, tab: Rect) -> Rect {
        let d = 18.0 * self.scale;
        Rect::new(tab.x + tab.w - d - 5.0 * self.scale, tab.y + (tab.h - d) / 2.0, d, d)
    }

    /// Suelta la memoria de dibujo (decenas de MB) de una ventana que no se ve.
    fn release(&mut self, sh: &Shared) {
        self.release_at = None;
        // Una capa nueva no reserva nada hasta su primer frame.
        self.surface = sh.gpu.surface();
        mac::set_layer(&self.window, &self.surface.layer);
    }

    fn draw(&mut self, sh: &mut Shared) {
        mac::place_buttons(&self.window, BAR as f64);
        if self.focused {
            // Lo que se tiene delante ya está visto.
            for id in self.tabs[self.active].root.leaves() {
                if self.panes.get_mut(&id).is_some_and(|p| p.alert.take().is_some()) {
                    notify::dismiss(id);
                }
            }
        }
        // Un atlas lleno se vacía a mitad de frame: basta con repetirlo.
        for _ in 0..2 {
            let generation = sh.fonts.generation;
            sh.quads.clear();
            self.build(&mut sh.quads, &mut sh.fonts);
            if let Some(u) = self.usage.as_ref().filter(|_| self.usage_open) {
                self.build_usage_panel(&mut sh.quads, &mut sh.fonts, u);
            }
            if let Some(m) = &self.menu {
                self.build_menu(&mut sh.quads, &mut sh.fonts, m);
            }
            if let Some(d) = &self.dialog {
                self.build_dialog(&mut sh.quads, &mut sh.fonts, d);
            }
            if sh.fonts.generation == generation {
                break;
            }
        }
        let size = (self.size.width, self.size.height);
        sh.gpu.present(&mut self.surface, size, &mut sh.fonts, theme::BG, &sh.quads);
    }

    fn build(&self, q: &mut Quads, f: &mut Fonts) {
        let (s, tab) = (self.scale, &self.tabs[self.active]);
        let leaves = tab.root.leaves();
        for id in &leaves {
            let p = &self.panes[id];
            let active = *id == tab.focus;
            let look = Look {
                px: self.px(),
                scale: s,
                focused: active && self.focused,
                preedit: if active && !self.renaming() { &self.preedit } else { "" },
                mouse: if self.menu.is_none() && matches!(self.drag, Drag::None) { self.mouse } else { (-1.0, -1.0) },
            };
            p.draw(q, f, &look);
            if !active {
                q.rect(p.rect, theme::alpha(theme::BAR, 90));
            }
        }
        q.clip(Rect::new(0.0, 0.0, self.size.width as f32, self.size.height as f32));
        for d in &self.dividers {
            q.rect(d.line, theme::LINE);
        }

        let bar = (BAR * s).round();
        let width = self.size.width as f32;
        q.rect(Rect::new(0.0, 0.0, width, bar), theme::BAR);
        q.rect(Rect::new(0.0, bar - s.round(), width, s.round()), theme::LINE);
        let toggle = self.toggle_rect();
        if self.sidebar || toggle.contains(self.mouse) {
            q.shape(toggle, theme::ICON, 5.0 * s, 0.0);
        }
        let mid = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        q.icon(f, "sidebar.left", (13.0 * s) as u16, mid(toggle), theme::FG);
        let folder = self.folder_rect();
        if folder.contains(self.mouse) {
            q.shape(folder, theme::ICON, 5.0 * s, 0.0);
        }
        q.icon(f, "folder", (13.0 * s) as u16, mid(folder), theme::FG);
        if self.sidebar {
            return self.build_sidebar(q, f);
        }
        let (rects, plus) = self.tab_rects();
        let px = (12.0 * s).round() as u16;
        let lifted = self.lifted().is_some();
        // La activa, la última: al arrastrarla pasa por encima de las demás.
        for i in (0..rects.len()).filter(|&i| i != self.active).chain([self.active]) {
            let r = &rects[i];
            let (on, hover) = (i == self.active, r.contains(self.mouse) && !lifted);
            if on || hover {
                q.shape(*r, if on { theme::CARD } else { theme::HOVER }, 7.0 * s, 0.0);
            }
            let (title, color, edit) = self.tab_text(i);
            let base = (r.y + r.h / 2.0 + px as f32 * 0.35).round();
            let close = self.close_rect(*r);
            let show_close = hover && r.w > 60.0 * s;
            let room = if show_close { close.x - r.x - 16.0 * s } else { r.w - 24.0 * s };
            let w = gpu::label_width(f, &title, px, 0).min(room);
            let x = (r.x + (r.w - w) / 2.0).min(close.x - 4.0 * s - w).max(r.x + 8.0 * s);
            q.label(f, &title, (x, base), px, 0, room, color);
            if edit {
                let cx = if color == theme::FAINT { x } else { x + w };
                q.rect(Rect::new(cx.round(), r.y + 6.0 * s, s.round(), r.h - 12.0 * s), theme::ACCENT);
            }
            if let Some(c) = self.alert_color(&self.tabs[i]) {
                let dot = (8.0 * s).round();
                q.shape(Rect::new((x - dot - 5.0 * s).max(r.x + 2.0 * s).round(), (r.y + (r.h - dot) / 2.0).round(), dot, dot), c, dot / 2.0, 0.0);
            }
            if show_close {
                if close.contains(self.mouse) {
                    q.shape(close, theme::alpha(theme::FG, 30), 5.0 * s, 0.0);
                }
                q.icon(f, "xmark", (9.0 * s) as u16, mid(close), theme::MUTED);
            }
        }
        if plus.contains(self.mouse) {
            q.shape(plus, theme::ICON, 7.0 * s, 0.0);
        }
        q.icon(f, "plus", (13.0 * s) as u16, mid(plus), theme::MUTED);
    }

    fn build_sidebar(&self, q: &mut Quads, f: &mut Fonts) {
        let (s, w, h) = (self.scale, self.side(), self.size.height as f32);
        let line = s.round();
        let mid = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let (px, small) = ((13.0 * s) as u16, (11.0 * s) as u16);
        let base = |cy: f32, px: u16| (cy + px as f32 * 0.35).round();
        let bar = (BAR * s).round();
        q.rect(Rect::new(0.0, bar, w, h - bar), theme::SIDE);

        // Buscador y botón de pestaña nueva.
        let find = self.find_rect();
        let plus = self.new_rect();
        let cy = mid(find).1;
        q.icon(f, "magnifyingglass", (11.0 * s) as u16, (13.0 * s, cy), theme::MUTED);
        let (tx, room) = (25.0 * s, plus.x - 32.0 * s);
        match self.search.as_deref() {
            None | Some("") => q.label(f, "Buscar pestañas…", (tx, base(cy, px)), px, 0, room, theme::FAINT),
            Some(t) => q.label(f, t, (tx, base(cy, px)), px, 0, room, theme::FG),
        };
        if let Some(t) = &self.search {
            let x = tx + gpu::label_width(f, t, px, 0).min(room);
            q.rect(Rect::new(x.round(), cy - 8.0 * s, line, 16.0 * s), theme::ACCENT);
        }
        if plus.contains(self.mouse) {
            q.shape(plus, theme::ICON, 5.0 * s, 0.0);
        }
        q.icon(f, "plus", (14.0 * s) as u16, mid(plus), theme::FG);
        q.rect(Rect::new(0.0, find.y + find.h - line, w, line), theme::ICON);

        q.clip(Rect::new(0.0, find.y + find.h, w, h));
        for (i, r) in self.cards() {
            if r.y > h || r.y + r.h < find.y {
                continue;
            }
            let (on, hover) = (i == self.active, r.contains(self.mouse) && self.lifted().is_none());
            if on {
                q.shape(r, theme::CARD, 5.0 * s, 0.0);
                q.shape(r, theme::CARD_EDGE, 5.0 * s, line);
            } else if hover {
                q.shape(r, theme::HOVER, 5.0 * s, 0.0);
            }
            q.rect(Rect::new(0.0, r.y + r.h + (4.0 * s).round(), w, line), theme::HOVER);

            let tab = &self.tabs[i];
            let p = &self.panes[&tab.focus];
            let sh = p.shell.lock().unwrap().clone();
            let d = (25.0 * s).round();
            let icon = Rect::new((r.x + 8.0 * s).round(), (r.y + (r.h - d) / 2.0).round(), d, d);
            if shell::is_claude(&sh.cmd) {
                q.shape(icon, theme::CLAUDE, d / 2.0, 0.0);
                q.icon(f, "asterisk", (12.0 * s) as u16, mid(icon), theme::FG);
            } else {
                q.shape(icon, if on { theme::ICON_ON } else { theme::ICON }, d / 2.0, 0.0);
                let mono = (11.0 * s) as u16;
                let m = f.metrics(mono);
                let at = (mid(icon).0 - m.cw, (mid(icon).1 - m.ch / 2.0 + m.baseline).round());
                q.mono(f, ">_", at, mono, BOLD, theme::FG);
            }

            if let Some(c) = self.alert_color(tab) {
                let (dot, edge) = ((9.0 * s).round(), (2.0 * s).round());
                let at = (icon.x + d - dot + edge, icon.y - edge);
                q.shape(Rect::new(at.0 - edge, at.1 - edge, dot + 2.0 * edge, dot + 2.0 * edge), if on { theme::CARD } else { theme::SIDE }, dot / 2.0 + edge, 0.0);
                q.shape(Rect::new(at.0, at.1, dot, dot), c, dot / 2.0, 0.0);
            }

            // Atajo a la derecha; al pasar el ratón, el botón de cerrar.
            let close = self.close_rect(r);
            let key = if i < 8 { format!("⌘{}", i + 1) } else { String::new() };
            let named = tab.name.is_some() || tab.edit.is_some();
            let sub = if named { &p.title } else if sh.at_prompt || p.title == sh.cwd { "" } else { &sh.cwd };
            let alone = sub.is_empty() && sh.branch.is_empty();
            let (y1, y2) = (r.y + r.h * if alone { 0.5 } else { 0.35 }, r.y + r.h * 0.70);
            if hover {
                if close.contains(self.mouse) {
                    q.shape(close, theme::CARD_EDGE, 4.0 * s, 0.0);
                }
                q.icon(f, "xmark", (10.0 * s) as u16, mid(close), theme::FG);
            } else {
                let kw = gpu::label_width(f, &key, small, 0);
                q.label(f, &key, (r.x + r.w - kw - 9.0 * s, base(y1, small)), small, 0, kw + 1.0, theme::MUTED);
            }
            let x = icon.x + d + 8.0 * s;
            let room = r.x + r.w - 32.0 * s - x;
            // Una ruta larga se recorta por la izquierda; un título, por la derecha.
            let fit = |f: &mut Fonts, text: &str, px: u16, room: f32| {
                let mut out = text.to_owned();
                let mut n = out.chars().count();
                while text == sh.cwd && n > 4 && gpu::label_width(f, &out, px, 0) > room {
                    n -= 1;
                    out = pane::tail(text, n);
                }
                out
            };
            let (title, color, edit) = self.tab_text(i);
            let title = if named { title } else { fit(f, &title, px, room) };
            let w1 = q.label(f, &title, (x, base(y1, px)), px, 0, room, if edit { color } else { theme::FG });
            if edit {
                let cx = if color == theme::FAINT { x } else { x + w1 };
                q.rect(Rect::new(cx.round(), y1 - 8.0 * s, line, 16.0 * s), theme::ACCENT);
            }
            let (mut x, mut sub_room) = (x, r.x + r.w - 10.0 * s - x);
            if named && !sh.branch.is_empty() {
                // Con nombre propio, la carpeta comparte la segunda línea con la rama.
                let text = fit(f, sub, small, sub_room * 0.55);
                let used = q.label(f, &text, (x, base(y2, small)), small, 0, sub_room * 0.55, theme::MUTED) + 8.0 * s;
                (x, sub_room) = (x + used, sub_room - used);
            }
            if sh.branch.is_empty() {
                let sub = fit(f, sub, small, sub_room);
                q.label(f, &sub, (x, base(y2, small)), small, 0, sub_room, theme::MUTED);
            } else {
                q.icon(f, "arrow.triangle.branch", (8.5 * s) as u16, (x + 4.0 * s, y2), theme::MUTED);
                q.label(f, &sh.branch, (x + 12.0 * s, base(y2, small)), small, 0, sub_room - 12.0 * s, theme::MUTED);
            }
        }
        q.clip(Rect::new(0.0, 0.0, self.size.width as f32, h));
        if let (Some(u), Some(r)) = (&self.usage, self.usage_rect()) {
            self.build_usage(q, f, u, r);
        }
        let dragging = matches!(self.drag, Drag::Side(_));
        let edge = dragging || self.menu.is_none() && matches!(self.drag, Drag::None) && self.on_side_edge(self.mouse);
        let (line, color) = if edge { (2.0 * line, theme::ACCENT) } else { (line, theme::ICON) };
        q.rect(Rect::new(w - line, bar, line, h - bar), color);
    }

    fn zoom_font(&mut self, sh: &mut Shared, pt: f32) {
        self.font_pt = pt.clamp(7.0, 40.0);
        self.relayout(sh);
    }

    fn shortcut(&mut self, sh: &mut Shared, key: &Key, repeat: bool) -> Result<Option<Action>, String> {
        let (shift, alt, ctrl) = (self.mods.shift_key(), self.mods.alt_key(), self.mods.control_key());
        let n = self.tabs.len();
        if ctrl && !self.mods.super_key() && *key == Key::Named(NamedKey::Tab) {
            self.select_tab(sh, if shift { (self.active + n - 1) % n } else { (self.active + 1) % n });
            return Ok(Some(Action::None));
        }
        if shift && !self.mods.super_key() {
            let dir = match key {
                Key::Named(NamedKey::PageUp) => 1.0,
                Key::Named(NamedKey::PageDown) => -1.0,
                _ => 0.0,
            };
            if dir != 0.0 {
                let p = self.pane();
                p.scroll_by(dir * p.rect.h * 0.8);
                return Ok(Some(Action::None));
            }
        }
        if !self.mods.super_key() {
            return Ok(None);
        }
        match key {
            Key::Named(k) => match k {
                NamedKey::ArrowLeft if alt => self.move_focus(-1.0, 0.0),
                NamedKey::ArrowRight if alt => self.move_focus(1.0, 0.0),
                NamedKey::ArrowUp if alt => self.move_focus(0.0, -1.0),
                NamedKey::ArrowDown if alt => self.move_focus(0.0, 1.0),
                NamedKey::ArrowLeft => self.pane().input(&b"\x01"[..]),
                NamedKey::ArrowRight => self.pane().input(&b"\x05"[..]),
                NamedKey::Backspace => self.pane().input(&b"\x15"[..]),
                NamedKey::ArrowUp => self.pane().jump_block(-1, sh.fonts.metrics(self.px()), self.scale),
                NamedKey::ArrowDown => self.pane().jump_block(1, sh.fonts.metrics(self.px()), self.scale),
                NamedKey::Enter if !repeat => {
                    let full = self.window.fullscreen().is_none();
                    self.window.set_fullscreen(full.then_some(winit::window::Fullscreen::Borderless(None)));
                },
                _ => {},
            },
            Key::Character(c) => match c.to_lowercase().as_str() {
                "c" => {
                    if let Some(s) = self.pane().selection() {
                        mac::set_clipboard(&s);
                    }
                },
                "v" => {
                    if let Some(s) = mac::clipboard() {
                        if self.renaming() {
                            self.rename_key(sh, &Key::Character("".into()), Some(&s));
                            return Ok(Some(Action::None));
                        }
                        if let Some(q) = &mut self.search {
                            q.extend(s.chars().filter(|c| !c.is_control()));
                            return Ok(Some(Action::None));
                        }
                        if self.finding() {
                            self.find_key(&Key::Character("".into()), Some(&s));
                            return Ok(Some(Action::None));
                        }
                        self.pane().paste(&s);
                    }
                },
                "+" | "=" => self.zoom_font(sh, self.font_pt + 1.0),
                "-" => self.zoom_font(sh, self.font_pt - 1.0),
                "0" => self.zoom_font(sh, sh.cfg.font_size),
                "k" => self.pane().clear(),
                "b" if !repeat => {
                    self.sidebar = !self.sidebar;
                    self.search = None;
                    self.relayout(sh);
                },
                "p" if self.sidebar => {
                    self.end_rename(self.active, true);
                    self.search = Some(String::new());
                },
                "r" if shift && !repeat => self.start_rename(),
                "f" => {
                    self.end_rename(self.active, true);
                    self.search = None;
                    self.pane().open_find();
                },
                "g" => {
                    if let Some(f) = &mut *self.pane().find.borrow_mut() {
                        f.step(if shift { 1 } else { -1 });
                    }
                },
                "u" if !repeat => self.toggle_usage(sh),
                // Lo que sigue crea o destruye cosas: no se repite al mantener.
                _ if repeat => {},
                "n" => return Ok(Some(Action::NewWindow)),
                "t" => {
                    let cwd = self.pane().cwd();
                    self.new_tab(sh, cwd)?;
                },
                "d" => self.split(sh, !shift)?,
                "w" => {
                    let a = if shift {
                        self.request_close_tab(sh, self.active)
                    } else {
                        self.request_close(sh, Target::Pane(self.focus_id()))
                    };
                    return Ok(Some(a));
                },
                "9" => self.select_tab(sh, n - 1),
                d => {
                    if let Some(i) = d.parse::<usize>().ok().filter(|i| (1..9).contains(i)) {
                        self.select_tab(sh, i - 1);
                    }
                },
            },
            _ => {},
        }
        Ok(Some(Action::None))
    }

    fn search_key(&mut self, sh: &mut Shared, key: &Key, text: Option<&str>) {
        let Some(q) = &mut self.search else { return };
        match key {
            Key::Named(NamedKey::Escape) => self.search = None,
            Key::Named(NamedKey::Enter) => match self.cards().first() {
                Some(&(i, _)) => self.select_tab(sh, i),
                None => self.search = None,
            },
            Key::Named(NamedKey::Backspace) => drop(q.pop()),
            _ => q.extend(text.unwrap_or("").chars().filter(|c| !c.is_control())),
        }
        self.side_scroll = 0.0;
        self.window.request_redraw();
    }

    /// El teclado es del buscador del panel activo.
    fn finding(&self) -> bool {
        self.pane().find.borrow().as_ref().is_some_and(|f| f.typing)
    }

    fn find_key(&mut self, key: &Key, text: Option<&str>) {
        let up = if self.mods.shift_key() { 1 } else { -1 };
        let mut find = self.pane().find.borrow_mut();
        let Some(f) = &mut *find else { return };
        match key {
            Key::Named(NamedKey::Escape) => *find = None,
            // Se empieza por lo más reciente, así que Intro va hacia arriba.
            Key::Named(NamedKey::Enter) => f.step(up),
            Key::Named(NamedKey::ArrowUp) => f.step(-1),
            Key::Named(NamedKey::ArrowDown) => f.step(1),
            Key::Named(NamedKey::Backspace) => f.edit(|q| {
                q.pop();
            }),
            _ => {
                let t: String = text.unwrap_or("").chars().filter(|c| !c.is_control()).collect();
                if !t.is_empty() {
                    f.edit(|q| q.push_str(&t));
                }
            },
        }
        drop(find);
        self.window.request_redraw();
    }

    fn key(&mut self, sh: &mut Shared, ev: KeyEvent) -> Result<Action, String> {
        if ev.state != ElementState::Pressed {
            return Ok(Action::None);
        }
        if self.dialog.is_some() {
            return Ok(self.dialog_key(sh, &ev.logical_key, ev.repeat));
        }
        if self.menu.is_some() {
            if !self.mods.super_key() {
                self.menu_key(&ev.logical_key, ev.text_with_all_modifiers());
                return Ok(Action::None);
            }
            // Un atajo de la app cierra el menú y se ejecuta (⌘ sola, no).
            if !matches!(ev.logical_key, Key::Named(NamedKey::Super)) {
                self.menu = None;
            }
        }
        if let Some(a) = self.shortcut(sh, &ev.logical_key, ev.repeat)? {
            self.window.request_redraw();
            return Ok(a);
        }
        if self.usage_open && ev.logical_key == Key::Named(NamedKey::Escape) {
            self.usage_open = false;
            self.window.request_redraw();
            return Ok(Action::None);
        }
        if self.renaming() {
            self.rename_key(sh, &ev.logical_key, ev.text_with_all_modifiers());
            return Ok(Action::None);
        }
        if self.search.is_some() {
            self.search_key(sh, &ev.logical_key, ev.text_with_all_modifiers());
            return Ok(Action::None);
        }
        if self.finding() {
            self.find_key(&ev.logical_key, ev.text_with_all_modifiers());
            return Ok(Action::None);
        }
        let mode = *self.pane().term.lock().mode();
        let base = ev.key_without_modifiers();
        if let Some(b) = keys::encode(&ev.logical_key, &base, ev.text_with_all_modifiers(), self.mods, mode) {
            self.pane().input(b);
            self.window.request_redraw();
        }
        Ok(Action::None)
    }

    fn mouse_down(&mut self, sh: &mut Shared, button: MouseButton) -> Result<Action, String> {
        let pos = self.mouse;
        if let Some(d) = &self.dialog {
            let (_, no, yes) = self.dialog_rects(d);
            let answer = if yes.contains(pos) { Some(true) } else { no.contains(pos).then_some(false) };
            return Ok(answer.map_or(Action::None, |a| self.answer(sh, a)));
        }
        if let Some(m) = &self.menu {
            let (card, rows) = self.menu_rects(m);
            if let Some(i) = rows.iter().position(|r| r.contains(pos)) {
                self.choose(m.top + i);
            } else if !card.contains(pos) {
                self.menu = None;
            }
            return Ok(Action::None);
        }
        let near = |a: (f32, f32)| (a.0 - pos.0).abs() + (a.1 - pos.1).abs() < 6.0 * self.scale;
        let again = self.click.0.elapsed() < Duration::from_millis(400) && near(self.click.1);
        self.click = (Instant::now(), pos, if again { self.click.2 + 1 } else { 1 });

        if self.renaming() {
            self.end_rename(self.active, true);
            self.sync_title();
            sh.touch();
        }
        if button == MouseButton::Left && self.on_side_edge(pos) {
            self.usage_open = false;
            if self.click.2 == 2 {
                self.set_side(sh, sh.cfg.sidebar_width);
            } else {
                self.drag = Drag::Side(pos.0 - self.side());
            }
            return Ok(Action::None);
        }
        if self.usage_rect().is_some_and(|r| r.contains(pos)) {
            self.toggle_usage(sh);
            return Ok(Action::None);
        }
        if std::mem::take(&mut self.usage_open) && self.usage_panel().contains(pos) {
            self.usage_open = true;
            return Ok(Action::None);
        }
        if self.toggle_rect().contains(pos) {
            self.sidebar = !self.sidebar;
            self.search = None;
            self.relayout(sh);
            return Ok(Action::None);
        }
        if self.folder_rect().contains(pos) {
            if button == MouseButton::Left && self.click.2 == 1 && let Some(dir) = self.pane().cwd() {
                #[cfg(feature = "selftest")]
                sh.notes.push(format!("finder | {}", dir.display()));
                #[cfg(not(feature = "selftest"))]
                let _ = std::process::Command::new("/usr/bin/open").args(["-a", "Finder"]).arg(dir).status();
            }
            return Ok(Action::None);
        }
        if pos.0 < self.side() && pos.1 >= BAR * self.scale {
            if self.new_rect().contains(pos) {
                let cwd = self.pane().cwd();
                self.new_tab(sh, cwd)?;
            } else if self.find_rect().contains(pos) {
                self.search.get_or_insert_default();
            } else if let Some((i, r)) = self.cards().into_iter().find(|(_, r)| r.contains(pos)) {
                if button == MouseButton::Middle || self.close_rect(r).contains(pos) {
                    return Ok(self.request_close_tab(sh, i));
                }
                self.press_tab(sh, i, button);
            }
            return Ok(Action::None);
        }
        self.search = None;
        if pos.1 < BAR * self.scale && self.sidebar {
            if button != MouseButton::Left {
            } else if self.click.2 == 2 {
                mac::zoom(&self.window);
            } else {
                let _ = self.window.drag_window();
            }
            return Ok(Action::None);
        }
        if pos.1 < BAR * self.scale {
            let (rects, plus) = self.tab_rects();
            if let Some(i) = rects.iter().position(|r| r.contains(pos)) {
                let on_x = self.close_rect(rects[i]).contains(pos) && rects[i].w > 60.0 * self.scale;
                if button == MouseButton::Middle || on_x {
                    return Ok(self.request_close_tab(sh, i));
                }
                self.press_tab(sh, i, button);
            } else if button != MouseButton::Left {
            } else if plus.contains(pos) {
                let cwd = self.pane().cwd();
                self.new_tab(sh, cwd)?;
            } else if self.click.2 == 2 {
                mac::zoom(&self.window);
            } else {
                let _ = self.window.drag_window();
            }
            return Ok(Action::None);
        }

        if let Some(d) = self.divider_at(pos) {
            self.drag = Drag::Divider(d);
            return Ok(Action::None);
        }
        let Some(id) = self.pane_at(pos) else { return Ok(Action::None) };
        self.tabs[self.active].focus = id;
        self.sync_title();
        if self.panes[&id].click_find(pos, self.scale) {
            return Ok(Action::None);
        }
        if let Some(act) = self.panes[&id].act_at(pos) {
            if button == MouseButton::Left && let Some(text) = self.panes[&id].act(act) {
                // Las pruebas no tocan el portapapeles.
                #[cfg(feature = "selftest")]
                sh.notes.push(format!("copiado | {text}"));
                #[cfg(not(feature = "selftest"))]
                mac::set_clipboard(&text);
            }
            return Ok(Action::None);
        }
        if let Some((chip, r)) = self.panes[&id].chip_at(pos) {
            if button == MouseButton::Left {
                self.open_menu(sh, id, chip, r);
            }
            return Ok(Action::None);
        }
        let p = &self.panes[&id];
        if self.mods.super_key() && button == MouseButton::Left {
            if let Some(url) = p.url_at(pos, self.scale) {
                let _ = std::process::Command::new("/usr/bin/open").arg(url).status();
            }
            return Ok(Action::None);
        }
        let mode = *p.term.lock().mode();
        let code = match button {
            MouseButton::Left => 0,
            MouseButton::Middle => 1,
            MouseButton::Right => 2,
            _ => return Ok(Action::None),
        };
        if mode.intersects(TermMode::MOUSE_MODE) && !self.mods.shift_key() {
            let (c, r) = p.cell_at(pos, self.scale);
            p.write(keys::mouse(code, true, c, r, self.mods, mode));
            self.drag = Drag::Report(id, code, (c, r));
        } else if code == 0 {
            let ty = match (self.click.2 - 1) % 3 {
                _ if self.mods.alt_key() => SelectionType::Block,
                0 => SelectionType::Simple,
                1 => SelectionType::Semantic,
                _ => SelectionType::Lines,
            };
            p.select_start(pos, self.scale, ty);
            self.drag = Drag::Select(id);
        }
        Ok(Action::None)
    }

    fn mouse_up(&mut self) {
        // Vuelven los botones de los bloques, y la pestaña arrastrada a su sitio.
        self.window.request_redraw();
        if self.lifted().is_some() {
            self.window.set_cursor(CursorIcon::Default);
        }
        if let Drag::Select(id) = self.drag
            && self.click.2 == 1
            && let Some(p) = self.panes.get(&id)
        {
            p.click_input(self.mouse, self.scale);
        }
        if let Drag::Report(id, code, _) = std::mem::replace(&mut self.drag, Drag::None)
            && let Some(p) = self.panes.get(&id)
        {
            let mode = *p.term.lock().mode();
            if mode.intersects(TermMode::MOUSE_MODE) {
                let (c, r) = p.cell_at(self.mouse, self.scale);
                p.write(keys::mouse(code, false, c, r, self.mods, mode));
            }
        }
    }

    fn divider_at(&self, p: (f32, f32)) -> Option<Divider> {
        let grab = -4.0 * self.scale;
        self.dividers.iter().find(|d| {
            let r = if d.vertical { (grab, 0.0) } else { (0.0, grab) };
            Rect::new(d.line.x + r.0, d.line.y + r.1, d.line.w - 2.0 * r.0, d.line.h - 2.0 * r.1).contains(p)
        }).cloned()
    }

    fn mouse_move(&mut self, sh: &mut Shared, pos: (f32, f32)) {
        let bar = BAR * self.scale;
        let side = self.side();
        let chrome = |p: (f32, f32)| p.1 < bar || p.0 < side;
        let chip = |w: &Self, p| w.pane_at(p).is_some_and(|id| w.panes[&id].chip_at(p).is_some());
        let was = chrome(self.mouse) || self.on_side_edge(self.mouse) || chip(self, self.mouse)
            || self.pane_at(self.mouse).is_some_and(|id| self.panes[&id].over_find(self.mouse, self.scale));
        let hover = |w: &Self, p| w.pane_at(p).map(|id| (id, w.panes[&id].hover(p)));
        let was = was || hover(self, self.mouse) != hover(self, pos);
        self.mouse = pos;
        let on_act = self.pane_at(pos).is_some_and(|id| self.panes[&id].act_at(pos).is_some());
        let on_edge = self.on_side_edge(pos);
        let on_chip = chip(self, pos);
        let on_find = self.pane_at(pos).is_some_and(|id| self.panes[&id].over_find(pos, self.scale));
        if self.dialog.is_some() || self.usage_open && self.usage_panel().contains(pos) {
            self.window.set_cursor(CursorIcon::Default);
            self.window.request_redraw();
            return;
        }
        if let Some(m) = &self.menu {
            let (_, rows) = self.menu_rects(m);
            let over = rows.iter().position(|r| r.contains(pos)).map(|i| m.top + i);
            self.window.set_cursor(if over.is_some() { CursorIcon::Pointer } else { CursorIcon::Default });
            if let (Some(i), Some(m)) = (over, &mut self.menu) {
                m.selected = i;
            }
            self.window.request_redraw();
            return;
        }
        match &mut self.drag {
            Drag::Select(id) => {
                self.panes[id].select_update(pos, self.scale);
                self.window.request_redraw();
            },
            Drag::Report(id, code, last) => {
                let p = &self.panes[id];
                let (c, r) = p.cell_at(pos, self.scale);
                let mode = *p.term.lock().mode();
                if *last != (c, r) && mode.intersects(TermMode::MOUSE_DRAG | TermMode::MOUSE_MOTION) {
                    *last = (c, r);
                    p.write(keys::mouse(*code + 32, true, c, r, self.mods, mode));
                }
            },
            Drag::Divider(d) => {
                let a = d.area;
                let v = if d.vertical { (pos.0 - a.x) / a.w } else { (pos.1 - a.y) / a.h };
                let path = d.path.clone();
                self.tabs[self.active].root.set_ratio(&path, v);
                self.relayout(sh);
            },
            Drag::Side(grab) => {
                let width = (pos.0 - *grab) / self.scale;
                self.set_side(sh, width);
            },
            Drag::Tab { .. } => self.drag_tab(sh),
            Drag::None => {
                if chrome(pos) || on_edge || on_chip || on_find || was {
                    self.window.request_redraw();
                }
                let icon = match self.divider_at(pos) {
                    _ if on_edge => CursorIcon::ColResize,
                    Some(d) if d.vertical => CursorIcon::ColResize,
                    Some(_) => CursorIcon::RowResize,
                    None if on_chip || on_act && !on_find => CursorIcon::Pointer,
                    None if chrome(pos) || on_find => CursorIcon::Default,
                    None => CursorIcon::Text,
                };
                self.window.set_cursor(icon);
            },
        }
    }

    fn wheel(&mut self, delta: MouseScrollDelta) {
        let (mouse, scale, mods) = (self.mouse, self.scale, self.mods);
        if self.dialog.is_some() {
            return;
        }
        if let Some(m) = &mut self.menu {
            self.menu_scroll += match delta {
                MouseScrollDelta::LineDelta(_, y) => y,
                MouseScrollDelta::PixelDelta(d) => d.y as f32 / (26.0 * scale),
            };
            let n = self.menu_scroll.trunc();
            self.menu_scroll -= n;
            m.scroll(-n as isize);
            self.window.request_redraw();
            return;
        }
        if mouse.0 < self.side() {
            self.side_scroll -= match delta {
                MouseScrollDelta::LineDelta(_, y) => y * 30.0 * scale,
                MouseScrollDelta::PixelDelta(d) => d.y as f32,
            };
            self.clamp_side(false);
            self.window.request_redraw();
            return;
        }
        let Some(p) = self.pane_at(mouse).and_then(|id| self.panes.get_mut(&id)) else { return };
        let mode = *p.term.lock().mode();
        let to_app = mode.intersects(TermMode::MOUSE_MODE) && !mods.shift_key();
        if !to_app && !mode.contains(TermMode::ALT_SCREEN) {
            p.scroll_by(match delta {
                MouseScrollDelta::LineDelta(_, y) => y * 3.0 * p.size.cell_height as f32,
                MouseScrollDelta::PixelDelta(d) => d.y as f32,
            });
            self.window.request_redraw();
            return;
        }
        p.scroll_acc += match delta {
            MouseScrollDelta::LineDelta(_, y) => y * 3.0,
            MouseScrollDelta::PixelDelta(d) => d.y as f32 / p.size.cell_height as f32,
        };
        let lines = p.scroll_acc.trunc() as i32;
        p.scroll_acc -= lines as f32;
        if lines == 0 {
            return;
        }
        let count = lines.unsigned_abs() as usize;
        if to_app {
            let (c, r) = p.cell_at(mouse, scale);
            p.write(keys::mouse(if lines > 0 { 64 } else { 65 }, true, c, r, mods, mode).repeat(count));
        } else if mode.contains(TermMode::ALTERNATE_SCROLL) {
            let key: &[u8] = match (lines > 0, mode.contains(TermMode::APP_CURSOR)) {
                (true, true) => b"\x1bOA",
                (true, false) => b"\x1b[A",
                (false, true) => b"\x1bOB",
                (false, false) => b"\x1b[B",
            };
            p.write(key.repeat(count));
        }
    }

    fn report_focus(&self) {
        let p = self.pane();
        if p.term.lock().mode().contains(TermMode::FOCUS_IN_OUT) {
            p.write(if self.focused { &b"\x1b[I"[..] } else { &b"\x1b[O"[..] });
        }
    }

    fn event(&mut self, sh: &mut Shared, ev: WindowEvent) -> Result<Action, String> {
        match ev {
            WindowEvent::CloseRequested => return Ok(self.request_close(sh, Target::Window)),
            WindowEvent::Moved(_) => sh.touch(),
            WindowEvent::Ime(_) | WindowEvent::DroppedFile(_) if self.dialog.is_some() => {},
            WindowEvent::RedrawRequested if !self.occluded => self.draw(sh),
            WindowEvent::Occluded(o) => {
                self.occluded = o;
                // Con margen: cambiar de ventana un momento no debe costar nada.
                self.release_at = o.then(|| Instant::now() + Duration::from_secs(5));
                if !o {
                    // Ya, sin esperar al siguiente ciclo: puede no haber nada pintado.
                    self.draw(sh);
                }
            },
            WindowEvent::Resized(size) => {
                self.size = size;
                self.fullscreen = self.window.fullscreen().is_some();
                self.relayout(sh);
            },
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor as f32;
                self.surface.layer.setContentsScale(scale_factor);
                self.size = self.window.inner_size();
                self.relayout(sh);
            },
            WindowEvent::Focused(f) => {
                // Las pruebas deciden el foco por su cuenta.
                let f = if cfg!(feature = "selftest") { self.focused } else { f };
                self.focused = f;
                if let Some(t) = sh.tracker.as_ref().filter(|_| f) {
                    t.poke();
                }
                if !f {
                    self.mods = ModifiersState::empty();
                }
                self.report_focus();
                self.window.request_redraw();
            },
            WindowEvent::ModifiersChanged(m) => self.mods = m.state(),
            WindowEvent::KeyboardInput { event, .. } => return self.key(sh, event),
            WindowEvent::Ime(Ime::Preedit(s, _)) => {
                self.preedit = s;
                let p = self.pane();
                let (cw, ch) = (p.size.cell_width as f32, p.size.cell_height as f32);
                let (x, y) = p.cursor_px.get();
                self.window.set_ime_cursor_area(PhysicalPosition::new(x, y), PhysicalSize::new(cw, ch));
                self.window.request_redraw();
            },
            WindowEvent::Ime(Ime::Commit(s)) => {
                self.preedit.clear();
                if self.menu.is_some() {
                    self.menu_key(&Key::Character("".into()), Some(&s));
                } else if self.renaming() {
                    self.rename_key(sh, &Key::Character("".into()), Some(&s));
                } else if self.search.is_some() {
                    self.search_key(sh, &Key::Character("".into()), Some(&s));
                } else if self.finding() {
                    self.find_key(&Key::Character("".into()), Some(&s));
                } else {
                    self.pane().input(s.into_bytes());
                }
            },
            WindowEvent::CursorMoved { position, .. } => {
                self.mouse_move(sh, (position.x as f32, position.y as f32));
            },
            WindowEvent::CursorLeft { .. } => {
                if matches!(self.drag, Drag::None) {
                    self.mouse = (-1.0, -1.0);
                    self.window.request_redraw();
                }
            },
            WindowEvent::MouseInput { state: ElementState::Pressed, button, .. } => {
                let r = self.mouse_down(sh, button);
                self.window.request_redraw();
                return r;
            },
            WindowEvent::MouseInput { .. } => self.mouse_up(),
            WindowEvent::MouseWheel { delta, .. } => self.wheel(delta),
            WindowEvent::DroppedFile(path) => {
                let s = path.to_string_lossy().replace('\'', r"'\''");
                self.pane().paste(&format!("'{s}' "));
            },
            _ => {},
        }
        Ok(Action::None)
    }
}

/// Convierte el árbol de paneles en su forma guardable.
fn snapshot(n: &Node, pane: &impl Fn(u64) -> Tree) -> Tree {
    match n {
        Node::Leaf(id) => pane(*id),
        Node::Split { vertical, ratio, a, b } => Tree::Split {
            vertical: *vertical,
            ratio: *ratio,
            a: snapshot(a, pane).into(),
            b: snapshot(b, pane).into(),
        },
    }
}

impl App {
    /// Marca el panel y, si Brisa no está delante, manda una notificación.
    fn alert(&mut self, pane: u64, what: Alert, title: &str, body: &str) {
        let away = !self.wins.values().any(|w| w.focused);
        let Some(w) = self.wins.values_mut().find(|w| w.panes.contains_key(&pane)) else { return };
        if w.focused && w.tabs[w.active].root.leaves().contains(&pane) {
            return; // Lo está viendo.
        }
        w.panes.get_mut(&pane).expect("panel").alert = Some(what);
        w.window.request_redraw();
        if away {
            #[cfg(feature = "selftest")]
            self.sh.notes.push(format!("{title} | {body}"));
            if !notify::allowed() {
                // Sin permiso para notificar, al menos salta el icono del Dock.
                w.window.request_user_attention(Some(winit::window::UserAttentionType::Informational));
            }
            notify::send(pane, title, body);
        }
    }

    fn finished(&mut self, pane: u64, f: Finished) {
        let after = self.sh.cfg.notify_after;
        // 130 = Ctrl+C: lo ha parado quien está delante.
        if after == 0 || f.ms < after * 1000 || f.code == 130 {
            return;
        }
        let time = shell::duration_short(f.ms);
        let (what, result) = match f.code {
            0 => (Alert::Done, format!("Ha terminado en {time}")),
            c => (Alert::Failed, format!("Ha fallado (código {c}) tras {time}")),
        };
        let cwd = self.cwd_label(pane);
        self.alert(pane, what, &f.cmd, &format!("{result} · {cwd}"));
    }

    fn claude_event(&mut self, pane: u64, what: Alert) {
        // Cualquier programa puede escribir ese título: solo cuenta con Claude abierto.
        let open = self.wins.values().find_map(|w| w.panes.get(&pane)).is_some_and(|p| {
            let sh = p.shell.lock().unwrap();
            !sh.at_prompt && shell::is_claude(&sh.cmd)
        });
        if !open || self.sh.cfg.notify_after == 0 {
            return;
        }
        let title = if what == Alert::Wait { "Claude necesita tu permiso" } else { "Claude ha terminado" };
        let cwd = self.cwd_label(pane);
        self.alert(pane, what, title, &cwd);
    }

    fn cwd_label(&self, pane: u64) -> String {
        let p = self.wins.values().find_map(|w| w.panes.get(&pane));
        p.map(|p| p.shell.lock().unwrap().cwd.clone()).unwrap_or_default()
    }

    /// Lleva a un panel, esté en la ventana y pestaña que esté.
    fn show(&mut self, pane: u64) {
        let Some(w) = self.wins.values_mut().find(|w| w.panes.contains_key(&pane)) else { return };
        if let Some(i) = w.tabs.iter().position(|t| t.root.leaves().contains(&pane)) {
            w.tabs[i].focus = pane;
            w.select_tab(&mut self.sh, i);
        }
        w.window.set_minimized(false);
        w.window.focus_window();
    }

    /// Escribe la sesión si ha cambiado.
    fn save(&mut self) {
        self.sh.dirty = None;
        if self.sealed || !self.sh.cfg.restore {
            return;
        }
        let mut wins: Vec<_> = self.wins.values().filter(|w| !w.tabs.is_empty()).collect();
        wins.sort_by_key(|w| w.panes.keys().min().copied());
        let text = session::encode(&wins.iter().map(|w| w.state()).collect::<Vec<_>>());
        if text != self.saved {
            session::store(&text);
            self.saved = text;
        }
    }

    fn restore(&mut self, el: &ActiveEventLoop) {
        if !self.sh.cfg.restore {
            return;
        }
        let mut front = None;
        for state in session::load() {
            match Win::new(el, &mut self.sh, None, None, Some(&state)) {
                Ok(w) => {
                    if state.focused {
                        front = Some(w.window.id());
                    }
                    self.wins.insert(w.window.id(), w);
                },
                Err(e) => eprintln!("brisa: no se pudo restaurar una ventana: {e}"),
            }
        }
        if let Some(w) = front.and_then(|id| self.wins.get(&id)) {
            w.window.focus_window();
        }
    }

    fn act(&mut self, el: &ActiveEventLoop, id: WindowId, action: Action) {
        match action {
            Action::None => {},
            Action::NewWindow => self.open(el, Some(id)),
            Action::CloseWindow => self.close(el, id),
            Action::Quit => {
                self.save();
                self.sealed = true;
                el.exit();
            },
        }
    }

    /// Salir con algo en marcha: se pregunta en la ventana activa.
    fn ask_quit(&mut self, el: &ActiveEventLoop) {
        let running: Vec<_> = self.wins.values().flat_map(|w| w.panes.values().filter_map(Pane::running)).collect();
        let id = self.wins.iter().max_by_key(|(_, w)| w.focused).map(|(id, _)| *id);
        let Some(id) = id else { return el.exit() };
        if running.is_empty() {
            return self.act(el, id, Action::Quit);
        }
        for w in self.wins.values_mut() {
            w.dialog = None;
            w.window.request_redraw();
        }
        let w = self.wins.get_mut(&id).expect("ventana");
        w.window.set_minimized(false);
        w.window.focus_window();
        w.ask(Target::Quit, running);
    }

    fn open(&mut self, el: &ActiveEventLoop, from: Option<WindowId>) {
        let near = from.and_then(|id| self.wins.get(&id));
        let cwd = near.and_then(|w| w.pane().cwd());
        match Win::new(el, &mut self.sh, cwd, near, None) {
            Ok(w) => {
                self.wins.insert(w.window.id(), w);
            },
            Err(e) => {
                eprintln!("brisa: {e}");
                if self.wins.is_empty() {
                    el.exit();
                }
            },
        }
    }

    fn close(&mut self, el: &ActiveEventLoop, id: WindowId) {
        // Cerrar la última ventana equivale a salir, y se recupera al volver.
        // Si se cerró panel a panel, ya no queda nada que recuperar.
        if self.wins.len() == 1 {
            self.save();
            self.sealed = true;
        }
        self.wins.remove(&id);
        self.sh.touch();
        if self.wins.is_empty() {
            el.exit();
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.wins.is_empty() {
            self.restore(el);
        }
        if self.wins.is_empty() {
            self.open(el, None);
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, ev: WindowEvent) {
        let Some(w) = self.wins.get_mut(&id) else { return };
        match w.event(&mut self.sh, ev) {
            Ok(a) => self.act(el, id, a),
            Err(e) => eprintln!("brisa: {e}"),
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        // Un segundo de margen para agrupar cambios seguidos (mover, redimensionar...).
        let now = Instant::now();
        let mut due = self.sh.dirty.map(|t| t + Duration::from_secs(1));
        if due.is_some_and(|t| t <= now) {
            self.save();
            due = None;
        }
        for w in self.wins.values_mut() {
            if w.release_at.is_some_and(|t| t <= now) {
                w.release(&self.sh);
            }
            due = [due, w.release_at].into_iter().flatten().min();
        }
        el.set_control_flow(due.map_or(ControlFlow::Wait, ControlFlow::WaitUntil));
    }

    fn exiting(&mut self, _: &ActiveEventLoop) {
        self.save();
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent) {
        let (pane, event) = match ev {
            UserEvent::Term { pane, event } => (pane, event),
            UserEvent::Quit => return self.ask_quit(el),
            UserEvent::Usage => {
                let report = self.sh.tracker.as_ref().and_then(|t| t.report.lock().unwrap().clone());
                self.sh.usage = report.map(Arc::new);
                for w in self.wins.values_mut() {
                    w.usage = self.sh.usage.clone();
                    w.clamp_side(false);
                    w.window.request_redraw();
                }
                return;
            },
            UserEvent::Claude { pane, what } => return self.claude_event(pane, what),
            UserEvent::Show(pane) => return self.show(pane),
            UserEvent::Menu(seq, items) => {
                for w in self.wins.values_mut() {
                    if let Some(m) = w.menu.as_mut().filter(|m| m.seq == seq) {
                        m.items = Some(items);
                        w.window.request_redraw();
                        break;
                    }
                }
                return;
            },
            #[cfg(feature = "selftest")]
            UserEvent::Test(cmd) => return self.selftest(el, &cmd),
        };
        let Some((&wid, w)) = self.wins.iter_mut().find(|(_, w)| w.panes.contains_key(&pane)) else { return };
        let visible = w.tabs[w.active].root.leaves().contains(&pane);
        let Some(p) = w.panes.get_mut(&pane) else { return };
        match event {
            TermEvent::Wakeup => {
                if visible && !w.occluded {
                    w.window.request_redraw();
                }
            },
            TermEvent::Title(t) => {
                // También cambian la rama o el directorio, aunque el título sea igual.
                p.title = t;
                // Claude cambia el título mientras trabaja y al terminar.
                if let Some(t) = &self.sh.tracker {
                    t.poke();
                }
                let (at_prompt, finished) = {
                    let mut sh = p.shell.lock().unwrap();
                    (sh.at_prompt, sh.finished.take())
                };
                if at_prompt {
                    self.sh.touch();
                }
                w.sync_title();
                w.window.request_redraw();
                if let Some(f) = finished {
                    self.finished(pane, f);
                }
            },
            TermEvent::PtyWrite(s) => p.write(s.into_bytes()),
            TermEvent::ClipboardStore(ClipboardType::Clipboard, s) => mac::set_clipboard(&s),
            TermEvent::ColorRequest(i, reply) => {
                let c = theme::lookup(i, p.term.lock().colors());
                p.write(reply(Rgb { r: c[0], g: c[1], b: c[2] }).into_bytes());
            },
            TermEvent::TextAreaSizeRequest(reply) => p.write(reply(p.size).into_bytes()),
            TermEvent::Exit | TermEvent::ChildExit(_) => {
                let empty = w.close_pane(&mut self.sh, pane);
                if empty {
                    self.close(el, wid);
                }
            },
            _ => {},
        }
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--claude-status") {
        return usage::status_line();
    }
    if std::env::args().nth(1).as_deref() == Some("--claude-hook") {
        // Claude Code emite por nosotros la secuencia: un gancho no tiene terminal.
        let _ = std::io::copy(&mut std::io::stdin(), &mut std::io::sink());
        let what = std::env::args().nth(2).unwrap_or_default();
        return println!(r#"{{"terminalSequence":"\u001b]2;{}{what}\u0007","suppressOutput":true}}"#, pane::CLAUDE_HOOK);
    }
    mac::enable_key_repeat();
    let el = EventLoop::<UserEvent>::with_user_event().build().expect("bucle de eventos");
    el.set_control_flow(ControlFlow::Wait);
    let cfg = Config::load();
    let gpu = Gpu::new();
    let fonts = Fonts::new(gpu.device.clone(), cfg.font.clone());
    let sh = Shared { cfg, gpu, fonts, proxy: el.create_proxy(), next_id: 0, quads: Quads::default(), dirty: None, tracker: None, usage: None,
        #[cfg(feature = "selftest")]
        notes: Vec::new(),
        #[cfg(feature = "selftest")]
        blur: false,
    };
    let mut sh = sh;
    if sh.cfg.notify_after > 0 {
        let proxy = sh.proxy.clone();
        notify::start(move |pane| drop(proxy.send_event(UserEvent::Show(pane))));
    }
    if sh.cfg.claude_usage {
        let proxy = sh.proxy.clone();
        sh.tracker = Tracker::start(move || drop(proxy.send_event(UserEvent::Usage)));
    }
    if sh.cfg.confirm_close {
        let proxy = sh.proxy.clone();
        mac::on_quit(move || !pane::any_busy() || proxy.send_event(UserEvent::Quit).is_err());
    }
    #[cfg(feature = "selftest")]
    selftest::listen(sh.proxy.clone());
    let mut app = App { sh, wins: HashMap::new(), saved: String::new(), sealed: false };
    if let Err(e) = el.run_app(&mut app) {
        eprintln!("brisa: {e}");
    }
}
