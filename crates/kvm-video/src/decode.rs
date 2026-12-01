//! MJPEG decoding.
//!
//! Many UVC devices send "AVI1" Motion-JPEG frames that omit the Huffman
//! tables (DHT) and rely on the standard tables from ITU-T T.81 Annex K.
//! Frames without a DHT segment get the standard tables inserted before
//! decoding.

use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

#[derive(Debug, thiserror::Error)]
#[error("JPEG decode failed: {0}")]
pub struct DecodeError(pub String);

const DC_LUM_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_CHR_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_LUM_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const AC_LUM_VALS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];
const AC_CHR_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_CHR_VALS: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
    0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
    0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
    0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

/// The standard DHT segment (all four tables).
fn standard_dht() -> Vec<u8> {
    let tables: [(u8, &[u8; 16], &[u8]); 4] = [
        (0x00, &DC_LUM_BITS, &DC_VALS),
        (0x10, &AC_LUM_BITS, &AC_LUM_VALS),
        (0x01, &DC_CHR_BITS, &DC_VALS),
        (0x11, &AC_CHR_BITS, &AC_CHR_VALS),
    ];
    let mut body = Vec::new();
    for (class_id, bits, vals) in tables {
        body.push(class_id);
        body.extend_from_slice(bits);
        body.extend_from_slice(vals);
    }
    let len = (body.len() + 2) as u16;
    let mut seg = vec![0xFF, 0xC4];
    seg.extend_from_slice(&len.to_be_bytes());
    seg.extend(body);
    seg
}

/// Walk the marker segments up to SOS. Returns (has_dht, sos_offset).
fn scan_markers(data: &[u8]) -> Option<(bool, usize)> {
    if data.len() < 4 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    let mut has_dht = false;
    while i + 4 <= data.len() {
        if data[i] != 0xFF {
            return None;
        }
        let marker = data[i + 1];
        if marker == 0xFF {
            i += 1; // fill byte
            continue;
        }
        if marker == 0xDA {
            return Some((has_dht, i));
        }
        if marker == 0xC4 {
            has_dht = true;
        }
        let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
        if len < 2 {
            return None;
        }
        i += 2 + len;
    }
    None
}

/// Return the frame with standard Huffman tables inserted if it has none.
pub fn ensure_huffman_tables(data: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    match scan_markers(data) {
        Some((false, sos)) => {
            let dht = standard_dht();
            let mut v = Vec::with_capacity(data.len() + dht.len());
            v.extend_from_slice(&data[..sos]);
            v.extend_from_slice(&dht);
            v.extend_from_slice(&data[sos..]);
            std::borrow::Cow::Owned(v)
        }
        _ => std::borrow::Cow::Borrowed(data),
    }
}

/// Decode a JPEG to RGBA into `out` (resized as needed). Returns (w, h).
pub fn decode_rgba(data: &[u8], out: &mut Vec<u8>) -> Result<(u32, u32), DecodeError> {
    let data = ensure_huffman_tables(data);
    let opts = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_strict_mode(false)
        .set_max_width(8192)
        .set_max_height(8192);
    let mut dec = JpegDecoder::new_with_options(std::io::Cursor::new(data.as_ref()), opts);
    dec.decode_headers()
        .map_err(|e| DecodeError(format!("{e:?}")))?;
    let info = dec
        .info()
        .ok_or_else(|| DecodeError("no image info".into()))?;
    let (w, h) = (info.width as u32, info.height as u32);
    let size = dec
        .output_buffer_size()
        .ok_or_else(|| DecodeError("unknown output size".into()))?;
    if size != (w as usize) * (h as usize) * 4 {
        return Err(DecodeError(format!(
            "unexpected output size {size} for {w}x{h}"
        )));
    }
    out.resize(size, 0);
    dec.decode_into(out)
        .map_err(|e| DecodeError(format!("{e:?}")))?;
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_jpeg(w: u16, h: u16) -> (Vec<u8>, Vec<u8>) {
        let mut rgb = Vec::new();
        for y in 0..h {
            for x in 0..w {
                rgb.extend_from_slice(&[(x * 255 / w) as u8, (y * 255 / h) as u8, 128]);
            }
        }
        let mut jpg = Vec::new();
        jpeg_encoder::Encoder::new(&mut jpg, 90)
            .encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        (jpg, rgb)
    }

    fn strip_dht(data: &[u8]) -> Vec<u8> {
        let mut out = data[..2].to_vec();
        let mut i = 2;
        loop {
            let marker = data[i + 1];
            if marker == 0xDA {
                out.extend_from_slice(&data[i..]);
                return out;
            }
            let len = u16::from_be_bytes([data[i + 2], data[i + 3]]) as usize;
            if marker != 0xC4 {
                out.extend_from_slice(&data[i..i + 2 + len]);
            }
            i += 2 + len;
        }
    }

    #[test]
    fn table_sizes_match_bit_counts() {
        let sum = |b: &[u8; 16]| b.iter().map(|&x| x as usize).sum::<usize>();
        assert_eq!(sum(&DC_LUM_BITS), DC_VALS.len());
        assert_eq!(sum(&DC_CHR_BITS), DC_VALS.len());
        assert_eq!(sum(&AC_LUM_BITS), AC_LUM_VALS.len());
        assert_eq!(sum(&AC_CHR_BITS), AC_CHR_VALS.len());
    }

    #[test]
    fn decodes_and_matches_source() {
        let (jpg, rgb) = sample_jpeg(64, 48);
        let mut out = Vec::new();
        assert_eq!(decode_rgba(&jpg, &mut out).unwrap(), (64, 48));
        let mut max_err = 0;
        for (o, i) in out.as_chunks::<4>().0.iter().zip(rgb.as_chunks::<3>().0) {
            for c in 0..3 {
                max_err = max_err.max((o[c] as i32 - i[c] as i32).abs());
            }
            assert_eq!(o[3], 255);
        }
        assert!(max_err < 24, "max error {max_err}");
    }

    #[test]
    fn frames_without_dht_decode_with_standard_tables() {
        let (jpg, _) = sample_jpeg(32, 32);
        let stripped = strip_dht(&jpg);
        assert!(scan_markers(&stripped).is_some_and(|(has, _)| !has));
        let mut a = Vec::new();
        let mut b = Vec::new();
        decode_rgba(&jpg, &mut a).unwrap();
        decode_rgba(&stripped, &mut b).unwrap();
        assert_eq!(
            a, b,
            "jpeg-encoder writes the standard tables, so output must be identical"
        );
    }

    #[test]
    fn garbage_is_an_error_not_a_panic() {
        let mut out = Vec::new();
        assert!(decode_rgba(&[], &mut out).is_err());
        assert!(decode_rgba(&[0xFF, 0xD8, 0xFF, 0xDA, 0, 2, 1, 2, 3], &mut out).is_err());
        let (jpg, _) = sample_jpeg(16, 16);
        let _ = decode_rgba(&jpg[..jpg.len() / 2], &mut out);
        let mut s: u32 = 7;
        for _ in 0..200 {
            let mut corrupt = jpg.clone();
            for _ in 0..8 {
                s = s.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let i = (s as usize >> 8) % corrupt.len();
                corrupt[i] ^= (s >> 3) as u8;
            }
            let _ = decode_rgba(&corrupt, &mut out);
        }
    }
}
