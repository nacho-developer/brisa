//! Control por stdin para pruebas de interfaz. No se compila en la app normal.
//! Órdenes: `type TEXTO` (admite \n), `key cmd+shift+d`, `click X Y`, `move X Y`,
//! `drag X Y X2 Y2`, `wheel LINEAS`, `resize ANCHO ALTO`, `preedit TEXTO`,
//! `search TEXTO`, `enter`, `dialog enter|esc`, `closewindow`,
//! `chip node|folder|branch`, `menu enter|esc|up|down|TEXTO`, `row N`,
//! `act N command|output|repeat` (bloque N desde el último), `rename enter|esc|TEXTO`,
//! `state`, `shot RUTA`, `quit`.

use std::io::BufRead;

use winit::dpi::LogicalSize;
use winit::event::{MouseButton, MouseScrollDelta};
use winit::event_loop::{ActiveEventLoop, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};

use crate::menu::Chip;
use crate::{Action, App, UserEvent, theme};

pub fn listen(proxy: EventLoopProxy<UserEvent>) {
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if proxy.send_event(UserEvent::Test(line)).is_err() {
                break;
            }
        }
    });
}

impl App {
    pub fn selftest(&mut self, el: &ActiveEventLoop, cmd: &str) {
        let (op, arg) = cmd.split_once(' ').unwrap_or((cmd, ""));
        let nums: Vec<f32> = arg.split(' ').filter_map(|n| n.parse().ok()).collect();
        // Siempre se actúa sobre la ventana más reciente.
        let newest = |w: &crate::Win| w.panes.keys().copied().max();
        let Some(id) = self.wins.iter().max_by_key(|(_, w)| newest(w)).map(|(id, _)| *id) else { return };
        let windows = self.wins.len();
        let Some(w) = self.wins.get_mut(&id) else { return };
        let sh = &mut self.sh;
        let s = w.scale;
        // Aunque otra ventana la tape, la prueba necesita que siga dibujando.
        if op == "blur" {
            sh.blur = arg == "1";
        }
        (w.focused, w.occluded) = (!sh.blur, false);
        w.draw(sh);
        let mut action = Action::None;
        match op {
            "type" => w.pane().input(arg.replace("\\n", "\r").into_bytes()),
            "key" => {
                let mut key = Key::Character("".into());
                for part in arg.split('+') {
                    match part {
                        "cmd" => w.mods |= ModifiersState::SUPER,
                        "shift" => w.mods |= ModifiersState::SHIFT,
                        "alt" => w.mods |= ModifiersState::ALT,
                        "ctrl" => w.mods |= ModifiersState::CONTROL,
                        "tab" => key = Key::Named(NamedKey::Tab),
                        "up" => key = Key::Named(NamedKey::ArrowUp),
                        "down" => key = Key::Named(NamedKey::ArrowDown),
                        "left" => key = Key::Named(NamedKey::ArrowLeft),
                        "right" => key = Key::Named(NamedKey::ArrowRight),
                        "plus" => key = Key::Character("+".into()),
                        c => key = Key::Character(c.into()),
                    }
                }
                action = w.shortcut(sh, &key, false).expect("atajo").unwrap_or(Action::None);
                w.mods = ModifiersState::empty();
            },
            "move" => w.mouse_move(sh, (nums[0] * s, nums[1] * s)),
            "click" => {
                w.mouse_move(sh, (nums[0] * s, nums[1] * s));
                action = w.mouse_down(sh, MouseButton::Left).expect("clic");
                w.mouse_up();
            },
            "drag" => {
                w.mouse_move(sh, (nums[0] * s, nums[1] * s));
                action = w.mouse_down(sh, MouseButton::Left).expect("clic");
                w.mouse_move(sh, (nums[2] * s, nums[3] * s));
                w.mouse_up();
            },
            "wheel" => w.wheel(MouseScrollDelta::LineDelta(0.0, nums[0] / 3.0)),
            "resize" => {
                let _ = w.window.request_inner_size(LogicalSize::new(nums[0], nums[1]));
            },
            "search" => arg.chars().for_each(|c| w.search_key(sh, &Key::Character("".into()), Some(&c.to_string()))),
            "dialog" => {
                let key = if arg == "enter" { NamedKey::Enter } else { NamedKey::Escape };
                action = w.dialog_key(sh, &Key::Named(key), false);
            },
            // Pulsa una etiqueta.
            "chip" => {
                let want = match arg { "node" => Chip::Node, "branch" => Chip::Branch, _ => Chip::Folder };
                let r = w.pane().chip(want).expect("etiqueta");
                w.mouse_move(sh, (r.x + r.w / 2.0, r.y + r.h / 2.0));
                action = w.mouse_down(sh, MouseButton::Left).expect("clic");
                w.mouse_up();
            },
            "menu" => {
                let key = match arg {
                    "enter" => Key::Named(NamedKey::Enter),
                    "esc" => Key::Named(NamedKey::Escape),
                    "down" => Key::Named(NamedKey::ArrowDown),
                    "up" => Key::Named(NamedKey::ArrowUp),
                    _ => Key::Character("".into()),
                };
                w.menu_key(&key, Some(arg));
            },
            // Clic en la fila N del menú.
            "row" => {
                let r = w.menu_rects(w.menu.as_ref().expect("menú")).1[nums[0] as usize];
                w.mouse_move(sh, (r.x + r.w / 2.0, r.y + r.h / 2.0));
                action = w.mouse_down(sh, MouseButton::Left).expect("clic");
                w.mouse_up();
            },
            // Pone el ratón en un bloque y pulsa uno de sus botones.
            "act" => {
                let (n, want) = arg.split_once(' ').expect("act N BOTÓN");
                let at = w.pane().block_center(n.parse().expect("bloque"));
                w.mouse_move(sh, at);
                w.draw(sh);
                let acts = w.pane().acts();
                println!("{:?}", acts.iter().map(|a| a.0).collect::<Vec<_>>());
                if let Some((_, r)) = acts.iter().find(|a| format!("{:?}", a.0).to_lowercase() == want) {
                    w.mouse_move(sh, (r.x + r.w / 2.0, r.y + r.h / 2.0));
                    action = w.mouse_down(sh, MouseButton::Left).expect("clic");
                    w.mouse_up();
                }
            },
            "rename" => {
                let key = match arg {
                    "enter" => Key::Named(NamedKey::Enter),
                    "esc" => Key::Named(NamedKey::Escape),
                    "back" => Key::Named(NamedKey::Backspace),
                    _ => Key::Character("".into()),
                };
                w.rename_key(sh, &key, Some(arg));
            },
            // Arrastra sin soltar, para la captura; `drop` suelta.
            "lift" => {
                w.mouse_move(sh, (nums[0] * s, nums[1] * s));
                action = w.mouse_down(sh, MouseButton::Left).expect("clic");
                w.mouse_move(sh, (nums[2] * s, nums[3] * s));
            },
            "drop" => w.mouse_up(),
            "hide" => return w.release(sh),
            "front" => w.window.set_window_level(winit::window::WindowLevel::AlwaysOnTop),
            "find" => {
                let key = match arg {
                    "enter" => Key::Named(NamedKey::Enter),
                    "esc" => Key::Named(NamedKey::Escape),
                    "back" => Key::Named(NamedKey::Backspace),
                    "down" => Key::Named(NamedKey::ArrowDown),
                    _ => Key::Character("".into()),
                };
                w.find_key(&key, Some(arg));
            },
            "blur" => {},
            "minimize" => w.window.set_minimized(arg == "1"),
            "closewindow" => action = w.request_close(sh, crate::Target::Window),
            "enter" => w.search_key(sh, &Key::Named(NamedKey::Enter), None),
            "preedit" => w.preedit = arg.into(),
            "state" => {
                let t = &w.tabs[w.active];
                let shell = w.pane().shell.lock().unwrap().clone();
                println!(
                    "windows={windows} tabs={} active={} panes={} size={}x{} title={:?} cwd={:?} selection={:?} prompt={} branch={:?} node={:?} cards={} dialog={:?} usage={:?} menu={:?} find={:?} visible={:?} notes={:?} alerts={:?} side={} names={:?}",
                    w.tabs.len(), w.active, t.root.leaves().len(), w.pane().size.num_cols,
                    w.pane().size.num_lines, w.pane().title, w.pane().cwd().unwrap_or_default(), w.pane().selection(),
                    shell.at_prompt, shell.branch, shell.node, w.cards().len(), w.dialog.as_ref().map(|d| &d.running),
                    w.usage.as_ref().map(|u| (format!("{:.3}", u.last(1)), format!("{:.3}", u.last(30)), u.limits.five_hour.map(|l| l.percent))),
                    w.menu.as_ref().map(|m| (m.visible().iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), m.selected, m.items.is_some())),
                    w.pane().find.borrow().as_ref().map(|f| (f.query.as_str(), f.current + 1, f.matches.len(), f.typing)),
                    w.pane().find_visible(),
                    sh.notes, w.tabs.iter().map(|t| t.root.leaves().iter().find_map(|l| w.panes[l].alert)).collect::<Vec<_>>(),
                    w.side() / s, (0..w.tabs.len()).map(|i| w.tab_title(i)).collect::<Vec<_>>(),
                );
            },
            "shot" => {
                sh.quads.clear();
                w.build(&mut sh.quads, &mut sh.fonts);
                if let Some(u) = w.usage.as_ref().filter(|_| w.usage_open) {
                    w.build_usage_panel(&mut sh.quads, &mut sh.fonts, u);
                }
                if let Some(m) = &w.menu {
                    w.build_menu(&mut sh.quads, &mut sh.fonts, m);
                }
                if let Some(d) = &w.dialog {
                    w.build_dialog(&mut sh.quads, &mut sh.fonts, d);
                }
                let size = (w.size.width, w.size.height);
                let px = sh.gpu.capture(&mut w.surface, size, &mut sh.fonts, theme::BG, &sh.quads);
                let mut out = format!("{} {}\n", size.0, size.1).into_bytes();
                out.extend(px);
                std::fs::write(arg, out).expect("captura");
                println!("shot");
            },
            "quit" => el.exit(),
            _ => println!("orden desconocida: {op}"),
        }
        w.window.request_redraw();
        self.act(el, id, action);
    }
}
