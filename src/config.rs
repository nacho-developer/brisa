//! Configuración opcional en `~/.config/brisa/config.toml` (líneas `clave = valor`).

use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// `None` = Menlo. "system" = SF Mono.
    pub font: Option<String>,
    pub font_size: f32,
    pub scrollback: usize,
    pub shell: Option<String>,
    /// "beam", "block" o "underline".
    pub cursor: String,
    /// Integración con zsh (bloques, duración y título).
    pub blocks: bool,
    /// Pestañas en una barra lateral (o arriba, si es `false`).
    pub sidebar: bool,
    /// Ancho inicial de la barra lateral, en puntos.
    pub sidebar_width: f32,
    /// Avisar al cerrar si hay algo ejecutándose.
    pub confirm_close: bool,
    /// Recuperar ventanas y pestañas al abrir.
    pub restore: bool,
    /// Sugerir el resto de la orden mientras se escribe.
    pub suggestions: bool,
    /// Colorear lo que se escribe y las salidas sin color.
    pub colors: bool,
    /// Mostrar el uso de Claude Code.
    pub claude_usage: bool,
    /// Avisar de órdenes que tarden al menos estos segundos; 0 = nunca.
    pub notify_after: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self { font: None, font_size: 13.0, scrollback: 5000, shell: None, cursor: "beam".into(), blocks: true, sidebar: true, sidebar_width: 246.0, confirm_close: true, restore: true, suggestions: true, colors: true, claude_usage: true, notify_after: 30 }
    }
}

impl Config {
    pub fn load() -> Self {
        let Some(home) = std::env::var_os("HOME") else { return Self::default() };
        let path = PathBuf::from(home).join(".config/brisa/config.toml");
        std::fs::read_to_string(path).map(|s| Self::parse(&s)).unwrap_or_default()
    }

    fn parse(s: &str) -> Self {
        let mut c = Self::default();
        for line in s.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with(['#', '['])) {
            let Some((k, v)) = line.split_once('=') else {
                eprintln!("brisa: línea de configuración no válida: {line}");
                continue;
            };
            let v = v.trim();
            let v = match v.strip_prefix('"') {
                Some(rest) => rest.split('"').next().unwrap_or(""),
                None => v.split('#').next().unwrap_or("").trim(),
            };
            match k.trim() {
                "font" if !v.is_empty() => c.font = Some(v.into()),
                "font_size" => c.font_size = v.parse().unwrap_or(c.font_size).clamp(6.0, 48.0),
                "scrollback" => c.scrollback = v.parse().unwrap_or(c.scrollback).min(100_000),
                "shell" if !v.is_empty() => c.shell = Some(v.into()),
                "cursor" => c.cursor = v.into(),
                "blocks" => c.blocks = v != "false",
                "sidebar" => c.sidebar = v != "false",
                "sidebar_width" => c.sidebar_width = v.parse().unwrap_or(c.sidebar_width).clamp(180.0, 480.0),
                "confirm_close" => c.confirm_close = v != "false",
                "restore" => c.restore = v != "false",
                "claude_usage" => c.claude_usage = v != "false",
                "colors" => c.colors = v != "false",
                "suggestions" => c.suggestions = v != "false",
                "notify_after" => c.notify_after = v.parse().unwrap_or(c.notify_after),
                k => eprintln!("brisa: opción desconocida: {k}"),
            }
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let c = Config::parse("# hola\nfont = \"JetBrains Mono\" # c\nfont_size = 15 # x\nblocks=false\nbasura\nscrollback = zz\n");
        assert_eq!(c.font.as_deref(), Some("JetBrains Mono"));
        assert_eq!(c.font_size, 15.0);
        assert!(!c.blocks);
        assert_eq!(c.scrollback, 5000);
    }
}
