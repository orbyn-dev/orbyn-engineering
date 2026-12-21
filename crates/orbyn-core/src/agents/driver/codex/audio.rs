use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::agents::driver::RunSpec;

pub(super) const CODEX_AUDIO_EXTENSIONS: [&str; 5] = [".wav", ".mp3", ".m4a", ".ogg", ".webm"];
pub(super) const CODEX_AUDIO_MAX_BYTES: u64 = 50 * 1024 * 1024;

const IMAGE_EXTENSIONS: [&str; 5] = [".png", ".jpg", ".jpeg", ".webp", ".gif"];
const MPEG1_LAYER3_KBPS: [usize; 15] = [
    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];
const MPEG2_LAYER3_KBPS: [usize; 15] =
    [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
const MPEG1_RATES: [usize; 3] = [44100, 48000, 32000];

/// Builds Codex `turn/start` input items for text and local image/audio attachments.
/// If total validated audio bytes exceed `CODEX_AUDIO_MAX_BYTES`, all `localAudio` items
/// are dropped cleanly.
pub(super) fn build_turn_input(text: &str, attachments: &[PathBuf]) -> Vec<Value> {
    let mut items = Vec::new();
    if !text.is_empty() || attachments.is_empty() {
        items.push(json!({ "type": "text", "text": text, "text_elements": [] }));
    }
    let mut audio_bytes: u64 = 0;
    for path in attachments {
        let Some(ext) = lower_extension(path) else {
            continue;
        };
        if IMAGE_EXTENSIONS.contains(&ext.as_str()) {
            items.push(json!({ "type": "localImage", "path": path.to_string_lossy() }));
        } else if CODEX_AUDIO_EXTENSIONS.contains(&ext.as_str())
            && let Some(size) = validated_audio_bytes(path, &ext)
        {
            audio_bytes = audio_bytes.saturating_add(size);
            items.push(json!({ "type": "localAudio", "path": path.to_string_lossy() }));
        }
    }
    if audio_bytes > CODEX_AUDIO_MAX_BYTES {
        items.retain(|item| item.get("type").and_then(Value::as_str) != Some("localAudio"));
    }
    if items.is_empty() {
        items.push(json!({ "type": "text", "text": text, "text_elements": [] }));
    }
    items
}

/// Builds Codex `developerInstructions`, preserving `spec.context` and appending any
/// structured native historical replay items ahead of `connector_note`.
pub(super) fn developer_instructions(spec: &RunSpec, connector_note: &str) -> String {
    let mut parts = Vec::new();
    if !spec.context.is_empty() {
        parts.push(spec.context.clone());
    }
    let replay = spec.native_handoff_messages();
    if !replay.is_empty()
        && let Ok(encoded) = serde_json::to_string(&replay)
    {
        let safe = encoded.replace("</", r"<\/");
        parts.push(format!(
            "<orbyn_historical_replay>\n{safe}\n</orbyn_historical_replay>"
        ));
    }
    parts.push(connector_note.to_owned());
    parts.join("\n")
}

fn lower_extension(path: &Path) -> Option<String> {
    let ext = path.extension()?.to_str()?;
    Some(format!(".{}", ext.to_ascii_lowercase()))
}

fn validated_audio_bytes(path: &Path, ext: &str) -> Option<u64> {
    let mut file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    if size == 0 {
        return None;
    }
    let valid = match ext {
        ".m4a" => is_audio_mp4_reader(&mut file, size),
        ".mp3" => is_mp3_file(&mut file, size),
        _ => {
            let cap = if ext == ".webm" { 64 * 1024 } else { 2048 };
            let buf = read_at(&mut file, 0, cap)?;
            if buf.len() < 12 {
                return None;
            }
            match ext {
                ".wav" => is_wav(&buf, size),
                ".ogg" => is_ogg(&buf),
                ".webm" => is_audio_webm(&buf),
                _ => false,
            }
        }
    };
    valid.then_some(size)
}

fn read_at<R: Read + Seek>(reader: &mut R, pos: u64, limit: usize) -> Option<Vec<u8>> {
    reader.seek(SeekFrom::Start(pos)).ok()?;
    let mut buf = vec![0u8; limit];
    let mut total = 0;
    while total < limit {
        match reader.read(&mut buf[total..]) {
            Ok(0) => break,
            Ok(n) => total += n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
    buf.truncate(total);
    Some(buf)
}

pub(super) fn is_wav(bytes: &[u8], size: u64) -> bool {
    if size <= 44 || bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return false;
    }
    let length = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as u64;
    length == u32::MAX as u64 || length + 8 <= size
}

fn mpeg_frame_len(bytes: &[u8]) -> Option<usize> {
    let (&sync, &flags, &info) = (bytes.first()?, bytes.get(1)?, bytes.get(2)?);
    if sync != 0xff || (flags & 0xe0) != 0xe0 {
        return None;
    }
    let version = (flags >> 3) & 3;
    if version == 1 || ((flags >> 1) & 3) != 1 {
        return None;
    }
    let mpeg1 = version == 3;
    let table = if mpeg1 {
        &MPEG1_LAYER3_KBPS
    } else {
        &MPEG2_LAYER3_KBPS
    };
    let kbps = *table.get((info >> 4) as usize).filter(|&&k| k > 0)?;
    let base = *MPEG1_RATES.get(((info >> 2) & 3) as usize)?;
    let rate = if mpeg1 {
        base
    } else if version == 2 {
        base / 2
    } else {
        base / 4
    };
    let samples = if mpeg1 { 1152 } else { 576 };
    let len = (samples / 8) * kbps * 1000 / rate + ((info >> 1) & 1) as usize;
    (len <= bytes.len()).then_some(len)
}

fn id3v2_payload_start(header: &[u8]) -> Option<u64> {
    if header.len() < 10 || &header[0..3] != b"ID3" {
        return None;
    }
    let tag_size = ((header[6] as u64 & 0x7f) << 21)
        | ((header[7] as u64 & 0x7f) << 14)
        | ((header[8] as u64 & 0x7f) << 7)
        | (header[9] as u64 & 0x7f);
    let footer = if header[3] == 4 && (header[5] & 0x10) != 0 {
        10
    } else {
        0
    };
    Some(10 + tag_size + footer)
}

#[cfg(test)]
pub(super) fn is_mp3(bytes: &[u8]) -> bool {
    if bytes.len() < 4 {
        return false;
    }
    if let Some(start) = id3v2_payload_start(bytes) {
        return usize::try_from(start)
            .ok()
            .and_then(|offset| bytes.get(offset..))
            .is_some_and(|rest| mpeg_frame_len(rest).is_some());
    }
    mpeg_frame_len(bytes).is_some()
}

fn is_mp3_file(file: &mut File, size: u64) -> bool {
    let Some(header) = read_at(file, 0, 2048) else {
        return false;
    };
    if header.len() < 12 {
        return false;
    }
    if let Some(start) = id3v2_payload_start(&header) {
        if start >= size {
            return false;
        }
        return read_at(file, start, 2048).is_some_and(|frame| mpeg_frame_len(&frame).is_some());
    }
    mpeg_frame_len(&header).is_some()
}

pub(super) fn is_ogg(bytes: &[u8]) -> bool {
    if bytes.len() < 28 || &bytes[0..6] != b"OggS\x00\x02" {
        return false;
    }
    let packet = 27 + bytes[26] as usize;
    if packet == 27 || packet + 8 > bytes.len() || bytes[27] < 8 {
        return false;
    }
    let mut end = packet;
    for &seg in &bytes[27..packet] {
        end += seg as usize;
    }
    if end + 27 > bytes.len() || &bytes[end..end + 4] != b"OggS" || (bytes[end + 5] & 2) != 0 {
        return false;
    }
    let sig = &bytes[packet..packet + 8];
    sig == b"OpusHead"
        || sig.starts_with(b"\x01vorbis")
        || sig.starts_with(b"\x7fFLAC")
        || sig == b"Speex   "
}

#[cfg(test)]
pub(super) fn is_audio_mp4(bytes: &[u8]) -> bool {
    let size = bytes.len() as u64;
    let mut cursor = std::io::Cursor::new(bytes);
    is_audio_mp4_reader(&mut cursor, size)
}

fn is_audio_mp4_reader<R: Read + Seek>(reader: &mut R, size: u64) -> bool {
    let mut at: u64 = 0;
    let mut audio = false;
    let mut movie_end: Option<u64> = None;
    let mut window_start: u64 = 0;
    let mut chunk: Vec<u8> = Vec::new();
    for _ in 0..48 {
        let limit = movie_end.unwrap_or(size);
        if at >= limit {
            break;
        }
        let window_end = window_start + chunk.len() as u64;
        if at < window_start || (at + 20).min(limit) > window_end {
            let Some(next) = read_at(reader, at, 4096) else {
                return false;
            };
            if next.len() < 8 {
                return false;
            }
            chunk = next;
            window_start = at;
        }
        let bytes = &chunk[(at - window_start) as usize..];
        if bytes.len() < 8 {
            return false;
        }
        let length = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as u64;
        let box_type = &bytes[4..8];
        if length < 8 || at + length > limit || (at == 0 && box_type != b"ftyp") {
            return false;
        }
        if box_type == b"moov" {
            if movie_end.is_some() {
                return false;
            }
            movie_end = Some(at + length);
        }
        if movie_end.is_some() && box_type == b"hdlr" {
            if length < 20 || bytes.len() < 20 {
                return false;
            }
            let handler = &bytes[16..20];
            if handler == b"vide" {
                return false;
            }
            if handler == b"soun" {
                audio = true;
            }
        }
        at += if matches!(box_type, b"moov" | b"trak" | b"mdia") {
            8
        } else {
            length
        };
    }
    Some(at) == movie_end && audio
}

struct WebmElement {
    id: u32,
    start: usize,
    end: Option<usize>,
}

fn webm_element(bytes: &[u8], at: usize) -> Option<WebmElement> {
    let first = *bytes.get(at)?;
    let id_len = first.leading_zeros() as usize + 1;
    let size_at = at + id_len;
    let size_first = *bytes.get(size_at)?;
    let size_len = size_first.leading_zeros() as usize + 1;
    let start = size_at + size_len;
    if id_len > 4 || size_len > 8 || start > bytes.len() {
        return None;
    }
    let mut id: u32 = 0;
    for &b in &bytes[at..size_at] {
        id = (id << 8) | b as u32;
    }
    let mask = (0xffu16 >> size_len) as u8;
    let mut size: u64 = (size_first & mask) as u64;
    for &b in &bytes[size_at + 1..start] {
        size = (size << 8) | b as u64;
    }
    let unknown_marker = (1u64 << (7 * size_len)) - 1;
    let end = if size == unknown_marker {
        None
    } else {
        Some(start.checked_add(usize::try_from(size).ok()?)?)
    };
    Some(WebmElement { id, start, end })
}

pub(super) fn is_audio_webm(bytes: &[u8]) -> bool {
    let Some(header) = webm_element(bytes, 0) else {
        return false;
    };
    let Some(header_end) = header.end else {
        return false;
    };
    if header.id != 0x1a45dfa3
        || header_end > bytes.len()
        || !bytes[header.start..header_end]
            .windows(4)
            .any(|w| w == b"webm")
    {
        return false;
    }
    let Some(segment) = webm_element(bytes, header_end) else {
        return false;
    };
    if segment.id != 0x18538067 {
        return false;
    }
    let seg_limit = segment.end.unwrap_or(bytes.len());
    let mut at = segment.start;
    while at < seg_limit {
        let Some(element) = webm_element(bytes, at) else {
            return false;
        };
        let Some(elem_end) = element.end else {
            return false;
        };
        if elem_end > bytes.len() || elem_end > seg_limit {
            return false;
        }
        at = elem_end;
        if element.id != 0x1654ae6b {
            continue;
        }
        let mut audio = false;
        let mut pos = element.start;
        while pos < elem_end {
            let Some(field) = webm_element(bytes, pos) else {
                return false;
            };
            let Some(field_end) = field.end else {
                return false;
            };
            if field_end > elem_end {
                return false;
            }
            pos = if field.id == 0xae {
                field.start
            } else {
                field_end
            };
            if field.id == 0x83 {
                let width = field_end - field.start;
                if !(1..=4).contains(&width) {
                    return false;
                }
                let mut track_type: u32 = 0;
                for &b in &bytes[field.start..field_end] {
                    track_type = (track_type << 8) | b as u32;
                }
                if track_type != 2 {
                    return false;
                }
                audio = true;
            }
        }
        return audio;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn be_box(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let len = (8 + payload.len()) as u32;
        let mut out = len.to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    fn ebml_vint_size(len: usize) -> Vec<u8> {
        if len < 0x7f {
            vec![0x80 | len as u8]
        } else {
            vec![0x40 | ((len >> 8) as u8), (len & 0xff) as u8]
        }
    }

    fn ebml_elem(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend(ebml_vint_size(body.len()));
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn validates_wav_mp3_ogg_m4a_and_webm_containers() {
        let mut wav = vec![0u8; 64];
        wav[0..4].copy_from_slice(b"RIFF");
        wav[4..8].copy_from_slice(&56u32.to_le_bytes());
        wav[8..12].copy_from_slice(b"WAVE");
        assert!(is_wav(&wav, 64));
        assert!(!is_wav(&wav, 40));

        // MPEG-1 Layer III 128kbps 44.1kHz -> frame length 417 bytes.
        let mut mp3 = vec![0u8; 417];
        mp3[0..3].copy_from_slice(&[0xff, 0xfb, 0x90]);
        assert!(is_mp3(&mp3));

        // ID3v2.4 with 10-byte footer + 2-byte tag body + valid frame.
        let mut id3 = vec![b'I', b'D', b'3', 4, 0, 0x10, 0, 0, 0, 2];
        id3.extend_from_slice(&[0, 0]);
        id3.extend_from_slice(&[0; 10]); // footer
        id3.extend_from_slice(&mp3);
        assert!(is_mp3(&id3));

        // Ogg Opus with non-BOS continuation page.
        let mut ogg = vec![0u8; 80];
        ogg[0..6].copy_from_slice(b"OggS\x00\x02");
        ogg[26] = 1;
        ogg[27] = 8;
        ogg[28..36].copy_from_slice(b"OpusHead");
        ogg[36..40].copy_from_slice(b"OggS");
        assert!(is_ogg(&ogg));
        ogg[41] = 0x02; // second BOS page rejected
        assert!(!is_ogg(&ogg));

        // MP4 audio-only vs video track.
        let ftyp = be_box(b"ftyp", b"M4A \x00\x00\x00\x00");
        let hdlr_soun = be_box(b"hdlr", &[&[0u8; 8][..], b"soun", &[0u8; 4][..]].concat());
        let hdlr_vide = be_box(b"hdlr", &[&[0u8; 8][..], b"vide", &[0u8; 4][..]].concat());
        let mut m4a = ftyp.clone();
        m4a.extend(be_box(
            b"moov",
            &be_box(b"trak", &be_box(b"mdia", &hdlr_soun)),
        ));
        assert!(is_audio_mp4(&m4a));
        let mut mp4_vid = ftyp;
        mp4_vid.extend(be_box(
            b"moov",
            &be_box(b"trak", &be_box(b"mdia", &hdlr_vide)),
        ));
        assert!(!is_audio_mp4(&mp4_vid));

        // WebM audio-only vs video track.
        let header = ebml_elem(
            &[0x1a, 0x45, 0xdf, 0xa3],
            &ebml_elem(&[0x42, 0x82], b"webm"),
        );
        let track_audio = ebml_elem(&[0xae], &ebml_elem(&[0x83], &[2]));
        let tracks_audio = ebml_elem(&[0x16, 0x54, 0xae, 0x6b], &track_audio);
        let seg_audio = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &tracks_audio);
        assert!(is_audio_webm(&[header.clone(), seg_audio].concat()));

        let track_video = ebml_elem(&[0xae], &ebml_elem(&[0x83], &[1]));
        let tracks_video = ebml_elem(&[0x16, 0x54, 0xae, 0x6b], &track_video);
        let seg_video = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &tracks_video);
        assert!(!is_audio_webm(&[header, seg_video].concat()));
    }

    #[test]
    fn build_turn_input_handles_images_audio_and_50mib_budget() {
        let dir = crate::testing::TempDir::new();
        let img = dir.path().join("shot.PNG");
        std::fs::write(&img, b"png").unwrap();

        let wav = dir.path().join("clip.wav");
        let mut bytes = vec![0u8; 64];
        bytes[0..4].copy_from_slice(b"RIFF");
        bytes[4..8].copy_from_slice(&56u32.to_le_bytes());
        bytes[8..12].copy_from_slice(b"WAVE");
        std::fs::write(&wav, &bytes).unwrap();

        let bad_wav = dir.path().join("fake.wav");
        std::fs::write(&bad_wav, b"not a wav file at all").unwrap();

        let items = build_turn_input("hi", &[img.clone(), wav.clone(), bad_wav]);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["type"], "text");
        assert_eq!(items[1]["type"], "localImage");
        assert_eq!(items[2]["type"], "localAudio");

        // Exceeding 50 MiB drops all localAudio items cleanly.
        let huge = dir.path().join("huge.wav");
        let file = File::create(&huge).unwrap();
        let huge_len = CODEX_AUDIO_MAX_BYTES + 1;
        file.set_len(huge_len).unwrap();
        drop(file);
        let mut f = std::fs::OpenOptions::new().write(true).open(&huge).unwrap();
        use std::io::Write;
        f.write_all(b"RIFF\xff\xff\xff\xffWAVE").unwrap();
        drop(f);

        let dropped = build_turn_input("hi", &[img, wav, huge]);
        assert_eq!(dropped.len(), 2);
        assert!(dropped.iter().all(|item| item["type"] != "localAudio"));
    }
}
