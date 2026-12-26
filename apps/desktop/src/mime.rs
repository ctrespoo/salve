//! Tipos de arquivo pela extensão.

use std::path::Path;

const TYPES: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
    ("bmp", "image/bmp"),
    ("svg", "image/svg+xml"),
    ("mp4", "video/mp4"),
    ("m4v", "video/x-m4v"),
    ("webm", "video/webm"),
    ("mov", "video/quicktime"),
    ("mkv", "video/x-matroska"),
    ("avi", "video/x-msvideo"),
    ("mpeg", "video/mpeg"),
    ("3gp", "video/3gpp"),
    ("mp3", "audio/mpeg"),
    ("m4a", "audio/mp4"),
    ("aac", "audio/aac"),
    ("ogg", "audio/ogg"),
    ("opus", "audio/ogg"),
    ("wav", "audio/wav"),
    ("flac", "audio/flac"),
    ("pdf", "application/pdf"),
    ("txt", "text/plain"),
    ("zip", "application/zip"),
    ("json", "application/json"),
];

pub const IMAGES: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
pub const VIDEOS: &[&str] = &["mp4", "m4v", "webm", "mov", "mkv", "avi", "mpeg", "3gp"];

pub fn from_path(path: &Path) -> &'static str {
    let extension = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    TYPES
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(extension))
        .map_or("application/octet-stream", |(_, mime)| mime)
}

/// Extensão com que um vídeo recebido pode ser aberto. `None` se o tipo não for de vídeo.
///
/// A extensão nunca vem do nome enviado pela outra pessoa: assim um arquivo recebido como
/// vídeo não vira um programa ao ser aberto.
pub fn video_extension(mime: &str) -> Option<&'static str> {
    let mime = mime.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    TYPES
        .iter()
        .find(|(extension, known)| *known == mime && VIDEOS.contains(extension))
        .map(|(extension, _)| *extension)
}

/// Controles de direção do texto: fariam `foto\u{202E}gpj.exe` parecer uma imagem.
const fn reorders_text(c: char) -> bool {
    matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// Nome sugerido ao salvar, sem caminhos nem caracteres que o Windows recusa.
pub fn safe_file_name(name: &str) -> String {
    const MAX: usize = 120;
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean: String = name
        .chars()
        .map(|c| if c.is_control() || reorders_text(c) || "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    let clean = clean.trim_matches(['.', ' ']);
    if clean.is_empty() {
        return "arquivo".to_owned();
    }
    let length = clean.chars().count();
    if length <= MAX {
        return clean.to_owned();
    }
    // Corta o meio e mantém o fim, para a extensão mostrada ser a verdadeira.
    let tail = 20;
    clean.chars().take(MAX - tail).chain(clean.chars().skip(length - tail)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_videos_get_an_extension_to_be_opened() {
        assert_eq!(video_extension("video/mp4"), Some("mp4"));
        assert_eq!(video_extension("Video/WebM; codecs=vp9"), Some("webm"));
        assert_eq!(video_extension("application/x-msdownload"), None);
        assert_eq!(video_extension("audio/ogg"), None);
    }

    #[test]
    fn file_names_cannot_leave_the_folder() {
        assert_eq!(safe_file_name("..\\..\\Windows\\a.dll"), "a.dll");
        assert_eq!(safe_file_name("../.."), "arquivo");
        assert_eq!(safe_file_name("foto: 1?.png"), "foto_ 1_.png");
        assert_eq!(safe_file_name("foto\u{202E}gpj.exe"), "foto_gpj.exe");
        let long = safe_file_name(&format!("{}.png.exe", "a".repeat(300)));
        assert_eq!((long.len(), long.ends_with(".png.exe")), (120, true));
    }
}
