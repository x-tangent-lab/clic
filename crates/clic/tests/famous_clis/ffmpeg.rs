//! Famous CLI example 9: `ffmpeg` 7.1.
//! Exercises `overrides = "both"` (POSIX flags + bare `a.b=v`), algebraic
//! payload value enum (unit + newtype + struct variants), fixed tuples
//! `(u32, u32)` and `(f64, f64, f64)`, strict float `gt`/`lt` bounds,
//! `negate_short` / `negate_long`, field `alias`, `trigger` + `parse_args`
//! parsing scoped multi-input/multi-output pipelines with `:stream_specifier`
//! ASTs, container-level and variant-level `validate`, and TOML
//! `--print-config` round-tripping.

use std::ffi::{OsStr, OsString};
use std::num::NonZeroU32;
use std::path::PathBuf;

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

/// Stream media type letter inside an FFmpeg `:stream_specifier`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamType {
    Video,
    VideoNotAttachedPic,
    Audio,
    Subtitle,
    Data,
    Attachment,
}

/// Target scope prefix for `-metadata[:g|s[:spec]|c:N|p:N]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataScope {
    Global,
    Stream,
    Chapter(u32),
    Program(u32),
}

/// Structured FFmpeg `:stream_specifier` AST.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamSpecifier {
    Index(u32),
    Type {
        kind: StreamType,
        index: Option<u32>,
    },
    Program {
        id: u32,
        inner: Option<Box<StreamSpecifier>>,
    },
    StreamId(String),
    Metadata {
        key: String,
        value: Option<String>,
    },
    Usable,
    MetadataTarget {
        scope: MetadataScope,
        stream: Option<Box<StreamSpecifier>>,
    },
}

/// Single option attached to either an input (`-i`) or an output file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScopedOption {
    pub name: String,
    pub specifier: Option<StreamSpecifier>,
    pub value: Option<String>,
}

/// One input stage (`[options...] -i <source>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegInput {
    pub source: PathBuf,
    pub options: Vec<ScopedOption>,
}

/// One output stage (`[options...] <target>`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FfmpegOutput {
    pub target: PathBuf,
    pub options: Vec<ScopedOption>,
}

/// Complete ordered multi-input / multi-output FFmpeg transcoding pipeline.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct FfmpegPipeline {
    pub inputs: Vec<FfmpegInput>,
    pub outputs: Vec<FfmpegOutput>,
}

const PIPELINE_FLAGS: &[&str] = &[
    "an",
    "vn",
    "sn",
    "dn",
    "re",
    "shortest",
    "copyts",
    "start_at_zero",
    "accurate_seek",
    "noaccurate_seek",
    "autorotate",
    "noautorotate",
    "autoscale",
    "noautoscale",
    "fix_sub_duration",
    "ignore_unknown",
    "copy_unknown",
    "bitexact",
    "reinit_filter",
    "noreinit_filter",
];

const PIPELINE_VALUE_OPTIONS: &[&str] = &[
    "c",
    "codec",
    "b",
    "bitrate",
    "filter",
    "bsf",
    "tag",
    "disposition",
    "profile",
    "level",
    "q",
    "qscale",
    "frames",
    "r",
    "fpsmax",
    "s",
    "aspect",
    "pix_fmt",
    "ar",
    "ac",
    "ab",
    "aq",
    "sample_fmt",
    "channel_layout",
    "ch_layout",
    "pre",
    "preset",
    "tune",
    "crf",
    "qp",
    "g",
    "keyint_min",
    "bf",
    "refs",
    "sc_threshold",
    "maxrate",
    "minrate",
    "bufsize",
    "rc_init_occupancy",
    "threads",
    "hwaccel",
    "hwaccel_device",
    "hwaccel_output_format",
    "time_base",
    "enc_time_base",
    "copytb",
    "streamid",
    "force_key_frames",
    "bits_per_raw_sample",
    "color_primaries",
    "color_trc",
    "colorspace",
    "color_range",
    "field_order",
    "top",
    "pass",
    "passlogfile",
    "apad",
    "af",
    "vf",
    "vframes",
    "aframes",
    "dframes",
    "vcodec",
    "acodec",
    "scodec",
    "dcodec",
    "vtag",
    "atag",
    "stag",
    "vpre",
    "apre",
    "spre",
    "fpre",
    "target",
    "metadata",
    "program",
    "filter_script",
    "fps_mode",
    "vsync",
    "async",
    "vol",
    "max_muxing_queue_size",
    "muxdelay",
    "muxpreload",
    "sdp_file",
    "timecode",
    "f",
    "ss",
    "to",
    "t",
    "sseof",
    "itsoffset",
    "itsscale",
    "stream_loop",
    "readrate",
    "readrate_initial_burst",
    "map",
    "map_channel",
    "map_metadata",
    "map_chapters",
    "movflags",
    "fflags",
    "flags",
    "flags2",
    "probesize",
    "analyzeduration",
    "thread_queue_size",
    "fs",
    "timestamp",
    "attach",
    "dump_attachment",
    "shortest_buf_duration",
    "hls_time",
    "hls_list_size",
    "hls_segment_filename",
    "segment_time",
    "segment_format",
    "strict",
    "x264opts",
    "x264-params",
    "x265-params",
    "svtav1-params",
    "aom-params",
    "rtsp_transport",
    "reconnect",
    "reconnect_streamed",
    "reconnect_delay_max",
    "headers",
    "user_agent",
    "protocol_whitelist",
    "safe",
    "use_wallclock_as_timestamps",
    "loop",
    "framerate",
    "video_size",
    "input_format",
    "pixel_format",
];

fn parse_stream_type(s: &str) -> Option<StreamType> {
    match s {
        "v" => Some(StreamType::Video),
        "V" => Some(StreamType::VideoNotAttachedPic),
        "a" => Some(StreamType::Audio),
        "s" => Some(StreamType::Subtitle),
        "d" => Some(StreamType::Data),
        "t" => Some(StreamType::Attachment),
        _ => None,
    }
}

fn parse_stream_specifier(spec: &str) -> Result<StreamSpecifier, String> {
    if spec.is_empty() {
        return Err("stream specifier must not be empty".to_owned());
    }
    if spec == "u" {
        return Ok(StreamSpecifier::Usable);
    }
    if let Some(id) = spec.strip_prefix('#') {
        if id.is_empty() {
            return Err("stream ID specifier `#` requires an ID".to_owned());
        }
        return Ok(StreamSpecifier::StreamId(id.to_owned()));
    }
    if let Some(id) = spec.strip_prefix("i:") {
        if id.is_empty() {
            return Err("stream ID specifier `i:` requires an ID".to_owned());
        }
        return Ok(StreamSpecifier::StreamId(id.to_owned()));
    }
    if let Some(rest) = spec.strip_prefix("m:") {
        if rest.is_empty() {
            return Err("metadata stream specifier `m:` requires a key".to_owned());
        }
        let (key, value) = match rest.split_once(':') {
            Some((k, v)) => (k.to_owned(), Some(v.to_owned())),
            None => (rest.to_owned(), None),
        };
        if key.is_empty() {
            return Err("metadata stream specifier key must not be empty".to_owned());
        }
        return Ok(StreamSpecifier::Metadata { key, value });
    }
    if let Some(rest) = spec.strip_prefix("p:") {
        let (id_str, sub) = match rest.split_once(':') {
            Some((id, tail)) => (id, Some(tail)),
            None => (rest, None),
        };
        let id: u32 = id_str
            .parse()
            .map_err(|_| format!("invalid program ID `{id_str}` in stream specifier `{spec}`"))?;
        let inner = match sub {
            Some(tail) => Some(Box::new(parse_stream_specifier(tail)?)),
            None => None,
        };
        return Ok(StreamSpecifier::Program { id, inner });
    }
    if spec.bytes().all(|b| b.is_ascii_digit()) {
        let index: u32 = spec
            .parse()
            .map_err(|_| format!("stream index `{spec}` overflows u32"))?;
        return Ok(StreamSpecifier::Index(index));
    }
    let (head, tail) = match spec.split_once(':') {
        Some((h, t)) => (h, Some(t)),
        None => (spec, None),
    };
    let kind = parse_stream_type(head)
        .ok_or_else(|| format!("unknown stream type `{head}` in stream specifier `{spec}`"))?;
    let index = match tail {
        Some(idx_str) => Some(
            idx_str
                .parse::<u32>()
                .map_err(|_| format!("invalid stream index `{idx_str}` in `{spec}`"))?,
        ),
        None => None,
    };
    Ok(StreamSpecifier::Type { kind, index })
}

fn parse_metadata_specifier(spec: &str) -> Result<StreamSpecifier, String> {
    if spec == "g" {
        return Ok(StreamSpecifier::MetadataTarget {
            scope: MetadataScope::Global,
            stream: None,
        });
    }
    if spec == "s" {
        return Ok(StreamSpecifier::MetadataTarget {
            scope: MetadataScope::Stream,
            stream: None,
        });
    }
    if let Some(rest) = spec.strip_prefix("s:") {
        return Ok(StreamSpecifier::MetadataTarget {
            scope: MetadataScope::Stream,
            stream: Some(Box::new(parse_stream_specifier(rest)?)),
        });
    }
    if let Some(rest) = spec.strip_prefix("c:") {
        let idx: u32 = rest
            .parse()
            .map_err(|_| format!("invalid chapter index `{rest}` in `-metadata:{spec}`"))?;
        return Ok(StreamSpecifier::MetadataTarget {
            scope: MetadataScope::Chapter(idx),
            stream: None,
        });
    }
    if let Some(rest) = spec.strip_prefix("p:") {
        let idx: u32 = rest
            .parse()
            .map_err(|_| format!("invalid program index `{rest}` in `-metadata:{spec}`"))?;
        return Ok(StreamSpecifier::MetadataTarget {
            scope: MetadataScope::Program(idx),
            stream: None,
        });
    }
    Err(format!(
        "invalid metadata specifier `{spec}` (expected g, s[:spec], c:N, or p:N)"
    ))
}

fn is_ffmpeg_pipeline_start(tok: &OsStr) -> bool {
    let bytes = tok.as_encoded_bytes();
    if bytes.is_empty() {
        return false;
    }
    if bytes == b"-" {
        return true;
    }
    if bytes.starts_with(b"--") {
        return false;
    }
    if bytes.starts_with(b"-") {
        return true;
    }
    !bytes.contains(&b'=')
}

/// Parses FFmpeg per-input (`[opts] -i <in>`) and per-output (`[opts] <out>`)
/// pipeline arguments with full `:stream_specifier` syntax.
pub fn parse_ffmpeg_pipeline(args: &[OsString]) -> Result<FfmpegPipeline, String> {
    let mut pipeline = FfmpegPipeline::default();
    let mut pending: Vec<ScopedOption> = Vec::new();
    let mut idx = 0;

    while idx < args.len() {
        let raw = &args[idx];
        idx += 1;

        if raw == OsStr::new("-i") {
            let Some(source) = args.get(idx) else {
                return Err("option `-i` requires an input path".to_owned());
            };
            idx += 1;
            pipeline.inputs.push(FfmpegInput {
                source: PathBuf::from(source),
                options: std::mem::take(&mut pending),
            });
            continue;
        }

        let Some(tok) = raw.to_str() else {
            pipeline.outputs.push(FfmpegOutput {
                target: PathBuf::from(raw),
                options: std::mem::take(&mut pending),
            });
            continue;
        };

        if tok != "-"
            && let Some(body) = tok.strip_prefix('-')
        {
            if body.is_empty() || body.starts_with('-') {
                return Err(format!("unexpected pipeline option `{tok}`"));
            }
            let (name, raw_spec) = match body.split_once(':') {
                Some((n, s)) => (n, Some(s)),
                None => (body, None),
            };

            if PIPELINE_FLAGS.contains(&name) {
                if raw_spec.is_some() {
                    return Err(format!("flag `-{name}` does not take a stream specifier"));
                }
                pending.push(ScopedOption {
                    name: name.to_owned(),
                    specifier: None,
                    value: None,
                });
                continue;
            }

            if PIPELINE_VALUE_OPTIONS.contains(&name) {
                let specifier = match raw_spec {
                    Some(spec) if name == "metadata" => Some(parse_metadata_specifier(spec)?),
                    Some(spec) => Some(parse_stream_specifier(spec)?),
                    None => None,
                };
                let Some(val_os) = args.get(idx) else {
                    return Err(format!("option `{tok}` requires a value"));
                };
                idx += 1;
                let value = val_os
                    .to_str()
                    .ok_or_else(|| format!("value for `{tok}` must be valid UTF-8"))?
                    .to_owned();
                pending.push(ScopedOption {
                    name: name.to_owned(),
                    specifier,
                    value: Some(value),
                });
                continue;
            }

            return Err(format!("unknown ffmpeg pipeline option `{tok}`"));
        }

        pipeline.outputs.push(FfmpegOutput {
            target: PathBuf::from(raw),
            options: std::mem::take(&mut pending),
        });
    }

    if !pending.is_empty() {
        return Err(format!(
            "trailing option `-{}` has no following `-i <input>` or output file",
            pending[0].name
        ));
    }

    Ok(pipeline)
}

fn validate_ffmpeg(cli: &FfmpegCli) -> Result<(), String> {
    for output in &cli.pipeline.outputs {
        for input in &cli.pipeline.inputs {
            if output.target == input.source {
                return Err(format!(
                    "output path `{}` must differ from input path",
                    output.target.display()
                ));
            }
        }
    }
    Ok(())
}

/// Media transcoding CLI modeled after `ffmpeg` 7.1.
#[derive(Debug, PartialEq, Clic)]
#[clic(
    name = "ffmpeg",
    version = "7.1",
    overrides = "both",
    meta(short_config = false, short_help = false, short_version = false),
    validate = validate_ffmpeg
)]
pub struct FfmpegCli {
    /// Overwrite output files without asking
    #[clic(short = 'y', negate_short = 'n', negate_long = "no-overwrite")]
    pub overwrite: bool,
    /// Set logging level and flags
    #[clic(short = 'v')]
    pub loglevel: Option<String>,
    /// Suppress printing the build banner
    #[clic(alias = "hide_banner")]
    pub hide_banner: bool,
    /// Dump full command line and log output to a report file
    pub report: bool,
    /// Exit and return error on any transcoding error
    pub xerror: bool,
    /// Print encoding progress statistics
    #[clic(negate_long = "nostats", default = true)]
    pub stats: bool,
    /// Define a complex filtergraph
    #[clic(alias = "filter_complex", alias = "lavfi", default)]
    pub filter_complex: Vec<String>,
    /// Number of threads for filter_complex graphs
    #[clic(alias = "filter_complex_threads")]
    pub filter_complex_threads: Option<NonZeroU32>,
    /// Force specific CPU flags
    pub cpuflags: Option<String>,
    /// Ratio of decoding errors above which ffmpeg exits with error (0.0..=1.0)
    #[clic(alias = "max_error_rate", min = 0.0_f64, max = 1.0_f64)]
    pub max_error_rate: Option<f64>,
    /// Show benchmarking information at end of encode
    pub benchmark: bool,
    /// Show benchmarking information during encode
    #[clic(alias = "benchmark_all")]
    pub benchmark_all: bool,
    /// Send program-friendly progress information to URL
    pub progress: Option<String>,
    /// Enable interaction on standard input
    #[clic(default = true)]
    pub stdin: bool,
    /// Exit after ffmpeg has been running for duration in seconds
    pub timelimit: Option<NonZeroU32>,
    /// Show available codecs
    pub codecs: bool,
    /// Show available decoders
    pub decoders: bool,
    /// Show available encoders
    pub encoders: bool,
    /// Show available formats
    pub formats: bool,
    /// Show available muxers
    pub muxers: bool,
    /// Show available demuxers
    pub demuxers: bool,
    /// Show available protocols
    pub protocols: bool,
    /// Show available filters
    pub filters: bool,
    /// Show available pixel formats
    #[clic(alias = "pix_fmts")]
    pub pix_fmts: bool,
    /// Show available audio sample formats
    #[clic(alias = "sample_fmts")]
    pub sample_fmts: bool,
    /// Show standard channel layouts
    pub layouts: bool,
    /// Show available color names
    pub colors: bool,
    /// Structured video encoding preset
    pub video: VideoOpts,
    /// Structured audio encoding preset
    pub audio: AudioOpts,
    /// Scoped per-input (`[opts] -i <in>`) and per-output (`[opts] <out>`) pipeline
    #[clic(
        positional,
        trailing,
        trigger = is_ffmpeg_pipeline_start,
        parse_args = parse_ffmpeg_pipeline,
        default
    )]
    pub pipeline: FfmpegPipeline,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clic::{ErrorKind, Outcome};

    #[test]
    fn ffmpeg_both_overrides_payload_enums_tuples_and_toml_roundtrip() {
        let argv = [
            "-y",
            "--hide_banner",
            "-v",
            "warning",
            "--nostats",
            "--lavfi",
            "[0:v][1:v]hstack=inputs=2[v]",
            "video.fps=60",
            "video.resolution=[1280, 720]",
            "--video.color-balance=[1.1, 1.0, 0.9]",
            "video.codec={ vp9 = { crf = 24, bitrate_kbps = 2500 } }",
            "--audio.bitrate-kbps=192",
            "audio.gain=1.5",
            "-i",
            "in.mp4",
            "-c:v:0",
            "libvpx-vp9",
            "out.webm",
        ];

        let Outcome::Run(parsed) = FfmpegCli::parse_from(argv, Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert!(parsed.value.overwrite);
        assert!(parsed.value.hide_banner);
        assert_eq!(parsed.value.loglevel.as_deref(), Some("warning"));
        assert!(!parsed.value.stats);
        assert_eq!(
            parsed.value.filter_complex,
            ["[0:v][1:v]hstack=inputs=2[v]"]
        );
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
        assert_eq!(parsed.value.pipeline.inputs.len(), 1);
        assert_eq!(
            parsed.value.pipeline.inputs[0].source,
            PathBuf::from("in.mp4")
        );
        assert_eq!(
            parsed.value.pipeline.outputs[0].target,
            PathBuf::from("out.webm")
        );

        let Outcome::Run(h264) = FfmpegCli::parse_from(
            ["video.codec={ h264 = \"slow\" }", "-i", "a.mov", "b.mp4"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(h264.value.video.codec, VideoCodec::H264(H264Preset::Slow));

        let mut print_args = vec!["--print-config=toml"];
        print_args.extend_from_slice(&argv);
        let Outcome::Exit {
            stdout: printed,
            code,
            ..
        } = FfmpegCli::parse_from(print_args, Vec::<(&str, &str)>::new()).unwrap()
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
    fn ffmpeg_scoped_multi_io_pipeline_and_stream_specifiers() {
        let Outcome::Run(parsed) = FfmpegCli::parse_from(
            [
                "-y",
                "-n",
                "--report",
                "--xerror",
                "--filter-complex-threads",
                "4",
                "--cpuflags",
                "+avx2",
                "--max-error-rate",
                "0.25",
                "--benchmark",
                "--benchmark-all",
                "--progress",
                "pipe:1",
                "--no-stdin",
                "--timelimit",
                "300",
                "-hwaccel",
                "cuda",
                "-stream_loop",
                "2",
                "-re",
                "-ss",
                "00:01:00",
                "-i",
                "video.mkv",
                "-f",
                "wav",
                "-i",
                "audio.wav",
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-c:v:0",
                "libx264",
                "-preset",
                "slow",
                "-crf",
                "18",
                "-pix_fmt",
                "yuv420p",
                "-filter:v:0",
                "scale=1280:720",
                "-b:a:1",
                "192k",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-metadata:s:a:0",
                "language=eng",
                "-disposition:s:0",
                "default",
                "-movflags",
                "+faststart",
                "-shortest",
                "-to",
                "00:05:00",
                "out.mp4",
                "-vn",
                "-an",
                "-sn",
                "-dn",
                "-t",
                "10",
                "-r",
                "24",
                "-s",
                "640x360",
                "-vf",
                "fps=24",
                "-af",
                "volume=0.8",
                "preview.mkv",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        let v = parsed.value;
        assert!(!v.overwrite);
        assert!(v.report && v.xerror && v.benchmark && v.benchmark_all && !v.stdin);
        assert_eq!(v.filter_complex_threads, NonZeroU32::new(4));
        assert_eq!(v.cpuflags.as_deref(), Some("+avx2"));
        assert_eq!(v.max_error_rate, Some(0.25));
        assert_eq!(v.progress.as_deref(), Some("pipe:1"));
        assert_eq!(v.timelimit, NonZeroU32::new(300));

        assert_eq!(v.pipeline.inputs.len(), 2);
        assert_eq!(v.pipeline.inputs[0].source, PathBuf::from("video.mkv"));
        assert_eq!(v.pipeline.inputs[0].options.len(), 4);
        assert_eq!(v.pipeline.inputs[0].options[0].name, "hwaccel");
        assert_eq!(v.pipeline.inputs[0].options[2].name, "re");
        assert_eq!(v.pipeline.inputs[0].options[2].value, None);
        assert_eq!(v.pipeline.inputs[1].source, PathBuf::from("audio.wav"));
        assert_eq!(v.pipeline.inputs[1].options[0].name, "f");

        assert_eq!(v.pipeline.outputs.len(), 2);
        let out0 = &v.pipeline.outputs[0];
        assert_eq!(out0.target, PathBuf::from("out.mp4"));
        assert!(out0.options.contains(&ScopedOption {
            name: "c".to_owned(),
            specifier: Some(StreamSpecifier::Type {
                kind: StreamType::Video,
                index: Some(0),
            }),
            value: Some("libx264".to_owned()),
        }));
        assert!(out0.options.contains(&ScopedOption {
            name: "b".to_owned(),
            specifier: Some(StreamSpecifier::Type {
                kind: StreamType::Audio,
                index: Some(1),
            }),
            value: Some("192k".to_owned()),
        }));
        assert!(out0.options.contains(&ScopedOption {
            name: "filter".to_owned(),
            specifier: Some(StreamSpecifier::Type {
                kind: StreamType::Video,
                index: Some(0),
            }),
            value: Some("scale=1280:720".to_owned()),
        }));
        assert!(out0.options.contains(&ScopedOption {
            name: "metadata".to_owned(),
            specifier: Some(StreamSpecifier::MetadataTarget {
                scope: MetadataScope::Stream,
                stream: Some(Box::new(StreamSpecifier::Type {
                    kind: StreamType::Audio,
                    index: Some(0),
                })),
            }),
            value: Some("language=eng".to_owned()),
        }));
        assert!(out0.options.contains(&ScopedOption {
            name: "disposition".to_owned(),
            specifier: Some(StreamSpecifier::Type {
                kind: StreamType::Subtitle,
                index: Some(0),
            }),
            value: Some("default".to_owned()),
        }));
        assert_eq!(v.pipeline.outputs[1].target, PathBuf::from("preview.mkv"));

        // Info query flags work with an empty pipeline.
        let Outcome::Run(info) = FfmpegCli::parse_from(
            [
                "--codecs",
                "--decoders",
                "--encoders",
                "--formats",
                "--muxers",
                "--demuxers",
                "--protocols",
                "--filters",
                "--pix_fmts",
                "--sample_fmts",
                "--layouts",
                "--colors",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert!(
            info.value.codecs && info.value.pix_fmts && info.value.sample_fmts && info.value.colors
        );
        assert!(info.value.pipeline.inputs.is_empty());
        assert!(info.value.pipeline.outputs.is_empty());

        // Input `-c:v:0` and bare output path both trigger pipeline cleanly.
        let Outcome::Run(hw) = FfmpegCli::parse_from(
            ["-c:v:0", "h264_cuvid", "-i", "in.mp4", "out.mp4"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(hw.value.pipeline.inputs[0].options[0].name, "c");
        assert_eq!(
            hw.value.pipeline.inputs[0].options[0].value.as_deref(),
            Some("h264_cuvid")
        );

        let Outcome::Run(bare_out) =
            FfmpegCli::parse_from(["video.fps=60", "out.mp4"], Vec::<(&str, &str)>::new()).unwrap()
        else {
            panic!("expected Run");
        };
        assert_eq!(bare_out.value.video.fps, 60.0);
        assert_eq!(
            bare_out.value.pipeline.outputs[0].target,
            PathBuf::from("out.mp4")
        );
    }

    #[test]
    fn ffmpeg_validators_strict_float_bounds_and_pipeline_errors() {
        let same_io = FfmpegCli::parse_from(
            ["-i", "other.mp4", "-i", "clip.mp4", "clip.mp4"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(same_io.kind(), ErrorKind::Validation);

        let bad_vp9 = FfmpegCli::parse_from(
            [
                "video.codec={ vp9 = { crf = 0, bitrate_kbps = 1000 } }",
                "-i",
                "in.mp4",
                "out.webm",
            ],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(bad_vp9.kind(), ErrorKind::Validation);

        let bad_fps = FfmpegCli::parse_from(
            ["video.fps=240.0", "-i", "in.mp4", "out.mp4"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(bad_fps.kind(), ErrorKind::Validation);

        let typo_root = FfmpegCli::parse_from(
            ["vidoe.fps=60", "-i", "in.mp4", "out.mp4"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(typo_root.kind(), ErrorKind::Usage);

        let typo_nested = FfmpegCli::parse_from(
            ["video.fsp=60", "-i", "in.mp4", "out.mp4"],
            Vec::<(&str, &str)>::new(),
        )
        .unwrap_err();
        assert_eq!(typo_nested.kind(), ErrorKind::Deserialize);

        for bad_pipe in [
            vec!["-i"],
            vec!["-i", "in.mp4", "-c:v:0"],
            vec!["-i", "in.mp4", "-c:z:0", "copy", "out.mp4"],
            vec!["-i", "in.mp4", "-metadata:x", "k=v", "out.mp4"],
            vec!["-i", "in.mp4", "-c:v:0", "libx264"],
            vec!["-i", "in.mp4", "-unknown_opt", "1", "out.mp4"],
        ] {
            let err = FfmpegCli::parse_from(&bad_pipe, Vec::<(&str, &str)>::new()).unwrap_err();
            assert_eq!(
                err.kind(),
                ErrorKind::Deserialize,
                "args {bad_pipe:?}: {err}"
            );
        }
    }
}
