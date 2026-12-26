//! Uso de Claude Code: límites del plan y coste equivalente a precio de API.
//!
//! - Límites: se preguntan con `claude -p /usage`, que no gasta tokens, si hay uso
//!   reciente y el dato tiene más de 5 minutos. Además, Claude Code los entrega al
//!   momento a su «status line». La integración con zsh
//!   lanza `claude` con `brisa --claude-status` como tal, y aquí se guardan.
//! - Coste: tokens del historial local (`~/.claude/projects`), que se lee de forma
//!   incremental en un hilo aparte. De los mensajes solo se guarda fecha, modelo
//!   y coste. Nada sale del equipo.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

use crate::session::support;

const DAY: i64 = 86_400;
/// Días que se muestran y se conservan.
pub const DAYS: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Limit {
    pub percent: f32,
    pub resets_at: i64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Limits {
    pub five_hour: Option<Limit>,
    pub seven_day: Option<Limit>,
    /// Cuándo se recibieron.
    pub at: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Report {
    pub limits: Limits,
    /// Coste por día; el último es hoy.
    pub days: Vec<f32>,
    /// Coste por modelo en todo el periodo, de mayor a menor.
    pub models: Vec<(String, f32)>,
    /// Modelos sin precio conocido, que no suman.
    pub unpriced: Vec<String>,
}

impl Report {
    pub fn last(&self, n: usize) -> f32 {
        self.days.iter().rev().take(n).sum()
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

pub fn local(t: i64) -> libc::tm {
    unsafe {
        let mut tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    }
}

/// Número de día en hora local.
fn local_day(t: i64) -> i64 {
    (t + local(t).tm_gmtoff).div_euclid(DAY)
}

// ---- Precios

/// USD por millón de tokens: (entrada, salida, lectura de caché).
/// Fuente: platform.claude.com/docs/en/about-claude/pricing (24-12-2026).
fn price(model: &str, prompt: u64) -> Option<(f64, f64, f64)> {
    const TABLE: &[(&str, (f64, f64, f64))] = &[
        ("fable-5-2", (8.0, 40.0, 0.20)),
        ("mythos-5-2", (8.0, 40.0, 0.20)),
        ("fable-5-1", (10.0, 50.0, 0.25)),
        ("mythos-5-1", (10.0, 50.0, 0.25)),
        ("fable-5", (10.0, 50.0, 1.0)),
        ("mythos-5", (10.0, 50.0, 1.0)),
        ("opus-5-6", (4.0, 20.0, 0.20)),
        ("opus-5-5", (4.0, 20.0, 0.20)),
        ("opus-5", (5.0, 25.0, 0.50)),
        ("opus-4-8", (5.0, 25.0, 0.50)),
        ("opus-4-7", (5.0, 25.0, 0.50)),
        ("opus-4-6", (5.0, 25.0, 0.50)),
        ("opus-4-5", (5.0, 25.0, 0.50)),
        ("opus-4-1", (15.0, 75.0, 1.50)),
        ("opus-4", (15.0, 75.0, 1.50)),
        ("sonnet-5-6", (2.0, 10.0, 0.10)),
        ("sonnet-5-5", (2.0, 10.0, 0.10)),
        ("sonnet-5", (2.0, 10.0, 0.20)),
        ("sonnet-4-6", (3.0, 15.0, 0.30)),
        ("sonnet-4-5", (3.0, 15.0, 0.30)),
        ("sonnet-4", (3.0, 15.0, 0.30)),
        ("haiku-5-5", (0.10, 0.50, 0.01)),
        ("haiku-4-5", (1.0, 5.0, 0.10)),
    ];
    let name = short_model(model);
    if name == "haiku-5-5" && prompt > 100_000 {
        return Some((0.50, 2.50, 0.05));
    }
    // Coincidencia exacta: un modelo futuro no hereda el precio de otro.
    TABLE.iter().find(|(n, _)| *n == name).map(|(_, p)| *p)
}

/// `claude-opus-4-1-20250805` -> `opus-4-1`
fn short_model(model: &str) -> &str {
    let m = model.rsplit(['/', '.']).next().unwrap_or(model);
    let m = m.strip_prefix("claude-").unwrap_or(m);
    let m = m.split(['[', '@']).next().unwrap_or(m);
    match m.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => m,
    }
}

/// `opus-5-6` -> `Opus 5.6`
fn pretty(short: &str) -> String {
    let (family, version) = short.split_once('-').unwrap_or((short, ""));
    let mut c = family.chars();
    let family: String = c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default();
    format!("{family} {}", version.replace('-', ".")).trim_end().to_owned()
}

#[derive(Deserialize)]
struct Line {
    timestamp: String,
    #[serde(rename = "requestId", default)]
    request: Option<String>,
    message: Message,
}

#[derive(Deserialize)]
struct Message {
    #[serde(default)]
    id: Option<String>,
    model: String,
    usage: Usage,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Usage {
    input_tokens: u64,
    output_tokens: u64,
    cache_read_input_tokens: u64,
    cache_creation_input_tokens: u64,
    cache_creation: Option<CacheWrite>,
    server_tool_use: Option<ServerTools>,
    speed: Option<String>,
    inference_geo: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct CacheWrite {
    ephemeral_1h_input_tokens: u64,
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ServerTools {
    web_search_requests: u64,
}

fn cost(model: &str, u: &Usage) -> Option<f64> {
    let prompt = u.input_tokens + u.cache_read_input_tokens + u.cache_creation_input_tokens;
    let (input, output, read) = price(model, prompt)?;
    // Escribir en caché cuesta 1,25x la entrada (5 min) o 2x (1 h).
    let hour = u.cache_creation.as_ref().map_or(0, |c| c.ephemeral_1h_input_tokens).min(u.cache_creation_input_tokens);
    let short = u.cache_creation_input_tokens - hour;
    let mut usd = (u.input_tokens as f64 * input
        + u.output_tokens as f64 * output
        + u.cache_read_input_tokens as f64 * read
        + short as f64 * input * 1.25
        + hour as f64 * input * 2.0)
        / 1e6;
    if u.speed.as_deref() == Some("fast") {
        usd *= 2.0;
    }
    if u.inference_geo.as_deref() == Some("us") {
        usd *= 1.1;
    }
    Some(usd + u.server_tool_use.as_ref().map_or(0, |s| s.web_search_requests) as f64 * 0.01)
}

/// `2026-12-24T00:15:00.123Z` -> segundos Unix.
fn parse_time(s: &str) -> Option<i64> {
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d) = (n(0..4)?, n(5..7)?, n(8..10)?);
    // Días desde 1970 (algoritmo de Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    Some(days * DAY + n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?)
}

// ---- Lectura incremental del historial

#[derive(Clone, Copy)]
struct Entry {
    time: i64,
    usd: f32,
    model: u16,
}

#[derive(Default)]
struct Store {
    /// Bytes ya leídos de cada archivo.
    files: HashMap<String, u64>,
    models: Vec<String>,
    /// Por mensaje: aparece repetido en varias líneas y en sesiones reanudadas.
    entries: HashMap<u64, Entry>,
}

const CACHE_HEADER: &str = "brisa-usage 1";

impl Store {
    fn load(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        Self::decode(&text).unwrap_or_default()
    }

    fn decode(text: &str) -> Option<Self> {
        let mut s = Self::default();
        let mut lines = text.lines();
        if lines.next()? != CACHE_HEADER {
            return None;
        }
        for l in lines {
            let (kind, rest) = l.split_once(' ')?;
            match kind {
                "f" => {
                    let (n, p) = rest.split_once(' ')?;
                    s.files.insert(p.into(), n.parse().ok()?);
                },
                "m" => s.models.push(rest.into()),
                "e" => {
                    let mut p = rest.split(' ');
                    let key = u64::from_str_radix(p.next()?, 16).ok()?;
                    let e = Entry { time: p.next()?.parse().ok()?, usd: p.next()?.parse().ok()?, model: p.next()?.parse().ok()? };
                    s.models.get(e.model as usize)?;
                    s.entries.insert(key, e);
                },
                _ => return None,
            }
        }
        Some(s)
    }

    fn encode(&self) -> String {
        use std::fmt::Write;
        let mut s = format!("{CACHE_HEADER}\n");
        for (p, n) in self.files.iter().filter(|(p, _)| !p.contains('\n')) {
            let _ = writeln!(s, "f {n} {p}");
        }
        for m in &self.models {
            let _ = writeln!(s, "m {}", m.replace('\n', " "));
        }
        for (k, e) in &self.entries {
            let _ = writeln!(s, "e {k:x} {} {} {}", e.time, e.usd, e.model);
        }
        s
    }

    /// Lee lo añadido desde la última vez. Devuelve si había algo nuevo.
    fn scan(&mut self, root: &Path) -> bool {
        let since = now() - (DAYS as i64 + 1) * DAY;
        let mut found = Vec::new();
        walk(root, 0, &mut found);
        let mut changed = false;
        for (path, len, modified) in found {
            let Some(key) = path.to_str() else { continue };
            let done = self.files.get(key).copied().unwrap_or(0);
            if modified < since || done == len {
                continue;
            }
            // Si ha encogido es otro archivo: se relee entero.
            let from = if done > len { 0 } else { done };
            if let Ok(end) = self.read(&path, from, since) {
                changed |= end != done;
                self.files.insert(key.to_owned(), end);
            }
        }
        let before = self.entries.len();
        self.entries.retain(|_, e| e.time >= since);
        changed || self.entries.len() != before
    }

    fn read(&mut self, path: &Path, from: u64, since: i64) -> std::io::Result<u64> {
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(from))?;
        let mut r = BufReader::with_capacity(256 * 1024, f);
        let usage = memchr::memmem::Finder::new(b"\"usage\"");
        let (mut line, mut pos) = (Vec::new(), from);
        loop {
            line.clear();
            let n = r.read_until(b'\n', &mut line)?;
            // Una línea sin terminar se está escribiendo: se deja para la próxima.
            if n == 0 || line.last() != Some(&b'\n') {
                return Ok(pos);
            }
            pos += n as u64;
            if usage.find(&line).is_some()
                && let Ok(l) = serde_json::from_slice::<Line>(&line)
            {
                self.add(&l, since);
            }
        }
    }

    fn add(&mut self, l: &Line, since: i64) {
        let Some(time) = parse_time(&l.timestamp).filter(|t| *t >= since) else { return };
        let Some(id) = &l.message.id else { return };
        if l.message.model.starts_with('<') {
            return; // Mensajes sintéticos, sin coste.
        }
        // Coste negativo = modelo sin precio conocido.
        let usd = cost(&l.message.model, &l.message.usage).unwrap_or(-1.0) as f32;
        let name = short_model(&l.message.model);
        let model = self.models.iter().position(|m| m == name).unwrap_or_else(|| {
            self.models.push(name.to_owned());
            self.models.len() - 1
        }) as u16;
        let key = fnv(id.bytes().chain([0]).chain(l.request.iter().flat_map(|r| r.bytes())));
        // Mientras se genera, la respuesta se anota con menos tokens de los finales.
        let e = self.entries.entry(key).or_insert(Entry { time, usd, model });
        if usd > e.usd {
            e.usd = usd;
        }
    }

    fn report(&self, limits: Limits) -> Report {
        let today = local_day(now());
        let mut r = Report { limits, days: vec![0.0; DAYS], ..Default::default() };
        let mut models = vec![0.0f32; self.models.len()];
        for e in self.entries.values() {
            let ago = today - local_day(e.time);
            if !(0..DAYS as i64).contains(&ago) {
                continue;
            }
            if e.usd < 0.0 {
                let name = pretty(&self.models[e.model as usize]);
                if !r.unpriced.contains(&name) {
                    r.unpriced.push(name);
                }
                continue;
            }
            r.days[DAYS - 1 - ago as usize] += e.usd;
            models[e.model as usize] += e.usd;
        }
        let named = self.models.iter().zip(models).filter(|(_, c)| *c > 0.0);
        r.models = named.map(|(m, c)| (pretty(m), c)).collect();
        r.models.sort_by(|a, b| b.1.total_cmp(&a.1));
        r
    }
}

fn fnv(bytes: impl Iterator<Item = u8>) -> u64 {
    bytes.fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01b3))
}

fn walk(dir: &Path, depth: u32, out: &mut Vec<(PathBuf, u64, i64)>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        // `file_type` no sigue enlaces: no hay ciclos.
        let (Ok(t), path) = (e.file_type(), e.path()) else { continue };
        if t.is_dir() && depth < 8 {
            walk(&path, depth + 1, out);
        } else if t.is_file() && path.extension().is_some_and(|x| x == "jsonl")
            && let Ok(m) = e.metadata()
        {
            let modified = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok());
            out.push((path, m.len(), modified.map_or(0, |d| d.as_secs() as i64)));
        }
    }
}

// ---- Límites

/// Conserva lo más reciente: una sesión inactiva puede repetir datos antiguos.
fn merge(old: Option<Limit>, new: Option<Limit>) -> Option<Limit> {
    match (old, new) {
        (Some(o), Some(n)) if (o.resets_at - n.resets_at).abs() <= 120 => {
            Some(if n.percent >= o.percent { n } else { o })
        },
        (Some(o), Some(n)) => Some(if n.resets_at > o.resets_at { n } else { o }),
        (o, n) => n.or(o),
    }
}

fn parse_limits(json: &[u8]) -> Option<Limits> {
    let v: serde_json::Value = serde_json::from_slice(json).ok()?;
    let r = v.get("rate_limits")?;
    let one = |k: &str| {
        let l = r.get(k)?;
        let percent = l.get("used_percentage")?.as_f64()? as f32;
        Some(Limit { percent: percent.clamp(0.0, 100.0), resets_at: l.get("resets_at")?.as_f64()? as i64 })
    };
    let l = Limits { five_hour: one("five_hour"), seven_day: one("seven_day"), at: now() };
    (l.five_hour.is_some() || l.seven_day.is_some()).then_some(l)
}

fn encode_limits(l: &Limits) -> String {
    let one = |x: Option<Limit>| x.map_or("- 0".into(), |x| format!("{} {}", x.percent, x.resets_at));
    format!("{} {} {}\n", l.at, one(l.five_hour), one(l.seven_day))
}

fn decode_limits(s: &str) -> Option<Limits> {
    let p: Vec<_> = s.split_whitespace().collect();
    let [at, p5, r5, p7, r7] = p[..] else { return None };
    let one = |p: &str, r: &str| Some(Limit { percent: p.parse().ok()?, resets_at: r.parse().ok()? });
    Some(Limits { at: at.parse().ok()?, five_hour: one(p5, r5), seven_day: one(p7, r7) })
}

fn load_limits() -> Limits {
    support("claude-limits")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| decode_limits(&s))
        .unwrap_or_default()
}

fn save_limits(l: &Limits) {
    if let Some(p) = support("claude-limits") {
        crate::session::replace(&p, &encode_limits(l));
    }
}

/// `brisa --claude-status`: Claude Code nos pasa su estado por la entrada estándar.
/// No se imprime nada, así que su barra de estado queda vacía.
pub fn status_line() {
    let mut buf = Vec::new();
    if std::io::stdin().take(1 << 20).read_to_end(&mut buf).is_err() {
        return;
    }
    if let Some(new) = parse_limits(&buf) {
        let old = load_limits();
        let (five_hour, seven_day) = (merge(old.five_hour, new.five_hour), merge(old.seven_day, new.seven_day));
        // Una sesión parada repite lo último que supo: eso no los hace recientes.
        if (five_hour, seven_day) != (old.five_hour, old.seven_day) {
            save_limits(&Limits { five_hour, seven_day, at: new.at });
        }
    }
}

// ---- Hilo

pub struct Tracker {
    poke: Sender<bool>,
    pub report: Arc<Mutex<Option<Report>>>,
}

impl Tracker {
    /// `done` se llama cuando hay datos nuevos.
    pub fn start(done: impl Fn() + Send + 'static) -> Option<Self> {
        let dir = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".claude")))?;
        let cache = support("claude-usage")?;
        let root = dir.join("projects");
        if !root.is_dir() {
            return None;
        }
        let (poke, rx) = channel();
        let report = Arc::new(Mutex::new(None));
        let out = report.clone();
        std::thread::Builder::new().name("uso-claude".into()).spawn(move || {
            // Prioridad de fondo: nunca compite con la terminal.
            unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
            run(&root, &cache, &rx, &out, &done);
        }).ok()?;
        Some(Self { poke, report })
    }

    /// Puede haber datos nuevos. Barato: se agrupan los avisos seguidos.
    pub fn poke(&self) {
        let _ = self.poke.send(false);
    }

    /// Alguien está mirando: actualizar ya.
    pub fn refresh(&self) {
        let _ = self.poke.send(true);
    }
}

/// Edad de los límites a partir de la que se preguntan: con uso reciente, con
/// el panel abierto y sin actividad conocida (puede haberla en otro equipo).
const STALE: i64 = 5 * 60;
const STALE_OPEN: i64 = 60;
const STALE_IDLE: i64 = 30 * 60;

fn run(root: &Path, cache: &Path, rx: &Receiver<bool>, out: &Mutex<Option<Report>>, done: &dyn Fn()) {
    let claude = find_claude();
    let mut store = Store::load(cache);
    let mut saved = Instant::now();
    let (mut unsaved, mut used, mut asked) = (false, false, 0);
    let mut open = false;
    loop {
        let first = out.lock().unwrap().is_none();
        if store.scan(root) {
            (unsaved, used) = (true, true);
        }
        // La caché es solo para no releer todo al abrir: basta con guardarla a ratos.
        if unsaved && (first || saved.elapsed() > Duration::from_secs(300)) {
            crate::session::replace(cache, &store.encode());
            (saved, unsaved) = (Instant::now(), false);
        }
        let limits = load_limits();
        let age = now() - limits.at.max(asked);
        *out.lock().unwrap() = Some(store.report(limits));
        done();

        let stale = if open { STALE_OPEN } else if used { STALE } else { STALE_IDLE };
        if let Some(bin) = claude.as_ref().filter(|_| age >= stale) {
            // También cuenta el intento fallido: sin red no se insiste.
            asked = now();
            used = false;
            if let Some(l) = ask_limits(bin) {
                save_limits(&l);
                *out.lock().unwrap() = Some(store.report(l));
                done();
            }
        }

        // Sin actividad no se despierta nunca.
        let Ok(mut now_open) = rx.recv() else { return };
        let until = Instant::now() + Duration::from_secs(if cfg!(feature = "selftest") { 1 } else { 10 });
        while !now_open && let Ok(o) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            now_open = o;
        }
        while rx.try_recv().is_ok() {}
        open = now_open;
    }
}

// ---- Consulta con `claude -p /usage`: responde sin llamar al modelo (0 tokens).

fn find_claude() -> Option<PathBuf> {
    if cfg!(feature = "selftest") {
        return std::env::var_os("BRISA_CLAUDE_BIN").map(Into::into);
    }
    // Desde Finder el PATH es mínimo: se añaden los sitios habituales.
    let home = PathBuf::from(std::env::var_os("HOME")?);
    let path = std::env::var_os("PATH").unwrap_or_default();
    [home.join(".local/bin"), home.join(".claude/local"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()]
        .into_iter()
        .chain(std::env::split_paths(&path))
        .map(|d| d.join("claude"))
        .find(|p| p.is_file())
}

fn ask_limits(bin: &Path) -> Option<Limits> {
    use std::process::{Command, Stdio};
    let mut c = Command::new(bin);
    // Sin ganchos, ajustes, MCP ni sesión guardada: solo la consulta.
    c.args(["-p", "/usage", "--output-format", "json", "--no-session-persistence", "--strict-mcp-config"])
        .args(["--setting-sources=", "--settings", r#"{"disableAllHooks":true}"#])
        .current_dir(support("")?)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    for (k, _) in std::env::vars_os() {
        // Si Brisa se abrió desde una sesión de Claude Code, no es parte de ella.
        if k.to_str().is_some_and(|k| k.starts_with("CLAUDE_CODE_") || k == "CLAUDECODE") {
            c.env_remove(k);
        }
    }
    let mut child = c.spawn().ok()?;
    let mut stdout = child.stdout.take()?;
    // La respuesta ocupa pocos KB: cabe en la tubería, así que se puede leer al final.
    let end = Instant::now() + Duration::from_secs(20);
    let ok = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.success(),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            },
        }
    };
    let mut text = String::new();
    stdout.read_to_string(&mut text).ok().filter(|_| ok)?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    parse_usage(v.get("result")?.as_str()?, now())
}

/// Texto para personas, sin formato garantizado: ante la duda, `None`.
fn parse_usage(text: &str, now: i64) -> Option<Limits> {
    let one = |name: &str| {
        let l = text.lines().find_map(|l| l.trim().strip_prefix(name))?;
        let percent = l.split_once("% used")?.0.rsplit(' ').next()?.parse::<f32>().ok()?;
        let reset = l.split_once("resets ").map(|r| r.1);
        let resets_at = match reset {
            Some(r) => parse_reset(r, now)?,
            None if percent == 0.0 => 0,
            None => return None,
        };
        Some(Limit { percent: percent.clamp(0.0, 100.0), resets_at })
    };
    let l = Limits { five_hour: one("Current session:"), seven_day: one("Current week (all models):"), at: now };
    (l.five_hour.is_some() || l.seven_day.is_some()).then_some(l)
}

/// `Dec 24 at 2:30pm (Europe/Madrid)` o `2:30pm (...)`, en hora local.
fn parse_reset(s: &str, now: i64) -> Option<i64> {
    let s = s.split(" (").next()?.trim();
    let (date, clock) = s.rsplit_once(" at ").map_or((None, s), |(d, c)| (Some(d), c));
    let (digits, pm) = clock.strip_suffix("pm").map(|c| (c, true)).or_else(|| Some((clock.strip_suffix("am")?, false)))?;
    let (h, m) = digits.split_once(':').unwrap_or((digits, "0"));
    let (h, m) = (h.trim().parse::<i32>().ok()?, m.parse::<i32>().ok()?);
    if !(1..=12).contains(&h) || !(0..60).contains(&m) {
        return None;
    }
    let mut tm = local(now);
    (tm.tm_hour, tm.tm_min, tm.tm_sec, tm.tm_isdst) = (h % 12 + if pm { 12 } else { 0 }, m, 0, -1);
    if let Some(d) = date {
        let (month, day) = d.split_once(' ')?;
        let months = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        tm.tm_mon = months.iter().position(|m| month.starts_with(m))? as i32;
        tm.tm_mday = day.trim_end_matches(',').parse().ok()?;
    }
    let mut next = tm;
    let t = unsafe { libc::mktime(&mut tm) };
    if t >= now - 3600 {
        return Some(t);
    }
    // Ya pasó: es mañana, o del año que viene.
    if date.is_some() { next.tm_year += 1 } else { next.tm_mday += 1 }
    Some(unsafe { libc::mktime(&mut next) })
}

// ---- Formato

/// `1234.5` -> `1.234,50 $`
pub fn money(v: f32) -> String {
    let cents = (v as f64 * 100.0).round() as u64;
    let whole = (cents / 100).to_string();
    let mut s = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            s.push('.');
        }
        s.push(c);
    }
    format!("{s},{:02} $", cents % 100)
}

/// Hora de renovación: `14:30` si es hoy, `vie 14:30` si no.
pub fn when(t: i64) -> String {
    let tm = local(t);
    let clock = format!("{}:{:02}", tm.tm_hour, tm.tm_min);
    if local_day(t) == local_day(now()) {
        return clock;
    }
    let day = ["dom", "lun", "mar", "mié", "jue", "vie", "sáb"][tm.tm_wday.rem_euclid(7) as usize];
    format!("{day} {clock}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(id: &str, model: &str, out: u64) -> Line {
        serde_json::from_str(&format!(
            r#"{{"type":"assistant","timestamp":"2026-12-24T00:15:00.123Z","requestId":"r","extra":[1],"message":{{"id":"{id}","model":"{model}",
            "usage":{{"input_tokens":1000,"output_tokens":{out},"cache_read_input_tokens":1000000,"cache_creation_input_tokens":3000,
            "cache_creation":{{"ephemeral_1h_input_tokens":1000,"ephemeral_5m_input_tokens":2000}},"server_tool_use":null,"speed":"standard"}}}}}}"#
        )).unwrap()
    }

    #[test]
    fn costs() {
        let l = line("a", "claude-opus-5-6", 10_000);
        // 1000·4 + 10000·20 + 1M·0,20 + 2000·5 + 1000·8 = 422000 / 1M
        assert!((cost(&l.message.model, &l.message.usage).unwrap() - 0.422).abs() < 1e-9);
        assert_eq!(price("claude-opus-4-1-20250805", 0), Some((15.0, 75.0, 1.5)));
        assert_eq!(price("claude-haiku-5-5", 100_001), Some((0.5, 2.5, 0.05)));
        assert_eq!(price("claude-opus-9", 0), None);
        assert_eq!(pretty(short_model("us.anthropic.claude-sonnet-5-5[1m]")), "Sonnet 5.5");
    }

    #[test]
    fn repeated_messages_count_once() {
        let mut s = Store::default();
        for out in [10, 10_000, 10_000] {
            s.add(&line("a", "claude-opus-5-6", out), 0);
        }
        s.add(&line("b", "claude-opus-9", 1), 0);
        assert_eq!(s.entries.len(), 2);
        let back = Store::decode(&s.encode()).unwrap();
        let sum = |s: &Store| s.entries.values().filter(|e| e.usd > 0.0).map(|e| e.usd).sum::<f32>();
        assert!((sum(&s) - 0.422).abs() < 1e-6 && sum(&back) == sum(&s));
    }

    #[test]
    fn times_and_money() {
        assert_eq!(parse_time("2026-12-24T00:15:00.123Z"), Some(1_798_071_300));
        assert_eq!(parse_time("1970-01-01T00:00:01Z"), Some(1));
        assert_eq!(parse_time("nada"), None);
        assert_eq!(money(1234.5), "1.234,50 $");
        assert_eq!(money(0.999), "1,00 $");
    }

    #[test]
    fn usage_text() {
        let now = 1_798_104_986; // 24-12-2026
        let t = "You are…\n\nCurrent session: 51% used · 1h 6m of 5h · resets Dec 24 at 2:30pm (Europe/Madrid)\nCurrent week (all models): 44% used · resets Jan 2 at 9am (Europe/Madrid)\n";
        let l = parse_usage(t, now).unwrap();
        let (a, b) = (l.five_hour.unwrap(), l.seven_day.unwrap());
        assert_eq!((a.percent, b.percent), (51.0, 44.0));
        let (x, y) = (local(a.resets_at), local(b.resets_at));
        assert_eq!((x.tm_mon, x.tm_mday, x.tm_hour, x.tm_min), (11, 24, 14, 30));
        assert_eq!((y.tm_year, y.tm_mon, y.tm_mday, y.tm_hour), (127, 0, 2, 9));
        let mid = local(parse_reset("12:05am", now).unwrap());
        assert_eq!((mid.tm_mday, mid.tm_hour, mid.tm_min), (25, 0, 5));
        assert_eq!(parse_usage("Current session: 0% used", now).unwrap().five_hour, Some(Limit { percent: 0.0, resets_at: 0 }));
        assert!(parse_usage("Current session: 9% used · resets pronto", now).is_none());
        assert!(parse_usage("Not logged in", now).is_none());
    }

    #[test]
    fn limits_keep_the_newest() {
        let json = br#"{"rate_limits":{"five_hour":{"used_percentage":23.5,"resets_at":5000}}}"#;
        let l = parse_limits(json).unwrap();
        assert_eq!(l.five_hour, Some(Limit { percent: 23.5, resets_at: 5000 }));
        assert_eq!(l.seven_day, None);
        assert_eq!(decode_limits(&encode_limits(&l)), Some(l));
        assert!(parse_limits(b"{}").is_none());
        let at = |percent, resets_at| Some(Limit { percent, resets_at });
        assert_eq!(merge(at(40.0, 5000), at(30.0, 5010)), at(40.0, 5000));
        assert_eq!(merge(at(90.0, 5000), at(1.0, 23000)), at(1.0, 23000));
        assert_eq!(merge(at(1.0, 23000), at(90.0, 5000)), at(1.0, 23000));
    }
}
