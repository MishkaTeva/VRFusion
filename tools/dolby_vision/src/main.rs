use dolby_vision::rpu::{
    dovi_rpu::DoviRpu,
    extension_metadata::blocks::{
        ExtMetadataBlock, ExtMetadataBlockLevel1, ExtMetadataBlockLevel6,
    },
    generate::{GenerateConfig, GenerateProfile, VideoShot},
    vdr_dm_data::CmVersion,
};
use std::{
    env, fs,
    io::{self, Write},
    path::Path,
};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = env::args().collect();
    let verify_only = a.len() == 4 && a[3] == "--verify";
    if a.len() != 3 && !verify_only {
        return Err("usage: vrfusion_dovi_poc stats.txt output.nals".into());
    }
    let input = fs::read_to_string(&a[1])?;
    let mut rows = input.lines().map(|line| {
        line.split_ascii_whitespace()
            .map(str::parse::<u16>)
            .collect::<Result<Vec<_>, _>>()
    });
    let head = rows.next().ok_or("missing CLL/FALL")??;
    if head.len() != 2 || head[0] > 203 || head[1] > head[0] {
        return Err("bad CLL/FALL".into());
    }
    let mut shots = Vec::new();
    for row in rows {
        let r = row?;
        if r.len() != 3 || r[0] > 12 || r[1] < 2081 || r[1] > 4095 || r[2] < 819 || r[2] >= r[1] {
            return Err(
                "measured L1 not within supported CM2.9 bounds; refuse to clamp/forge".into(),
            );
        }
        shots.push(VideoShot {
            start: shots.len(),
            duration: 1,
            metadata_blocks: vec![ExtMetadataBlock::Level1(ExtMetadataBlockLevel1::new(
                r[0], r[1], r[2],
            ))],
            ..Default::default()
        });
    }
    if shots.is_empty() || shots.len() > 128 {
        return Err("expected 1..128 synthetic frames".into());
    }
    let config = GenerateConfig {
        profile: GenerateProfile::Profile81,
        cm_version: CmVersion::V29,
        length: shots.len(),
        shots,
        level6: Some(ExtMetadataBlockLevel6 {
            max_display_mastering_luminance: 1000,
            min_display_mastering_luminance: 1,
            max_content_light_level: head[0],
            max_frame_average_light_level: head[1],
        }),
        ..Default::default()
    };
    let rpus = config.generate_rpu_list()?;
    let input_nals = if verify_only {
        Some(fs::read(&a[2])?)
    } else {
        None
    };
    let parsed_nals: Vec<&[u8]> = if let Some(bytes) = input_nals.as_deref() {
        let starts: Vec<usize> = bytes
            .windows(4)
            .enumerate()
            .filter_map(|(i, w)| (w == [0, 0, 0, 1]).then_some(i))
            .collect();
        if starts.len() != rpus.len() || starts.first() != Some(&0) {
            return Err("wrong RPU count/framing".into());
        }
        starts
            .iter()
            .enumerate()
            .map(|(i, &s)| &bytes[s + 4..starts.get(i + 1).copied().unwrap_or(bytes.len())])
            .collect()
    } else {
        Vec::new()
    };
    let mut data = Vec::new();
    for (i, rpu) in rpus.iter().enumerate() {
        let nal = if verify_only {
            parsed_nals[i].to_vec()
        } else {
            rpu.write_hevc_unspec62_nalu()?
        };
        if nal.len() < 3 || nal[..2] != [0x7c, 1] {
            return Err("invalid NAL".into());
        }
        let check = DoviRpu::parse_unspec62_nalu(&nal)?;
        if check.dovi_profile != 8 {
            return Err("not profile8".into());
        }
        let dm = check.vdr_dm_data.ok_or("missing dynamic metadata")?;
        let Some(ExtMetadataBlock::Level1(actual)) = dm.get_block(1) else {
            return Err("missing L1".into());
        };
        let ExtMetadataBlock::Level1(expected) = &config.shots[i].metadata_blocks[0] else {
            unreachable!()
        };
        if (actual.min_pq, actual.max_pq, actual.avg_pq)
            != (expected.min_pq, expected.max_pq, expected.avg_pq)
        {
            return Err("L1 changed in serialization".into());
        }
        let Some(ExtMetadataBlock::Level6(actual_l6)) = dm.get_block(6) else {
            return Err("missing L6".into());
        };
        if Some(actual_l6) != config.level6.as_ref() {
            return Err("wrong L6".into());
        }
        data.extend_from_slice(&[0, 0, 0, 1]);
        data.extend_from_slice(&nal);
    }
    if verify_only {
        println!(
            "Verified {} existing RPU NALs against measured L1/L6",
            rpus.len()
        );
        return Ok(());
    }
    let mut output = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(Path::new(&a[2]))?;
    output.write_all(&data)?;
    output.flush()?;
    writeln!(
        io::stdout(),
        "profile8.1 experimental NALs={} bytes={}",
        rpus.len(),
        data.len()
    )?;
    Ok(())
}
