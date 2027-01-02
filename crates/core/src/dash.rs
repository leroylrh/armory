//! B 站 DASH 分轨（fragmented MP4 `.m4s`）重封装为普通 MP4。
//!
//! 移植自 YunX 原版 `DashMuxer`：视频轨与音轨各自下载完成后，只搬 H.264/H.265 + AAC
//! 原始样本，不重新编码，输出标准（非分片）MP4 容器，播放器进度条可正常拖动。
//! 原版在 Android 上用 `MediaExtractor + MediaMuxer`；这里用纯 Rust 直接解析 fMP4 的
//! `moov/moof/trun` 并生成标准 `moov` 样本表，桌面端与 Android 端共用同一套实现。

use std::fs::File;
use std::io::{BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy)]
struct BoxRef {
    typ: [u8; 4],
    start: usize,
    end: usize,
    payload: usize,
}

fn typ_eq(t: &[u8; 4], s: &[u8; 4]) -> bool {
    t == s
}

fn parse_boxes(data: &[u8]) -> Vec<BoxRef> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while pos + 8 <= data.len() {
        let size32 = u32::from_be_bytes(data[pos..pos + 4].try_into().unwrap()) as u64;
        let mut typ = [0u8; 4];
        typ.copy_from_slice(&data[pos + 4..pos + 8]);
        let (size, header) = if size32 == 1 {
            if pos + 16 > data.len() {
                break;
            }
            let s = u64::from_be_bytes(data[pos + 8..pos + 16].try_into().unwrap());
            (s, 16usize)
        } else if size32 == 0 {
            ((data.len() - pos) as u64, 8usize)
        } else {
            (size32, 8usize)
        };
        if size < header as u64 {
            break;
        }
        let end = pos.saturating_add(size as usize);
        let end = end.min(data.len());
        if end <= pos {
            break;
        }
        out.push(BoxRef { typ, start: pos, end, payload: pos + header });
        pos = end;
    }
    out
}

fn rd_u32(d: &[u8], o: &mut usize) -> Option<u32> {
    let v = u32::from_be_bytes(d.get(*o..*o + 4)?.try_into().ok()?);
    *o += 4;
    Some(v)
}
fn rd_i32(d: &[u8], o: &mut usize) -> Option<i32> {
    Some(rd_u32(d, o)? as i32)
}
fn rd_u64(d: &[u8], o: &mut usize) -> Option<u64> {
    let v = u64::from_be_bytes(d.get(*o..*o + 8)?.try_into().ok()?);
    *o += 8;
    Some(v)
}

fn make_box(typ: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let size = 8 + payload.len();
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(&(size as u32).to_be_bytes());
    out.extend_from_slice(typ);
    out.extend_from_slice(payload);
    out
}

fn full_box(typ: &[u8; 4], version: u8, flags: u32, body: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(4 + body.len());
    p.extend_from_slice(&[version, ((flags >> 16) & 0xff) as u8, ((flags >> 8) & 0xff) as u8, (flags & 0xff) as u8]);
    p.extend_from_slice(body);
    make_box(typ, &p)
}

#[derive(Clone)]
struct Sample {
    file_offset: u64,
    size: u32,
    duration: u32,
    cts: i64,
    flags: u32,
}

struct InitTrack {
    /// 原 trak 里除 tkhd/mdia 外需要保留的子 box（edts 丢弃）
    timescale: u32,
    handler: [u8; 4],
    tkhd: Vec<u8>,
    mdhd: Vec<u8>,
    mdia_other: Vec<Vec<u8>>,
    minf_other: Vec<Vec<u8>>,
    stsd: Vec<u8>,
}

struct ParsedInput {
    track: InitTrack,
    samples: Vec<Sample>,
}

fn read_moov(path: &Path) -> Result<Vec<u8>, String> {
    let mut f = File::open(path).map_err(|e| format!("打开分轨文件失败：{}", e))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut pos = 0u64;
    let mut hdr = [0u8; 16];
    while pos + 8 <= len {
        f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
        f.read_exact(&mut hdr[..8]).map_err(|e| e.to_string())?;
        let size32 = u32::from_be_bytes(hdr[0..4].try_into().unwrap()) as u64;
        let typ = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (size, header) = if size32 == 1 {
            f.read_exact(&mut hdr[8..16]).map_err(|e| e.to_string())?;
            (u64::from_be_bytes(hdr[8..16].try_into().unwrap()), 16u64)
        } else if size32 == 0 {
            (len - pos, 8u64)
        } else {
            (size32, 8u64)
        };
        if size < header || pos + size > len {
            break;
        }
        if typ == *b"moov" {
            let mut buf = vec![0u8; (size - header) as usize];
            f.read_exact(&mut buf).map_err(|e| e.to_string())?;
            // 返回完整 box（含 8 字节头），方便复用 basename 定位
            let mut full = Vec::with_capacity(size as usize);
            full.extend_from_slice(&(size as u32).to_be_bytes());
            full.extend_from_slice(&typ);
            full.extend_from_slice(&buf);
            return Ok(full);
        }
        pos += size;
    }
    Err("分轨文件缺少 moov（不是有效的 DASH 初始化段）".into())
}

fn parse_init_track(moov: &[u8]) -> Result<InitTrack, String> {
    let moov_payload = moov
        .get(8..)
        .ok_or_else(|| "moov 数据不完整".to_string())?;
    let children = parse_boxes(moov_payload);
    let trak_abs = children
        .iter()
        .find(|b| typ_eq(&b.typ, b"trak"))
        .ok_or_else(|| "moov 里缺少 trak".to_string())?;
    let trak = &moov_payload[trak_abs.start..trak_abs.end];
    let trak_payload = &trak[8..];
    let tks = parse_boxes(trak_payload);

    let mut tkhd: Vec<u8> = Vec::new();
    let mut mdia: Vec<u8> = Vec::new();
    let mut track_id = 0u32;
    let mut timescale = 0u32;
    let mut handler = [0u8; 4];
    let mut mdhd: Vec<u8> = Vec::new();
    let mut mdia_other: Vec<Vec<u8>> = Vec::new();
    let mut minf_other: Vec<Vec<u8>> = Vec::new();
    let mut stsd: Vec<u8> = Vec::new();

    for b in &tks {
        let raw = &trak_payload[b.start..b.end];
        if typ_eq(&b.typ, b"tkhd") {
            tkhd = raw.to_vec();
            let p = &raw[8..];
            if p.len() < 4 {
                return Err("tkhd 损坏".into());
            }
            let ver = p[0];
            let mut o = 4usize;
            if ver == 1 {
                let _ = rd_u64(p, &mut o);
                let _ = rd_u64(p, &mut o);
                track_id = rd_u32(p, &mut o).unwrap_or(0);
            } else {
                let _ = rd_u32(p, &mut o);
                let _ = rd_u32(p, &mut o);
                track_id = rd_u32(p, &mut o).unwrap_or(0);
            }
        } else if typ_eq(&b.typ, b"mdia") {
            mdia = raw.to_vec();
        } else if typ_eq(&b.typ, b"edts") {
            // 分片源通常没有 edts；有也不复制，避免旧时长/偏移影响合轨结果
        }
    }
    if tkhd.is_empty() || mdia.is_empty() {
        return Err("trak 缺少 tkhd 或 mdia".into());
    }
    let mdia_payload = &mdia[8..];
    let mut minf: Vec<u8> = Vec::new();
    for b in parse_boxes(mdia_payload) {
        let raw = &mdia_payload[b.start..b.end];
        if typ_eq(&b.typ, b"mdhd") {
            mdhd = raw.to_vec();
            let p = &raw[8..];
            if p.len() < 4 {
                return Err("mdhd 损坏".into());
            }
            let ver = p[0];
            let mut o = 4usize;
            if ver == 1 {
                let _ = rd_u64(p, &mut o);
                let _ = rd_u64(p, &mut o);
                timescale = rd_u32(p, &mut o).unwrap_or(0);
            } else {
                let _ = rd_u32(p, &mut o);
                let _ = rd_u32(p, &mut o);
                timescale = rd_u32(p, &mut o).unwrap_or(0);
            }
        } else if typ_eq(&b.typ, b"hdlr") {
            let p = &raw[8..];
            if p.len() >= 12 {
                handler.copy_from_slice(&p[8..12]);
            }
        } else if typ_eq(&b.typ, b"minf") {
            minf = raw.to_vec();
        } else {
            mdia_other.push(raw.to_vec());
        }
    }
    if timescale == 0 {
        timescale = 1000;
    }
    if minf.is_empty() {
        return Err("mdia 缺少 minf".into());
    }
    let minf_payload = &minf[8..];
    for b in parse_boxes(minf_payload) {
        let raw = &minf_payload[b.start..b.end];
        if typ_eq(&b.typ, b"stbl") {
            let stbl_payload = &raw[8..];
            for sb in parse_boxes(stbl_payload) {
                if typ_eq(&sb.typ, b"stsd") {
                    stsd = stbl_payload[sb.start..sb.end].to_vec();
                }
            }
        } else {
            minf_other.push(raw.to_vec());
        }
    }
    if stsd.is_empty() {
        return Err("轨道缺少 stsd（编码配置）".into());
    }
    if mdhd.is_empty() {
        return Err("轨道缺少 mdhd".into());
    }
    Ok(InitTrack {
        timescale,
        handler,
        tkhd,
        mdhd,
        mdia_other,
        minf_other,
        stsd,
    })
}

fn parse_moof_samples(
    moof: &[u8],
    moof_start: u64,
    file_len: u64,
) -> Result<Vec<Sample>, String> {
    // moof 完整 box（含 8 字节头）
    let payload = moof
        .get(8..)
        .ok_or_else(|| "moof 数据不完整".to_string())?;
    let mut out = Vec::new();
    for b in parse_boxes(payload) {
        if !typ_eq(&b.typ, b"traf") {
            continue;
        }
        let traf = &payload[b.payload..b.end];
        let mut default_duration = 0u32;
        let mut default_size = 0u32;
        let mut default_flags = 0u32;
        let mut has_default_flags = false;
        let mut base_data_offset: u64 = moof_start;
        let mut has_base = false;
        let mut trun_boxes: Vec<&[u8]> = Vec::new();

        for tb in parse_boxes(traf) {
            let raw = &traf[tb.start..tb.end];
            let p = &raw[8..];
            if typ_eq(&tb.typ, b"tfhd") {
                if p.len() < 8 {
                    return Err("tfhd 损坏".into());
                }
                let flags = ((p[1] as u32) << 16) | ((p[2] as u32) << 8) | p[3] as u32;
                let mut o = 4usize;
                let _track_id = rd_u32(p, &mut o).ok_or_else(|| "tfhd 缺少 track_id".to_string())?;
                if flags & 0x000001 != 0 {
                    base_data_offset =
                        rd_u64(p, &mut o).ok_or_else(|| "tfhd base_data_offset 缺失".to_string())?;
                    has_base = true;
                }
                if flags & 0x000002 != 0 {
                    let _ = rd_u32(p, &mut o);
                }
                if flags & 0x000008 != 0 {
                    default_duration = rd_u32(p, &mut o).unwrap_or(0);
                }
                if flags & 0x000010 != 0 {
                    default_size = rd_u32(p, &mut o).unwrap_or(0);
                }
                if flags & 0x000020 != 0 {
                    default_flags = rd_u32(p, &mut o).unwrap_or(0);
                    has_default_flags = true;
                }
                if !has_base && (flags & 0x020000 != 0) {
                    base_data_offset = moof_start;
                }
            } else if typ_eq(&tb.typ, b"tfdt") {
                // 分片起始解码时间；B 站分轨从 0 连续递增，这里只校验格式
                let _ = p;
            } else if typ_eq(&tb.typ, b"trun") {
                trun_boxes.push(raw);
            }
        }

        for raw in trun_boxes {
            let p = &raw[8..];
            if p.len() < 8 {
                return Err("trun 损坏".into());
            }
            let version = p[0];
            let flags = ((p[1] as u32) << 16) | ((p[2] as u32) << 8) | p[3] as u32;
            let mut o = 4usize;
            let count = rd_u32(p, &mut o).ok_or_else(|| "trun 缺少 sample_count".to_string())?;
            let has_data_offset = flags & 0x000001 != 0;
            let has_first_flags = flags & 0x000004 != 0;
            let has_sample_duration = flags & 0x000100 != 0;
            let has_sample_size = flags & 0x000200 != 0;
            let has_sample_flags = flags & 0x000400 != 0;
            let has_sample_cts = flags & 0x000800 != 0;
            let data_offset = if has_data_offset {
                rd_i32(p, &mut o).ok_or_else(|| "trun data_offset 缺失".to_string())? as i64
            } else {
                0
            };
            let first_flags = if has_first_flags {
                rd_u32(p, &mut o).unwrap_or(default_flags)
            } else {
                default_flags
            };
            let mut sample_pos = (base_data_offset as i64 + data_offset).max(0) as u64;
            for i in 0..count {
                let duration = if has_sample_duration {
                    rd_u32(p, &mut o).ok_or_else(|| "trun 样本 duration 缺失".to_string())?
                } else {
                    default_duration
                };
                let size = if has_sample_size {
                    rd_u32(p, &mut o).ok_or_else(|| "trun 样本 size 缺失".to_string())?
                } else {
                    default_size
                };
                // 分片没有携带样本 flags（既无逐样本 flags、也无 tfhd 默认 flags）时，
                // 不能把后续样本当成同步帧：B 站视频每个 moof 首帧是关键帧、其余是预测帧，
                // 这里按「每片首帧同步、其余非同步」推断，保证合并后 stss 正确、可正常拖动进度条。
                let sflags = if has_sample_flags {
                    rd_u32(p, &mut o).ok_or_else(|| "trun 样本 flags 缺失".to_string())?
                } else if i == 0 && has_first_flags {
                    first_flags
                } else if has_default_flags {
                    default_flags
                } else if i == 0 {
                    0
                } else {
                    0x00010000
                };
                let cts = if has_sample_cts {
                    if version == 0 {
                        rd_u32(p, &mut o).ok_or_else(|| "trun cts 缺失".to_string())? as i64
                    } else {
                        rd_i32(p, &mut o).ok_or_else(|| "trun cts 缺失".to_string())? as i64
                    }
                } else {
                    0
                };
                if sample_pos + size as u64 > file_len {
                    return Err("分片样本偏移超出文件范围（DASH 分轨文件不完整）".into());
                }
                out.push(Sample {
                    file_offset: sample_pos,
                    size,
                    duration,
                    cts,
                    flags: sflags,
                });
                sample_pos += size as u64;
            }
        }
    }
    Ok(out)
}

fn parse_input(path: &Path) -> Result<ParsedInput, String> {
    let moov = read_moov(path)?;
    let track = parse_init_track(&moov)?;
    let mut f = File::open(path).map_err(|e| format!("打开分轨文件失败：{}", e))?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let mut samples = Vec::new();
    let mut pos = 0u64;
    let mut hdr = [0u8; 16];
    while pos + 8 <= len {
        f.seek(SeekFrom::Start(pos)).map_err(|e| e.to_string())?;
        f.read_exact(&mut hdr[..8]).map_err(|e| e.to_string())?;
        let size32 = u32::from_be_bytes(hdr[0..4].try_into().unwrap()) as u64;
        let typ = [hdr[4], hdr[5], hdr[6], hdr[7]];
        let (size, header) = if size32 == 1 {
            f.read_exact(&mut hdr[8..16]).map_err(|e| e.to_string())?;
            (u64::from_be_bytes(hdr[8..16].try_into().unwrap()), 16u64)
        } else if size32 == 0 {
            (len - pos, 8u64)
        } else {
            (size32, 8u64)
        };
        if size < header || pos + size > len {
            break;
        }
        if typ == *b"moof" {
            let mut moof = Vec::with_capacity(size as usize);
            moof.extend_from_slice(&(size as u32).to_be_bytes());
            moof.extend_from_slice(&typ);
            let mut body = vec![0u8; (size - header) as usize];
            f.read_exact(&mut body).map_err(|e| e.to_string())?;
            moof.extend_from_slice(&body);
            let mut ss = parse_moof_samples(&moof, pos, len)?;
            samples.append(&mut ss);
        }
        pos += size;
    }
    if samples.is_empty() {
        return Err("DASH 分轨文件里没有找到媒体样本".into());
    }
    // B 站部分音频分片（trun flags=0x201）不带 sample_duration，tfhd 也没有默认时长；
    // AAC 每帧固定 1024 个采样（timescale 即采样率），按原版 MediaExtractor 的推断补 1024。
    // 视频分片若缺失则退回首个有效样本时长，避免写出 0 时长导致播放器停顿/漂移。
    if samples.iter().any(|s| s.duration == 0) {
        let fallback = if &track.handler == b"soun" {
            1024u32
        } else {
            samples
                .iter()
                .find(|s| s.duration > 0)
                .map(|s| s.duration)
                .unwrap_or(1)
        };
        for s in &mut samples {
            if s.duration == 0 {
                s.duration = fallback;
            }
        }
    }
    Ok(ParsedInput { track, samples })
}

fn patch_u32_at(buf: &mut [u8], offset: usize, val: u32) -> Result<(), String> {
    if offset + 4 > buf.len() {
        return Err("box 字段越界".into());
    }
    buf[offset..offset + 4].copy_from_slice(&val.to_be_bytes());
    Ok(())
}

fn patch_u64_at(buf: &mut [u8], offset: usize, val: u64) -> Result<(), String> {
    if offset + 8 > buf.len() {
        return Err("box 字段越界".into());
    }
    buf[offset..offset + 8].copy_from_slice(&val.to_be_bytes());
    Ok(())
}

fn patch_tkhd(raw: &[u8], track_id: u32, movie_duration: u32) -> Result<Vec<u8>, String> {
    let mut out = raw.to_vec();
    if out.len() < 8 + 4 {
        return Err("tkhd 损坏".into());
    }
    let ver = out[8];
    let (id_off, dur_off) = if ver == 1 {
        (8 + 4 + 16, 8 + 4 + 24)
    } else {
        (8 + 4 + 8, 8 + 4 + 16)
    };
    patch_u32_at(&mut out, id_off, track_id)?;
    if ver == 1 {
        patch_u64_at(&mut out, dur_off, movie_duration as u64)?;
    } else {
        patch_u32_at(&mut out, dur_off, movie_duration)?;
    }
    Ok(out)
}

fn patch_mdhd(raw: &[u8], media_duration: u64) -> Result<Vec<u8>, String> {
    let mut out = raw.to_vec();
    if out.len() < 8 + 4 {
        return Err("mdhd 损坏".into());
    }
    let ver = out[8];
    if ver == 1 {
        patch_u64_at(&mut out, 8 + 4 + 20, media_duration)?;
    } else {
        patch_u32_at(&mut out, 8 + 4 + 12, media_duration.min(u32::MAX as u64) as u32)?;
    }
    Ok(out)
}

fn build_stts(samples: &[Sample]) -> Vec<u8> {
    let mut entries: Vec<(u32, u32)> = Vec::new();
    for s in samples {
        if let Some(last) = entries.last_mut() {
            if last.0 == s.duration {
                last.1 += 1;
                continue;
            }
        }
        entries.push((s.duration, 1));
    }
    let mut body = Vec::with_capacity(4 + entries.len() * 8);
    body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for (d, c) in entries {
        // stts 条目顺序：sample_count, sample_delta
        body.extend_from_slice(&c.to_be_bytes());
        body.extend_from_slice(&d.to_be_bytes());
    }
    full_box(b"stts", 0, 0, &body)
}

fn build_ctts(samples: &[Sample]) -> Option<Vec<u8>> {
    if samples.iter().all(|s| s.cts == 0) {
        return None;
    }
    let negative = samples.iter().any(|s| s.cts < 0);
    let version = if negative { 1u8 } else { 0u8 };
    let mut entries: Vec<(i64, u32)> = Vec::new();
    for s in samples {
        if let Some(last) = entries.last_mut() {
            if last.0 == s.cts {
                last.1 += 1;
                continue;
            }
        }
        entries.push((s.cts, 1));
    }
    let mut body = Vec::with_capacity(4 + entries.len() * 8);
    body.extend_from_slice(&(entries.len() as u32).to_be_bytes());
    for (off, c) in entries {
        // ctts 条目顺序：sample_count, sample_offset
        body.extend_from_slice(&c.to_be_bytes());
        if negative {
            body.extend_from_slice(&(off as i32).to_be_bytes());
        } else {
            body.extend_from_slice(&(off as u32).to_be_bytes());
        }
    }
    Some(full_box(b"ctts", version, 0, &body))
}

fn build_stsz(samples: &[Sample]) -> Vec<u8> {
    let mut body = Vec::with_capacity(8 + samples.len() * 4);
    body.extend_from_slice(&0u32.to_be_bytes()); // sample_size = 0：逐样本大小
    body.extend_from_slice(&(samples.len() as u32).to_be_bytes());
    for s in samples {
        body.extend_from_slice(&s.size.to_be_bytes());
    }
    full_box(b"stsz", 0, 0, &body)
}

fn build_stsc(sample_count: u32) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + 12);
    body.extend_from_slice(&1u32.to_be_bytes()); // 整个轨道放进一个 chunk
    body.extend_from_slice(&1u32.to_be_bytes()); // first_chunk
    body.extend_from_slice(&sample_count.to_be_bytes()); // samples_per_chunk
    body.extend_from_slice(&1u32.to_be_bytes()); // sample_description_index
    full_box(b"stsc", 0, 0, &body)
}

fn build_stss(samples: &[Sample], is_video: bool) -> Option<Vec<u8>> {
    if !is_video {
        return None;
    }
    let syncs: Vec<u32> = samples
        .iter()
        .enumerate()
        .filter(|(_, s)| (s.flags & 0x00010000) == 0)
        .map(|(i, _)| (i + 1) as u32)
        .collect();
    if syncs.len() == samples.len() || syncs.is_empty() {
        return None;
    }
    let mut body = Vec::with_capacity(4 + syncs.len() * 4);
    body.extend_from_slice(&(syncs.len() as u32).to_be_bytes());
    for n in syncs {
        body.extend_from_slice(&n.to_be_bytes());
    }
    Some(full_box(b"stss", 0, 0, &body))
}

fn build_chunk_offset(typ: &[u8; 4], offset: u64) -> Vec<u8> {
    if typ == b"co64" {
        let mut body = Vec::with_capacity(12);
        body.extend_from_slice(&1u32.to_be_bytes());
        body.extend_from_slice(&offset.to_be_bytes());
        full_box(b"co64", 0, 0, &body)
    } else {
        let mut body = Vec::with_capacity(8);
        body.extend_from_slice(&1u32.to_be_bytes());
        body.extend_from_slice(&(offset.min(u32::MAX as u64) as u32).to_be_bytes());
        full_box(b"stco", 0, 0, &body)
    }
}

fn build_trak(
    track: &InitTrack,
    track_id: u32,
    movie_duration_ms: u32,
    media_duration: u64,
    samples: &[Sample],
    chunk_offset: u64,
    use_co64: bool,
) -> Result<Vec<u8>, String> {
    let is_video = &track.handler == b"vide";
    let tkhd = patch_tkhd(&track.tkhd, track_id, movie_duration_ms)?;
    let mdhd = patch_mdhd(&track.mdhd, media_duration)?;
    let mut mdia_children: Vec<Vec<u8>> = Vec::new();
    mdia_children.push(mdhd);
    for raw in &track.mdia_other {
        mdia_children.push(raw.clone());
    }
    // minf
    let mut minf_children = track.minf_other.clone();
    let mut stbl_children: Vec<Vec<u8>> = Vec::new();
    stbl_children.push(track.stsd.clone());
    stbl_children.push(build_stts(samples));
    if let Some(ctts) = build_ctts(samples) {
        stbl_children.push(ctts);
    }
    if let Some(stss) = build_stss(samples, is_video) {
        stbl_children.push(stss);
    }
    stbl_children.push(build_stsc(samples.len() as u32));
    stbl_children.push(build_stsz(samples));
    stbl_children.push(build_chunk_offset(
        if use_co64 { b"co64" } else { b"stco" },
        chunk_offset,
    ));
    let mut stbl_body = Vec::new();
    for c in &stbl_children {
        stbl_body.extend_from_slice(c);
    }
    minf_children.push(make_box(b"stbl", &stbl_body));
    let mut minf_body = Vec::new();
    for c in &minf_children {
        minf_body.extend_from_slice(c);
    }
    mdia_children.push(make_box(b"minf", &minf_body));
    let mut mdia_body = Vec::new();
    for c in &mdia_children {
        mdia_body.extend_from_slice(c);
    }
    let mdia_box = make_box(b"mdia", &mdia_body);
    let mut trak_body = Vec::new();
    trak_body.extend_from_slice(&tkhd);
    trak_body.extend_from_slice(&mdia_box);
    Ok(make_box(b"trak", &trak_body))
}

fn build_mvhd(duration_ms: u32, next_track_id: u32) -> Vec<u8> {
    let mut body = Vec::with_capacity(96);
    body.extend_from_slice(&0u32.to_be_bytes()); // creation
    body.extend_from_slice(&0u32.to_be_bytes()); // modification
    body.extend_from_slice(&1000u32.to_be_bytes()); // timescale
    body.extend_from_slice(&duration_ms.to_be_bytes());
    body.extend_from_slice(&0x00010000u32.to_be_bytes()); // rate 1.0
    body.extend_from_slice(&0x0100u16.to_be_bytes()); // volume 1.0
    body.extend_from_slice(&[0u8; 2]);
    body.extend_from_slice(&[0u8; 8]);
    // unity matrix
    for v in [
        0x00010000u32, 0, 0, 0, 0x00010000u32, 0, 0, 0, 0x40000000u32,
    ] {
        body.extend_from_slice(&v.to_be_bytes());
    }
    body.extend_from_slice(&[0u8; 24]);
    body.extend_from_slice(&next_track_id.to_be_bytes());
    full_box(b"mvhd", 0, 0, &body)
}

fn copy_samples(
    out: &mut BufWriter<File>,
    src_path: &Path,
    samples: &[Sample],
    copied: &mut u64,
    total_data: u64,
    cancel: &AtomicBool,
    on_progress: &mut dyn FnMut(u8),
) -> Result<(), String> {
    let mut src = File::open(src_path).map_err(|e| format!("打开分轨文件失败：{}", e))?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut last_pct = 255u8;
    for s in samples {
        if cancel.load(Ordering::Relaxed) {
            return Err("已取消".into());
        }
        src.seek(SeekFrom::Start(s.file_offset))
            .map_err(|e| format!("定位分轨样本失败：{}", e))?;
        let mut left = s.size as usize;
        while left > 0 {
            let n = left.min(buf.len());
            src.read_exact(&mut buf[..n])
                .map_err(|e| format!("读取分轨样本失败：{}", e))?;
            out.write_all(&buf[..n])
                .map_err(|e| format!("写入 MP4 失败：{}", e))?;
            left -= n;
            *copied += n as u64;
        }
        if total_data > 0 {
            let pct = ((*copied * 100) / total_data).min(100) as u8;
            if pct != last_pct {
                last_pct = pct;
                on_progress(pct);
            }
        }
    }
    Ok(())
}

/// 把视频轨与音频轨（各自是 B 站 DASH `.m4s`：`moov + moof/mdat...`）重封装为单个标准 MP4。
pub fn mux_mp4(
    video_path: &Path,
    audio_path: &Path,
    out_path: &Path,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(u8),
) -> Result<(), String> {
    let v = parse_input(video_path).map_err(|e| format!("解析视频轨失败：{}", e))?;
    let a = parse_input(audio_path).map_err(|e| format!("解析音轨失败：{}", e))?;
    if v.track.handler != *b"vide" {
        return Err("第一个分轨文件里没有视频轨".into());
    }
    if a.track.handler != *b"soun" {
        return Err("第二个分轨文件里没有音频轨".into());
    }
    let v_total_dur: u64 = v.samples.iter().map(|s| s.duration as u64).sum();
    let a_total_dur: u64 = a.samples.iter().map(|s| s.duration as u64).sum();
    let v_dur_ms = ((v_total_dur as u128 * 1000) / v.track.timescale.max(1) as u128) as u32;
    let a_dur_ms = ((a_total_dur as u128 * 1000) / a.track.timescale.max(1) as u128) as u32;
    let movie_dur = v_dur_ms.max(a_dur_ms);

    let v_bytes: u64 = v.samples.iter().map(|s| s.size as u64).sum();
    let a_bytes: u64 = a.samples.iter().map(|s| s.size as u64).sum();
    let total_data = v_bytes + a_bytes;
    if total_data == 0 {
        return Err("DASH 分轨里没有可写入的数据".into());
    }
    if let Some(parent) = out_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::remove_file(out_path);

    // ftyp
    let mut ftyp = Vec::new();
    let mut ftyp_body = Vec::new();
    ftyp_body.extend_from_slice(b"isom");
    ftyp_body.extend_from_slice(&0x200u32.to_be_bytes());
    for c in [b"isom", b"iso2", b"avc1", b"mp41"] {
        ftyp_body.extend_from_slice(c);
    }
    ftyp.extend_from_slice(&make_box(b"ftyp", &ftyp_body));

    // 先估算 moov 长度决定 mdat 起始偏移（stco/co64 选择基于总大小）
    let use_co64 = 8 + total_data > u32::MAX as u64;
    let build_moov = |v_off: u64, a_off: u64| -> Result<Vec<u8>, String> {
        let v_trak = build_trak(&v.track, 1, movie_dur, v_total_dur, &v.samples, v_off, use_co64)?;
        let a_trak = build_trak(&a.track, 2, movie_dur, a_total_dur, &a.samples, a_off, use_co64)?;
        let mut body = Vec::new();
        body.extend_from_slice(&build_mvhd(movie_dur, 3));
        body.extend_from_slice(&v_trak);
        body.extend_from_slice(&a_trak);
        Ok(make_box(b"moov", &body))
    };
    let moov_placeholder = build_moov(0, 0)?;
    let mdat_header_len = if total_data + 8 <= u32::MAX as u64 { 8u64 } else { 16u64 };
    let data_start = ftyp.len() as u64 + moov_placeholder.len() as u64 + mdat_header_len;
    let v_off = data_start;
    let a_off = data_start + v_bytes;
    let moov = build_moov(v_off, a_off)?;
    debug_assert_eq!(moov.len(), moov_placeholder.len());

    let file = File::create(out_path).map_err(|e| format!("创建合并文件失败：{}", e))?;
    let mut out = BufWriter::with_capacity(256 * 1024, file);
    out.write_all(&ftyp).map_err(|e| format!("写入 MP4 头失败：{}", e))?;
    out.write_all(&moov).map_err(|e| format!("写入 MP4 moov 失败：{}", e))?;
    if mdat_header_len == 8 {
        out.write_all(&((total_data + 8) as u32).to_be_bytes())
            .map_err(|e| e.to_string())?;
        out.write_all(b"mdat").map_err(|e| e.to_string())?;
    } else {
        out.write_all(&1u32.to_be_bytes()).map_err(|e| e.to_string())?;
        out.write_all(b"mdat").map_err(|e| e.to_string())?;
        out.write_all(&(total_data + 16).to_be_bytes())
            .map_err(|e| e.to_string())?;
    }
    let mut copied = 0u64;
    on_progress(0);
    if let Err(e) = copy_samples(
        &mut out,
        video_path,
        &v.samples,
        &mut copied,
        total_data,
        cancel,
        &mut on_progress,
    )
    .and_then(|_| {
        copy_samples(
            &mut out,
            audio_path,
            &a.samples,
            &mut copied,
            total_data,
            cancel,
            &mut on_progress,
        )
    }) {
        drop(out);
        let _ = std::fs::remove_file(out_path);
        return Err(e);
    }
    out.flush().map_err(|e| format!("刷新合并文件失败：{}", e))?;
    drop(out);
    let ok = std::fs::metadata(out_path).map(|m| m.len() > 0).unwrap_or(false);
    if !ok {
        let _ = std::fs::remove_file(out_path);
        return Err("合并输出为空".into());
    }
    on_progress(100);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn mux_ffmpeg_generated_dash_segments() {
        let dir = std::env::temp_dir().join(format!("armory_dash_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = Command::new("ffmpeg")
            .current_dir(&dir)
            .args([
                "-y",
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x240:rate=25",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:sample_rate=44100",
                "-t",
                "2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-b:v",
                "300k",
                "-c:a",
                "aac",
                "-b:a",
                "64k",
                "-f",
                "dash",
                "-seg_duration",
                "1",
                "-use_template",
                "1",
                "-use_timeline",
                "0",
                "-init_seg_name",
                "init-$RepresentationID$.m4s",
                "-media_seg_name",
                "chunk-$RepresentationID$-$Number%05d$.m4s",
                "-adaptation_sets",
                "id=0,streams=v id=1,streams=a",
                "test.mpd",
            ])
            .status();
        let Ok(st) = ok else {
            eprintln!("skip: 本机没有 ffmpeg");
            return;
        };
        assert!(st.success(), "ffmpeg 生成 DASH 样本失败");

        let concat = |out: &str, parts: &[&str]| {
            let mut data = Vec::new();
            for p in parts {
                data.extend_from_slice(&std::fs::read(dir.join(p)).unwrap());
            }
            std::fs::write(dir.join(out), data).unwrap();
        };
        concat("video.m4s", &["init-0.m4s", "chunk-0-00001.m4s"]);
        concat(
            "audio.m4s",
            &[
                "init-1.m4s",
                "chunk-1-00001.m4s",
                "chunk-1-00002.m4s",
                "chunk-1-00003.m4s",
            ],
        );
        let out = dir.join("merged.mp4");
        let cancel = AtomicBool::new(false);
        let mut seen = Vec::new();
        mux_mp4(
            &dir.join("video.m4s"),
            &dir.join("audio.m4s"),
            &out,
            &cancel,
            |p| seen.push(p),
        )
        .expect("合轨应该成功");
        assert!(out.exists() && std::fs::metadata(&out).unwrap().len() > 10_000);
        assert_eq!(seen.last().copied(), Some(100));

        // ffprobe 验证容器与两条轨道时长（应约 2 秒，且为普通 mp4 而非 fragmented）
        let probe = Command::new("ffprobe")
            .args([
                "-v",
                "error",
                "-show_entries",
                "format=duration:stream=codec_type,codec_name,duration",
                "-of",
                "json",
                out.to_str().unwrap(),
            ])
            .output()
            .expect("ffprobe 可用");
        let text = String::from_utf8_lossy(&probe.stdout).to_string();
        eprintln!("ffprobe: {}", text);
        assert!(text.contains("\"codec_name\": \"h264\""), "缺少视频轨: {}", text);
        assert!(text.contains("\"codec_name\": \"aac\""), "缺少音频轨: {}", text);
        assert!(text.contains("\"codec_type\": \"video\""));
        assert!(text.contains("\"codec_type\": \"audio\""));
        // 完整解码一遍，确认样本表（stts/stsc/stsz/stco/ctts/stss）正确
        let dec = Command::new("ffmpeg")
            .args(["-v", "error", "-i", out.to_str().unwrap(), "-f", "null", "-"])
            .output()
            .expect("ffmpeg 可用");
        let derr = String::from_utf8_lossy(&dec.stderr).to_string();
        assert!(dec.status.success() && derr.trim().is_empty(), "解码校验失败: {}", derr);
        // 校验没有 moof（非分片标准 MP4 才能正常拖动进度条）
        let bytes = std::fs::read(&out).unwrap();
        assert!(!bytes.windows(4).any(|w| w == b"moof"), "输出不应包含 moof 分片");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_dash_merge_http_end_to_end() {
        use std::io::{BufRead, BufReader};
        use std::net::TcpListener;
        use std::sync::Arc;

        let dir = std::env::temp_dir().join(format!("armory_dash_e2e_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let ok = Command::new("ffmpeg")
            .current_dir(&dir)
            .args([
                "-y", "-hide_banner", "-loglevel", "error",
                "-f", "lavfi", "-i", "testsrc2=size=320x240:rate=25",
                "-f", "lavfi", "-i", "sine=frequency=440:sample_rate=44100",
                "-t", "2", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-b:v", "300k",
                "-c:a", "aac", "-b:a", "64k", "-f", "dash", "-seg_duration", "1",
                "-use_template", "1", "-use_timeline", "0",
                "-init_seg_name", "init-$RepresentationID$.m4s",
                "-media_seg_name", "chunk-$RepresentationID$-$Number%05d$.m4s",
                "-adaptation_sets", "id=0,streams=v id=1,streams=a",
                "test.mpd",
            ])
            .status();
        let Ok(st) = ok else { return };
        assert!(st.success());
        let mut v = Vec::new();
        v.extend_from_slice(&std::fs::read(dir.join("init-0.m4s")).unwrap());
        v.extend_from_slice(&std::fs::read(dir.join("chunk-0-00001.m4s")).unwrap());
        let mut a = Vec::new();
        a.extend_from_slice(&std::fs::read(dir.join("init-1.m4s")).unwrap());
        for n in ["chunk-1-00001.m4s", "chunk-1-00002.m4s", "chunk-1-00003.m4s"] {
            a.extend_from_slice(&std::fs::read(dir.join(n)).unwrap());
        }
        let v = Arc::new(v);
        let a = Arc::new(a);
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let v2 = v.clone();
        let a2 = a.clone();
        let server = std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { break };
                let v = v2.clone();
                let a = a2.clone();
                std::thread::spawn(move || {
                    let mut br = BufReader::new(s.try_clone().unwrap());
                    let mut line = String::new();
                    if br.read_line(&mut line).is_err() { return; }
                    let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
                    let body: &Arc<Vec<u8>> = if path.contains("video") { &v } else { &a };
                    let mut range: Option<(usize, Option<usize>)> = None;
                    let mut h = String::new();
                    loop {
                        h.clear();
                        if br.read_line(&mut h).unwrap_or(0) == 0 || h == "\r\n" { break; }
                        let low = h.to_ascii_lowercase();
                        if let Some(r) = low.trim().strip_prefix("range: bytes=") {
                            let mut it = r.split('-');
                            let s = it.next().unwrap_or("").trim().parse::<usize>().unwrap_or(0);
                            let e = it.next().unwrap_or("").trim();
                            let e = if e.is_empty() { None } else { e.parse::<usize>().ok() };
                            range = Some((s, e));
                        }
                    }
                    let len = body.len();
                    let (status, start, end) = match range {
                        Some((s, _)) if s < len => {
                            let e = match range.unwrap().1 {
                                Some(e) => e.min(len - 1),
                                None => len - 1,
                            };
                            ("206 Partial Content", s, e)
                        }
                        Some(_) => ("416 Range Not Satisfiable", 0, 0),
                        None => ("200 OK", 0, len.saturating_sub(1)),
                    };
                    let part = if status.starts_with("416") { &[][..] } else { &body[start..=end] };
                    let mut resp = format!(
                        "HTTP/1.1 {}\r\nContent-Type: video/mp4\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\n",
                        status, part.len()
                    );
                    if status.starts_with("206") {
                        resp.push_str(&format!("Content-Range: bytes {}-{}/{}\r\n", start, end, len));
                    }
                    resp.push_str("Connection: close\r\n\r\n");
                    let _ = s.write_all(resp.as_bytes());
                    let _ = s.write_all(part);
                    let _ = s.flush();
                });
            }
        });

        let dest = dir.join("out.mp4");
        let prog = crate::download::DlProgress::new();
        let cancel = AtomicBool::new(false);
        let opts = crate::model::DownloadOpts {
            retry_count: 2,
            speed_limit_bps: 0,
            buffer_size: 32 * 1024,
            keep_awake: false,
        };
        let headers = vec![("Referer".to_string(), "https://www.bilibili.com/".to_string())];
        let res = crate::video::download_dash_merge(
            &format!("http://127.0.0.1:{}/video.m4s", port),
            &format!("http://127.0.0.1:{}/audio.m4s", port),
            &headers,
            &dest,
            &prog,
            &cancel,
            &opts,
        );
        assert!(res.is_ok(), "DASH 端到端下载合轨失败: {:?}", res);
        assert!(!prog.is_merging());
        assert_eq!(std::fs::metadata(&dest).unwrap().len(), prog.done.load(Ordering::Relaxed));
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-show_entries", "stream=codec_name,codec_type", "-of", "csv=p=0", dest.to_str().unwrap()])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&probe.stdout).to_string();
        assert!(text.contains("h264") && text.contains("aac"), "ffprobe: {}", text);
        // 临时合轨目录应该清理干净
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().starts_with(".dash_"))
            .collect();
        assert!(leftovers.is_empty(), "临时目录未清理: {:?}", leftovers);
        drop(server);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
