//! Straight-alpha, linear-light RGBA compositing for the software overlay.
//! Constant-source rectangles repeat many identical destinations (e.g. the
//! 3x3 radar cells). Reuse only an exact input/output pair within one draw.
//! This reduces transfer-function work without approximation or a global cache.

#[inline]
fn srgb_to_linear(v: u8) -> f32 {
    let x = v as f32 / 255.0;
    if x <= 0.04045 { x / 12.92 } else { ((x + 0.055) / 1.055).powf(2.4) }
}

#[inline]
fn linear_to_srgb(y: f32) -> u8 {
    let y = y.clamp(0.0, 1.0);
    let x = if y <= 0.0031308 { y * 12.92 } else { 1.055 * y.powf(1.0 / 2.4) - 0.055 };
    (x * 255.0).round().clamp(0.0, 255.0) as u8
}

#[inline]
pub(super) fn source_over(src: [u8; 4], dst: [u8; 4]) -> [u8; 4] {
    if src[3] == 255 { return src; }
    if src[3] == 0 { return dst; }
    let sa = src[3] as f32 / 255.0;
    let da = dst[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 { return dst; }
    let dst_weight = da * (1.0 - sa);
    let mut out = src;
    if da != 0.0 && src[..3] != dst[..3] {
        for ch in 0..3 {
            if src[ch] != dst[ch] {
                let lin = (srgb_to_linear(src[ch]) * sa + srgb_to_linear(dst[ch]) * dst_weight) / out_a;
                out[ch] = linear_to_srgb(lin);
            }
        }
    }
    out[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    out
}

/// One source color per clipped rectangle. The last **input** destination is
/// kept separately from its blended output; pixels already modified by earlier
/// draws are compared again as ordinary fresh inputs. Cache never crosses a
/// source change, never assumes opacity, and never survives this rectangle.
pub(super) struct RectBlend {
    source: [u8; 4],
    previous_destination: [u8; 4],
    previous_output: [u8; 4],
}

impl RectBlend {
    pub(super) fn new(source: [u8; 4]) -> Self {
        Self {
            source,
            previous_destination: [0; 4],
            previous_output: source_over(source, [0; 4]),
        }
    }

    pub(super) fn row(&mut self, rgba: &mut [u8]) {
        debug_assert_eq!(rgba.len() % 4, 0);
        for px in rgba.chunks_exact_mut(4) {
            let destination = [px[0], px[1], px[2], px[3]];
            if destination != self.previous_destination {
                self.previous_destination = destination;
                self.previous_output = source_over(self.source, destination);
            }
            px.copy_from_slice(&self.previous_output);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Independent scalar oracle copied from the original per-pixel Canvas
    // implementation. The rectangle cache must remain bit-identical to it.
    fn original(src: [u8; 4], mut dst: [u8; 4]) -> [u8; 4] {
        let [r, g, b, a] = src;
        if a == 255 {
            return [r, g, b, 255];
        } else if a > 0 {
            let sa = a as f32 / 255.0;
            let da = dst[3] as f32 / 255.0;
            let out_a = sa + da * (1.0 - sa);
            if out_a > 0.0 {
                let dst_weight = da * (1.0 - sa);
                let [dr, dg, db, _] = dst;
                if da == 0.0 || (r == dr && g == dg && b == db) {
                    dst[0] = r;
                    dst[1] = g;
                    dst[2] = b;
                } else {
                    let blend_ch = |src: u8, dst: u8| -> u8 {
                        if src == dst { return src; }
                        let lin = (srgb_to_linear(src) * sa + srgb_to_linear(dst) * dst_weight) / out_a;
                        linear_to_srgb(lin)
                    };
                    dst[0] = blend_ch(r, dr);
                    dst[1] = blend_ch(g, dg);
                    dst[2] = blend_ch(b, db);
                }
                dst[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        dst
    }

    #[test]
    fn exact_source_over_for_all_alpha_pairs_and_transfer_breakpoints() {
        for sa in 0..=255u8 {
            for da in 0..=255u8 {
                let src = [0, 10, 255, sa];
                let dst = [255, 11, 0, da];
                assert_eq!(source_over(src, dst), original(src, dst));
                let src = [127, 128, 10, sa];
                let dst = [128, 128, 11, da];
                assert_eq!(source_over(src, dst), original(src, dst));
            }
        }
    }

    #[test]
    fn repeated_source_cache_never_confuses_input_output_or_alpha_and_restarts_each_draw() {
        // Destination changes, same RGB/different alpha, transparent nonblack
        // values, repeated previous output as a later input, and row boundary.
        let d = [11, 155, 9, 70];
        let s = [177, 42, 244, 153];
        let blended = original(s, d);
        assert_ne!(blended, d);
        let row0 = [d, d, [11,155,9,71], blended, blended, d];
        let row1 = [d, [177,42,244,0], [1,2,3,0], [0;4], blended, blended];
        let mut pixels = [row0, row1].concat().concat();
        let mut expected = pixels.clone();
        for src in [[177,42,244,153], [111,222,10,52], [111,222,10,0], [9,8,7,255], [3,0,1,1]] {
            let mut cache = RectBlend::new(src);
            for row in pixels.chunks_exact_mut(row0.len()*4) { cache.row(row); }
            for px in expected.chunks_exact_mut(4) {
                let dst = [px[0], px[1], px[2], px[3]];
                px.copy_from_slice(&original(src, dst));
            }
            assert_eq!(pixels, expected);
        }
    }
}
