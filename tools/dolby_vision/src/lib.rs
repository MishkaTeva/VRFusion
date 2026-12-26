use dolby_vision::rpu::{
    dovi_rpu::DoviRpu,
    extension_metadata::blocks::{
        ExtMetadataBlock, ExtMetadataBlockLevel1, ExtMetadataBlockLevel6,
    },
    generate::{GenerateConfig, GenerateProfile},
    vdr_dm_data::CmVersion,
};
use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    ptr,
};

pub const ABI_VERSION: u32 = 1;
pub const MAX_NAL_BYTES: usize = 512;
const SCENE_REFRESH: u32 = 1;

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct VrfusionDoviStats {
    pub measured_min: u16,
    pub measured_max: u16,
    pub measured_avg: u16,
    pub encoded_min: u16,
    pub encoded_max: u16,
    pub encoded_avg: u16,
    pub normalized: u16,
    pub reserved: u16,
}

fn pq_code(nits: f32) -> u16 {
    // SMPTE ST 2084: full-range 12 bit PQ, nits measured in [0,203].
    let t = (f64::from(nits) / 10000.0).powf(2610.0 / 16384.0);
    let pq =
        ((3424.0 / 4096.0 + 2413.0 / 128.0 * t) / (1.0 + 2392.0 / 128.0 * t)).powf(2523.0 / 32.0);
    (pq * 4095.0).round() as u16
}

fn encode(flags: u32, min: f32, max: f32, avg: f32) -> Result<(Vec<u8>, VrfusionDoviStats), i32> {
    if flags & !SCENE_REFRESH != 0
        || ![min, max, avg].iter().all(|v| v.is_finite())
        || min < 0.0
        || max > 203.0
        || min > avg
        || avg > max
    {
        return Err(-1);
    }
    // Uniform/flat-limited frames often share luminance values. Reuse only
    // identical f32 inputs; the exact PQ formula is unchanged for every other value.
    let min_pq = pq_code(min);
    let max_pq = if max.to_bits() == min.to_bits() { min_pq } else { pq_code(max) };
    let avg_pq = if avg.to_bits() == min.to_bits() { min_pq }
        else if avg.to_bits() == max.to_bits() { max_pq }
        else { pq_code(avg) };
    let measured = (min_pq, max_pq, avg_pq);
    // This is the explicitly documented upstream CM2.9 normalization, NOT a measurement.
    // Never claim that floors represent measured luminance. No creative trim is generated.
    let l1 = ExtMetadataBlockLevel1::from_stats_cm_version(
        measured.0,
        measured.1,
        measured.2,
        CmVersion::V29,
    );
    let represented = (l1.min_pq, l1.max_pq, l1.avg_pq);
    let stats = VrfusionDoviStats {
        measured_min: measured.0,
        measured_max: measured.1,
        measured_avg: measured.2,
        encoded_min: represented.0,
        encoded_max: represented.1,
        encoded_avg: represented.2,
        normalized: u16::from(measured != represented),
        reserved: 0,
    };
    // Match native PQ DV base: 1000-nit synthetic reference mastering envelope,
    // 0.0001-nit minimum. Infinite live sequence CLL/FALL unknown, not invented.
    let cfg = GenerateConfig {
        profile: GenerateProfile::Profile81,
        cm_version: CmVersion::V29,
        level6: Some(ExtMetadataBlockLevel6 {
            max_display_mastering_luminance: 1000,
            min_display_mastering_luminance: 1,
            max_content_light_level: 0,
            max_frame_average_light_level: 0,
        }),
        default_metadata_blocks: vec![ExtMetadataBlock::Level1(l1)],
        ..Default::default()
    };
    let mut rpu = DoviRpu::profile81_config(&cfg).map_err(|_| -3)?;
    rpu.vdr_dm_data
        .as_mut()
        .ok_or(-3)?
        .set_scene_cut(flags & SCENE_REFRESH != 0);
    let nal = rpu.write_hevc_unspec62_nalu().map_err(|_| -3)?;
    if nal.len() < 3 || nal[..2] != [0x7c, 1] || nal.len() + 4 > MAX_NAL_BYTES {
        return Err(-3);
    }
    // Keep the upstream NAL allocation; the caller owns the Annex B
    // destination. No second temporary Vec or full-payload intermediate copy.
    Ok((nal, stats))
}

#[unsafe(no_mangle)]
pub extern "C" fn vrfusion_dovi_abi_version() -> u32 {
    ABI_VERSION
}

/// Experimental single-layer P8.1 RPU serialization. Caller owns valid, disjoint
/// memory buffers. No external I/O, no global state, no previous-frame dependence.
/// Return 0 success, -1 invalid input, -2 bad buffers, -3 serialization failure,
/// -4 internal panic. On failure `written` is zero if non-null/aligned and no
/// bytes are copied into out. stats has defined data only after success.
/// # Safety
/// Caller must supply writable, non-null, disjoint, aligned pointers with valid
/// lifetimes; `out` must contain at least `capacity` writable bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn vrfusion_dovi_make_rpu(
    flags: u32,
    min_nits: f32,
    max_nits: f32,
    mean_nits: f32,
    out: *mut u8,
    capacity: u32,
    written: *mut u32,
    stats: *mut VrfusionDoviStats,
) -> i32 {
    if written.is_null() || !written.is_aligned() {
        return -2;
    }
    unsafe { ptr::write(written, 0) };
    if out.is_null() || stats.is_null() || !stats.is_aligned() || capacity < (MAX_NAL_BYTES as u32)
    {
        return -2;
    }
    let result = catch_unwind(AssertUnwindSafe(|| {
        encode(flags, min_nits, max_nits, mean_nits)
    }));
    match result {
        Ok(Ok((nal, s))) => {
            // The NAL length and caller's complete output capacity were
            // validated before writing any bytes; failure has no partial output.
            unsafe {
                ptr::copy_nonoverlapping([0, 0, 0, 1].as_ptr(), out, 4);
                ptr::copy_nonoverlapping(nal.as_ptr(), out.add(4), nal.len());
                ptr::write(stats, s);
                ptr::write(written, (nal.len() + 4) as u32)
            };
            0
        }
        Ok(Err(code)) => code,
        Err(_) => -4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn verify(min: f32, max: f32, avg: f32, flags: u32) -> VrfusionDoviStats {
        let (nal, s) = encode(flags, min, max, avg).unwrap();
        assert_eq!(&nal[..2], &[0x7c, 1]);
        let rpu = DoviRpu::parse_unspec62_nalu(&nal).unwrap();
        assert_eq!(rpu.dovi_profile, 8);
        assert!(rpu.header.disable_residual_flag);
        let dm = rpu.vdr_dm_data.unwrap();
        assert_eq!(dm.scene_refresh_flag, u64::from(flags & 1));
        let Some(ExtMetadataBlock::Level1(l1)) = dm.get_block(1) else {
            panic!("missing L1")
        };
        assert_eq!(
            (l1.min_pq, l1.max_pq, l1.avg_pq),
            (s.encoded_min, s.encoded_max, s.encoded_avg)
        );
        let Some(ExtMetadataBlock::Level6(l6)) = dm.get_block(6) else {
            panic!("missing L6")
        };
        assert_eq!(
            (
                l6.max_display_mastering_luminance,
                l6.min_display_mastering_luminance,
                l6.max_content_light_level,
                l6.max_frame_average_light_level
            ),
            (1000, 1, 0, 0)
        );
        assert!(dm.get_block(2).is_none());
        assert!(dm.get_block(8).is_none());
        s
    }
    #[test]
    fn black() {
        let s = verify(0.0, 0.0, 0.0, 1);
        assert_eq!((s.measured_min, s.measured_max, s.measured_avg), (0, 0, 0));
        assert_eq!(
            (s.encoded_min, s.encoded_max, s.encoded_avg, s.normalized),
            (0, 2081, 819, 1)
        );
    }
    #[test]
    fn dark() {
        let s = verify(0.001, 0.02, 0.005, 0);
        assert_eq!(s.normalized, 1);
        assert_eq!(s.encoded_max, 2081);
        assert_eq!(s.encoded_avg, 819);
    }
    #[test]
    fn white() {
        let s = verify(203.0, 203.0, 203.0, 1);
        assert_eq!(s.normalized, 1);
        assert_eq!(s.encoded_min, 12);
        assert_eq!(s.encoded_avg, s.encoded_max - 1);
    }
    #[test]
    fn bright_varied() {
        let a = verify(0.0, 180.0, 50.0, 1);
        let b = verify(0.0, 203.0, 100.0, 0);
        assert_eq!(a.normalized, 0);
        assert_eq!(b.normalized, 0);
        assert_ne!(a, b);
    }
    #[test]
    fn reject_bad() {
        for (flags, min, max, avg) in [
            (0, f32::NAN, 0., 0.),
            (0, 0., f32::INFINITY, 0.),
            (0, -1., 1., 0.),
            (0, 0., 204., 10.),
            (0, 2., 4., 1.),
            (0, 0., 1., 2.),
            (2, 0., 0., 0.),
        ] {
            assert_eq!(encode(flags, min, max, avg).unwrap_err(), -1)
        }
    }
    #[test]
    fn annex_b_golden_bytes_and_exact_shared_luminance() {
        // Full baseline ABI bytes, not just a successful parsed result.
        for (flags, min, max, avg, golden) in [
            (1, 0., 0., 0., "000000017c0119080908406136506f003ff801ffc00fffd0000008000006800000400000340000030200000301a2566000035ea2566f9fceb1c256644ca00000100000030080000003008000000301c36224301860a5e308e0514000001a63e5affff000000300000300000300060200f80e15103008004109998080500000030000030000030120c07d00002000000300006a1f109280"),
            (0, 0., 203., 100., "000000017c0119080908406136506f003ff801ffc00fffd0000008000006800000400000340000030200000301c95980000d7a8959be7f3ac7095991328000004000000302000003000200000300070d8890c06182978c23814500000300698f96bfffc000000300000300000300180803e03854403008004a54108080500000030000030000030120c07d0000200000030000cd516eee80"),
        ] {
            let mut out = [0xa5; MAX_NAL_BYTES];
            let mut written = 0;
            let mut stats = VrfusionDoviStats::default();
            let code = unsafe { vrfusion_dovi_make_rpu(flags,min,max,avg,out.as_mut_ptr(),MAX_NAL_BYTES as u32,&mut written,&mut stats) };
            assert_eq!(code, 0);
            let actual: String = out[..written as usize].iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(actual, golden);
            assert!(out[written as usize..].iter().all(|b| *b == 0xa5));
        }
        for (min, max, avg) in [(-0., 0., -0.),(0., 203., 0.),(0.,203.,203.),(1.,1.,1.),(0.001,0.02,0.005)] {
            let (_, stats) = encode(0,min,max,avg).unwrap();
            assert_eq!((stats.measured_min,stats.measured_max,stats.measured_avg),(pq_code(min),pq_code(max),pq_code(avg)));
        }
    }
    #[test]
    fn abi() {
        assert_eq!(std::mem::size_of::<VrfusionDoviStats>(), 16);
        assert_eq!(vrfusion_dovi_abi_version(), 1);
        let mut b = [0xa5; MAX_NAL_BYTES];
        let mut n = 99;
        let mut s = VrfusionDoviStats::default();
        unsafe {
            assert_eq!(
                vrfusion_dovi_make_rpu(1, 0., 0., 0., b.as_mut_ptr(), 32, &mut n, &mut s),
                -2
            );
            assert_eq!(n, 0);
            assert!(b.iter().all(|x| *x == 0xa5));
            assert_eq!(
                vrfusion_dovi_make_rpu(1, 0., 0., 0., b.as_mut_ptr(), 512, &mut n, &mut s),
                0
            );
            assert!(n > 6 && n < 512);
            assert_eq!(s.normalized, 1);
        }
    }
}
