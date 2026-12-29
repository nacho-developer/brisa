//! Estado que la integración con zsh comunica por el título (OSC 2).

use alacritty_terminal::term::cell::Cell;

pub const MARK: &str = "brisa:";
/// Enlace que llevan las celdas de la orden escrita.
const CMD: &str = "brisa-cmd:";

/// Se actualiza desde el hilo del PTY con el terminal bloqueado, así que
/// siempre concuerda con lo que hay en la rejilla.
#[derive(Debug, Default, Clone)]
pub struct Shell {
    pub at_prompt: bool,
    /// Identificador del prompt vivo.
    pub id: String,
    pub node: String,
    pub branch: String,
    pub cwd: String,
    pub cmd: String,
    /// Orden recién terminada, hasta que la app la recoge.
    pub finished: Option<Finished>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Finished {
    pub cmd: String,
    pub code: i32,
    pub ms: u64,
}

impl Shell {
    /// Procesa un título propio y devuelve el visible; `None` si es de otro programa.
    /// El token impide que la salida de un comando falsifique el estado.
    pub fn update(&mut self, title: &str, token: &str) -> Option<String> {
        let msg = title.strip_prefix("brisa-")?.strip_prefix(token)?.strip_prefix(';')?;
        let (kind, rest) = msg.split_once(';')?;
        match kind {
            "run" => {
                self.at_prompt = false;
                self.cmd = rest.to_owned();
                Some(self.cmd.clone())
            },
            "prompt" => {
                let mut f = rest.splitn(5, ';').map(str::to_owned);
                let (id, meta, node, branch, cwd) = (f.next()?, f.next()?, f.next()?, f.next()?, f.next()?);
                let finished = parse_result(&meta).map(|(code, ms)| Finished { cmd: std::mem::take(&mut self.cmd), code, ms });
                // La app puede no haber recogido aún la anterior.
                let finished = finished.or(self.finished.take());
                *self = Self { finished, at_prompt: true, id: format!("b{id}"), node, branch, cwd, cmd: String::new() };
                Some(self.cwd.clone())
            },
            _ => None,
        }
    }
}

/// Orden completa que se va a ejecutar, si el título la trae.
pub fn command(title: &str, token: &str) -> Option<String> {
    let text = title.strip_prefix("brisa-")?.strip_prefix(token)?.strip_prefix(";cmd;")?;
    Some(text.replace("%09", "\t").replace("%0A", "\n").replace("%3B", ";").replace("%25", "%"))
}

pub fn is_command(cell: &Cell) -> bool {
    cell.hyperlink().is_some_and(|h| h.uri() == CMD)
}

/// Marca de prompt en una celda: (identificador, resultado del comando anterior).
pub struct Mark {
    pub id: String,
    /// `None` si no hubo comando anterior.
    pub result: Option<(i32, u64)>,
}

impl Mark {
    pub fn of(cell: &Cell) -> Option<Self> {
        let h = cell.hyperlink()?;
        let meta = h.uri().strip_prefix(MARK)?;
        Some(Self { id: h.id().to_owned(), result: parse_result(meta) })
    }
}

/// `código:milisegundos`; `first` o `empty` si no hubo orden.
fn parse_result(meta: &str) -> Option<(i32, u64)> {
    let (code, ms) = meta.split_once(':')?;
    Some((code.parse().ok()?, ms.parse().ok()?))
}

pub fn is_claude(cmd: &str) -> bool {
    cmd.split_whitespace().next().is_some_and(|p| p.rsplit('/').next() == Some("claude"))
}

/// Para leer de un vistazo: `45 s`, `2 min 3 s`, `1 h 5 min`.
pub fn duration_short(ms: u64) -> String {
    match ms / 1000 {
        s @ 0..60 => format!("{s} s"),
        s @ 60..3600 => format!("{} min {} s", s / 60, s % 60),
        s => format!("{} h {} min", s / 3600, s / 60 % 60),
    }
}

pub fn duration(ms: u64) -> String {
    match ms {
        0..60_000 => format!("{:.3}s", ms as f64 / 1000.0),
        60_000..3_600_000 => format!("{}m {}s", ms / 60_000, ms / 1000 % 60),
        _ => format!("{}h {}m {}s", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titles() {
        let mut s = Shell::default();
        assert_eq!(s.update("brisa-T;prompt;9-1;first;v24.1.0;main;~/a;b", "T").as_deref(), Some("~/a;b"));
        assert!(s.at_prompt && s.id == "b9-1" && s.branch == "main" && s.node == "v24.1.0");
        assert_eq!(s.update("brisa-T;run;ls; pwd", "T").as_deref(), Some("ls; pwd"));
        assert!(!s.at_prompt && s.branch == "main");
        s.update("brisa-T;prompt;9-2;3:1500;;;~", "T");
        assert_eq!(s.finished, Some(Finished { cmd: "ls; pwd".into(), code: 3, ms: 1500 }));
        s.update("brisa-T;prompt;9-3;empty;;;~", "T");
        assert!(s.finished.is_some() && s.cmd.is_empty());
        assert!(s.update("brisa-X;run;rm", "T").is_none());
        assert!(s.update("vim", "T").is_none());
    }

    #[test]
    fn commands() {
        assert_eq!(command("brisa-T;cmd;a%3B b%0A%2509%09c", "T").as_deref(), Some("a; b\n%09\tc"));
        assert_eq!(command("brisa-X;cmd;rm", "T"), None);
        assert_eq!(command("brisa-T;run;ls", "T"), None);
    }

    #[test]
    fn durations() {
        assert_eq!(duration_short(123_400), "2 min 3 s");
        assert!(is_claude("/opt/bin/claude -c") && !is_claude("claudette"));
        assert_eq!(duration(41), "0.041s");
        assert_eq!(duration(7_055_000), "1h 57m 35s");
    }
}
