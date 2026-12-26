//! Color con significado para la salida que llega sin color.
//!
//! Es solo dibujo: la rejilla no cambia, así que copiar y buscar dan el texto
//! original, y lo que un programa ya colorea se deja como está. Las mismas
//! tintas llegan a zsh (`export`) para la línea que se escribe.

use crate::theme::{self, Rgba, hex};

const CMD: Rgba = hex(0xb4fa72);
/// Como el azul ANSI, que es con el que `ls` pinta las carpetas.
const DIR: Rgba = hex(0xa5d5fe);
const DIR_SOFT: Rgba = hex(0x7d9db8);
const CODE: Rgba = hex(0x86e1c8);
const DATA: Rgba = hex(0xf5cf8e);
const DOC: Rgba = hex(0xece2c6);
const MEDIA: Rgba = hex(0xf5a9dc);
const PACK: Rgba = hex(0xdba585);
const NOISE: Rgba = hex(0x858585);
const STR: Rgba = hex(0xe9e8a6);
const KEY: Rgba = hex(0xc3bdfc);
const OPT: Rgba = hex(0x9cc7d8);
const VALUE: Rgba = hex(0xffa6c9);
const URL: Rgba = theme::ACCENT;
/// De frío a caliente: tamaños y duraciones.
const HEAT: [Rgba; 4] = [NOISE, CODE, theme::AMBER, theme::ERROR];

/// Familias de archivo por extensión.
const KINDS: [(Rgba, &str); 6] = [
    (CODE, "rs py js jsx ts tsx mjs cjs go c h cc cpp hpp m mm swift kt kts java rb php lua zig cs scala ex exs erl hs ml vue svelte astro html css scss sass less sql sh zsh bash fish pl dart metal wgsl glsl graphql proto gradle"),
    (DATA, "json jsonc json5 jsonl toml yaml yml xml plist ini conf cfg env csv tsv properties db sqlite parquet ipynb"),
    (DOC, "md mdx txt rst pdf doc docx odt rtf tex epub xls xlsx ppt pptx"),
    (MEDIA, "png jpg jpeg gif webp svg ico icns heic avif bmp tiff psd mp4 mov mkv webm avi mp3 wav flac m4a aac ogg ttf otf woff woff2"),
    (PACK, "zip tar gz tgz bz2 xz zst 7z rar dmg pkg iso jar apk ipa deb rpm wasm app"),
    (NOISE, "lock log tmp bak swp pyc o map orig"),
];

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tint {
    pub fg: Option<Rgba>,
    pub bg: Option<Rgba>,
}

/// La paleta como pares `nombre #color`, para `assets/zshenv.zsh`.
pub fn export() -> String {
    let roles = [
        ("cmd", CMD), ("sub", CODE), ("op", theme::MUTED), ("opt", OPT), ("str", STR), ("var", VALUE), ("url", URL),
        ("dir", DIR), ("file", DOC), ("note", NOISE), ("warn", theme::AMBER), ("bad", theme::ERROR),
    ];
    let mut out = String::new();
    let mut add = |name: &str, c: Rgba| out.push_str(&format!("{name} #{:02x}{:02x}{:02x} ", c[0], c[1], c[2]));
    roles.iter().for_each(|(n, c)| add(n, *c));
    for (c, exts) in KINDS {
        exts.split(' ').for_each(|e| add(&format!(".{e}"), c));
    }
    out
}

/// Programas que dibujan su propia interfaz sin pantalla alternativa.
pub fn draws_itself(cmd: &str) -> bool {
    let assign = |w: &str| w.split_once('=').is_some_and(|(k, _)| ident(&k.chars().collect::<Vec<_>>()));
    let name = cmd.split_whitespace().find(|w| !assign(w) && !["sudo", "env", "command", "exec", "time"].contains(w));
    let name = name.map_or("", |w| w.rsplit('/').next().unwrap_or(w));
    ["claude", "codex", "gemini", "opencode", "aider", "fzf"].contains(&name)
}

/// Tintas de una línea completa (ya unida si el ancho la partió).
pub fn line(c: &[char]) -> Vec<Tint> {
    let mut o = vec![Tint::default(); c.len()];
    if listing(c, &mut o) {
        return o;
    }
    let start = c.iter().take_while(|c| c.is_whitespace()).count();
    let mut prev = String::new();
    let mut i = start;
    while i < c.len() {
        if c[i] == '"' {
            if let Some(end) = closing(c, i) {
                let colon = c[end + 1..].iter().find(|c| **c != ' ') == Some(&':');
                paint(&mut o, i, end + 1, if colon { KEY } else { STR });
                if !colon && !c[i + 1..end].contains(&' ') {
                    thing(c, i + 1, end, &mut o);
                }
                i = end;
            }
            i += 1;
            continue;
        }
        if edge(c[i]) {
            i += 1;
            continue;
        }
        if let Some(n) = url_len(c, i) {
            paint(&mut o, i, i + n, URL);
            i += n;
            continue;
        }
        let end = c[i..].iter().position(|c| edge(*c)).map_or(c.len(), |n| i + n);
        word(c, i, end, start, &prev, &mut o);
        prev = c[i..end].iter().collect::<String>().to_lowercase();
        i = end;
    }
    o
}

fn paint(o: &mut [Tint], a: usize, b: usize, color: Rgba) {
    o[a..b].iter_mut().for_each(|t| t.fg = Some(color));
}

fn edge(c: char) -> bool {
    c.is_whitespace() || c == '\0' || "()[]{}<>,;|\"'`│┃".contains(c)
}

fn ident(w: &[char]) -> bool {
    w.first().is_some_and(|c| c.is_ascii_alphabetic() || *c == '_')
        && w.iter().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(*c))
}

fn closing(c: &[char], open: usize) -> Option<usize> {
    let mut i = open + 1;
    while i < c.len() {
        match c[i] {
            '\\' => i += 1,
            '"' => return Some(i),
            _ => {},
        }
        i += 1;
    }
    None
}

fn url_len(c: &[char], i: usize) -> Option<usize> {
    let web = |p: &str| p.chars().enumerate().all(|(k, p)| c.get(i + k) == Some(&p));
    if !web("https://") && !web("http://") {
        return None;
    }
    crate::pane::url_in(c, i).map(|u| u.chars().count())
}

fn word(c: &[char], mut a: usize, mut b: usize, start: usize, prev: &str, o: &mut [Tint]) {
    // `"clave":true`: los dos puntos van pegados al valor.
    if c[a] == ':' {
        a += 1;
    }
    let raw = b;
    while b > a && ".:!?".contains(c[b - 1]) {
        b -= 1;
    }
    if a == b {
        return;
    }
    let w = &c[a..b];
    let text: String = w.iter().collect();
    let low = text.to_lowercase();
    let after = || c[raw..].iter().find(|c| !c.is_whitespace()).copied();

    if let Some(color) = verdict(&text, &low, a == start || c[raw..].iter().all(|c| c.is_whitespace())) {
        // «0 errors», «errors: 0»: buenas noticias, que no llamen la atención.
        let zero = c[raw..].iter().skip_while(|c| **c == ' ').take_while(|c| !edge(**c)).eq(&['0']);
        let none = ["0", "no", "sin", "without", "zero"].contains(&prev) || (c[raw - 1] == ':' && zero);
        return paint(o, a, b, if none && color != CMD { NOISE } else { color });
    }
    if thing(c, a, b, o) {
        return;
    }
    // `clave=valor`
    if let Some(eq) = w.iter().position(|c| *c == '=').filter(|n| ident(&w[..*n])) {
        paint(o, a, a + eq, KEY);
        let v = a + eq + 1;
        if let Some(n) = url_len(c, v) {
            paint(o, v, (v + n).min(b), URL);
        } else if v < b && !thing(c, v, b, o) {
            word(c, v, b, usize::MAX, "=", o);
        }
        return;
    }
    // `clave: valor` al empezar la línea (YAML, cabeceras HTTP).
    if a == start && c[b..].first() == Some(&':') && c.get(b + 1).is_none_or(|c| *c == ' ') && ident(w) {
        return paint(o, a, b, KEY);
    }
    if ["true", "false", "null", "nil", "none"].contains(&&*low) && (prev == "=" || value_place(c, a)) {
        return paint(o, a, b, VALUE);
    }
    // Opciones, como en `--help`.
    let opt = match w {
        ['-', '-', x, ..] => x.is_ascii_alphabetic(),
        ['-', x] => x.is_ascii_alphabetic(),
        _ => false,
    };
    if opt {
        let n = w.iter().position(|c| *c == '=').unwrap_or(w.len());
        return paint(o, a, a + n, OPT);
    }
    // `4.2 MB`: la unidad va suelta.
    if after().is_some_and(|c| c.is_ascii_alphabetic()) && text.parse::<f64>().is_ok() {
        let u = raw + c[raw..].iter().take_while(|c| **c == ' ').count();
        let end = c[u..].iter().position(|c| edge(*c)).map_or(c.len(), |n| u + n);
        let unit: String = c[u..end].iter().collect();
        let unit = unit.trim_end_matches(['.', ':']);
        if raw == b && unit.len() > 1 && let Some(heat) = measure(&format!("{text}{unit}")) {
            paint(o, a, b, heat);
            paint(o, u, u + unit.len(), heat);
        }
    }
}

/// ¿Lo anterior deja claro que aquí va un valor?
fn value_place(c: &[char], a: usize) -> bool {
    c[..a].iter().rfind(|c| **c != ' ').is_some_and(|c| ":=,[".contains(*c))
}

/// Palabras que dicen cómo ha ido.
fn verdict(text: &str, low: &str, at_edge: bool) -> Option<Rgba> {
    let shout = !text.chars().any(|c| c.is_lowercase());
    match low {
        "error" | "errors" | "failed" | "failure" | "failures" | "fatal" | "panic" | "panicked" | "exception"
        | "critical" | "denied" | "✗" | "✘" | "✖" | "❌" => Some(theme::ERROR),
        "warning" | "warnings" | "warn" | "deprecated" | "⚠" => Some(theme::AMBER),
        "passed" | "success" | "successful" | "successfully" | "succeeded" | "✓" | "✔" | "✅" => Some(CMD),
        "ok" | "pass" | "done" if shout || at_edge => Some(CMD),
        "fail" if shout || at_edge => Some(theme::ERROR),
        "info" | "notice" if shout => Some(DIR),
        "debug" | "trace" | "verbose" if shout => Some(NOISE),
        // TypeError, NullPointerException…
        _ if text.len() > 7 && text.is_ascii() && !shout && (text.ends_with("Error") || text.ends_with("Exception")) => {
            Some(theme::ERROR)
        },
        _ => None,
    }
}

/// Cosas que se reconocen por su forma. Devuelve si lo era.
fn thing(c: &[char], a: usize, b: usize, o: &mut [Tint]) -> bool {
    let w = &c[a..b];
    if w.is_empty() {
        return false;
    }
    if let Some(n) = url_len(c, a) {
        paint(o, a, (a + n).min(b), URL);
        return true;
    }
    // Un color se enseña con su propio color.
    if w[0] == '#' && w.len() == 7 && w[1..].iter().all(char::is_ascii_hexdigit) {
        let v = u32::from_str_radix(&w[1..].iter().collect::<String>(), 16).unwrap_or(0);
        let bg = hex(v);
        let light = bg[0] as u32 * 299 + bg[1] as u32 * 587 + bg[2] as u32 * 114 > 140_000;
        let fg = if light { theme::BAR } else { theme::FG };
        o[a..b].fill(Tint { fg: Some(fg), bg: Some(bg) });
        return true;
    }
    let text: String = w.iter().collect();
    let color = if stamp(w) {
        Some(NOISE)
    } else if identity(w) {
        Some(own_color(&text))
    } else {
        measure(&text)
    };
    if let Some(color) = color {
        paint(o, a, b, color);
        return true;
    }
    path(c, a, b, o)
}

/// Fecha u hora: `2026-01-31`, `12:30:01.5`, `2026-01-31T12:30:01Z`.
fn stamp(w: &[char]) -> bool {
    let like = |p: &str, from: usize| {
        w.len() >= from + p.len()
            && p.chars().zip(&w[from..]).all(|(p, c)| if p == '0' { c.is_ascii_digit() } else { p == *c })
    };
    let rest = |n: usize| w[n..].iter().all(|c| c.is_ascii_digit() || ".:+-TZ".contains(*c));
    (like("0000-00-00", 0) && (w.len() == 10 || (w[10] == 'T' && rest(10)))) || (like("00:00:00", 0) && rest(8))
}

/// Identificadores: hash de git, contenedor, UUID o dirección IP.
fn identity(w: &[char]) -> bool {
    let hexa = |c: &char| c.is_ascii_digit() || ('a'..='f').contains(c);
    let mixed = w.iter().any(char::is_ascii_digit) && w.iter().any(|c| c.is_ascii_lowercase());
    if (7..=64).contains(&w.len()) && w.iter().all(hexa) {
        return mixed;
    }
    if w.len() == 36 && [8, 13, 18, 23].iter().all(|i| w[*i] == '-') {
        return w.iter().all(|c| *c == '-' || c.is_ascii_hexdigit());
    }
    let host: String = w.iter().take_while(|c| **c != ':' && **c != '/').collect();
    let port = w[host.chars().count()..].iter().all(|c| c.is_ascii_digit() || ":/".contains(*c));
    port && (host.parse::<std::net::Ipv4Addr>().is_ok() || (host == "localhost" && w.len() > 9))
}

/// Siempre el mismo tono para el mismo identificador: se sigue con la vista.
fn own_color(id: &str) -> Rgba {
    let hash = id.bytes().fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let hue = (hash >> 8) % 360;
    let ch = |shift: u32| {
        // Onda triangular entre 145 y 245: tonos pastel, todos legibles.
        let d = ((hue + shift) % 360).abs_diff(180) as f32 / 180.0;
        (145.0 + 100.0 * (d * 1.5 - 0.25).clamp(0.0, 1.0)) as u8
    };
    [ch(0), ch(240), ch(120), 255]
}

/// Tamaño (`4.2M`, `12KB`) o duración (`35ms`, `1.2s`), según lo grande que sea.
fn measure(t: &str) -> Option<Rgba> {
    let n = t.find(|c: char| !c.is_ascii_digit() && c != '.')?;
    let v: f64 = t[..n].parse().ok()?;
    let level = match &t[n..] {
        "ns" | "us" | "µs" => 0,
        "ms" => time(v),
        "s" => time(v * 1e3),
        "min" => time(v * 6e4),
        "B" => bytes(v),
        "K" | "Ki" | "KB" | "kB" | "KiB" => bytes(v * 1024.0),
        "M" | "Mi" | "MB" | "MiB" => bytes(v * 1024f64.powi(2)),
        "G" | "Gi" | "GB" | "GiB" => bytes(v * 1024f64.powi(3)),
        "T" | "Ti" | "TB" | "TiB" => 3,
        _ => return None,
    };
    Some(HEAT[level])
}

fn time(ms: f64) -> usize {
    [100.0, 1e3, 1e4].iter().filter(|t| ms >= **t).count()
}

fn bytes(n: f64) -> usize {
    [1024.0, 1024f64.powi(2), 1024f64.powi(3)].iter().filter(|t| n >= **t).count()
}

fn kind(name: &str) -> Option<Rgba> {
    match name {
        "Makefile" | "Dockerfile" | "Justfile" | "Gemfile" | "Rakefile" => return Some(CODE),
        "README" | "LICENSE" | "CHANGELOG" => return Some(DOC),
        ".DS_Store" => return Some(NOISE),
        _ => {},
    }
    let (stem, ext) = name.rsplit_once('.')?;
    if stem.is_empty() {
        // .gitignore, .zshrc
        return (ext.len() > 2 && ext.chars().all(|c| c.is_ascii_lowercase() || c == '_' || c == '-')).then_some(DATA);
    }
    let ext = ext.to_ascii_lowercase();
    KINDS.iter().find(|k| k.1.split(' ').any(|e| e == ext)).map(|k| k.0)
}

/// `src/main.rs:12:5`: la carpeta, el archivo según su tipo y la posición.
fn path(c: &[char], a: usize, b: usize, o: &mut [Tint]) -> bool {
    let w = &c[a..b];
    let mut end = w.len();
    for _ in 0..2 {
        let digits = w[..end].iter().rev().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 && end > digits + 1 && w[end - digits - 1] == ':' {
            end -= digits + 1;
        }
    }
    let (body, slash) = (&w[..end], w[..end].iter().rposition(|c| *c == '/'));
    if body.iter().any(|c| "=:*$%\\".contains(*c)) {
        return false;
    }
    let base = slash.map_or(0, |i| i + 1);
    let color = kind(&body[base..].iter().collect::<String>());
    let root = match body {
        ['/', x, ..] => x.is_alphanumeric() || *x == '.' || *x == '_',
        ['~', '/', ..] | ['.', '/', ..] | ['.', '.', '/', ..] => true,
        _ => false,
    };
    let folder = base == body.len() && body.iter().any(|c| c.is_alphanumeric());
    if color.is_none() && !(slash.is_some() && (root || folder)) {
        return false;
    }
    paint(o, a, a + base, if color.is_some() { DIR_SOFT } else { DIR });
    paint(o, a + base, a + end, color.unwrap_or(DIR));
    paint(o, a + end, b, theme::AMBER);
    true
}

/// Una línea de `ls -l`: permisos letra a letra, tamaño con temperatura y nombre.
fn listing(c: &[char], o: &mut [Tint]) -> bool {
    let perms = c.len() > 11
        && "-dlbcps".contains(c[0])
        && c[1..10].iter().enumerate().all(|(i, p)| *p == '-' || "rwx".chars().nth(i % 3) == Some(*p) || "sStT".contains(*p))
        && (c[10] == ' ' || "@+.".contains(c[10]));
    if !perms {
        return false;
    }
    for (i, p) in c[..11].iter().enumerate() {
        o[i].fg = Some(match p {
            'd' => DIR,
            'l' => KEY,
            'r' => DATA,
            'w' => theme::ERROR,
            'x' | 's' | 't' => CMD,
            _ => theme::FAINT,
        });
    }
    // Enlaces, dueño, grupo, tamaño, mes, día, hora; lo demás es el nombre.
    let mut i = 11;
    for field in 1..=8 {
        i += c[i..].iter().take_while(|c| **c == ' ').count();
        if i >= c.len() {
            break;
        }
        let end = if field == 8 { c.len() } else { c[i..].iter().position(|c| *c == ' ').map_or(c.len(), |n| i + n) };
        let text: String = c[i..end].iter().collect();
        let color = match field {
            4 => text.parse().map(|n| HEAT[bytes(n)]).ok().or_else(|| measure(&text)).unwrap_or(NOISE),
            8 if c[0] == 'd' => DIR,
            8 if c[0] == 'l' => KEY,
            8 if c[3] == 'x' => CMD,
            8 => kind(text.trim_end()).unwrap_or(theme::FG),
            _ => NOISE,
        };
        paint(o, i, end, color);
        i = end;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Color del fragmento `part`, que debe ser uniforme.
    fn of(text: &str, part: &str) -> Option<Rgba> {
        let c: Vec<char> = text.chars().collect();
        let at = text[..text.find(part).unwrap()].chars().count();
        let t = line(&c);
        let got = &t[at..at + part.chars().count()];
        assert!(got.iter().all(|t| t.fg == got[0].fg), "{part:?} con varios colores en {text:?}");
        got[0].fg
    }

    #[test]
    fn paths() {
        let l = "  --> src/main.rs:12:5";
        assert_eq!((of(l, "src/"), of(l, "main.rs"), of(l, ":12:5")), (Some(DIR_SOFT), Some(CODE), Some(theme::AMBER)));
        assert_eq!(of("en /usr/share.", "/usr/share"), Some(DIR));
        assert_eq!(of("foto.PNG  target/", "foto.PNG"), Some(MEDIA));
        assert_eq!(of("foto.PNG  target/", "target/"), Some(DIR));
        for s in ["and/or", "text/html", "3.14", "e.g.", "a / b", "ver 1.2.3", "...", "/", "=", ":::", "-", "\"", "--"] {
            assert!(line(&s.chars().collect::<Vec<_>>()).iter().all(|t| t.fg.is_none()), "{s}");
        }
    }

    #[test]
    fn verdicts() {
        assert_eq!(of("error[E0308]: x", "error"), Some(theme::ERROR));
        assert_eq!(of("3 passed; 0 failed", "failed"), Some(NOISE));
        assert_eq!(of("3 passed; 2 failed", "failed"), Some(theme::ERROR));
        assert_eq!(of("errors: 0", "errors"), Some(NOISE));
        assert_eq!(of("he said ok then", "ok"), None);
        assert_eq!(of("test a ... ok", "ok"), Some(CMD));
    }

    #[test]
    fn data() {
        let l = r#"{"id": "9f2c1ab", "on":true, "c": "a b"}"#;
        assert_eq!((of(l, "\"id\""), of(l, "true"), of(l, "\"a b\"")), (Some(KEY), Some(VALUE), Some(STR)));
        assert_eq!(of(l, "9f2c1ab"), of("commit 9f2c1ab", "9f2c1ab"));
        assert_eq!(of("PATH=/usr/bin", "PATH"), Some(KEY));
        assert_eq!(of("u=https://a.com/x", "https://a.com/x"), Some(URL));
        assert_eq!(of("(https://a.com/x).", "https://a.com/x"), Some(URL));
        assert_eq!(of("deadbeef 12345678", "deadbeef 12345678"), None);
        assert_eq!(line(&"#ff8800".chars().collect::<Vec<_>>())[0].bg, Some(hex(0xff8800)));
    }

    #[test]
    fn heat() {
        assert_eq!(of("took 35ms", "35ms"), Some(HEAT[0]));
        assert_eq!(of("took 12.5s", "12.5s"), Some(HEAT[3]));
        assert_eq!(of("4.2 MB libres", "4.2"), Some(HEAT[2]));
        assert_eq!(of("4.2 MB libres", "MB"), Some(HEAT[2]));
        let l = "-rw-r--r--@  1 ana  staff  2097152 26 dic 10:00 mi foto.png";
        assert_eq!((of(l, "2097152"), of(l, "mi foto.png")), (Some(HEAT[2]), Some(MEDIA)));
    }

    #[test]
    fn own_interfaces() {
        assert!(draws_itself("A=1 sudo /opt/bin/claude -c") && !draws_itself("cat claude"));
    }
}
