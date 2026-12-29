//! Media metadata reading with no external dependencies.
//!
//! Supported: MP3 (ID3v2 / ID3v1 + MPEG frame headers for duration),
//! FLAC (STREAMINFO + every VORBIS_COMMENT + PICTURE), MP4/M4A/MOV
//! (mvhd + every ilst item), WAV (fmt/data chunks).

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use eframe::egui::{self, RichText};

#[derive(Default, Clone, Debug)]
pub struct MediaInfo {
    pub format: String,
    /// Every metadata item in file order, possibly duplicates ("Disc total" twice).
    pub fields: Vec<(String, String)>,
    pub duration_secs: Option<u64>,
    pub bitrate_kbps: Option<u64>,
    pub sample_rate: Option<u64>,
    /// Bytes of audio payload (excluding tags), when known.
    pub data_bytes: Option<u64>,
    pub size: u64,
}

impl MediaInfo {
    fn add(&mut self, name: &str, value: String) {
        self.fields.push((name.to_string(), value));
    }
}

/// File extensions that should open in the media comparison view.
pub fn is_media(path: &Path) -> bool {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()) {
        Some(ext) => matches!(
            ext.as_str(),
            "mp3" | "flac" | "m4a" | "m4b" | "mp4" | "mov" | "wav" | "aif" | "aiff"
        ),
        None => false,
    }
}

pub fn read(path: &Path) -> Option<MediaInfo> {
    let size = std::fs::metadata(path).ok()?.len();
    let mut f = File::open(path).ok()?;
    let mut head = [0u8; 16];
    f.read_exact(&mut head).ok()?;
    if &head[0..3] == b"ID3" {
        return read_id3v2(path, &head, size);
    }
    if &head[0..4] == b"fLaC" {
        return read_flac(&mut f, size);
    }
    if &head[4..8] == b"ftyp" || &head[4..8] == b"moov" || &head[4..8] == b"wide" {
        return read_mp4(&mut f, 0, size);
    }
    if &head[0..4] == b"RIFF" && &head[8..12] == b"WAVE" {
        return read_wav(&mut f, size);
    }
    // Raw MPEG audio without an ID3v2 header (or with only an ID3v1 tail).
    let mut info = MediaInfo { format: "MP3".into(), size, ..Default::default() };
    read_id3v1(&mut f, size, &mut info);
    let (bitrate, duration, sample_rate) = mp3_duration(&mut f, 0, size)?;
    info.duration_secs = Some(duration);
    info.bitrate_kbps = Some(bitrate);
    info.sample_rate = Some(sample_rate);
    Some(info)
}

fn syncsafe(b: &[u8]) -> u32 {
    ((b[0] as u32) << 21) | ((b[1] as u32) << 14) | ((b[2] as u32) << 7) | (b[3] as u32)
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn be64(b: &[u8]) -> u64 {
    u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

fn le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

/// Decode an ID3 text payload: first byte is the encoding.
fn decode_text(data: &[u8]) -> Option<String> {
    if data.is_empty() {
        return None;
    }
    let body = &data[1..];
    let s = match data[0] {
        0 => body
            .iter()
            .take_while(|&&c| c != 0)
            .map(|&c| c as char)
            .collect::<String>(),
        1 => {
            // UTF-16 with BOM
            let (little_endian, body) = if body.len() >= 2 && body[0] == 0xFF && body[1] == 0xFE {
                (true, &body[2..])
            } else if body.len() >= 2 && body[0] == 0xFE && body[1] == 0xFF {
                (false, &body[2..])
            } else {
                (true, body)
            };
            let units: Vec<u16> = body
                .chunks_exact(2)
                .take_while(|c| !(c[0] == 0 && c[1] == 0))
                .map(|c| {
                    if little_endian {
                        u16::from_le_bytes([c[0], c[1]])
                    } else {
                        u16::from_be_bytes([c[0], c[1]])
                    }
                })
                .collect();
            String::from_utf16_lossy(&units)
        }
        2 => {
            let units: Vec<u16> = body
                .chunks_exact(2)
                .take_while(|c| !(c[0] == 0 && c[1] == 0))
                .map(|c| u16::from_be_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        _ => {
            String::from_utf8_lossy(&body[..body.iter().position(|&c| c == 0).unwrap_or(body.len())])
                .into_owned()
        }
    };
    let s = s.trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(s)
    }
}

/// Human-readable names for common tag keys (Beyond Compare style).
fn pretty_tag(id: &str) -> Option<&'static str> {
    Some(match id {
        "TIT2" | "TT2" => "Title",
        "TPE1" | "TP1" => "Artist",
        "TALB" | "TAL" => "Album",
        "TCON" | "TCO" => "Genre",
        "TRCK" | "TRK" => "Track number",
        "TPOS" | "TPA" => "Disc number",
        "TPE2" | "TP2" => "Album artist",
        "TBPM" => "Beats per minute",
        "TCOM" => "Composer",
        "TCOP" => "Copyright",
        "TENC" | "TEN" => "Encoder",
        "TSRC" => "ISRC",
        "TPUB" => "Publisher",
        "TDRC" => "Recording date",
        "TYER" | "TYE" => "Recording year",
        "TDAT" | "TRD" => "Recording date",
        "TORY" => "Original release year",
        "TDOR" => "Original release date",
        "TLAN" => "Language",
        "TIT3" | "TT3" => "Subtitle",
        "USLT" | "ULT" => "Lyrics",
        "TKEY" => "Initial key",
        "TMED" => "Media type",
        _ => return None,
    })
}

fn add_text_field(info: &mut MediaInfo, id: &str, txxx_desc: Option<&str>, value: String) {
    let name = match (id, txxx_desc) {
        ("TXXX", Some(desc)) => format!("Other ({desc})"),
        _ => pretty_tag(id).unwrap_or(id).to_string(),
    };
    info.add(&name, value);
}

fn read_id3v2(path: &Path, head: &[u8; 16], size: u64) -> Option<MediaInfo> {
    let ver = head[3];
    let flags = head[5];
    let tag_size = syncsafe(&head[6..10]) as usize;
    let mut info = MediaInfo {
        format: "MP3".into(),
        size,
        ..Default::default()
    };

    let mut f = File::open(path).ok()?;
    f.seek(SeekFrom::Start(10)).ok()?;
    if flags & 0x40 != 0 {
        // Extended header: skip via its own size field.
        let mut eh = [0u8; 4];
        f.read_exact(&mut eh).ok()?;
        let eh_size = if ver >= 4 { syncsafe(&eh) } else { be32(&eh) } as i64;
        f.seek(SeekFrom::Current(eh_size)).ok()?;
    }
    let mut data = vec![0u8; tag_size];
    f.read_exact(&mut data).ok()?;

    let mut pos = 0usize;
    while pos < data.len() {
        if ver >= 3 {
            if pos + 10 > data.len() || data[pos] == 0 {
                break;
            }
            let id = String::from_utf8_lossy(&data[pos..pos + 4]).into_owned();
            let frame_size = if ver >= 4 {
                syncsafe(&data[pos + 4..pos + 8]) as usize
            } else {
                be32(&data[pos + 4..pos + 8]) as usize
            };
            if frame_size == 0 || pos + 10 + frame_size > data.len() {
                break;
            }
            let body = &data[pos + 10..pos + 10 + frame_size];
            if id == "APIC" || id == "PIC" {
                if let Some(pic) = describe_picture(body) {
                    info.add(&pic.0, pic.1);
                }
            } else if let Some(v) = decode_text(body) {
                add_text_field(&mut info, &id, None, v);
            }
            pos += 10 + frame_size;
        } else {
            // ID3v2.2: 3-char ids, 3-byte sizes, 6-byte header.
            if pos + 6 > data.len() || data[pos] == 0 {
                break;
            }
            let id = String::from_utf8_lossy(&data[pos..pos + 3]).into_owned();
            let frame_size = ((data[pos + 3] as usize) << 16)
                | ((data[pos + 4] as usize) << 8)
                | (data[pos + 5] as usize);
            if frame_size == 0 || pos + 6 + frame_size > data.len() {
                break;
            }
            let body = &data[pos + 6..pos + 6 + frame_size];
            if id == "PIC" {
                if let Some(pic) = describe_picture(body) {
                    info.add(&pic.0, pic.1);
                }
            } else if let Some(v) = decode_text(body) {
                add_text_field(&mut info, &id, None, v);
            }
            pos += 6 + frame_size;
        }
    }

    // Duration from the first MPEG frame; audio starts after the tag.
    let audio_start = 10 + tag_size as u64;
    let mut audio_end = size;
    let mut tail = [0u8; 128];
    if size >= 128 {
        f.seek(SeekFrom::End(-128)).ok()?;
        if f.read_exact(&mut tail).ok().is_some() && &tail[0..3] == b"TAG" {
            read_id3v1_fields(&tail, &mut info);
            audio_end -= 128;
        }
    }
    info.data_bytes = audio_end.checked_sub(audio_start);
    if let Some((bitrate, duration, sample_rate)) = mp3_duration(&mut f, audio_start, audio_end) {
        info.duration_secs = Some(duration);
        info.bitrate_kbps = Some(bitrate);
        info.sample_rate = Some(sample_rate);
    }
    Some(info)
}

fn read_id3v1_fields(tail: &[u8; 128], info: &mut MediaInfo) {
    let trim = |b: &[u8]| -> Option<String> {
        let s = String::from_utf8_lossy(b)
            .trim_matches(|c: char| c == '\0' || c.is_whitespace())
            .to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    };
    if info.fields.iter().all(|(k, _)| k != "Title") {
        if let Some(v) = trim(&tail[3..33]) {
            info.add("Title", v);
        }
    }
    if info.fields.iter().all(|(k, _)| k != "Artist") {
        if let Some(v) = trim(&tail[33..63]) {
            info.add("Artist", v);
        }
    }
    if info.fields.iter().all(|(k, _)| k != "Album") {
        if let Some(v) = trim(&tail[63..93]) {
            info.add("Album", v);
        }
    }
    if info.fields.iter().all(|(k, _)| k != "Recording year") {
        if let Some(v) = trim(&tail[93..97]) {
            info.add("Recording year", v);
        }
    }
    if info.fields.iter().all(|(k, _)| k != "Track number") && tail[125] == 0 && tail[126] != 0 {
        info.add("Track number", tail[126].to_string());
    }
}

fn read_id3v1(f: &mut File, size: u64, info: &mut MediaInfo) {
    if size < 128 {
        return;
    }
    let mut tail = [0u8; 128];
    if f.seek(SeekFrom::End(-128)).ok().is_none() {
        return;
    }
    if f.read_exact(&mut tail).ok().is_none() {
        return;
    }
    if &tail[0..3] == b"TAG" {
        read_id3v1_fields(&tail, info);
    }
}

/// Summarise an APIC/PIC picture frame: "(desc, mime) N bytes".
fn describe_picture(body: &[u8]) -> Option<(String, String)> {
    if body.is_empty() {
        return None;
    }
    let enc = body[0];
    let mut pos = 1usize;
    let mime;
    if &body[0..1] == b"\x00" || body.len() > 1 {
        // APIC: mime is a NUL-terminated latin-1 string.
        let end = body[pos..].iter().position(|&c| c == 0)? + pos;
        mime = String::from_utf8_lossy(&body[pos..end]).into_owned();
        pos = end + 1;
    } else {
        return None;
    }
    // Picture type (1 byte), description (encoded, NUL-terminated).
    if pos + 1 > body.len() {
        return None;
    }
    pos += 1;
    let desc = if enc == 1 || enc == 2 {
        let mut units = Vec::new();
        while pos + 2 <= body.len() {
            let u = u16::from_be_bytes([body[pos], body[pos + 1]]);
            pos += 2;
            if u == 0 {
                break;
            }
            units.push(u);
        }
        String::from_utf16_lossy(&units)
    } else {
        let end = body[pos..].iter().position(|&c| c == 0).map(|p| p + pos).unwrap_or(body.len());
        let d = String::from_utf8_lossy(&body[pos..end]).into_owned();
        pos = end + 1;
        d
    };
    Some((
        format!("Picture ({})", if desc.is_empty() { &mime } else { &desc }),
        format!("({}, {}) {} bytes", desc, mime, body.len().saturating_sub(pos)),
    ))
}

const MPEG1_L3_BITRATES: [u64; 15] = [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320];
const MPEG2_L3_BITRATES: [u64; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];

/// Estimate MP3 duration from the first frame header (and Xing/Info frame count).
/// Returns (kbps, seconds, sample rate).
fn mp3_duration(f: &mut File, start: u64, end: u64) -> Option<(u64, u64, u64)> {
    if end <= start {
        return None;
    }
    let window = 64 * 1024;
    let len = window.min((end - start) as usize);
    f.seek(SeekFrom::Start(start)).ok()?;
    let mut buf = vec![0u8; len];
    let got = f.read(&mut buf).ok().unwrap_or(0);
    let mut i = 0usize;
    while i + 4 <= got {
        if buf[i] == 0xFF && buf[i + 1] & 0xE0 == 0xE0 {
            let version_bits = (buf[i + 1] >> 3) & 0x03; // 0=MPEG2.5, 3=MPEG1
            let layer_bits = (buf[i + 1] >> 1) & 0x03; // 1 = Layer III
            let bitrate_idx = (buf[i + 2] >> 4) & 0x0F;
            let sr_idx = (buf[i + 2] >> 2) & 0x03;
            if version_bits == 1 || layer_bits != 1 || bitrate_idx == 0 || bitrate_idx == 15 || sr_idx == 3 {
                i += 1;
                continue;
            }
            let mpeg1 = version_bits == 3;
            let table = if mpeg1 { &MPEG1_L3_BITRATES } else { &MPEG2_L3_BITRATES };
            let bitrate = table[bitrate_idx as usize] * 1000;
            let sample_rate = match version_bits {
                3 => [44_100, 48_000, 32_000][sr_idx as usize],
                2 => [22_050, 24_000, 16_000][sr_idx as usize],
                _ => [11_025, 12_000, 8_000][sr_idx as usize],
            };
            let samples: usize = if mpeg1 { 1152 } else { 576 };
            // Xing/Info frame carries the total frame count for VBR files.
            let payload = &buf[i + 4..got.min(i + 4 + 200)];
            let frames = payload
                .windows(4)
                .position(|w| w == b"Xing" || w == b"Info")
                .and_then(|p| payload.get(p + 4..p + 12))
                .filter(|fr| be32(&fr[0..4]) != 0)
                .map(|fr| be32(&fr[4..8]) as u64);
            let duration = match frames {
                Some(n) => n * samples as u64 / sample_rate as u64,
                None => {
                    let audio = end - start - i as u64;
                    audio * 8 / bitrate.max(1)
                }
            };
            return Some((bitrate / 1000, duration, sample_rate as u64));
        }
        i += 1;
    }
    None
}

fn read_flac(f: &mut File, size: u64) -> Option<MediaInfo> {
    let mut info = MediaInfo { format: "FLAC".into(), size, ..Default::default() };
    let mut tag_bytes = 4u64;
    f.seek(SeekFrom::Start(4)).ok()?;
    loop {
        let mut h = [0u8; 4];
        if f.read_exact(&mut h).ok().is_none() {
            break;
        }
        tag_bytes += 4;
        let last = h[0] & 0x80 != 0;
        let block_type = h[0] & 0x7F;
        let block_len = ((h[1] as usize) << 16) | ((h[2] as usize) << 8) | (h[3] as usize);
        tag_bytes += block_len as u64;
        if block_type == 0 {
            // STREAMINFO
            let mut b = vec![0u8; block_len];
            if f.read_exact(&mut b).ok().is_none() || b.len() < 18 {
                break;
            }
            let sample_rate = ((b[10] as u32) << 12) | ((b[11] as u32) << 4) | ((b[12] as u32) >> 4);
            let total = (((b[13] as u64) & 0x0F) << 32)
                | ((b[14] as u64) << 24)
                | ((b[15] as u64) << 16)
                | ((b[16] as u64) << 8)
                | (b[17] as u64);
            if sample_rate > 0 {
                info.sample_rate = Some(sample_rate as u64);
            }
            if sample_rate > 0 && total > 0 {
                info.duration_secs = Some(total / sample_rate as u64);
            }
        } else if block_type == 3 {
            // PICTURE
            let mut b = vec![0u8; block_len];
            if f.read_exact(&mut b).ok().is_none() {
                break;
            }
            let mut p = 4usize; // picture type
            let mime_len = b.get(p..p + 4).map(|x| le32(x) as usize)?;
            p += 4;
            let mime = String::from_utf8_lossy(b.get(p..p + mime_len)?).into_owned();
            p += mime_len;
            let desc_len = b.get(p..p + 4).map(|x| le32(x) as usize)?;
            p += 4;
            let desc = String::from_utf8_lossy(b.get(p..p + desc_len)?).into_owned();
            p += desc_len;
            let width = b.get(p..p + 4).map(|x| le32(x)).unwrap_or(0);
            let height = b.get(p + 4..p + 8).map(|x| le32(x)).unwrap_or(0);
            p += 16;
            let data_len = b.get(p..p + 4).map(|x| le32(x) as usize).unwrap_or(0);
            let label = if desc.is_empty() { mime.clone() } else { desc.clone() };
            info.add(
                &format!("Picture ({label})"),
                format!("({}, {}) {}x{}, {} bytes", desc, mime, width, height, data_len),
            );
        } else if block_type == 4 {
            // VORBIS_COMMENT
            let mut b = vec![0u8; block_len];
            if f.read_exact(&mut b).ok().is_none() {
                break;
            }
            let mut pos = 0usize;
            let vendor_len = b.get(pos..pos + 4).map(|x| le32(x) as usize)?;
            pos += 4 + vendor_len;
            let count = b.get(pos..pos + 4).map(|x| le32(x) as usize)?;
            pos += 4;
            for _ in 0..count {
                let clen = b.get(pos..pos + 4).map(|x| le32(x) as usize)?;
                pos += 4;
                if pos + clen > b.len() {
                    break;
                }
                let kv = String::from_utf8_lossy(&b[pos..pos + clen]).into_owned();
                pos += clen;
                if let Some((key, value)) = kv.split_once('=') {
                    let value = value.trim().to_string();
                    if value.is_empty() {
                        continue;
                    }
                    let name = match key.to_ascii_uppercase().as_str() {
                        "TITLE" => "Title",
                        "ARTIST" => "Artist",
                        "ALBUM" => "Album",
                        "GENRE" => "Genre",
                        "TRACKNUMBER" => "Track number",
                        "TRACKTOTAL" | "TOTALTRACKS" => "Track total",
                        "DISCNUMBER" => "Disc number",
                        "DISCTOTAL" | "TOTALDISCS" => "Disc total",
                        "DATE" => "Recording date",
                        "ORIGINALDATE" => "Original release date",
                        "YEAR" => "Recording year",
                        "ALBUMARTIST" => "Album artist",
                        "BPM" => "Beats per minute",
                        "COMPOSER" => "Composer",
                        "COPYRIGHT" => "Copyright",
                        "ENCODER" | "ENCODEDBY" => "Encoder",
                        "ISRC" => "ISRC",
                        "LYRICIST" => "Lyricist",
                        "LYRICS" => "Lyrics",
                        "REPLAYGAIN_ALBUM_GAIN" => "Other (REPLAYGAIN_ALBUM_GAIN)",
                        "REPLAYGAIN_ALBUM_PEAK" => "Other (REPLAYGAIN_ALBUM_PEAK)",
                        "REPLAYGAIN_TRACK_GAIN" => "Other (REPLAYGAIN_TRACK_GAIN)",
                        "REPLAYGAIN_TRACK_PEAK" => "Other (REPLAYGAIN_TRACK_PEAK)",
                        other => {
                            if other.starts_with("REPLAYGAIN") || other.starts_with("MUSICBRAINZ") {
                                // e.g. MUSICBRAINZ_ALBUMARTISTID -> Other (…)
                                let label = other
                                    .trim_start_matches("REPLAYGAIN_")
                                    .trim_start_matches("MUSICBRAINZ_")
                                    .to_string();
                                if other.starts_with("MUSICBRAINZ_") {
                                    info.add(&format!("Other (MUSICBRAINZ_{label})"), value);
                                    continue;
                                }
                                info.add(&format!("Other ({label})"), value);
                                continue;
                            }
                            info.add(&format!("Other ({key})"), value);
                            continue;
                        }
                    };
                    info.add(name, value);
                }
            }
        } else {
            f.seek(SeekFrom::Current(block_len as i64)).ok()?;
        }
        if last {
            break;
        }
    }
    info.data_bytes = size.checked_sub(tag_bytes);
    if let Some(d) = info.duration_secs {
        if d > 0 {
            info.bitrate_kbps = Some(size * 8 / d / 1000);
        }
    }
    Some(info)
}

fn read_wav(f: &mut File, size: u64) -> Option<MediaInfo> {
    let mut info = MediaInfo { format: "WAV".into(), size, ..Default::default() };
    f.seek(SeekFrom::Start(12)).ok()?;
    let mut byte_rate = 0u32;
    let mut sample_rate = 0u32;
    let mut data_len = 0u64;
    loop {
        let mut h = [0u8; 8];
        if f.read_exact(&mut h).ok().is_none() {
            break;
        }
        let chunk_len = le32(&h[4..8]) as u64;
        if &h[0..4] == b"fmt " && chunk_len >= 16 {
            let mut b = vec![0u8; chunk_len as usize];
            if f.read_exact(&mut b).ok().is_none() {
                break;
            }
            sample_rate = le32(&b[4..8]);
            byte_rate = le32(&b[8..12]);
        } else if &h[0..4] == b"data" {
            data_len = chunk_len;
            break;
        } else if f.seek(SeekFrom::Current(chunk_len as i64)).is_err() {
            break;
        }
        if chunk_len % 2 == 1 {
            let _ = f.seek(SeekFrom::Current(1));
        }
    }
    info.sample_rate = if sample_rate > 0 { Some(sample_rate as u64) } else { None };
    info.data_bytes = if data_len > 0 { Some(data_len) } else { None };
    if byte_rate > 0 && data_len > 0 {
        info.duration_secs = Some(data_len / byte_rate as u64);
        info.bitrate_kbps = Some(byte_rate as u64 * 8 / 1000);
    }
    Some(info)
}

/// Walk MP4/MOV atoms. `meta` atoms carry a 4-byte version/flags payload
/// before their children.
fn read_mp4(f: &mut File, base: u64, base_end: u64) -> Option<MediaInfo> {
    let mut info = MediaInfo { format: "MP4".into(), size: base_end, ..Default::default() };
    read_mp4_atoms(f, base, base_end, &mut info);
    if let Some(d) = info.duration_secs {
        if d > 0 {
            info.bitrate_kbps = Some(info.size * 8 / d / 1000);
        }
    }
    Some(info)
}

fn read_mp4_atoms(f: &mut File, base: u64, base_end: u64, info: &mut MediaInfo) -> Option<()> {
    let mut pos = base;
    while pos + 8 <= base_end {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 8];
        if f.read_exact(&mut h).ok().is_none() {
            break;
        }
        let mut atom_len = be32(&h[0..4]) as u64;
        let atom_type: [u8; 4] = h[4..8].try_into().ok()?;
        let header_len = 8u64;
        if atom_len == 1 {
            let mut e = [0u8; 8];
            if f.read_exact(&mut e).ok().is_none() {
                break;
            }
            atom_len = be64(&e);
        } else if atom_len == 0 {
            atom_len = base_end - pos;
        }
        if atom_len < header_len {
            break;
        }
        let payload = pos + header_len;
        let next = pos + atom_len.max(header_len);

        match &atom_type {
            b"moov" | b"udta" => {
                read_mp4_atoms(f, payload, payload + atom_len - header_len, info);
            }
            b"meta" => {
                // full atom: skip 4 bytes of version/flags
                read_mp4_atoms(f, payload + 4, payload + atom_len - header_len, info);
            }
            b"mvhd" => {
                let mut b = vec![0u8; (atom_len - header_len).min(64) as usize];
                if f.read_exact(&mut b).ok().is_some() && !b.is_empty() {
                    let (timescale, duration) = if b[0] == 1 {
                        (be32(&b[20..24]), be64(&b[24..32]))
                    } else {
                        (be32(&b[12..16]), be32(&b[16..20]) as u64)
                    };
                    if timescale > 0 {
                        info.duration_secs = Some(duration / timescale as u64);
                    }
                }
            }
            b"ilst" => {
                read_ilst(f, payload, payload + atom_len - header_len, info);
            }
            _ => {}
        }
        pos = next;
    }
    Some(())
}

fn ilst_name(t: &[u8; 4]) -> String {
    match t {
        t if t == b"\xA9nam" => "Title".to_string(),
        t if t == b"\xA9ART" => "Artist".to_string(),
        t if t == b"\xA9alb" => "Album".to_string(),
        t if t == b"\xA9day" => "Recording date".to_string(),
        t if t == b"trkn" => "Track number".to_string(),
        t if t == b"disk" => "Disc number".to_string(),
        t if t == b"aART" => "Album artist".to_string(),
        t if t == b"tmpo" => "Beats per minute".to_string(),
        t if t == b"\xA9wrt" => "Composer".to_string(),
        t if t == b"cprt" => "Copyright".to_string(),
        t if t == b"\xA9gen" || t == b"gnre" => "Genre".to_string(),
        t if t == b"covr" => "Picture".to_string(),
        t if t == &[0xA9, b't', b'o', b'o'] => "Encoder".to_string(),
        other => {
            let s = String::from_utf8_lossy(other);
            let s = s.replace('\u{A9}', "");
            format!("Other ({s})")
        }
    }
}

fn read_ilst(f: &mut File, base: u64, base_end: u64, info: &mut MediaInfo) -> Option<()> {
    let mut pos = base;
    while pos + 8 <= base_end {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut ih = [0u8; 8];
        if f.read_exact(&mut ih).ok().is_none() {
            break;
        }
        let ilen = be32(&ih[0..4]) as u64;
        let itype: [u8; 4] = ih[4..8].try_into().ok()?;
        if ilen < 16 || pos + ilen > base_end {
            break;
        }
        // 'data' sub-atom: size(4) 'data'(4) type flags(4) locale(4) value
        let mut datah = [0u8; 16];
        if f.read_exact(&mut datah).ok().is_some() && &datah[4..8] == b"data" {
            let dlen = be32(&datah[0..4]) as u64;
            let value_len = dlen.saturating_sub(16) as usize;
            let mut value = vec![0u8; value_len.min(4096)];
            if f.read_exact(&mut value).ok().is_some() {
                let name = ilst_name(&itype);
                match &itype {
                    t if t == b"trkn" || t == b"disk" => {
                        // 16-bit gap, index, total (optional)
                        if value.len() >= 4 {
                            let index = u16::from_be_bytes([value[2], value[3]]);
                            if value.len() >= 6 {
                                let total = u16::from_be_bytes([value[4], value[5]]);
                                info.add(&name, index.to_string());
                                if total > 0 {
                                    let total_name = if t == b"trkn" { "Track total" } else { "Disc total" };
                                    info.add(total_name, total.to_string());
                                }
                            } else {
                                info.add(&name, index.to_string());
                            }
                        }
                    }
                    t if t == b"covr" => {
                        info.add("Picture", format!("(image) {} bytes", value.len()));
                    }
                    _ => {
                        let text = String::from_utf8_lossy(&value).trim().to_string();
                        if !text.is_empty() {
                            info.add(&name, text);
                        }
                    }
                }
            }
        }
        pos += ilen;
    }
    Some(())
}

/// Side-by-side comparison of two files' media metadata.
pub struct MediaSession {
    pub left: MediaInfo,
    pub right: MediaInfo,
    pub lpath: PathBuf,
    pub rpath: PathBuf,
}

impl MediaSession {
    pub fn open(lp: &Path, rp: &Path) -> Result<Self, String> {
        let left = read(lp).ok_or_else(|| format!("Could not read media tags from {}", lp.display()))?;
        let right = read(rp).ok_or_else(|| format!("Could not read media tags from {}", rp.display()))?;
        Ok(MediaSession {
            left,
            right,
            lpath: lp.to_path_buf(),
            rpath: rp.to_path_buf(),
        })
    }

    pub fn view(&self, ui: &mut egui::Ui) {
        ui.heading("Media Compare");
        ui.columns(2, |cols| {
            cols[0].label(RichText::new(self.lpath.display().to_string()).weak());
            cols[1].label(RichText::new(self.rpath.display().to_string()).weak());
        });
        ui.add_space(8.0);

        // Merge field names preserving file order (left first, then right-only).
        let mut names: Vec<String> = Vec::new();
        for (k, _) in &self.left.fields {
            if !names.iter().any(|n| n == k) {
                names.push(k.clone());
            }
        }
        for (k, _) in &self.right.fields {
            if !names.iter().any(|n| n == k) {
                names.push(k.clone());
            }
        }
        let lookup = |info: &MediaInfo, key: &str| -> String {
            info.fields
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .unwrap_or_else(|| "—".to_string())
        };

        let mut diff_count = 0usize;
        let row = |ui: &mut egui::Ui, name: &str, l: String, r: String, out: &mut usize| {
            let diff = l != r;
            if diff {
                *out += 1;
            }
            let lc = if diff { crate::theme::red() } else { crate::theme::same() };
            ui.label(name);
            ui.label(RichText::new(l).color(lc));
            ui.label(RichText::new(r).color(lc));
            ui.end_row();
        };

        ui.strong("Metadata");
        egui::Grid::new("media-metadata")
            .striped(true)
            .min_col_width(150.0)
            .show(ui, |ui| {
                ui.strong("Name");
                ui.strong("Left");
                ui.strong("Right");
                ui.end_row();
                for name in &names {
                    let l = lookup(&self.left, name);
                    let r = lookup(&self.right, name);
                    row(ui, name, l, r, &mut diff_count);
                }
            });

        ui.add_space(8.0);
        ui.strong("Audio");
        egui::Grid::new("media-audio")
            .striped(true)
            .min_col_width(150.0)
            .show(ui, |ui| {
                ui.strong("Name");
                ui.strong("Left");
                ui.strong("Right");
                ui.end_row();
                let bytes = |m: &MediaInfo| m.data_bytes.map(|b| format!("{b} bytes")).unwrap_or_else(|| "—".into());
                let dur = |m: &MediaInfo| m.duration_secs.map(fmt_duration).unwrap_or_else(|| "—".into());
                let br = |m: &MediaInfo| m.bitrate_kbps.map(|b| format!("{b} kbps")).unwrap_or_else(|| "—".into());
                let sr = |m: &MediaInfo| m.sample_rate.map(|s| format!("{s} Hz")).unwrap_or_else(|| "—".into());
                row(ui, "Format", self.left.format.clone(), self.right.format.clone(), &mut diff_count);
                row(ui, "Data", bytes(&self.left), bytes(&self.right), &mut diff_count);
                row(ui, "Duration", dur(&self.left), dur(&self.right), &mut diff_count);
                row(ui, "Bitrate", br(&self.left), br(&self.right), &mut diff_count);
                row(ui, "Sample rate", sr(&self.left), sr(&self.right), &mut diff_count);
                row(ui, "Size", human_bytes(self.left.size), human_bytes(self.right.size), &mut diff_count);
            });

        ui.add_space(8.0);
        if diff_count == 0 {
            ui.colored_label(crate::theme::same(), "Metadata is identical.");
        } else {
            ui.label(format!("{diff_count} difference(s)."));
        }
    }
}

fn human_bytes(n: u64) -> String {
    if n < 1024 {
        format!("{n} B")
    } else if n < 1024 * 1024 {
        format!("{:.1} KB", n as f64 / 1024.0)
    } else {
        format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
    }
}

/// Format seconds as h:mm:ss or mm:ss.
pub fn fmt_duration(secs: u64) -> String {
    let (h, rem) = (secs / 3600, secs % 3600);
    let (m, s) = (rem % 3600 / 60, rem % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_files() {
        for p in [
            "/mnt/pool/Music/Music/Σtella/Adagio [2025]/01 - Σtella - Adagio.flac",
            "/mnt/pool/Music/Muuusic/SOVA/sovacusa_due north_resampled - maps.mp3",
            "/mnt/pool/Music/Emby Karaoke/Emby Karaoke/Fontaines D.C. - Six Shot Morning.m4a",
            "/mnt/pool/Music/Muuusic/SOVA/sovacusa_music 95bpm.wav",
            "/mnt/pool/Music/Broca/nineteenfortytwo.mp4",
        ] {
            if !Path::new(p).exists() {
                continue;
            }
            let m = read(Path::new(p));
            assert!(m.is_some(), "failed to parse {p}");
            let m = m.unwrap();
            eprintln!(
                "[{p}]\n  format={} dur={:?} kbps={:?} sr={:?} data={:?} fields={}",
                m.format,
                m.duration_secs.map(fmt_duration),
                m.bitrate_kbps,
                m.sample_rate,
                m.data_bytes,
                m.fields.len()
            );
            for (k, v) in m.fields.iter().take(5) {
                eprintln!("    {k} = {v}");
            }
        }
    }
}
