use std::path::Path;
use std::time::UNIX_EPOCH;
use unicode_normalization::UnicodeNormalization;

pub type Res<T> = Result<T, String>;

pub fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

/// Composição Unicode NFC, como o EchoPod espera nos caminhos.
pub fn nfc(s: &str) -> String {
    s.nfc().collect()
}

/// Hash FNV-1a de 32 bits, o mesmo que o EchoPod usa nas chaves de marcadores.
pub fn fnv1a(data: &[u8]) -> u32 {
    let mut v: u32 = 2166136261;
    for b in data {
        v ^= *b as u32;
        v = v.wrapping_mul(16777619);
    }
    v
}

/// Nome seguro para FAT/exFAT: sem caracteres proibidos, sem ponto/espaço no fim, curto.
pub fn safe_name(name: &str, max_chars: usize) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) < 32 => '_',
            c => c,
        })
        .collect();
    out = out.trim().to_string();
    if out.chars().count() > max_chars {
        out = out.chars().take(max_chars).collect::<String>().trim().to_string();
    }
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    if out.starts_with('.') {
        out.replace_range(0..1, "_");
    }
    if out.is_empty() {
        out = "Sem nome".into();
    }
    nfc(&out)
}

pub fn mtime_secs(p: &Path) -> i64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Formatos que o EchoPod toca (MP3, FLAC, WAV, AAC/ALAC em .m4a e Opus).
pub fn device_supports(ext: &str) -> bool {
    matches!(ext, "mp3" | "flac" | "wav" | "m4a" | "opus")
}

pub const AUDIO_EXTS: &[&str] = &[
    "mp3", "flac", "wav", "m4a", "opus", "ogg", "aiff", "aif", "wma", "ape", "aac",
];
