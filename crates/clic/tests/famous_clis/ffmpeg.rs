//! Famous CLI example 9: `ffmpeg`.
//! Exercises `overrides = "both"` (POSIX flags + bare `a.b=v`), algebraic
//! payload value enum (unit + newtype + struct variants), fixed tuples
//! `(u32, u32)` and `(f64, f64, f64)`, strict float `gt`/`lt` bounds,
//! container-level `validate`, and variant-level `validate`.

use std::num::NonZeroU32;

use clic::Clic;

#[derive(Debug, PartialEq, Clic)]
pub enum H264Preset {
    Ultrafast,
    Fast,
    Medium,
    Slow,
}

fn validate_vp9(codec: &VideoCodec) -> Result<(), String> {
    if let VideoCodec::Vp9 {
        crf: 0,
        bitrate_kbps: Some(_),
    } = codec
    {
        return Err("lossless vp9 (crf=0) cannot specify a target bitrate".to_owned());
    }
    Ok(())
}

#[derive(Debug, Default, PartialEq, Clic)]
pub enum VideoCodec {
    #[default]
    Copy,
    H264(H264Preset),
    #[clic(validate = validate_vp9)]
    Vp9 {
        #[clic(default = 30, min = 0, max = 63)]
        crf: u8,
        bitrate_kbps: Option<NonZeroU32>,
    },
}

#[derive(Debug, PartialEq, Clic)]
pub struct VideoOpts {
    #[clic(default = VideoCodec::Copy)]
    pub codec: VideoCodec,
    #[clic(default = (1920, 1080))]
    pub resolution: (u32, u32),
    #[clic(default = 30.0, gt = 0.0_f64, lt = 240.0_f64)]
    pub fps: f64,
    #[clic(default = (1.0, 1.0, 1.0))]
    pub color_balance: (f64, f64, f64),
}

#[derive(Debug, PartialEq, Clic)]
pub struct AudioOpts {
    #[clic(default = "aac")]
    pub codec: String,
    #[clic(default = 128, min = 32, max = 512)]
    pub bitrate_kbps: u16,
    #[clic(default = 1.0, gt = 0.0_f32, lt = 4.0_f32)]
    pub gain: f32,
}

fn validate_ffmpeg(cli: &FfmpegCli) -> Result<(), String> {
    if cli.input.as_path() == cli.output.as_path() {
        return Err("output path must differ from input path".to_owned());
    }
    Ok(())
}

/// Media transcoding CLI modeled after `ffmpeg`.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "ffmpeg",
    version = "7.1",
    overrides = "both",
    validate = validate_ffmpeg
)]
pub struct FfmpegCli {
    #[clic(short = 'i', value_hint = "path")]
    pub input: clic::Path,
    #[clic(short = 'y', no_negate, conflicts_with = "no_overwrite")]
    pub overwrite: bool,
    #[clic(short = 'n')]
    pub no_overwrite: bool,
    pub video: VideoOpts,
    pub audio: AudioOpts,
    #[clic(positional, value_hint = "path")]
    pub output: clic::Path,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome};

    #[test]
    fn ffmpeg_both_overrides_payload_enums_and_tuples() {
        let Outcome::Run(parsed) = FfmpegCli::parse_from(
            [
                "-i",
                "in.mp4",
                "-y",
                "video.fps=60",
                "video.resolution=[1280, 720]",
                "--video.color-balance=[1.1, 1.0, 0.9]",
                "video.codec={ vp9 = { crf = 24, bitrate_kbps = 2500 } }",
                "--audio.bitrate-kbps=192",
                "audio.gain=1.5",
                "out.webm",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(parsed.value.overwrite);
        assert_eq!(parsed.value.video.resolution, (1280, 720));
        assert_eq!(parsed.value.video.fps, 60.0);
        assert_eq!(parsed.value.video.color_balance, (1.1, 1.0, 0.9));
        assert_eq!(
            parsed.value.video.codec,
            VideoCodec::Vp9 {
                crf: 24,
                bitrate_kbps: NonZeroU32::new(2500),
            }
        );
        assert_eq!(parsed.value.audio.bitrate_kbps, 192);
        assert_eq!(parsed.value.audio.gain, 1.5);

        let Outcome::Run(h264) = FfmpegCli::parse_from(
            ["-i", "a.mov", "video.codec={ h264 = \"slow\" }", "b.mp4"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(h264.value.video.codec, VideoCodec::H264(H264Preset::Slow));

        let Outcome::Exit {
            stdout: printed,
            code,
            ..
        } = FfmpegCli::parse_from(
            [
                "--print-config=toml",
                "-i",
                "in.mp4",
                "-y",
                "video.fps=60",
                "video.resolution=[1280, 720]",
                "--video.color-balance=[1.1, 1.0, 0.9]",
                "video.codec={ vp9 = { crf = 24, bitrate_kbps = 2500 } }",
                "--audio.bitrate-kbps=192",
                "audio.gain=1.5",
                "out.webm",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap()
        else {
            panic!("expected Exit");
        };
        assert_eq!(code, 0);
        let Outcome::Run(rt) = FfmpegCli::parse_with(
            Vec::<&str>::new(),
            Vec::<(&str, &str)>::new(),
            clic::ParseOptions::new().with_config_str("toml", printed),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(rt.value, parsed.value);
    }

    #[test]
    fn ffmpeg_container_variant_validators_and_strict_float_bounds() {
        let same_io =
            FfmpegCli::parse_from(["-i", "clip.mp4", "clip.mp4"], Vec::<(&str, &str)>::new())
                .unwrap_err();
        assert_eq!(same_io.kind(), ErrorKind::Validation);

        let bad_vp9 = FfmpegCli::parse_from(
            [
                "-i",
                "in.mp4",
                "video.codec={ vp9 = { crf = 0, bitrate_kbps = 1000 } }",
                "out.webm",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(bad_vp9.kind(), ErrorKind::Validation);

        let bad_fps = FfmpegCli::parse_from(
            ["-i", "in.mp4", "video.fps=240.0", "out.mp4"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(bad_fps.kind(), ErrorKind::Validation);
    }
}
