//! Minimal EBML/WebM demuxer for animated stickers and custom emoji.
//!
//! Reads WebM video tracks without requiring optional Matroska metadata such as
//! `MuxingApp`/`WritingApp`, and preserves `BlockAdditions` (`BlockAddId == 1`)
//! payloads so VP8/VP9 alpha planes can be decoded alongside color frames.

use std::io::Read;
use std::path::Path;

const ID_EBML: u32 = 0x1A45_DFA3;
const ID_SEGMENT: u32 = 0x1853_8067;
const ID_INFO: u32 = 0x1549_A966;
const ID_TIMESTAMP_SCALE: u32 = 0x002A_D7B1;
const ID_TRACKS: u32 = 0x1654_AE6B;
const ID_TRACK_ENTRY: u32 = 0xAE;
const ID_TRACK_NUMBER: u32 = 0xD7;
const ID_TRACK_TYPE: u32 = 0x83;
const ID_CODEC_ID: u32 = 0x86;
const ID_VIDEO: u32 = 0xE0;
const ID_ALPHA_MODE: u32 = 0x53C0;
const ID_CLUSTER: u32 = 0x1F43_B675;
const ID_CLUSTER_TIMESTAMP: u32 = 0xE7;
const ID_BLOCK_GROUP: u32 = 0xA0;
const ID_BLOCK: u32 = 0xA1;
const ID_SIMPLE_BLOCK: u32 = 0xA3;
const ID_BLOCK_ADDITIONS: u32 = 0x75A1;
const ID_BLOCK_MORE: u32 = 0xA6;
const ID_BLOCK_ADD_ID: u32 = 0xEE;
const ID_BLOCK_ADDITIONAL: u32 = 0xA5;

// Level-1 Segment children used to terminate an unknown-size Cluster.
const ID_SEEK_HEAD: u32 = 0x114D_9B74;
const ID_CUES: u32 = 0x1C53_BB6B;
const ID_ATTACHMENTS: u32 = 0x1941_A469;
const ID_CHAPTERS: u32 = 0x1043_A770;
const ID_TAGS: u32 = 0x1254_C367;

const TRACK_TYPE_VIDEO: u64 = 1;
const DEFAULT_TIMESTAMP_SCALE_NS: u64 = 1_000_000;
const MAX_WEBM_FILE_BYTES: u64 = 64 * 1024 * 1024;

/// Video track metadata extracted from a WebM container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct WebmVideoTrack {
    pub(super) track_number: u64,
    pub(super) codec_id: String,
    pub(super) alpha_mode: bool,
    pub(super) timestamp_scale_ns: u64,
}

/// One demuxed video frame packet, optionally paired with its alpha plane packet.
#[derive(Debug, Clone)]
pub(super) struct WebmBlock {
    pub(super) timestamp_ms: u64,
    pub(super) color: Vec<u8>,
    pub(super) alpha: Option<Vec<u8>>,
    pub(super) is_invisible: bool,
}

/// Parsed WebM video track and ordered video blocks.
pub(super) struct WebmContainer {
    pub(super) track: WebmVideoTrack,
    pub(super) blocks: Vec<WebmBlock>,
}

/// Reads and demuxes a WebM file from disk.
pub(super) fn parse_file(path: &Path) -> Result<WebmContainer, String> {
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("Failed to open a WebM animation: {e:?}"))?;
    let metadata = file
        .metadata()
        .map_err(|e| format!("Failed to stat a WebM animation: {e:?}"))?;
    if metadata.len() > MAX_WEBM_FILE_BYTES {
        return Err("Failed to demux a WebM animation: file exceeds size limit".to_owned());
    }

    let mut data = Vec::with_capacity(metadata.len() as usize);
    file.read_to_end(&mut data)
        .map_err(|e| format!("Failed to read a WebM animation: {e:?}"))?;

    parse_bytes(&data).map_err(|e| format!("Failed to demux a WebM animation: {e}"))
}

/// Demuxes a WebM byte buffer into its primary video track and packet sequence.
pub(super) fn parse_bytes(data: &[u8]) -> Result<WebmContainer, String> {
    let mut pos = 0;
    let (ebml_id, ebml_body, ebml_end) = read_element(data, pos, data.len())?;
    if ebml_id != ID_EBML {
        return Err("missing EBML header".to_owned());
    }
    let _ = ebml_body;
    pos = ebml_end;

    let mut seg_range = None;
    while pos < data.len() {
        let (id, body_start, body_end) = read_element(data, pos, data.len())?;
        if id == ID_SEGMENT {
            seg_range = Some((body_start, body_end));
            break;
        }
        pos = body_end;
    }

    let (seg_start, seg_end) = seg_range.ok_or_else(|| "missing Matroska Segment".to_owned())?;
    parse_segment(data, seg_start, seg_end)
}

fn parse_segment(data: &[u8], start: usize, end: usize) -> Result<WebmContainer, String> {
    let mut timestamp_scale_ns = DEFAULT_TIMESTAMP_SCALE_NS;
    let mut track: Option<WebmVideoTrack> = None;
    let mut blocks = Vec::new();

    let mut pos = start;
    while pos < end {
        let (id, body_start, mut body_end) = read_element_maybe_unknown(data, pos, end)?;
        match id {
            ID_INFO => {
                if let Some(scale) = parse_info(data, body_start, body_end)? {
                    timestamp_scale_ns = scale;
                }
            }
            ID_TRACKS => {
                if track.is_none() {
                    track = parse_tracks(data, body_start, body_end, timestamp_scale_ns)?;
                }
            }
            ID_CLUSTER => {
                let video_track = track
                    .as_ref()
                    .ok_or_else(|| "Cluster appeared before Tracks".to_owned())?;
                if body_end == end {
                    body_end = find_cluster_end(data, body_start, end)?;
                }
                parse_cluster(data, body_start, body_end, video_track, &mut blocks)?;
            }
            _ => {}
        }
        pos = body_end;
    }

    let mut track = track.ok_or_else(|| "WebM animation has no supported video track".to_owned())?;
    track.timestamp_scale_ns = timestamp_scale_ns;

    Ok(WebmContainer { track, blocks })
}

fn find_cluster_end(data: &[u8], start: usize, limit: usize) -> Result<usize, String> {
    let mut pos = start;
    while pos < limit {
        let (id, _) = read_element_id(data, pos, limit)?;
        if is_level1_segment_id(id) {
            return Ok(pos);
        }
        let (_, _, next_pos) = read_element(data, pos, limit)?;
        pos = next_pos;
    }
    Ok(limit)
}

fn is_level1_segment_id(id: u32) -> bool {
    matches!(
        id,
        ID_SEEK_HEAD | ID_INFO | ID_TRACKS | ID_CLUSTER | ID_CUES | ID_ATTACHMENTS | ID_CHAPTERS | ID_TAGS
    )
}

fn parse_info(data: &[u8], start: usize, end: usize) -> Result<Option<u64>, String> {
    let mut pos = start;
    let mut scale = None;
    while pos < end {
        let (id, body_start, body_end) = read_element(data, pos, end)?;
        if id == ID_TIMESTAMP_SCALE {
            let value = read_uint(&data[body_start..body_end])?;
            if value > 0 {
                scale = Some(value);
            }
        }
        pos = body_end;
    }
    Ok(scale)
}

fn parse_tracks(
    data: &[u8],
    start: usize,
    end: usize,
    timestamp_scale_ns: u64,
) -> Result<Option<WebmVideoTrack>, String> {
    let mut pos = start;
    while pos < end {
        let (id, body_start, body_end) = read_element(data, pos, end)?;
        if id == ID_TRACK_ENTRY {
            if let Some(track) = parse_track_entry(data, body_start, body_end, timestamp_scale_ns)? {
                return Ok(Some(track));
            }
        }
        pos = body_end;
    }
    Ok(None)
}

fn parse_track_entry(
    data: &[u8],
    start: usize,
    end: usize,
    timestamp_scale_ns: u64,
) -> Result<Option<WebmVideoTrack>, String> {
    let mut track_number = None;
    let mut track_type = None;
    let mut codec_id = None;
    let mut alpha_mode = false;

    let mut pos = start;
    while pos < end {
        let (id, body_start, body_end) = read_element(data, pos, end)?;
        match id {
            ID_TRACK_NUMBER => track_number = Some(read_uint(&data[body_start..body_end])?),
            ID_TRACK_TYPE => track_type = Some(read_uint(&data[body_start..body_end])?),
            ID_CODEC_ID => {
                codec_id = Some(String::from_utf8_lossy(&data[body_start..body_end]).into_owned());
            }
            ID_VIDEO => {
                alpha_mode = parse_video_settings(data, body_start, body_end)?;
            }
            _ => {}
        }
        pos = body_end;
    }

    if track_type != Some(TRACK_TYPE_VIDEO) {
        return Ok(None);
    }

    let (Some(track_number), Some(codec_id)) = (track_number, codec_id) else {
        return Ok(None);
    };

    Ok(Some(WebmVideoTrack {
        track_number,
        codec_id,
        alpha_mode,
        timestamp_scale_ns,
    }))
}

fn parse_video_settings(data: &[u8], start: usize, end: usize) -> Result<bool, String> {
    let mut alpha_mode = false;
    let mut pos = start;
    while pos < end {
        let (id, body_start, body_end) = read_element(data, pos, end)?;
        if id == ID_ALPHA_MODE {
            alpha_mode = read_uint(&data[body_start..body_end])? == 1;
        }
        pos = body_end;
    }
    Ok(alpha_mode)
}

fn parse_cluster(
    data: &[u8],
    start: usize,
    end: usize,
    track: &WebmVideoTrack,
    blocks: &mut Vec<WebmBlock>,
) -> Result<(), String> {
    let mut cluster_ts: u64 = 0;
    let mut pos = start;
    while pos < end {
        let (id, body_start, body_end) = read_element(data, pos, end)?;
        match id {
            ID_CLUSTER_TIMESTAMP => {
                cluster_ts = read_uint(&data[body_start..body_end])?;
            }
            ID_SIMPLE_BLOCK => {
                parse_block_frames(
                    &data[body_start..body_end],
                    cluster_ts,
                    track,
                    None,
                    blocks,
                )?;
            }
            ID_BLOCK_GROUP => {
                parse_block_group(data, body_start, body_end, cluster_ts, track, blocks)?;
            }
            _ => {}
        }
        pos = body_end;
    }
    Ok(())
}

fn parse_block_group(
    data: &[u8],
    start: usize,
    end: usize,
    cluster_ts: u64,
    track: &WebmVideoTrack,
    blocks: &mut Vec<WebmBlock>,
) -> Result<(), String> {
    let mut block_slice = None;
    let mut alpha_data = None;

    let mut pos = start;
    while pos < end {
        let (id, body_start, body_end) = read_element(data, pos, end)?;
        match id {
            ID_BLOCK => block_slice = Some(&data[body_start..body_end]),
            ID_BLOCK_ADDITIONS => {
                if let Some(alpha) = parse_block_additions(data, body_start, body_end)? {
                    alpha_data = Some(alpha);
                }
            }
            _ => {}
        }
        pos = body_end;
    }

    if let Some(raw_block) = block_slice {
        parse_block_frames(raw_block, cluster_ts, track, alpha_data, blocks)?;
    }
    Ok(())
}

fn parse_block_additions(
    data: &[u8],
    start: usize,
    end: usize,
) -> Result<Option<Vec<u8>>, String> {
    let mut pos = start;
    while pos < end {
        let (id, body_start, body_end) = read_element(data, pos, end)?;
        if id == ID_BLOCK_MORE {
            let mut add_id: u64 = 1;
            let mut payload = None;
            let mut sub_pos = body_start;
            while sub_pos < body_end {
                let (sub_id, sub_start, sub_end) = read_element(data, sub_pos, body_end)?;
                match sub_id {
                    ID_BLOCK_ADD_ID => add_id = read_uint(&data[sub_start..sub_end])?,
                    ID_BLOCK_ADDITIONAL => payload = Some(&data[sub_start..sub_end]),
                    _ => {}
                }
                sub_pos = sub_end;
            }
            if add_id == 1 {
                if let Some(alpha) = payload {
                    return Ok(Some(alpha.to_vec()));
                }
            }
        }
        pos = body_end;
    }
    Ok(None)
}

fn parse_block_frames(
    raw: &[u8],
    cluster_ts: u64,
    track: &WebmVideoTrack,
    alpha_data: Option<Vec<u8>>,
    out: &mut Vec<WebmBlock>,
) -> Result<(), String> {
    let (track_num, header_len) = read_vint(raw, 0, raw.len())?
        .0
        .map(|v| (v, read_vint_len(raw[0])))
        .ok_or_else(|| "invalid block track number".to_owned())?;

    if track_num != track.track_number {
        return Ok(());
    }

    if header_len + 3 > raw.len() {
        return Err("truncated Matroska block header".to_owned());
    }

    let rel_ts = i16::from_be_bytes([raw[header_len], raw[header_len + 1]]);
    let flags = raw[header_len + 2];
    let is_invisible = (flags & 0x08) != 0;
    let lacing = (flags >> 1) & 0x03;

    let raw_ts = cluster_ts.saturating_add_signed(i64::from(rel_ts));
    let timestamp_ms =
        ((u128::from(raw_ts) * u128::from(track.timestamp_scale_ns)) / 1_000_000) as u64;

    let payload = &raw[header_len + 3..];
    let frames = unpack_laced_frames(payload, lacing)?;

    let mut alpha_iter = alpha_data.into_iter();
    for frame in frames {
        out.push(WebmBlock {
            timestamp_ms,
            color: frame.to_vec(),
            alpha: alpha_iter.next(),
            is_invisible,
        });
    }

    Ok(())
}

fn unpack_laced_frames(payload: &[u8], lacing: u8) -> Result<Vec<&[u8]>, String> {
    if lacing == 0 {
        return Ok(vec![payload]);
    }
    if payload.is_empty() {
        return Err("empty laced Matroska block".to_owned());
    }

    let frame_count = usize::from(payload[0]) + 1;
    let mut pos = 1;
    let mut frames = Vec::with_capacity(frame_count);

    match lacing {
        1 => {
            // Xiph lacing
            let mut sizes = Vec::with_capacity(frame_count - 1);
            for _ in 0..frame_count - 1 {
                let mut total = 0usize;
                loop {
                    let b = *payload
                        .get(pos)
                        .ok_or_else(|| "truncated Xiph lace".to_owned())?;
                    pos += 1;
                    total = total.saturating_add(usize::from(b));
                    if b < 255 {
                        break;
                    }
                }
                sizes.push(total);
            }
            for size in sizes {
                let next = pos + size;
                if next > payload.len() {
                    return Err("Xiph lace exceeds block size".to_owned());
                }
                frames.push(&payload[pos..next]);
                pos = next;
            }
            frames.push(&payload[pos..]);
        }
        2 => {
            // Fixed-size lacing
            let data = &payload[pos..];
            if !data.len().is_multiple_of(frame_count) {
                return Err("fixed-size lace not divisible by frame count".to_owned());
            }
            let frame_len = data.len() / frame_count;
            for chunk in data.chunks_exact(frame_len) {
                frames.push(chunk);
            }
        }
        3 => {
            // EBML lacing
            let mut sizes = Vec::with_capacity(frame_count - 1);
            let (first_opt, next_pos) = read_vint(payload, pos, payload.len())?;
            let first = first_opt.ok_or_else(|| "invalid EBML lace size".to_owned())?;
            pos = next_pos;
            let mut prev = i64::try_from(first).map_err(|_| "lace size overflow".to_owned())?;
            sizes.push(usize::try_from(prev).map_err(|_| "lace size overflow".to_owned())?);

            for _ in 1..frame_count - 1 {
                let (delta_raw_opt, next_pos) = read_vint(payload, pos, payload.len())?;
                let vint_len = next_pos - pos;
                let delta_raw =
                    delta_raw_opt.ok_or_else(|| "invalid EBML lace delta".to_owned())?;
                pos = next_pos;
                let bias = (1_i64 << (7 * vint_len - 1)) - 1;
                prev += (delta_raw as i64) - bias;
                let size = usize::try_from(prev)
                    .map_err(|_| "negative EBML laced frame size".to_owned())?;
                sizes.push(size);
            }

            for size in sizes {
                let next = pos + size;
                if next > payload.len() {
                    return Err("EBML lace exceeds block size".to_owned());
                }
                frames.push(&payload[pos..next]);
                pos = next;
            }
            frames.push(&payload[pos..]);
        }
        _ => return Err("unknown Matroska lacing mode".to_owned()),
    }

    Ok(frames)
}

fn read_element(data: &[u8], pos: usize, limit: usize) -> Result<(u32, usize, usize), String> {
    let (id, body_start, body_end) = read_element_maybe_unknown(data, pos, limit)?;
    if body_end > limit {
        return Err("EBML element extends past parent boundary".to_owned());
    }
    Ok((id, body_start, body_end))
}

fn read_element_maybe_unknown(
    data: &[u8],
    pos: usize,
    limit: usize,
) -> Result<(u32, usize, usize), String> {
    let (id, size_pos) = read_element_id(data, pos, limit)?;
    let (size_opt, body_start) = read_vint(data, size_pos, limit)?;
    let body_end = match size_opt {
        Some(size) => {
            let end = body_start
                .checked_add(usize::try_from(size).map_err(|_| "element size overflow".to_owned())?)
                .ok_or_else(|| "element end overflow".to_owned())?;
            if end > limit {
                return Err("EBML element exceeds container size".to_owned());
            }
            end
        }
        None => limit,
    };
    Ok((id, body_start, body_end))
}

fn read_element_id(data: &[u8], pos: usize, limit: usize) -> Result<(u32, usize), String> {
    if pos >= limit {
        return Err("unexpected end of EBML stream".to_owned());
    }
    let len = read_vint_len(data[pos]);
    if len > 4 || pos + len > limit {
        return Err("invalid EBML element ID".to_owned());
    }
    let mut id = 0_u32;
    for &b in &data[pos..pos + len] {
        id = (id << 8) | u32::from(b);
    }
    Ok((id, pos + len))
}

fn read_vint(data: &[u8], pos: usize, limit: usize) -> Result<(Option<u64>, usize), String> {
    if pos >= limit {
        return Err("unexpected end of EBML VINT".to_owned());
    }
    let b0 = data[pos];
    if b0 == 0 {
        return Err("invalid zero VINT prefix".to_owned());
    }
    let len = read_vint_len(b0);
    if len > 8 || pos + len > limit {
        return Err("invalid EBML VINT length".to_owned());
    }
    let first_mask = (1_u8 << (8 - len)) - 1;
    let mut val = u64::from(b0 & first_mask);
    for &b in &data[pos + 1..pos + len] {
        val = (val << 8) | u64::from(b);
    }
    let all_ones = (1_u64 << (7 * len)) - 1;
    if val == all_ones {
        Ok((None, pos + len))
    } else {
        Ok((Some(val), pos + len))
    }
}

fn read_vint_len(first_byte: u8) -> usize {
    first_byte.leading_zeros() as usize + 1
}

fn read_uint(bytes: &[u8]) -> Result<u64, String> {
    if bytes.len() > 8 {
        return Err("EBML integer larger than 64 bits".to_owned());
    }
    let mut val = 0_u64;
    for &b in bytes {
        val = (val << 8) | u64::from(b);
    }
    Ok(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_vint_size(len: u64) -> Vec<u8> {
        if len < 0x7F {
            vec![(len as u8) | 0x80]
        } else {
            let bytes = (len as u16 | 0x4000).to_be_bytes();
            bytes.to_vec()
        }
    }

    fn ebml_elem(id: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(id);
        out.extend_from_slice(&encode_vint_size(body.len() as u64));
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn parses_webm_without_muxing_app_and_keeps_block_additions() {
        // Construct a minimal WebM with Info (no MuxingApp/WritingApp), Tracks (V_VP9 + AlphaMode=1),
        // and one Cluster/BlockGroup carrying Block + BlockAdditions (AddId=1).
        let ebml = ebml_elem(&[0x1A, 0x45, 0xDF, 0xA3], &[0x42, 0x86, 0x81, 0x01]);
        let info = ebml_elem(&[0x15, 0x49, 0xA9, 0x66], &ebml_elem(&[0x2A, 0xD7, 0xB1], &[0x0F, 0x42, 0x40]));

        let mut track_body = Vec::new();
        track_body.extend(ebml_elem(&[0xD7], &[1]));
        track_body.extend(ebml_elem(&[0x83], &[1]));
        track_body.extend(ebml_elem(&[0x86], b"V_VP9"));
        track_body.extend(ebml_elem(&[0xE0], &ebml_elem(&[0x53, 0xC0], &[1])));
        let tracks = ebml_elem(&[0x16, 0x54, 0xAE, 0x6B], &ebml_elem(&[0xAE], &track_body));

        let mut block_payload = vec![0x81, 0x00, 0x21, 0x80]; // track 1, rel_ts 33, flags 0x80
        block_payload.extend_from_slice(b"COLOR");
        let block = ebml_elem(&[0xA1], &block_payload);

        let mut block_more = Vec::new();
        block_more.extend(ebml_elem(&[0xEE], &[1]));
        block_more.extend(ebml_elem(&[0xA5], b"ALPHA"));
        let additions = ebml_elem(&[0x75, 0xA1], &ebml_elem(&[0xA6], &block_more));

        let mut bg_body = Vec::new();
        bg_body.extend(block);
        bg_body.extend(additions);
        let block_group = ebml_elem(&[0xA0], &bg_body);

        let mut cluster_body = ebml_elem(&[0xE7], &[0x64]); // timestamp 100
        cluster_body.extend(block_group);
        let cluster = ebml_elem(&[0x1F, 0x43, 0xB6, 0x75], &cluster_body);

        let mut seg_body = Vec::new();
        seg_body.extend(info);
        seg_body.extend(tracks);
        seg_body.extend(cluster);
        let segment = ebml_elem(&[0x18, 0x53, 0x80, 0x67], &seg_body);

        let mut webm = ebml;
        webm.extend(segment);

        let parsed = parse_bytes(&webm).unwrap();
        assert_eq!(parsed.track.track_number, 1);
        assert_eq!(parsed.track.codec_id, "V_VP9");
        assert!(parsed.track.alpha_mode);
        assert_eq!(parsed.blocks.len(), 1);
        assert_eq!(parsed.blocks[0].timestamp_ms, 133);
        assert_eq!(parsed.blocks[0].color, b"COLOR");
        assert_eq!(parsed.blocks[0].alpha.as_deref(), Some(b"ALPHA".as_slice()));
    }
}
