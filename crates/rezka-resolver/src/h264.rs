//! Разрешение из H.264 SPS (FR-018).
//!
//! Сайт отдаёт HLS с TS-сегментами (`seg-N-v1-a1.ts`), поэтому ни master-
//! плейлиста с `RESOLUTION`, ни `moov` в файле нет. Ширина и высота кадра
//! лежат в SPS (`nal_unit_type = 7`) — это единственный достоверный источник
//! реального качества.
//!
//! Разбор идёт по началу первого сегмента: SPS приходит в первых килобайтах
//! (перед первым IDR-кадром), скачивать сегмент целиком не нужно.

/// Минимальный правдоподобный размер кадра.
const MIN_SIDE: u32 = 16;
/// Максимальный правдоподобный размер кадра (8K).
const MAX_SIDE: u32 = 8192;
/// Предохранитель от циклов с мусорным числом элементов.
const MAX_LOOP: u32 = 256;

/// Ищет разрешение в потоке H.264 (TS/PES/Annex B).
///
/// Сканируются стартовые коды `00 00 01`; берётся первый SPS, из которого
/// удалось получить правдоподобные размеры. `None` — SPS нет или он битый.
pub fn resolution(data: &[u8]) -> Option<(u32, u32)> {
    for (index, window) in data.windows(3).enumerate() {
        if window != [0, 0, 1] {
            continue;
        }
        let nal_start = index + 3;
        let Some(header) = data.get(nal_start) else {
            break;
        };
        if header & 0x1F != 7 {
            continue;
        }
        let end = data[nal_start..]
            .windows(3)
            .position(|window| window == [0, 0, 1])
            .map_or(data.len(), |offset| nal_start + offset);
        if let Some(resolution) = parse_sps(&data[nal_start..end]) {
            return Some(resolution);
        }
    }
    None
}

/// Разбирает SPS (начиная с `nal_unit_header`) и возвращает размер кадра.
fn parse_sps(nal: &[u8]) -> Option<(u32, u32)> {
    let rbsp = remove_emulation_prevention(nal.get(1..)?);
    let mut bits = BitReader::new(&rbsp);

    let profile_idc = bits.bits(8)?;
    bits.bits(8)?; // constraint flags
    bits.bits(8)?; // level_idc
    bits.ue()?; // seq_parameter_set_id

    let mut chroma_format_idc = 1;
    if matches!(
        profile_idc,
        100 | 110 | 122 | 244 | 44 | 83 | 86 | 118 | 128 | 138 | 139 | 134 | 135
    ) {
        chroma_format_idc = bits.ue()?;
        if chroma_format_idc == 3 {
            bits.bit()?; // separate_colour_plane_flag
        }
        bits.ue()?; // bit_depth_luma_minus8
        bits.ue()?; // bit_depth_chroma_minus8
        bits.bit()?; // qpprime_y_zero_transform_bypass_flag
        if bits.bit()? == 1 {
            // seq_scaling_matrix_present_flag
            let count = if chroma_format_idc != 3 { 8 } else { 12 };
            for index in 0..count {
                if bits.bit()? == 1 {
                    skip_scaling_list(&mut bits, if index < 6 { 16 } else { 64 })?;
                }
            }
        }
    }

    bits.ue()?; // log2_max_frame_num_minus4
    match bits.ue()? {
        0 => {
            bits.ue()?; // log2_max_pic_order_cnt_lsb_minus4
        }
        1 => {
            bits.bit()?; // delta_pic_order_always_zero_flag
            bits.se()?; // offset_for_non_ref_pic
            bits.se()?; // offset_for_top_to_bottom_field
            let count = bits.ue()?.min(MAX_LOOP);
            for _ in 0..count {
                bits.se()?;
            }
        }
        _ => {}
    }
    bits.ue()?; // max_num_ref_frames
    bits.bit()?; // gaps_in_frame_num_value_allowed_flag

    let width_mbs = bits.ue()?.checked_add(1)?;
    let height_map_units = bits.ue()?.checked_add(1)?;
    if width_mbs > MAX_SIDE / 16 || height_map_units > MAX_SIDE / 16 {
        return None;
    }

    let frame_mbs_only = bits.bit()?;
    if frame_mbs_only == 0 {
        bits.bit()?; // mb_adaptive_frame_field_flag
    }
    bits.bit()?; // direct_8x8_inference_flag

    let (mut crop_left, mut crop_right, mut crop_top, mut crop_bottom) = (0, 0, 0, 0);
    if bits.bit()? == 1 {
        crop_left = bits.ue()?;
        crop_right = bits.ue()?;
        crop_top = bits.ue()?;
        crop_bottom = bits.ue()?;
    }

    let (sub_width, sub_height) = match chroma_format_idc {
        0 | 3 => (1, 1),
        2 => (2, 1),
        _ => (2, 2),
    };

    let width = width_mbs * 16;
    let height = (2 - frame_mbs_only) * height_map_units * 16;
    let crop_x = crop_left.checked_add(crop_right)?.checked_mul(sub_width)?;
    let crop_y = crop_top.checked_add(crop_bottom)?.checked_mul(sub_height)?;
    let width = width.checked_sub(crop_x)?;
    let height = height.checked_sub(crop_y)?;

    ((MIN_SIDE..=MAX_SIDE).contains(&width) && (MIN_SIDE..=MAX_SIDE).contains(&height))
        .then_some((width, height))
}

/// Пропускает `scaling_list` (delta-кодирование, SPEC H.264 7.3.2.1.1.1).
fn skip_scaling_list(bits: &mut BitReader<'_>, size: u32) -> Option<()> {
    let mut last_scale: i32 = 8;
    let mut next_scale: i32 = 8;
    for _ in 0..size {
        if next_scale != 0 {
            let delta = bits.se()?;
            next_scale = (last_scale + delta + 256).rem_euclid(256);
        }
        if next_scale != 0 {
            last_scale = next_scale;
        }
    }
    Some(())
}

/// Удаляет байты предотвращения эмуляции (`00 00 03` → `00 00`).
fn remove_emulation_prevention(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut index = 0;
    while index < nal.len() {
        if index + 2 < nal.len() && nal[index] == 0 && nal[index + 1] == 0 && nal[index + 2] == 3 {
            out.push(0);
            out.push(0);
            index += 3;
        } else {
            out.push(nal[index]);
            index += 1;
        }
    }
    out
}

/// Читатель битов RBSP; любое чтение за границей — `None`.
struct BitReader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, position: 0 }
    }

    fn bit(&mut self) -> Option<u32> {
        let byte = *self.data.get(self.position / 8)?;
        let shift = 7 - (self.position % 8);
        self.position += 1;
        Some(u32::from((byte >> shift) & 1))
    }

    fn bits(&mut self, count: u32) -> Option<u32> {
        let mut value = 0u32;
        for _ in 0..count {
            value = (value << 1) | self.bit()?;
        }
        Some(value)
    }

    /// Беззнаковый Exp-Golomb (`ue(v)`).
    fn ue(&mut self) -> Option<u32> {
        let mut zeros = 0;
        while self.bit()? == 0 {
            zeros += 1;
            if zeros > 31 {
                return None;
            }
        }
        let suffix = if zeros == 0 { 0 } else { self.bits(zeros)? };
        Some((1u32 << zeros) - 1 + suffix)
    }

    /// Знаковый Exp-Golomb (`se(v)`).
    fn se(&mut self) -> Option<i32> {
        let value = self.ue()? as i32;
        Some(if value % 2 == 0 {
            -(value / 2)
        } else {
            (value + 1) / 2
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Реальный SPS из потока HDrezka с меткой `1080p` (фактически 720p).
    const REAL_720P_SPS: &[u8] = &[
        0x67, 0x64, 0x00, 0x29, 0xac, 0xd9, 0x40, 0x50, 0x05, 0xbb, 0x01, 0x10, 0x00, 0x00, 0x3e,
        0x90, 0x00, 0x0b, 0xb8, 0x00, 0xf1, 0x83, 0x19, 0x60,
    ];

    #[test]
    fn reads_real_sps_resolution() {
        let mut stream = vec![0x00, 0x00, 0x01];
        stream.extend_from_slice(REAL_720P_SPS);
        stream.extend_from_slice(&[0x00, 0x00, 0x01, 0x65, 0x88]);
        assert_eq!(resolution(&stream), Some((1280, 720)));
    }

    #[test]
    fn finds_sps_after_garbage() {
        let mut stream = vec![0x47; 64];
        stream.extend_from_slice(&[0x00, 0x00, 0x01]);
        stream.extend_from_slice(REAL_720P_SPS);
        assert_eq!(resolution(&stream), Some((1280, 720)));
    }

    #[test]
    fn ignores_non_sps_nals() {
        let stream = [
            0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x00, 0x00, 0x01, 0x41, 0x9a,
        ];
        assert_eq!(resolution(&stream), None);
    }

    #[test]
    fn rejects_truncated_sps() {
        let mut stream = vec![0x00, 0x00, 0x01];
        stream.extend_from_slice(&REAL_720P_SPS[..6]);
        assert_eq!(resolution(&stream), None);
    }

    #[test]
    fn rejects_empty_input() {
        assert_eq!(resolution(&[]), None);
    }

    #[test]
    fn removes_emulation_prevention_bytes() {
        let data = [0x00, 0x00, 0x03, 0x01, 0x00, 0x00, 0x03, 0x00];
        assert_eq!(
            remove_emulation_prevention(&data),
            vec![0x00, 0x00, 0x01, 0x00, 0x00, 0x00]
        );
    }

    #[test]
    fn bit_reader_reads_ue_and_se() {
        // 1 → ue=0; 010 → ue=1; 011 → ue=2; 00100 → ue=3
        let mut bits = BitReader::new(&[0b1010_0110, 0b0100_0000]);
        assert_eq!(bits.ue(), Some(0));
        assert_eq!(bits.ue(), Some(1));
        assert_eq!(bits.ue(), Some(2));
        assert_eq!(bits.ue(), Some(3));
    }

    #[test]
    fn bit_reader_does_not_read_past_end() {
        let mut bits = BitReader::new(&[0x00]);
        assert_eq!(bits.bits(9), None);
    }
}
