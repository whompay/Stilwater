// SPDX-License-Identifier: Apache-2.0
//! sound61: Microsoft ADPCM decoder for XACT ADPCM waves (SR2 PC wave banks, mini-format tag 2).
//!
//! VERIFIED (probe_audio.txt, s61): SR2 PC banks Movement/Animation/Other*/Weapons/Ambients/SR2_VOC_* store
//! most waves as tag 2 with align field 48: XACT block align = (field + 22) * channels = 70 B mono, 128
//! samples per block; play_length = blocks * 70 exactly (Movement wave 0: 7424 samples = 58 blocks = 4060 B).
//! Block = per channel predictor u8, delta i16, sample1 i16, sample2 i16, then 4-bit nibbles (high first,
//! channels interleaved). Standard MS ADPCM coefficient + adaptation tables.

const COEF: [(i32, i32); 7] = [(256, 0), (512, -256), (0, 0), (192, 64), (240, 0), (460, -208), (392, -232)];
const ADAPT: [i32; 16] = [230, 230, 230, 230, 307, 409, 512, 614, 768, 614, 512, 409, 307, 230, 230, 230];

/// XACT mini-format ADPCM block align from the 8-bit align field.
pub fn xact_block_align(align_field: u8, channels: u8) -> usize { (align_field as usize + 22) * channels.max(1) as usize }

/// Samples (per channel) in one block.
pub fn samples_per_block(block_align: usize, channels: usize) -> usize {
    let ch = channels.max(1);
    if block_align < 7 * ch { return 0; }
    (block_align - 7 * ch) * 2 / ch + 2
}

/// Decode `data` (whole blocks) to interleaved i16; `max_frames` trims the padded tail.
pub fn decode(data: &[u8], channels: u8, block_align: usize, max_frames: Option<usize>) -> Vec<i16> {
    let ch = channels.clamp(1, 2) as usize;
    let spb = samples_per_block(block_align, ch);
    if spb == 0 { return Vec::new(); }
    let mut out = Vec::with_capacity(data.len() / block_align.max(1) * spb * ch + spb * ch);
    for blk in data.chunks(block_align) {
        if blk.len() < 7 * ch { break; }
        let rd = |o: usize| i16::from_le_bytes([blk[o], blk[o + 1]]) as i32;
        let mut pred = [0usize; 2];
        let mut delta = [0i32; 2];
        let mut s1 = [0i32; 2];
        let mut s2 = [0i32; 2];
        for c in 0..ch {
            pred[c] = (blk[c] as usize).min(6);
            delta[c] = rd(ch + c * 2);
            s1[c] = rd(3 * ch + c * 2);
            s2[c] = rd(5 * ch + c * 2);
        }
        for c in 0..ch { out.push(s2[c] as i16); }
        for c in 0..ch { out.push(s1[c] as i16); }
        let total = (spb - 2) * ch;
        let mut n = 0usize;
        'b: for &b in &blk[7 * ch..] {
            for nib in [b >> 4, b & 15] {
                if n >= total { break 'b; }
                let c = n % ch;
                let u = nib as i32;
                let sn = if u & 8 != 0 { u - 16 } else { u };
                let (c1, c2) = COEF[pred[c]];
                let p = (((s1[c] * c1 + s2[c] * c2) >> 8) + sn * delta[c]).clamp(-32768, 32767);
                s2[c] = s1[c];
                s1[c] = p;
                delta[c] = ((ADAPT[u as usize] * delta[c]) >> 8).max(16);
                out.push(p as i16);
                n += 1;
            }
        }
    }
    if let Some(m) = max_frames { out.truncate(m * ch); }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn silent_block() {
        // mono block: pred 0, delta 16, s1 0, s2 0, nibbles 0 -> 128 zero samples
        let mut b = vec![0u8; 70];
        b[1] = 16;
        let o = super::decode(&b, 1, 70, None);
        assert_eq!(o.len(), 128);
        assert!(o.iter().all(|&s| s == 0));
    }
}
