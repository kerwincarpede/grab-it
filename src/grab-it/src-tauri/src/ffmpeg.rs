use std::{
    cell::Cell,
    ffi::OsString,
    fmt, fs,
    io::{self, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStderr, ChildStdin, Command, ExitStatus, Stdio},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

use crate::{pixel_format::PixelFormat, rt::AppHandle};
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{Emitter, Manager};

pub const FFMPEG_DIR: &str = "ffmpeg";
pub const FFMPEG_ENV: &str = "GRAB_IT_FFMPEG";
pub const FFMPEG_STATUS_EVENT: &str = "ffmpeg-status";
pub const RELEASE_URL: &str =
    "https://github.com/FFmpeg-Builds/FFmpeg-Builds/releases/download/autobuild-2026-10-31-12-59";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Build {
    pub archive: &'static str,
    pub sha256: &'static str,
}

pub const LINUX_X64: Build = Build {
    archive: "ffmpeg-n8.1.3-27-g8dca1586f4-linux64-lgpl-8.1.tar.xz",
    sha256: "a64f3171e6ad1f7d358d28890a907ee478c331d1177ec696a93418f79ac3f1f3",
};
pub const LINUX_ARM64: Build = Build {
    archive: "ffmpeg-n8.1.3-27-g8dca1586f4-linuxarm64-lgpl-8.1.tar.xz",
    sha256: "2ea30086a637e3f0ad0f49a1b38db34121422b85e93cc82df2e01d9ee5200809",
};
pub const WINDOWS_X64: Build = Build {
    archive: "ffmpeg-n8.1.3-27-g8dca1586f4-win64-lgpl-8.1.zip",
    sha256: "d4c2a42673917b4a97104a3e9f082729a9730796b98664e37c0b7eba6c6c613d",
};
pub const WINDOWS_ARM64: Build = Build {
    archive: "ffmpeg-n8.1.3-27-g8dca1586f4-winarm64-lgpl-8.1.zip",
    sha256: "c918142d3920f6b15282739dd523885be0586cbd8684f400acea9d4a8c97002f",
};
#[cfg(test)]
pub const BUILDS: [Build; 4] = [LINUX_X64, LINUX_ARM64, WINDOWS_X64, WINDOWS_ARM64];

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const PROBE_SIZE: (u32, u32) = (256, 256);
const STALL_TIMEOUT: Duration = Duration::from_secs(60);
const REWRITE_BYTES_PER_SEC: u64 = 4_000_000;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(500);
const KILL_TIMEOUT: Duration = Duration::from_secs(5);
const ABORT_POLL: Duration = Duration::from_millis(50);
const VAAPI_DEVICE: &str = "/dev/dri/renderD128";

pub fn build_for(os: &str, arch: &str) -> Option<Build> {
    match (os, arch) {
        ("linux", "x86_64") => Some(LINUX_X64),
        ("linux", "aarch64") => Some(LINUX_ARM64),
        ("windows", "x86_64") => Some(WINDOWS_X64),
        ("windows", "aarch64") => Some(WINDOWS_ARM64),
        _ => None,
    }
}

pub fn platform_build() -> Option<Build> {
    build_for(std::env::consts::OS, std::env::consts::ARCH)
}

pub fn executable_name_for(os: &str) -> &'static str {
    if os == "windows" {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

pub fn executable_name() -> &'static str {
    executable_name_for(std::env::consts::OS)
}

pub fn installed_path(app_data: &Path) -> PathBuf {
    app_data.join(FFMPEG_DIR).join(executable_name())
}

pub fn install_command(os: &str) -> Option<&'static str> {
    match os {
        "macos" => Some("brew install ffmpeg"),
        _ => None,
    }
}

pub fn system_dirs(
    os: &str,
    path: Option<OsString>,
    env: impl Fn(&str) -> Option<OsString>,
) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = path
        .map(|path| std::env::split_paths(&path).collect())
        .unwrap_or_default();
    let under = |var: &str, rest: &[&str]| {
        env(var).filter(|base| !base.is_empty()).map(|base| {
            rest.iter()
                .fold(PathBuf::from(base), |dir, part| dir.join(part))
        })
    };
    match os {
        "macos" => dirs
            .extend(["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from)),
        "windows" => dirs.extend(
            [
                under("LOCALAPPDATA", &["Microsoft", "WinGet", "Links"]),
                under("ProgramData", &["chocolatey", "bin"]),
                under("USERPROFILE", &["scoop", "shims"]),
            ]
            .into_iter()
            .flatten(),
        ),
        _ => {
            dirs.extend(
                [
                    "/usr/local/bin",
                    "/usr/bin",
                    "/home/linuxbrew/.linuxbrew/bin",
                ]
                .map(PathBuf::from),
            );
            dirs.extend(under("HOME", &[".local", "bin"]));
        }
    }
    dirs.retain(|dir| dir.is_absolute());
    dirs
}

pub fn find_in(dirs: &[PathBuf], name: &str) -> Vec<PathBuf> {
    let mut seen = Vec::new();
    let mut found = Vec::new();
    for dir in dirs {
        let path = dir.join(name);
        if !path.is_file() {
            continue;
        }
        let real = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen.contains(&real) {
            seen.push(real);
            found.push(path);
        }
    }
    found
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Override(PathBuf),
    Search {
        found: Vec<PathBuf>,
        download: Option<Download>,
        install: Option<&'static str>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub build: Build,
    pub to: PathBuf,
}

pub fn locate_with(
    app_data: &Path,
    env: Option<OsString>,
    system: Vec<PathBuf>,
    build: Option<Build>,
    install: Option<&'static str>,
) -> Source {
    if let Some(path) = env.filter(|path| !path.is_empty()) {
        return Source::Override(PathBuf::from(path));
    }
    let installed = installed_path(app_data);
    let mut found = system;
    if installed.is_file() {
        found.push(installed.clone());
    }
    Source::Search {
        found,
        download: build.map(|build| Download {
            build,
            to: installed,
        }),
        install,
    }
}

pub fn locate(app_data: &Path) -> Source {
    let os = std::env::consts::OS;
    let system = find_in(
        &system_dirs(os, std::env::var_os("PATH"), |var| std::env::var_os(var)),
        executable_name(),
    );
    locate_with(
        app_data,
        std::env::var_os(FFMPEG_ENV),
        system,
        platform_build(),
        install_command(os),
    )
}

#[derive(Debug)]
pub enum FfmpegError {
    Download(String),
    Checksum { expected: String, actual: String },
    Io(io::Error),
    NotInstalled { install: Option<&'static str> },
    Missing(PathBuf),
    NoEncoder,
    NoSoundFilters(PathBuf),
    Encode(String),
}

impl fmt::Display for FfmpegError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Download(err) => write!(f, "could not download ffmpeg: {err}"),
            Self::Checksum { expected, actual } => write!(
                f,
                "the ffmpeg download was damaged (its SHA-256 is {actual}, not {expected})"
            ),
            Self::Io(err) => write!(f, "{err}"),
            Self::NotInstalled {
                install: Some(command),
            } => {
                write!(f, "ffmpeg is not installed; install it with `{command}`")
            }
            Self::NotInstalled { install: None } => f.write_str("ffmpeg is not installed"),
            Self::Missing(path) => write!(
                f,
                "{FFMPEG_ENV} is set to {}, which does not exist",
                path.display()
            ),
            Self::NoEncoder => f.write_str("ffmpeg could not encode H.264 with any encoder"),
            Self::NoSoundFilters(path) => write!(
                f,
                "{} cannot add sound to a recording; Grab-it needs ffmpeg 4.4 or later",
                path.display()
            ),
            Self::Encode(err) => write!(f, "ffmpeg failed: {err}"),
        }
    }
}

impl std::error::Error for FfmpegError {}

impl From<io::Error> for FfmpegError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

pub type FfmpegResult<T> = std::result::Result<T, FfmpegError>;

const DOWNLOAD_STALL_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn download_agent(stall: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(crate::net::tls_config())
        .timeout_resolve(Some(stall))
        .timeout_connect(Some(stall))
        .timeout_send_request(Some(stall))
        .timeout_recv_response(Some(stall))
        .timeout_per_read(Some(stall))
        .timeout_per_write(Some(stall))
        .build()
        .new_agent()
}

pub fn download(build: Build, to: &Path, progress: impl FnMut(u64, u64)) -> FfmpegResult<()> {
    download_from(
        &download_agent(DOWNLOAD_STALL_TIMEOUT),
        RELEASE_URL,
        build,
        executable_name(),
        to,
        progress,
    )
}

fn download_from(
    agent: &ureq::Agent,
    base_url: &str,
    build: Build,
    name: &str,
    to: &Path,
    mut progress: impl FnMut(u64, u64),
) -> FfmpegResult<()> {
    let dir = to.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    static NEXT_PART: AtomicU64 = AtomicU64::new(0);
    let suffix = format!(
        "part-{}-{}",
        std::process::id(),
        NEXT_PART.fetch_add(1, Ordering::Relaxed)
    );
    let archive = dir.join(format!("{}.{suffix}", build.archive));
    let unpacked = dir.join(format!("{name}.{suffix}"));
    let result = (|| -> FfmpegResult<()> {
        let actual = download_hashed(
            agent,
            &format!("{base_url}/{}", build.archive),
            &archive,
            &mut progress,
        )?;
        if actual != build.sha256 {
            return Err(FfmpegError::Checksum {
                expected: build.sha256.to_owned(),
                actual,
            });
        }
        unpack(&archive, build.archive, name, &unpacked)?;
        make_executable(&unpacked)?;
        fs::rename(&unpacked, to)?;
        Ok(())
    })();
    let _ = fs::remove_file(&archive);
    if result.is_err() {
        let _ = fs::remove_file(&unpacked);
    }
    result
}

pub(crate) fn remove_parts(dir: &Path, in_use: impl Fn(&Path) -> bool) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let partial = path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.starts_with("part-"));
        if partial && !in_use(&path) {
            let _ = fs::remove_file(&path);
        }
    }
}

pub(crate) fn download_hashed(
    agent: &ureq::Agent,
    url: &str,
    to: &Path,
    progress: &mut impl FnMut(u64, u64),
) -> FfmpegResult<String> {
    download_hashed_until(agent, url, to, progress, &|| false)
}

pub(crate) fn download_hashed_until(
    agent: &ureq::Agent,
    url: &str,
    to: &Path,
    progress: &mut impl FnMut(u64, u64),
    cancelled: &dyn Fn() -> bool,
) -> FfmpegResult<String> {
    let stopped = || FfmpegError::Download("the download was cancelled".to_owned());
    if cancelled() {
        return Err(stopped());
    }
    let response = agent
        .get(url)
        .call()
        .map_err(|err| FfmpegError::Download(err.to_string()))?;
    let total = response
        .headers()
        .get("content-length")
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .unwrap_or(0);
    progress(0, total);
    let mut reader = response.into_body().into_reader();
    let mut out = fs::File::create(to)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0; 64 * 1024];
    let mut written = 0u64;
    loop {
        if cancelled() {
            return Err(stopped());
        }
        let read = match reader.read(&mut buffer) {
            Ok(0) => break,
            Ok(read) => read,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(FfmpegError::Download(err.to_string())),
        };
        out.write_all(&buffer[..read])?;
        hasher.update(&buffer[..read]);
        written += read as u64;
        progress(written, total.max(written));
    }
    out.sync_all()?;
    if written == 0 {
        return Err(FfmpegError::Download(format!("{url} was empty")));
    }
    Ok(format!("{:x}", hasher.finalize()))
}

fn is_executable_entry(path: &Path, name: &str) -> bool {
    path.file_name().is_some_and(|file| file == name)
        && path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|dir| dir == "bin")
}

fn unpack(from: &Path, archive: &str, name: &str, to: &Path) -> FfmpegResult<()> {
    let damaged = |err: &dyn fmt::Display| {
        FfmpegError::Download(format!("could not unpack {archive}: {err}"))
    };
    let file = BufReader::new(fs::File::open(from)?);
    let mut out = fs::File::create(to)?;
    if archive.ends_with(".zip") {
        let mut zip = zip::ZipArchive::new(file).map_err(|err| damaged(&err))?;
        for index in 0..zip.len() {
            let mut entry = zip.by_index(index).map_err(|err| damaged(&err))?;
            if entry
                .enclosed_name()
                .is_some_and(|path| is_executable_entry(&path, name))
            {
                io::copy(&mut entry, &mut out).map_err(|err| damaged(&err))?;
                out.sync_all()?;
                return Ok(());
            }
        }
    } else {
        let xz = lzma_rust2::XzReader::new(file, true);
        let mut tar = tar::Archive::new(xz);
        for entry in tar.entries().map_err(|err| damaged(&err))? {
            let mut entry = entry.map_err(|err| damaged(&err))?;
            let wanted = entry
                .path()
                .is_ok_and(|path| is_executable_entry(&path, name));
            if wanted {
                io::copy(&mut entry, &mut out).map_err(|err| damaged(&err))?;
                out.sync_all()?;
                return Ok(());
            }
        }
    }
    Err(damaged(&format!("it has no bin/{name}")))
}

#[cfg(unix)]
fn make_executable(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> io::Result<()> {
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Encoder {
    pub name: &'static str,
    pix_fmt: PixelFormat,
    vaapi: bool,
    preset: Option<&'static str>,
}

impl Encoder {
    const fn new(name: &'static str, pix_fmt: PixelFormat) -> Self {
        Self {
            name,
            pix_fmt,
            vaapi: false,
            preset: None,
        }
    }

    pub const fn pixel_format(self) -> PixelFormat {
        self.pix_fmt
    }
}

pub const VIDEOTOOLBOX: Encoder = Encoder::new("h264_videotoolbox", PixelFormat::Yuv420p);
pub const NVENC: Encoder = Encoder::new("h264_nvenc", PixelFormat::Yuv420p);
pub const QSV: Encoder = Encoder::new("h264_qsv", PixelFormat::Nv12);
pub const AMF: Encoder = Encoder::new("h264_amf", PixelFormat::Yuv420p);
pub const MEDIA_FOUNDATION: Encoder = Encoder::new("h264_mf", PixelFormat::Yuv420p);
pub const VAAPI: Encoder = Encoder {
    name: "h264_vaapi",
    pix_fmt: PixelFormat::Nv12,
    vaapi: true,
    preset: None,
};
pub const X264: Encoder = Encoder {
    name: "libx264",
    pix_fmt: PixelFormat::Yuv420p,
    vaapi: false,
    preset: Some("veryfast"),
};
pub const OPENH264: Encoder = Encoder::new("libopenh264", PixelFormat::Yuv420p);

pub fn candidates(os: &str) -> Vec<Encoder> {
    let mut list = match os {
        "macos" => vec![VIDEOTOOLBOX],
        "windows" => vec![NVENC, QSV, AMF, MEDIA_FOUNDATION],
        "linux" => vec![NVENC, VAAPI],
        _ => Vec::new(),
    };
    list.extend([X264, OPENH264]);
    list
}

pub fn choose(candidates: &[Encoder], mut works: impl FnMut(Encoder) -> bool) -> Option<Encoder> {
    candidates.iter().copied().find(|encoder| works(*encoder))
}

pub fn choose_encoder(ffmpeg: &Path) -> Option<Encoder> {
    choose(&candidates(std::env::consts::OS), |encoder| {
        match probe(ffmpeg, encoder) {
            Ok(()) => true,
            Err(err) => {
                eprintln!("Grab-it: ffmpeg cannot use {}: {err}", encoder.name);
                false
            }
        }
    })
}

fn usable_encoder(ffmpeg: &Path) -> FfmpegResult<Encoder> {
    let encoder = choose_encoder(ffmpeg).ok_or(FfmpegError::NoEncoder)?;
    let sound = probe_sound(ffmpeg, encoder).or_else(|err| {
        eprintln!(
            "Grab-it: trying the sound of {} again: {err}",
            ffmpeg.display()
        );
        probe_sound(ffmpeg, encoder)
    });
    sound.map_err(|err| {
        eprintln!("Grab-it: {} cannot add sound: {err}", ffmpeg.display());
        FfmpegError::NoSoundFilters(ffmpeg.to_path_buf())
    })?;
    Ok(encoder)
}

fn probe_path(name: &str) -> PathBuf {
    static NEXT_PROBE: AtomicU64 = AtomicU64::new(0);
    std::env::temp_dir().join(format!(
        "grab-it-probe-{}-{}-{name}",
        std::process::id(),
        NEXT_PROBE.fetch_add(1, Ordering::Relaxed),
    ))
}

fn probe(ffmpeg: &Path, encoder: Encoder) -> FfmpegResult<()> {
    let output = probe_path(&format!("{}.mp4", encoder.name));
    let result = write_probe_video(ffmpeg, encoder, &output);
    let _ = fs::remove_file(&output);
    result
}

fn write_probe_video(ffmpeg: &Path, encoder: Encoder, output: &Path) -> FfmpegResult<()> {
    let input_format = encoder.pixel_format();
    let spec = VideoSpec {
        input: PROBE_SIZE,
        input_format,
        output: PROBE_SIZE,
        fps: 30,
        bits_per_pixel: 0.1,
    };
    let mut video = Video::start_recording(ffmpeg, encoder, &spec, output)?;
    video.patience = PROBE_TIMEOUT;
    let mut probe_frame = vec![0u8; input_format.frame_bytes(PROBE_SIZE.0, PROBE_SIZE.1)];
    video.write_raw(&mut probe_frame)?;
    video.finish_within(PROBE_TIMEOUT)?;
    match fs::metadata(output) {
        Ok(meta) if meta.len() > 0 => Ok(()),
        _ => Err(FfmpegError::Encode("it wrote nothing".to_owned())),
    }
}

fn probe_sound(ffmpeg: &Path, encoder: Encoder) -> FfmpegResult<()> {
    let video = probe_path("video.mp4");
    let wav = probe_path("sound.wav");
    let output = probe_path("mixed.mp4");
    let result = (|| -> FfmpegResult<()> {
        write_probe_video(ffmpeg, encoder, &video)?;
        let mut sound = crate::audio::WavWriter::new(fs::File::create(&wav)?, 1, 48_000)?;
        sound.write_silence(4_800)?;
        sound.finish()?;
        let track = |offset| AudioTrack {
            wav: &wav,
            offset,
            microphone: false,
        };
        let tracks = [track(0.02), track(0.0)];
        let duration = Duration::from_millis(100);
        run(
            ffmpeg,
            mux_args(&video, &tracks, None, duration, &output),
            PROBE_TIMEOUT,
        )
    })();
    for path in [&video, &wav, &output] {
        let _ = fs::remove_file(path);
    }
    result
}

const HARDWARE_MIN_SIDE: u32 = 256;
const MIN_BITRATE: u64 = 64_000;

impl Encoder {
    fn is_software(self) -> bool {
        [X264.name, OPENH264.name].contains(&self.name)
    }

    fn for_size(self, size: (u32, u32), software: impl FnOnce() -> Option<Self>) -> Self {
        if self.is_software() || size.0.min(size.1) >= HARDWARE_MIN_SIDE {
            self
        } else {
            software().unwrap_or(self)
        }
    }
}

fn software_encoder(ffmpeg: &Path) -> Option<Encoder> {
    static FOUND: Mutex<Option<(PathBuf, Option<Encoder>)>> = Mutex::new(None);
    let mut found = FOUND
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match &*found {
        Some((path, encoder)) if path == ffmpeg => *encoder,
        _ => {
            let encoder = choose(&[X264, OPENH264], |encoder| probe(ffmpeg, encoder).is_ok());
            *found = Some((ffmpeg.to_path_buf(), encoder));
            encoder
        }
    }
}

pub fn video_size(input: (u32, u32), max_width: u32) -> (u32, u32) {
    let (width, height) = (input.0.max(2), input.1.max(2));
    let (width, height) = if width > max_width {
        let scaled = (f64::from(height) * f64::from(max_width) / f64::from(width)).round();
        (max_width, scaled as u32)
    } else {
        (width, height)
    };
    let even = |side: u32| (side & !1).max(2);
    (even(width), even(height))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoSpec {
    pub input: (u32, u32),
    pub input_format: PixelFormat,
    pub output: (u32, u32),
    pub fps: u32,
    pub bits_per_pixel: f64,
}

impl VideoSpec {
    pub fn bitrate(&self) -> u64 {
        let pixels = f64::from(self.output.0) * f64::from(self.output.1);
        ((pixels * f64::from(self.fps) * self.bits_per_pixel).round() as u64).max(MIN_BITRATE)
    }
}

const COLOUR_TAGS: [&str; 8] = [
    "-color_range",
    "tv",
    "-colorspace",
    "bt709",
    "-color_primaries",
    "bt709",
    "-color_trc",
    "bt709",
];

const INDEX_IN_FRONT: &str = "+faststart";
const IN_FRAGMENTS: &str = "+frag_keyframe+empty_moov+delay_moov+default_base_moof";

pub fn encode_args(
    encoder: Encoder,
    spec: &VideoSpec,
    layout: &str,
    output: &Path,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-y"]
        .into_iter()
        .map(OsString::from)
        .collect();
    let mut push = |arg: &str| args.push(OsString::from(arg));
    let converted = spec.input_format != PixelFormat::Rgba;
    if encoder.vaapi {
        push("-vaapi_device");
        push(VAAPI_DEVICE);
    }
    for arg in [
        "-f",
        "rawvideo",
        "-pix_fmt",
        spec.input_format.ffmpeg_name(),
        "-s",
    ] {
        push(arg);
    }
    push(&format!("{}x{}", spec.input.0, spec.input.1));
    push("-framerate");
    push(&spec.fps.to_string());
    if converted {
        COLOUR_TAGS.into_iter().for_each(&mut push);
    }
    for arg in ["-i", "pipe:0"] {
        push(arg);
    }
    let mut filters = Vec::new();
    if spec.input != spec.output || !converted {
        let mut scale = format!("scale={}:{}:flags=bicubic", spec.output.0, spec.output.1);
        if !converted {
            scale.push_str(":out_color_matrix=bt709:out_range=tv");
        }
        filters.push(scale);
    }
    if spec.input_format != encoder.pix_fmt || encoder.vaapi {
        filters.push(format!("format={}", encoder.pix_fmt.ffmpeg_name()));
    }
    if encoder.vaapi {
        filters.push("hwupload".to_owned());
    }
    if !filters.is_empty() {
        push("-vf");
        push(&filters.join(","));
    }
    COLOUR_TAGS.into_iter().for_each(&mut push);
    push("-c:v");
    push(encoder.name);
    if let Some(preset) = encoder.preset {
        push("-preset");
        push(preset);
    }
    push("-b:v");
    push(&spec.bitrate().to_string());
    push("-g");
    push(&(spec.fps * 2).to_string());
    for arg in ["-an", "-movflags", layout] {
        push(arg);
    }
    if layout == IN_FRAGMENTS {
        args.push("-flush_packets".into());
        args.push("1".into());
    }
    args.push(output.as_os_str().to_owned());
    args
}

pub(crate) fn command(ffmpeg: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

struct Feeder {
    frames: mpsc::Sender<Vec<u8>>,
    written: mpsc::Receiver<(Vec<u8>, io::Result<()>)>,
}

impl Feeder {
    fn start(mut stdin: ChildStdin) -> Self {
        let (frames, queued) = mpsc::channel::<Vec<u8>>();
        let (done, written) = mpsc::channel();
        thread::spawn(move || {
            for frame in queued {
                let result = stdin.write_all(&frame);
                if done.send((frame, result)).is_err() {
                    return;
                }
            }
        });
        Self { frames, written }
    }

    fn write(
        &self,
        bytes: &mut Vec<u8>,
        patience: Duration,
        aborted: impl Fn() -> bool,
    ) -> Option<io::Result<()>> {
        if self.frames.send(std::mem::take(bytes)).is_err() {
            return Some(Err(io::ErrorKind::BrokenPipe.into()));
        }
        let deadline = Instant::now() + patience;
        loop {
            match self.written.recv_timeout(ABORT_POLL) {
                Ok((frame, result)) => {
                    *bytes = frame;
                    return Some(result);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Some(Err(io::ErrorKind::BrokenPipe.into()));
                }
                Err(mpsc::RecvTimeoutError::Timeout) if aborted() || Instant::now() >= deadline => {
                    return None;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

pub struct Video {
    child: Child,
    stdin: Option<Feeder>,
    aborted: Arc<AtomicBool>,
    patience: Duration,
    stderr: Option<JoinHandle<String>>,
    input_format: PixelFormat,
    frame_bytes: usize,
    output: PathBuf,
}

impl Video {
    pub fn start(
        ffmpeg: &Path,
        encoder: Encoder,
        spec: &VideoSpec,
        output: &Path,
    ) -> FfmpegResult<Self> {
        Self::start_as(ffmpeg, encoder, spec, INDEX_IN_FRONT, output)
    }

    pub fn start_recording(
        ffmpeg: &Path,
        encoder: Encoder,
        spec: &VideoSpec,
        output: &Path,
    ) -> FfmpegResult<Self> {
        Self::start_as(ffmpeg, encoder, spec, IN_FRAGMENTS, output)
    }

    fn start_as(
        ffmpeg: &Path,
        encoder: Encoder,
        spec: &VideoSpec,
        layout: &str,
        output: &Path,
    ) -> FfmpegResult<Self> {
        let encoder = encoder.for_size(spec.output, || software_encoder(ffmpeg));
        let mut child = command(ffmpeg)
            .args(encode_args(encoder, spec, layout, output))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| {
                FfmpegError::Encode(format!("could not start {}: {err}", ffmpeg.display()))
            })?;
        let stdin = child.stdin.take().map(Feeder::start);
        let stderr = child.stderr.take().map(|mut stderr| {
            thread::spawn(move || {
                let mut text = String::new();
                let _ = stderr.read_to_string(&mut text);
                text
            })
        });
        Ok(Self {
            child,
            stdin,
            aborted: Arc::default(),
            patience: STALL_TIMEOUT,
            stderr,
            input_format: spec.input_format,
            frame_bytes: spec.input_format.frame_bytes(spec.input.0, spec.input.1),
            output: output.to_path_buf(),
        })
    }

    pub(crate) fn aborter(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.aborted)
    }

    pub fn write_raw(&mut self, bytes: &mut Vec<u8>) -> FfmpegResult<()> {
        if bytes.len() != self.frame_bytes {
            return Err(FfmpegError::Encode(format!(
                "a {} frame was {} bytes, not {}",
                self.input_format.ffmpeg_name(),
                bytes.len(),
                self.frame_bytes
            )));
        }
        let Some(stdin) = self.stdin.as_ref() else {
            return Err(FfmpegError::Encode("the video is finished".to_owned()));
        };
        let aborted = || self.aborted.load(Ordering::SeqCst);
        match stdin.write(bytes, self.patience, aborted) {
            Some(Ok(())) => Ok(()),
            Some(Err(err)) => {
                let said = self.close(Limit::Total(PROBE_TIMEOUT), || false).err();
                Err(said.unwrap_or_else(|| FfmpegError::Encode(err.to_string())))
            }
            None => {
                self.stdin = None;
                end(&mut self.child);
                Err(FfmpegError::Encode(Limit::Stalled.exceeded()))
            }
        }
    }

    pub fn finish(self) -> FfmpegResult<()> {
        self.finish_cancellable(|| false)
    }

    pub(crate) fn finish_cancellable(mut self, cancelled: impl Fn() -> bool) -> FfmpegResult<()> {
        self.close(Limit::Stalled, cancelled)
    }

    fn finish_within(mut self, timeout: Duration) -> FfmpegResult<()> {
        self.close(Limit::Total(timeout), || false)
    }

    fn close(&mut self, limit: Limit, cancelled: impl Fn() -> bool) -> FfmpegResult<()> {
        drop(self.stdin.take());
        let status = limit.wait(&mut self.child, &self.output, &cancelled);
        let said = self.stderr.take().map(said_by).unwrap_or_default();
        outcome(status, &said, limit, cancelled)
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        drop(self.stdin.take());
        end(&mut self.child);
    }
}

pub(crate) const AUDIO_BITRATE: &str = "160k";
pub(crate) const MUXING_SUFFIX: &str = ".muxing.mp4";

#[derive(Debug, Clone, Copy)]
pub struct AudioTrack<'a> {
    pub wav: &'a Path,
    pub offset: f64,
    pub microphone: bool,
}

fn escape_filter_value(value: &str) -> String {
    let escape = |text: &str, special: &[char]| {
        let mut escaped = String::with_capacity(text.len());
        for ch in text.chars() {
            if special.contains(&ch) {
                escaped.push('\\');
            }
            escaped.push(ch);
        }
        escaped
    };
    escape(
        &escape(value, &['\\', '\'', ':']),
        &['\\', '\'', '[', ']', ',', ';'],
    )
}

fn denoise(track: &AudioTrack<'_>, model: Option<&Path>) -> String {
    match model {
        Some(model) if track.microphone => format!("{},", noise_filter(model)),
        _ => String::new(),
    }
}

pub fn noise_filter(model: &Path) -> String {
    format!(
        "aresample=48000,asetnsamples=n=480:p=1,arnndn=m={}",
        escape_filter_value(&model.to_string_lossy())
    )
}

pub const MIX_FORMAT: &str = "aformat=sample_rates=48000:channel_layouts=stereo";

pub fn mix(inputs: usize) -> String {
    format!("amix=inputs={inputs}:duration=longest:dropout_transition=0:normalize=0")
}

fn push_audio_inputs(args: &mut Vec<OsString>, tracks: &[AudioTrack<'_>]) -> Vec<i64> {
    let mut delays = Vec::with_capacity(tracks.len());
    for track in tracks {
        let millis = (track.offset * 1000.0).round() as i64;
        if millis < 0 {
            args.push("-ss".into());
            args.push(format!("{:.3}", millis.unsigned_abs() as f64 / 1000.0).into());
        }
        args.push("-i".into());
        args.push(track.wav.as_os_str().to_owned());
        delays.push(millis.max(0));
    }
    delays
}

fn delay(millis: i64) -> String {
    if millis > 0 {
        format!("adelay=delays={millis}:all=1,")
    } else {
        String::new()
    }
}

pub fn mux_args(
    video: &Path,
    tracks: &[AudioTrack<'_>],
    noise_model: Option<&Path>,
    duration: Duration,
    output: &Path,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-y", "-i"]
        .into_iter()
        .map(OsString::from)
        .collect();
    args.push(video.as_os_str().to_owned());
    let delays = push_audio_inputs(&mut args, tracks);
    let mut push = |arg: &str| args.push(OsString::from(arg));
    if let &[millis] = delays.as_slice() {
        for arg in ["-map", "0:v:0", "-map", "1:a:0", "-c:v", "copy", "-af"] {
            push(arg);
        }
        push(&format!(
            "{}{}apad",
            denoise(&tracks[0], noise_model),
            delay(millis)
        ));
    } else {
        let mut graph = String::new();
        for (index, (track, millis)) in tracks.iter().zip(&delays).enumerate() {
            graph.push_str(&format!(
                "[{}:a]{}{}{MIX_FORMAT}[a{index}];",
                index + 1,
                denoise(track, noise_model),
                delay(*millis)
            ));
        }
        for index in 0..delays.len() {
            graph.push_str(&format!("[a{index}]"));
        }
        graph.push_str(&format!("{},apad[mix]", mix(delays.len())));
        for arg in [
            "-filter_complex",
            graph.as_str(),
            "-map",
            "0:v:0",
            "-map",
            "[mix]",
            "-c:v",
            "copy",
        ] {
            push(arg);
        }
    }
    for arg in ["-c:a", "aac", "-b:a", AUDIO_BITRATE, "-t"] {
        push(arg);
    }
    push(&format!("{:.3}", duration.as_secs_f64()));
    for arg in ["-movflags", "+faststart"] {
        push(arg);
    }
    args.push(output.as_os_str().to_owned());
    args
}

pub fn add_audio(
    ffmpeg: &Path,
    video: &Path,
    tracks: &[AudioTrack<'_>],
    noise_model: Option<&Path>,
    duration: Duration,
) -> FfmpegResult<()> {
    replace_with(ffmpeg, video, |output| {
        mux_args(video, tracks, noise_model, duration, output)
    })
}

pub fn index_args(video: &Path, output: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-y", "-i"]
        .into_iter()
        .map(OsString::from)
        .collect();
    args.push(video.as_os_str().to_owned());
    for arg in ["-map", "0:v:0", "-c", "copy", "-movflags", INDEX_IN_FRONT] {
        args.push(arg.into());
    }
    args.push(output.as_os_str().to_owned());
    args
}

pub fn join_fragments(ffmpeg: &Path, video: &Path) -> FfmpegResult<()> {
    replace_with(ffmpeg, video, |output| index_args(video, output))
}

fn replace_with(
    ffmpeg: &Path,
    video: &Path,
    args: impl FnOnce(&Path) -> Vec<OsString>,
) -> FfmpegResult<()> {
    let output = crate::capture::sidecar_path(video, MUXING_SUFFIX);
    let result = run_writing(ffmpeg, args(&output), &output)
        .and_then(|()| fs::rename(&output, video).map_err(FfmpegError::from));
    if result.is_err() {
        let _ = fs::remove_file(&output);
    }
    result
}

pub fn sound_args(tracks: &[AudioTrack<'_>], duration: Duration, output: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = ["-hide_banner", "-loglevel", "error", "-y"]
        .into_iter()
        .map(OsString::from)
        .collect();
    let delays = push_audio_inputs(&mut args, tracks);
    let graph = delays
        .iter()
        .enumerate()
        .map(|(index, millis)| format!("[{index}:a]{}apad[s{index}]", delay(*millis)))
        .collect::<Vec<_>>()
        .join(";");
    args.push("-filter_complex".into());
    args.push(graph.into());
    for index in 0..delays.len() {
        args.push("-map".into());
        args.push(format!("[s{index}]").into());
    }
    for arg in ["-c:a", "aac", "-b:a", AUDIO_BITRATE, "-t"] {
        args.push(arg.into());
    }
    args.push(format!("{:.3}", duration.as_secs_f64()).into());
    for arg in ["-movflags", "+faststart"] {
        args.push(arg.into());
    }
    args.push(output.as_os_str().to_owned());
    args
}

pub fn write_sound(
    ffmpeg: &Path,
    tracks: &[AudioTrack<'_>],
    duration: Duration,
    output: &Path,
) -> FfmpegResult<()> {
    let result = run_writing(ffmpeg, sound_args(tracks, duration, output), output);
    if result.is_err() {
        let _ = fs::remove_file(output);
    }
    result
}

pub(crate) fn run(ffmpeg: &Path, args: Vec<OsString>, timeout: Duration) -> FfmpegResult<()> {
    run_cancellable(ffmpeg, args, timeout, || false)
}

pub(crate) fn run_cancellable(
    ffmpeg: &Path,
    args: Vec<OsString>,
    timeout: Duration,
    cancelled: impl Fn() -> bool,
) -> FfmpegResult<()> {
    run_limited(
        ffmpeg,
        args,
        Limit::Total(timeout),
        Path::new(""),
        cancelled,
    )
}

fn run_writing(ffmpeg: &Path, args: Vec<OsString>, output: &Path) -> FfmpegResult<()> {
    run_limited(ffmpeg, args, Limit::Stalled, output, || false)
}

fn run_limited(
    ffmpeg: &Path,
    args: Vec<OsString>,
    limit: Limit,
    output: &Path,
    cancelled: impl Fn() -> bool,
) -> FfmpegResult<()> {
    let mut child = command(ffmpeg)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|err| {
            FfmpegError::Encode(format!("could not start {}: {err}", ffmpeg.display()))
        })?;
    let stderr = child.stderr.take().map(|mut stderr| {
        thread::spawn(move || {
            let mut text = String::new();
            let _ = stderr.read_to_string(&mut text);
            text
        })
    });
    let status = limit.wait(&mut child, output, &cancelled);
    let said = stderr.map(said_by).unwrap_or_default();
    outcome(status, &said, limit, cancelled)
}

fn outcome(
    status: Option<ExitStatus>,
    said: &str,
    limit: Limit,
    cancelled: impl Fn() -> bool,
) -> FfmpegResult<()> {
    match status {
        Some(status) if status.success() => Ok(()),
        Some(status) => Err(FfmpegError::Encode(match last_line(said) {
            Some(line) => line.to_owned(),
            None => format!("it exited with {status}"),
        })),
        None if cancelled() => Err(FfmpegError::Encode("cancelled".into())),
        None => Err(FfmpegError::Encode(limit.exceeded())),
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Limit {
    Total(Duration),
    Stalled,
}

impl Limit {
    pub(crate) fn wait(
        self,
        child: &mut Child,
        output: &Path,
        cancelled: impl Fn() -> bool,
    ) -> Option<ExitStatus> {
        match self {
            Self::Total(timeout) => wait_for_unless(child, timeout, cancelled),
            Self::Stalled => {
                let mut progress = FileProgress::new(Instant::now(), STALL_TIMEOUT);
                let watch = FileWatch::start(vec![output.to_path_buf()], PROGRESS_INTERVAL);
                wait_until(child, || {
                    cancelled() || progress.stalled(watch.latest(), Instant::now())
                })
            }
        }
    }

    pub(crate) fn exceeded(self) -> String {
        match self {
            Self::Total(timeout) => {
                format!("it did not finish within {} seconds", timeout.as_secs())
            }
            Self::Stalled => "it stopped making progress".to_owned(),
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FileState {
    len: u64,
    modified: Option<SystemTime>,
}

impl FileState {
    pub(crate) fn of(paths: &[&Path]) -> Self {
        paths
            .iter()
            .filter_map(|path| fs::metadata(path).ok())
            .fold(Self::default(), |state, meta| Self {
                len: state.len + meta.len(),
                modified: state.modified.max(meta.modified().ok()),
            })
    }
}

pub(crate) struct FileWatch {
    states: mpsc::Receiver<FileState>,
    latest: Cell<FileState>,
}

impl FileWatch {
    pub(crate) fn start(paths: Vec<PathBuf>, interval: Duration) -> Self {
        let (found, states) = mpsc::sync_channel(0);
        thread::spawn(move || {
            let paths: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
            while found.send(FileState::of(&paths)).is_ok() {
                thread::sleep(interval);
            }
        });
        Self {
            states,
            latest: Cell::default(),
        }
    }

    pub(crate) fn latest(&self) -> FileState {
        if let Ok(state) = self.states.try_recv() {
            self.latest.set(state);
        }
        self.latest.get()
    }
}

pub(crate) struct FileProgress {
    patience: Duration,
    last: FileState,
    changed_at: Instant,
}

impl FileProgress {
    pub(crate) fn new(now: Instant, patience: Duration) -> Self {
        Self {
            patience,
            last: FileState::default(),
            changed_at: now,
        }
    }

    pub(crate) fn stalled(&mut self, state: FileState, now: Instant) -> bool {
        if state != self.last {
            self.last = state;
            self.changed_at = now;
        }
        let allowed = self.patience + Duration::from_secs(state.len / REWRITE_BYTES_PER_SEC);
        now.saturating_duration_since(self.changed_at) >= allowed
    }
}

pub(crate) fn text_of(stderr: Option<ChildStderr>) -> JoinHandle<String> {
    thread::spawn(move || {
        let mut text = String::new();
        if let Some(mut stderr) = stderr {
            let _ = stderr.read_to_string(&mut text);
        }
        text
    })
}

pub(crate) fn said_by(reader: JoinHandle<String>) -> String {
    let deadline = Instant::now() + KILL_TIMEOUT;
    while !reader.is_finished() {
        if Instant::now() >= deadline {
            return String::new();
        }
        thread::sleep(Duration::from_millis(5));
    }
    reader.join().unwrap_or_default()
}

fn end(child: &mut Child) {
    let _ = child.kill();
    let deadline = Instant::now() + KILL_TIMEOUT;
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(5));
    }
}

pub(crate) fn last_line(text: &str) -> Option<&str> {
    text.lines().map(str::trim).rfind(|line| !line.is_empty())
}

pub(crate) fn wait_for(child: &mut Child, timeout: Duration) -> Option<ExitStatus> {
    wait_for_unless(child, timeout, || false)
}

pub(crate) fn wait_for_unless(
    child: &mut Child,
    timeout: Duration,
    cancelled: impl Fn() -> bool,
) -> Option<ExitStatus> {
    let deadline = Instant::now() + timeout;
    wait_until(child, || cancelled() || Instant::now() >= deadline)
}

fn wait_until(child: &mut Child, mut give_up: impl FnMut() -> bool) -> Option<ExitStatus> {
    loop {
        match child.try_wait() {
            Ok(Some(status)) => return Some(status),
            Ok(None) if !give_up() => thread::sleep(Duration::from_millis(20)),
            _ => {
                end(child);
                return None;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Probe {
    pub duration_ms: Option<u64>,
    pub size: Option<(u32, u32)>,
    pub audio: bool,
    pub untagged_hd: bool,
}

fn is_on_its_side(said: &str) -> bool {
    said.lines()
        .skip_while(|line| !(line.contains("Stream #") && line.contains("Video:")))
        .skip(1)
        .take_while(|line| !line.contains("Stream #"))
        .find_map(|line| {
            line.split_once("rotation of ")?
                .1
                .split(' ')
                .next()?
                .parse()
                .ok()
        })
        .is_some_and(|degrees: f64| (degrees.abs() - 90.0).abs() < 45.0)
}

fn has_colour_matrix(stream: &str) -> bool {
    let Some((_, format)) = stream.split_once(" yuv") else {
        return true;
    };
    let details = format
        .trim_start_matches(|letter: char| letter.is_ascii_alphanumeric())
        .strip_prefix('(')
        .and_then(|details| details.split(')').next())
        .unwrap_or_default();
    details.split(", ").any(|detail| {
        let matrix = detail.split('/').next().unwrap_or_default();
        [
            "bt", "smpte", "fcc", "ycgco", "ictcp", "chroma", "ipt", "gbr",
        ]
        .iter()
        .any(|known| matrix.starts_with(known))
    })
}

const HD_WIDTH: u32 = 1280;
const SD_HEIGHT: u32 = 576;

pub fn parse_probe(said: &str) -> Probe {
    let duration_ms = said.lines().find_map(|line| {
        let rest = line.trim().strip_prefix("Duration:")?;
        let stamp = rest.split(',').next()?.trim();
        let mut parts = stamp.split(':');
        let hours: f64 = parts.next()?.parse().ok()?;
        let minutes: f64 = parts.next()?.parse().ok()?;
        let seconds: f64 = parts.next()?.parse().ok()?;
        let total = (hours * 3600.0 + minutes * 60.0 + seconds) * 1000.0;
        (total.is_finite() && total >= 0.0).then(|| total.round() as u64)
    });
    let size = said
        .lines()
        .filter(|line| line.contains("Stream #") && line.contains("Video:"))
        .find_map(|line| {
            line.split([' ', ',']).find_map(|word| {
                let (width, height) = word.split_once('x')?;
                let width: u32 = width.parse().ok()?;
                let height: u32 = height.parse().ok()?;
                (width > 0 && height > 0).then_some((width, height))
            })
        })
        .map(|(width, height)| {
            if is_on_its_side(said) {
                (height, width)
            } else {
                (width, height)
            }
        });
    let audio = said
        .lines()
        .any(|line| line.contains("Stream #") && line.contains("Audio:"));
    let untagged_hd = size.is_some_and(|(width, height)| width >= HD_WIDTH || height > SD_HEIGHT)
        && said
            .lines()
            .find(|line| line.contains("Stream #") && line.contains("Video:"))
            .is_some_and(|line| !has_colour_matrix(line));
    Probe {
        duration_ms,
        size,
        audio,
        untagged_hd,
    }
}

pub fn probe_file(ffmpeg: &Path, video: &Path) -> Probe {
    probe_file_cancellable(ffmpeg, video, || false)
}

pub(crate) fn probe_file_cancellable(
    ffmpeg: &Path,
    video: &Path,
    cancelled: impl Fn() -> bool,
) -> Probe {
    let said = command(ffmpeg)
        .arg("-hide_banner")
        .arg("-i")
        .arg(video)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .ok()
        .and_then(|mut child| {
            let reader = child.stderr.take().map(|mut stderr| {
                thread::spawn(move || {
                    let mut text = String::new();
                    let _ = stderr.read_to_string(&mut text);
                    text
                })
            });
            wait_for_unless(&mut child, Duration::from_secs(10), cancelled);
            reader.and_then(|reader| reader.join().ok())
        });
    said.as_deref().map(parse_probe).unwrap_or_default()
}

pub fn video_frame(
    ffmpeg: &Path,
    video: &Path,
    at_ms: u64,
    max: u32,
) -> Result<image::DynamicImage, String> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let frame = std::env::temp_dir().join(format!(
        "grab-it-frame-{}-{}.png",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let args: Vec<OsString> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "error".into(),
        "-ss".into(),
        format!("{:.3}", at_ms as f64 / 1000.0).into(),
        "-i".into(),
        video.into(),
        "-frames:v".into(),
        "1".into(),
        "-vf".into(),
        format!("scale={max}:{max}:force_original_aspect_ratio=decrease").into(),
        "-y".into(),
        frame.clone().into(),
    ];
    let image = run(ffmpeg, args, Duration::from_secs(10))
        .map_err(|err| err.to_string())
        .and_then(|()| image::open(&frame).map_err(|err| err.to_string()));
    let _ = fs::remove_file(&frame);
    image.map_err(|err| format!("could not read a frame of {}: {err}", video.display()))
}

pub fn preview_at_ms(duration_ms: Option<u64>) -> u64 {
    duration_ms.map_or(1000, |duration| duration.min(2000) / 2)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, specta::Type)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum FfmpegStatus {
    Missing,
    Downloading { downloaded: u64, total: u64 },
    Checking,
    Ready { path: String, encoder: String },
    NotInstalled { install: Option<String> },
    Failed { message: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ready {
    pub path: PathBuf,
    pub encoder: Encoder,
}

struct Inner {
    status: FfmpegStatus,
    ready: Option<Ready>,
    busy: bool,
}

pub struct FfmpegState {
    app_data: PathBuf,
    inner: Mutex<Inner>,
}

impl FfmpegState {
    fn new(app_data: PathBuf) -> Self {
        Self {
            app_data,
            inner: Mutex::new(Inner {
                status: FfmpegStatus::Missing,
                ready: None,
                busy: false,
            }),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn status(&self) -> FfmpegStatus {
        self.lock().status.clone()
    }
}

pub fn start(app: &AppHandle, app_data: PathBuf, wants_mp4: bool) {
    if let Some(dir) = installed_path(&app_data).parent() {
        remove_parts(dir, |_| false);
    }
    app.manage(FfmpegState::new(app_data));
    if wants_mp4 {
        prepare_in_background(app);
    }
}

pub fn ready(app: &AppHandle) -> Option<Ready> {
    app.try_state::<FfmpegState>()
        .and_then(|state| state.lock().ready.clone())
}

pub fn status(app: &AppHandle) -> FfmpegStatus {
    app.try_state::<FfmpegState>()
        .map_or(FfmpegStatus::Missing, |state| state.status())
}

fn set_status(app: &AppHandle, status: FfmpegStatus) {
    let Some(state) = app.try_state::<FfmpegState>() else {
        return;
    };
    {
        let mut inner = state.lock();
        if inner.status == status {
            return;
        }
        inner.status = status.clone();
    }
    let _ = app.emit(FFMPEG_STATUS_EVENT, status);
}

pub fn prepare_in_background(app: &AppHandle) {
    let Some(state) = app.try_state::<FfmpegState>() else {
        return;
    };
    let source = {
        let mut inner = state.lock();
        if inner.busy || inner.ready.is_some() {
            return;
        }
        inner.busy = true;
        locate(&state.app_data)
    };
    set_status(
        app,
        match &source {
            Source::Search {
                found,
                download: Some(_),
                ..
            } if found.is_empty() => FfmpegStatus::Downloading {
                downloaded: 0,
                total: 0,
            },
            _ => FfmpegStatus::Checking,
        },
    );
    let handle = app.clone();
    let spawned = thread::Builder::new()
        .name("grab-it-ffmpeg".into())
        .spawn(move || {
            let result = prepare(&handle, source);
            let state = handle.state::<FfmpegState>();
            let status = match result {
                Ok(ready) => {
                    let status = FfmpegStatus::Ready {
                        path: ready.path.display().to_string(),
                        encoder: ready.encoder.name.to_owned(),
                    };
                    state.lock().ready = Some(ready);
                    crate::library::rescan_in_background(
                        &handle,
                        crate::library::current_save_folder(&handle),
                    );
                    status
                }
                Err(FfmpegError::NotInstalled { install }) => FfmpegStatus::NotInstalled {
                    install: install.map(str::to_owned),
                },
                Err(err) => {
                    eprintln!("Grab-it: {err}");
                    FfmpegStatus::Failed {
                        message: err.to_string(),
                    }
                }
            };
            state.lock().busy = false;
            set_status(&handle, status);
            crate::unfinished::finish_left_behind(&handle);
        });
    if let Err(err) = spawned {
        state.lock().busy = false;
        set_status(
            app,
            FfmpegStatus::Failed {
                message: format!("could not start getting ffmpeg ready: {err}"),
            },
        );
    }
}

fn prepare(app: &AppHandle, source: Source) -> FfmpegResult<Ready> {
    let (found, download_to, install) = match source {
        Source::Override(path) => {
            if !path.is_file() {
                return Err(FfmpegError::Missing(path));
            }
            let encoder = usable_encoder(&path)?;
            return Ok(Ready { path, encoder });
        }
        Source::Search {
            found,
            download,
            install,
        } => (found, download, install),
    };
    let mut unusable = None;
    for path in &found {
        set_status(app, FfmpegStatus::Checking);
        match usable_encoder(path) {
            Ok(encoder) => {
                return Ok(Ready {
                    path: path.clone(),
                    encoder,
                });
            }
            Err(err) => unusable = Some(err),
        }
    }
    let Some(Download { build, to }) = download_to else {
        return Err(unusable.unwrap_or(FfmpegError::NotInstalled { install }));
    };
    set_status(
        app,
        FfmpegStatus::Downloading {
            downloaded: 0,
            total: 0,
        },
    );
    let mut last_percent = None;
    download(build, &to, |downloaded, total| {
        let step = (downloaded * 100)
            .checked_div(total)
            .unwrap_or(downloaded >> 20);
        if last_percent != Some(step) {
            last_percent = Some(step);
            set_status(app, FfmpegStatus::Downloading { downloaded, total });
        }
    })?;
    set_status(app, FfmpegStatus::Checking);
    let encoder = usable_encoder(&to)?;
    Ok(Ready { path: to, encoder })
}

pub fn fallback_reason(status: &FfmpegStatus) -> String {
    match status {
        FfmpegStatus::Downloading { .. } | FfmpegStatus::Missing => {
            "Saved as a GIF: ffmpeg, which MP4 needs, is still downloading.".to_owned()
        }
        FfmpegStatus::Checking => {
            "Saved as a GIF: ffmpeg, which MP4 needs, is still getting ready.".to_owned()
        }
        FfmpegStatus::Ready { .. } => "Saved as a GIF.".to_owned(),
        FfmpegStatus::NotInstalled { .. } => {
            "Saved as a GIF: MP4 needs ffmpeg, which is not installed. See Settings → Recording."
                .to_owned()
        }
        FfmpegStatus::Failed { .. } => {
            "Saved as a GIF: ffmpeg, which MP4 needs, could not be set up. See Settings → Recording."
                .to_owned()
        }
    }
}

#[tauri::command]
#[specta::specta]
pub fn ffmpeg_status(app: AppHandle) -> FfmpegStatus {
    status(&app)
}

#[tauri::command]
#[specta::specta]
pub fn ffmpeg_retry(app: AppHandle) -> FfmpegStatus {
    prepare_in_background(&app);
    status(&app)
}

#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    pub(crate) fn installed() -> Option<Ready> {
        let path = find_in(
            &system_dirs(std::env::consts::OS, std::env::var_os("PATH"), |var| {
                std::env::var_os(var)
            }),
            executable_name(),
        )
        .into_iter()
        .next()?;
        let encoder = choose_encoder(&path)?;
        Some(Ready { path, encoder })
    }

    pub(crate) fn tone(wav: &Path, millis: u64, sample_rate: u32) {
        let samples: Vec<i16> = (0..millis * u64::from(sample_rate) / 1000)
            .map(|at| {
                let turn = at as f64 * 300.0 * std::f64::consts::TAU / f64::from(sample_rate);
                (turn.sin() * 8_000.0) as i16
            })
            .collect();
        let mut writer =
            crate::audio::WavWriter::new(fs::File::create(wav).unwrap(), 1, sample_rate).unwrap();
        writer.write(&samples).unwrap();
        writer.finish().unwrap();
    }

    pub(crate) fn loudest(ffmpeg: &Path, file: &Path) -> f32 {
        let output = command(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(file)
            .args(["-map", "0:a:0", "-f", "f32le", "pipe:1"])
            .output()
            .unwrap();
        loudest_of(&output.stdout)
    }

    pub(crate) fn loudest_of(f32le: &[u8]) -> f32 {
        assert!(!f32le.is_empty());
        f32le
            .as_chunks::<4>()
            .0
            .iter()
            .map(|bytes| f32::from_le_bytes(*bytes).abs())
            .fold(0.0, |loudest, sample| {
                if sample.is_nan() {
                    f32::INFINITY
                } else {
                    loudest.max(sample)
                }
            })
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_probe_reads_the_length_and_size() {
        let said = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'a.mp4':
  Metadata:
    encoder         : Lavf61.7.100
  Duration: 00:01:02.50, start: 0.000000, bitrate: 1785 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709, progressive), 1920x1080 [SAR 1:1 DAR 16:9], 1650 kb/s, 30 fps, 30 tbr, 15360 tbn (default)
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp, 128 kb/s (default)
At least one output file must be specified";
        assert_eq!(
            parse_probe(said),
            Probe {
                duration_ms: Some(62_500),
                size: Some((1920, 1080)),
                audio: true,
                untagged_hd: false,
            }
        );
    }

    #[test]
    fn a_gif_probe_reads_its_size_and_a_missing_length_is_none() {
        let said = "Input #0, gif, from 'a.gif':
  Duration: N/A, bitrate: N/A
  Stream #0:0: Video: gif, bgra, 640x360, 10 fps, 10 tbr, 100 tbn";
        assert_eq!(
            parse_probe(said),
            Probe {
                duration_ms: None,
                size: Some((640, 360)),
                audio: false,
                untagged_hd: false,
            }
        );
        assert_eq!(parse_probe(""), Probe::default());
    }

    #[test]
    fn a_probe_gives_the_size_an_upright_video_is_shown_at() {
        let said = |turn: &str| {
            format!(
                "  Stream #0:0[0x1](und): Video: hevc (Main) (hvc1 / 0x31637668), yuv420p(tv, bt709), 1920x1080, 30 fps
    Metadata:
      encoder         : HEVC
    Side data:
      {turn}
  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 48000 Hz, stereo, fltp"
            )
        };
        for (turn, size) in [
            ("displaymatrix: rotation of -90.00 degrees", (1080, 1920)),
            ("Display Matrix: rotation of 90.00 degrees", (1080, 1920)),
            ("displaymatrix: rotation of 180.00 degrees", (1920, 1080)),
            ("displaymatrix: rotation of -0.00 degrees", (1920, 1080)),
            ("displaymatrix: rotation of nan degrees", (1920, 1080)),
        ] {
            assert_eq!(parse_probe(&said(turn)).size, Some(size), "{turn}");
        }
    }

    #[test]
    fn a_probe_tells_an_hd_video_without_a_colour_matrix() {
        for (format, size, untagged) in [
            ("yuv420p(progressive)", "1920x1080", true),
            ("yuv420p", "1920x1080", true),
            ("yuv420p, 1000k (x)", "1920x1080", true),
            ("yuv420p(tv, progressive)", "1280x720", true),
            (
                "yuv420p(tv, unknown/bt709/bt709, progressive)",
                "720x1280",
                true,
            ),
            ("yuv420p(tv, bt709, progressive)", "1920x1080", false),
            (
                "yuv420p(tv, bt709/unknown/unknown, progressive)",
                "1920x1080",
                false,
            ),
            ("yuvj420p(pc, bt470bg/unknown/unknown)", "1920x1080", false),
            (
                "yuv420p10le(tv, bt2020nc/bt2020/arib-std-b67)",
                "1920x1080",
                false,
            ),
            ("yuv420p(progressive)", "640x480", false),
            ("bgra", "1920x1080", false),
        ] {
            let said = format!(
                "  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), {format}, \
                 {size} [SAR 1:1 DAR 16:9], 1650 kb/s, 30 fps"
            );
            assert_eq!(parse_probe(&said).untagged_hd, untagged, "{format} {size}");
        }
    }

    #[test]
    fn a_probe_tells_a_silent_video_from_one_with_sound() {
        let silent = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'a.mp4':
  Metadata:
    title           : Audio: none
  Duration: 00:00:05.00, start: 0.000000, bitrate: 900 kb/s
  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p, 1280x720, 30 fps";
        assert!(!parse_probe(silent).audio);
        let sound =
            format!("{silent}\n  Stream #0:1[0x2](und): Audio: aac (LC), 48000 Hz, stereo, fltp");
        assert!(parse_probe(&sound).audio);
    }

    #[test]
    fn the_preview_frame_is_a_second_in_or_halfway_through() {
        assert_eq!(preview_at_ms(Some(46_000)), 1000);
        assert_eq!(preview_at_ms(Some(600)), 300);
        assert_eq!(preview_at_ms(None), 1000);
    }

    use super::*;
    use std::net::TcpListener;

    #[test]
    fn each_platform_but_macos_has_its_build() {
        assert_eq!(build_for("linux", "x86_64"), Some(LINUX_X64));
        assert_eq!(build_for("linux", "aarch64"), Some(LINUX_ARM64));
        assert_eq!(build_for("windows", "x86_64"), Some(WINDOWS_X64));
        assert_eq!(build_for("windows", "aarch64"), Some(WINDOWS_ARM64));
        assert_eq!(build_for("macos", "aarch64"), None);
        assert_eq!(build_for("macos", "x86_64"), None);
        assert_eq!(install_command("macos"), Some("brew install ffmpeg"));
        assert_eq!(install_command("linux"), None);
        for build in BUILDS {
            assert_eq!(build.sha256.len(), 64, "{}", build.archive);
            assert!(
                build
                    .sha256
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
            );
            assert!(
                build.archive.contains("-lgpl-"),
                "{} is not LGPL",
                build.archive
            );
        }
    }

    #[cfg(unix)]
    fn no_env(_: &str) -> Option<OsString> {
        None
    }

    #[test]
    #[cfg(unix)]
    fn path_comes_before_where_package_managers_put_ffmpeg() {
        let path = std::env::join_paths(["/custom/bin", "relative/bin", "/usr/bin"]).unwrap();
        assert_eq!(
            system_dirs("macos", Some(path.clone()), no_env),
            [
                "/custom/bin",
                "/usr/bin",
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "/opt/local/bin"
            ]
            .map(PathBuf::from)
        );
        let home = |var: &str| (var == "HOME").then(|| OsString::from("/home/me"));
        assert_eq!(
            system_dirs("linux", Some(path), home),
            [
                "/custom/bin",
                "/usr/bin",
                "/usr/local/bin",
                "/usr/bin",
                "/home/linuxbrew/.linuxbrew/bin",
                "/home/me/.local/bin"
            ]
            .map(PathBuf::from)
        );
        assert_eq!(system_dirs("linux", None, no_env).len(), 3);
    }

    #[test]
    #[cfg(windows)]
    fn windows_looks_where_winget_chocolatey_and_scoop_put_ffmpeg() {
        let env = |var: &str| match var {
            "LOCALAPPDATA" => Some(OsString::from(r"C:\Users\me\AppData\Local")),
            "ProgramData" => Some(OsString::from(r"C:\ProgramData")),
            "USERPROFILE" => Some(OsString::from(r"C:\Users\me")),
            _ => None,
        };
        assert_eq!(
            system_dirs("windows", Some(OsString::from(r"C:\Tools")), env),
            [
                r"C:\Tools",
                r"C:\Users\me\AppData\Local\Microsoft\WinGet\Links",
                r"C:\ProgramData\chocolatey\bin",
                r"C:\Users\me\scoop\shims"
            ]
            .map(PathBuf::from)
        );
    }

    #[test]
    #[cfg(unix)]
    fn each_installed_ffmpeg_is_found_once_in_order() {
        let root = tempfile::tempdir().unwrap();
        let [first, second, empty] = ["first", "second", "empty"].map(|dir| {
            let dir = root.path().join(dir);
            fs::create_dir_all(&dir).unwrap();
            dir
        });
        fs::write(first.join("ffmpeg"), b"").unwrap();
        fs::write(second.join("ffmpeg"), b"").unwrap();
        let linked = root.path().join("linked");
        std::os::unix::fs::symlink(&first, &linked).unwrap();
        fs::create_dir_all(empty.join("ffmpeg")).unwrap();
        assert_eq!(
            find_in(
                &[
                    empty,
                    second.clone(),
                    linked,
                    first,
                    root.path().join("gone")
                ],
                "ffmpeg"
            ),
            [
                second.join("ffmpeg"),
                root.path().join("linked").join("ffmpeg")
            ]
        );
    }

    #[test]
    fn the_override_comes_first_then_installed_ffmpegs_then_a_download() {
        let dir = tempfile::tempdir().unwrap();
        let installed = installed_path(dir.path());
        let system = vec![PathBuf::from("/usr/bin/ffmpeg")];
        assert_eq!(
            locate_with(
                dir.path(),
                Some("/opt/ffmpeg".into()),
                system.clone(),
                Some(LINUX_X64),
                None
            ),
            Source::Override(PathBuf::from("/opt/ffmpeg"))
        );
        assert_eq!(
            locate_with(
                dir.path(),
                Some("".into()),
                system.clone(),
                Some(LINUX_X64),
                None
            ),
            Source::Search {
                found: system.clone(),
                download: Some(Download {
                    build: LINUX_X64,
                    to: installed.clone()
                }),
                install: None,
            }
        );
        assert_eq!(
            locate_with(
                dir.path(),
                None,
                Vec::new(),
                None,
                Some("brew install ffmpeg")
            ),
            Source::Search {
                found: Vec::new(),
                download: None,
                install: Some("brew install ffmpeg"),
            }
        );

        fs::create_dir_all(installed.parent().unwrap()).unwrap();
        fs::write(&installed, b"ffmpeg").unwrap();
        let Source::Search { found, .. } =
            locate_with(dir.path(), None, system, Some(LINUX_X64), None)
        else {
            panic!("expected a search");
        };
        assert_eq!(found, [PathBuf::from("/usr/bin/ffmpeg"), installed.clone()]);
        assert_eq!(installed.parent().unwrap(), dir.path().join(FFMPEG_DIR));
    }

    #[test]
    fn not_installed_says_how_to_install_it() {
        assert_eq!(
            FfmpegError::NotInstalled {
                install: Some("brew install ffmpeg")
            }
            .to_string(),
            "ffmpeg is not installed; install it with `brew install ffmpeg`"
        );
        assert_eq!(
            serde_json::to_value(FfmpegStatus::NotInstalled {
                install: Some("brew install ffmpeg".into())
            })
            .unwrap(),
            serde_json::json!({ "state": "notInstalled", "install": "brew install ffmpeg" })
        );
    }

    #[test]
    fn hardware_encoders_are_tried_before_x264_then_openh264() {
        let names = |os: &str| candidates(os).iter().map(|e| e.name).collect::<Vec<_>>();
        assert_eq!(
            names("macos"),
            ["h264_videotoolbox", "libx264", "libopenh264"]
        );
        assert_eq!(
            names("windows"),
            [
                "h264_nvenc",
                "h264_qsv",
                "h264_amf",
                "h264_mf",
                "libx264",
                "libopenh264"
            ]
        );
        assert_eq!(
            names("linux"),
            ["h264_nvenc", "h264_vaapi", "libx264", "libopenh264"]
        );
        assert_eq!(names("freebsd"), ["libx264", "libopenh264"]);
    }

    #[test]
    fn the_first_encoder_that_works_is_chosen_and_none_after_it_tried() {
        let mut tried = Vec::new();
        let chosen = choose(&candidates("windows"), |encoder| {
            tried.push(encoder.name);
            encoder == AMF
        });
        assert_eq!(chosen, Some(AMF));
        assert_eq!(tried, ["h264_nvenc", "h264_qsv", "h264_amf"]);
        assert_eq!(choose(&candidates("linux"), |_| false), None);
    }

    #[test]
    fn videos_are_even_sized_and_at_most_full_hd_wide() {
        assert_eq!(video_size((800, 600), 1920), (800, 600));
        assert_eq!(video_size((801, 601), 1920), (800, 600));
        assert_eq!(video_size((3840, 2160), 1920), (1920, 1080));
        assert_eq!(video_size((3840, 2160), 3840), (3840, 2160));
        assert_eq!(video_size((5120, 1441), 1920), (1920, 540));
        assert_eq!(video_size((5120, 2880), 3840), (3840, 2160));
        assert_eq!(video_size((1, 1), 1920), (2, 2));
    }

    #[test]
    fn frames_are_piped_in_their_format_and_skip_unnecessary_filters() {
        let join = |args: Vec<OsString>| {
            args.into_iter()
                .map(|arg| arg.into_string().unwrap())
                .collect::<Vec<_>>()
                .join(" ")
        };

        let spec = VideoSpec {
            input: (3840, 2160),
            input_format: PixelFormat::Rgba,
            output: (1920, 1080),
            fps: 30,
            bits_per_pixel: 0.2,
        };
        let joined = join(encode_args(
            OPENH264,
            &spec,
            INDEX_IN_FRONT,
            Path::new("/tmp/clip.mp4"),
        ));
        assert!(
            joined.contains("-f rawvideo -pix_fmt rgba -s 3840x2160 -framerate 30 -i pipe:0"),
            "{joined}"
        );
        assert!(
            joined.contains(
                "-vf scale=1920:1080:flags=bicubic:out_color_matrix=bt709:out_range=tv,format=yuv420p \
                 -color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709 -c:v"
            ),
            "{joined}"
        );
        assert!(
            joined.contains("-c:v libopenh264 -b:v 12441600"),
            "{joined}"
        );
        assert!(
            joined.ends_with("-movflags +faststart /tmp/clip.mp4"),
            "{joined}"
        );

        let yuv_spec = VideoSpec {
            input: (1920, 1080),
            input_format: PixelFormat::Yuv420p,
            output: (1920, 1080),
            fps: 60,
            bits_per_pixel: 0.2,
        };
        for encoder in [X264, OPENH264, VIDEOTOOLBOX, NVENC, AMF, MEDIA_FOUNDATION] {
            let cmd = join(encode_args(
                encoder,
                &yuv_spec,
                INDEX_IN_FRONT,
                Path::new("clip.mp4"),
            ));
            assert!(
                cmd.contains("-f rawvideo -pix_fmt yuv420p -s 1920x1080 -framerate 60 \
                    -color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709 -i pipe:0"),
                "{cmd}"
            );
            assert!(
                !cmd.contains("-vf"),
                "unexpected -vf for {}: {cmd}",
                encoder.name
            );
        }

        let nv12_spec = VideoSpec {
            input_format: PixelFormat::Nv12,
            ..yuv_spec
        };
        let qsv = join(encode_args(
            QSV,
            &nv12_spec,
            INDEX_IN_FRONT,
            Path::new("clip.mp4"),
        ));
        assert!(
            qsv.contains(
                "-f rawvideo -pix_fmt nv12 -s 1920x1080 -framerate 60 \
                -color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709 -i pipe:0"
            ),
            "{qsv}"
        );
        assert!(!qsv.contains("-vf"), "{qsv}");

        let vaapi = join(encode_args(
            VAAPI,
            &nv12_spec,
            INDEX_IN_FRONT,
            Path::new("clip.mp4"),
        ));
        assert!(
            vaapi.contains("-vaapi_device /dev/dri/renderD128 -f rawvideo -pix_fmt nv12"),
            "{vaapi}"
        );
        assert!(
            vaapi.contains("-vf format=nv12,hwupload -color_range tv -colorspace bt709 -color_primaries bt709 -color_trc bt709 -c:v h264_vaapi"),
            "{vaapi}"
        );

        let x264 = encode_args(X264, &spec, INDEX_IN_FRONT, Path::new("clip.mp4"))
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(
            x264.contains("-c:v libx264 -preset veryfast -b:v"),
            "{x264}"
        );
    }

    #[test]
    fn sound_is_muxed_as_aac_beside_the_copied_video() {
        let args = |offset: f64| {
            mux_args(
                Path::new("/rec/clip.mp4"),
                &[AudioTrack {
                    wav: Path::new("/tmp/mic.wav"),
                    offset,
                    microphone: true,
                }],
                None,
                Duration::from_millis(12_345),
                Path::new("/rec/clip.muxing.mp4"),
            )
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect::<Vec<_>>()
            .join(" ")
        };
        assert_eq!(
            args(-0.25),
            "-hide_banner -loglevel error -y -i /rec/clip.mp4 -ss 0.250 -i /tmp/mic.wav \
             -map 0:v:0 -map 1:a:0 -c:v copy -af apad -c:a aac -b:a 160k -t 12.345 \
             -movflags +faststart /rec/clip.muxing.mp4"
        );
        let later = args(0.1204);
        assert!(
            later.contains("-i /rec/clip.mp4 -i /tmp/mic.wav"),
            "{later}"
        );
        assert!(
            later.contains("-af adelay=delays=120:all=1,apad -c:a aac"),
            "{later}"
        );
        let none = args(-0.0004);
        assert!(!none.contains("-ss"), "{none}");
        assert!(none.contains("-af apad -c:a"), "{none}");
    }

    #[test]
    fn the_microphone_and_system_sound_are_mixed_into_one_track() {
        let args = |microphone: f64, system: f64| {
            mux_args(
                Path::new("/rec/clip.mp4"),
                &[
                    AudioTrack {
                        wav: Path::new("/tmp/mic.wav"),
                        offset: microphone,
                        microphone: true,
                    },
                    AudioTrack {
                        wav: Path::new("/tmp/system.wav"),
                        offset: system,
                        microphone: false,
                    },
                ],
                None,
                Duration::from_millis(12_345),
                Path::new("/rec/clip.muxing.mp4"),
            )
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect::<Vec<_>>()
        };
        assert_eq!(
            args(-0.25, 0.12).join(" "),
            "-hide_banner -loglevel error -y -i /rec/clip.mp4 \
             -ss 0.250 -i /tmp/mic.wav -i /tmp/system.wav \
             -filter_complex \
             [1:a]aformat=sample_rates=48000:channel_layouts=stereo[a0];\
             [2:a]adelay=delays=120:all=1,aformat=sample_rates=48000:channel_layouts=stereo[a1];\
             [a0][a1]amix=inputs=2:duration=longest:dropout_transition=0:normalize=0,apad[mix] \
             -map 0:v:0 -map [mix] -c:v copy -c:a aac -b:a 160k -t 12.345 \
             -movflags +faststart /rec/clip.muxing.mp4"
        );
        let both = args(0.0, -0.5);
        let graph = both
            .iter()
            .position(|arg| arg == "-filter_complex")
            .unwrap()
            + 1;
        assert!(both[graph].starts_with("[1:a]aformat="), "{}", both[graph]);
        assert_eq!(both.iter().filter(|arg| *arg == "-map").count(), 2);
        assert!(!both.iter().any(|arg| arg == "-af"));
        assert!(
            both.join(" ")
                .contains("-i /tmp/mic.wav -ss 0.500 -i /tmp/system.wav")
        );
    }

    fn denoised(system: bool, model: &str) -> Vec<String> {
        let mut tracks = vec![AudioTrack {
            wav: Path::new("/tmp/mic.wav"),
            offset: 0.12,
            microphone: true,
        }];
        if system {
            tracks.push(AudioTrack {
                wav: Path::new("/tmp/system.wav"),
                offset: 0.0,
                microphone: false,
            });
        }
        mux_args(
            Path::new("/rec/clip.mp4"),
            &tracks,
            Some(Path::new(model)),
            Duration::from_millis(12_345),
            Path::new("/rec/clip.muxing.mp4"),
        )
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect()
    }

    fn after<'a>(args: &'a [String], flag: &str) -> &'a str {
        let at = args.iter().position(|arg| arg == flag).unwrap();
        &args[at + 1]
    }

    #[test]
    fn noise_is_removed_from_the_microphone_alone() {
        let args = denoised(false, "/opt/grab-it/noise-models/bd.rnnn");
        assert_eq!(
            after(&args, "-af"),
            "aresample=48000,asetnsamples=n=480:p=1,arnndn=m=/opt/grab-it/noise-models/bd.rnnn,\
             adelay=delays=120:all=1,apad"
        );
    }

    #[test]
    fn noise_is_removed_from_the_microphone_but_not_system_sound() {
        let args = denoised(true, "/opt/grab-it/noise-models/bd.rnnn");
        let graph = after(&args, "-filter_complex");
        assert_eq!(
            graph,
            "[1:a]aresample=48000,asetnsamples=n=480:p=1,\
             arnndn=m=/opt/grab-it/noise-models/bd.rnnn,adelay=delays=120:all=1,\
             aformat=sample_rates=48000:channel_layouts=stereo[a0];\
             [2:a]aformat=sample_rates=48000:channel_layouts=stereo[a1];\
             [a0][a1]amix=inputs=2:duration=longest:dropout_transition=0:normalize=0,apad[mix]"
        );
        assert_eq!(graph.matches("arnndn").count(), 1);
    }

    #[test]
    fn a_denoised_recording_keeps_its_last_moment_clean() {
        let Some(ready) = testing::installed() else {
            return;
        };
        let model = Path::new(env!("CARGO_MANIFEST_DIR")).join("noise-models/bd.rnnn");
        let dir = tempfile::tempdir().unwrap();
        let video = dir.path().join("video.mp4");
        write_probe_video(&ready.path, ready.encoder, &video).unwrap();
        let wav = dir.path().join("microphone.wav");
        let output = dir.path().join("mixed.mp4");
        for sample_rate in [48_000, 44_100] {
            testing::tone(&wav, 2_302, sample_rate);
            let microphone = AudioTrack {
                wav: &wav,
                offset: 0.0,
                microphone: true,
            };
            for tracks in [vec![microphone], vec![microphone, microphone]] {
                for _ in 0..10 {
                    let length = Duration::from_millis(2_500);
                    let args = mux_args(&video, &tracks, Some(&model), length, &output);
                    run(&ready.path, args, PROBE_TIMEOUT).unwrap();
                    let loudest = testing::loudest(&ready.path, &output);
                    assert!(loudest < 1.0, "{loudest}");
                }
            }
        }
    }

    #[test]
    fn system_sound_alone_is_never_denoised() {
        let args = mux_args(
            Path::new("/rec/clip.mp4"),
            &[AudioTrack {
                wav: Path::new("/tmp/system.wav"),
                offset: 0.0,
                microphone: false,
            }],
            Some(Path::new("/opt/bd.rnnn")),
            Duration::from_millis(12_345),
            Path::new("/rec/clip.muxing.mp4"),
        );
        assert!(
            !args
                .iter()
                .any(|arg| arg.to_string_lossy().contains("arnndn"))
        );
    }

    #[test]
    fn a_windows_model_path_is_escaped_for_the_filter_graph() {
        let args = denoised(true, r"C:\Program Files\Grab-it\noise-models\bd.rnnn");
        let graph = after(&args, "-filter_complex");
        assert!(
            graph.starts_with(
                r"[1:a]aresample=48000,asetnsamples=n=480:p=1,arnndn=m=C\\:\\\\Program Files\\\\Grab-it\\\\noise-models\\\\bd.rnnn,adelay="
            ),
            "{graph}"
        );
        assert_eq!(
            escape_filter_value("/a,b;c[d]'e'"),
            r"/a\,b\;c\[d\]\\\'e\\\'"
        );
    }

    #[test]
    fn the_microphone_alone_is_kept_as_one_aligned_stream() {
        let args = |offset: f64| {
            sound_args(
                &[AudioTrack {
                    wav: Path::new("/tmp/mic.wav"),
                    offset,
                    microphone: true,
                }],
                Duration::from_millis(12_345),
                Path::new("/rec/clip.sound.m4a"),
            )
            .into_iter()
            .map(|arg| arg.into_string().unwrap())
            .collect::<Vec<_>>()
            .join(" ")
        };
        assert_eq!(
            args(-0.25),
            "-hide_banner -loglevel error -y -ss 0.250 -i /tmp/mic.wav \
             -filter_complex [0:a]apad[s0] -map [s0] -c:a aac -b:a 160k -t 12.345 \
             -movflags +faststart /rec/clip.sound.m4a"
        );
        let later = args(0.12);
        assert!(
            later.contains("-i /tmp/mic.wav -filter_complex [0:a]adelay=delays=120:all=1,apad[s0]"),
            "{later}"
        );
        assert!(!later.contains("aformat"), "{later}");
    }

    #[test]
    fn the_microphone_and_system_sound_are_kept_as_separate_streams() {
        let args = sound_args(
            &[
                AudioTrack {
                    wav: Path::new("/tmp/mic.wav"),
                    offset: -0.25,
                    microphone: true,
                },
                AudioTrack {
                    wav: Path::new("/tmp/system.wav"),
                    offset: 0.12,
                    microphone: false,
                },
            ],
            Duration::from_millis(12_345),
            Path::new("/rec/clip.sound.m4a"),
        )
        .into_iter()
        .map(|arg| arg.into_string().unwrap())
        .collect::<Vec<_>>();
        assert_eq!(
            args.join(" "),
            "-hide_banner -loglevel error -y -ss 0.250 -i /tmp/mic.wav -i /tmp/system.wav \
             -filter_complex [0:a]apad[s0];[1:a]adelay=delays=120:all=1,apad[s1] \
             -map [s0] -map [s1] -c:a aac -b:a 160k -t 12.345 \
             -movflags +faststart /rec/clip.sound.m4a"
        );
        assert!(!args.iter().any(|arg| arg.contains("amix")));
        assert_eq!(args.iter().filter(|arg| *arg == "-map").count(), 2);
        assert!(!args.iter().any(|arg| arg.contains(":v")));
    }

    #[test]
    fn the_bitrate_is_bits_per_pixel_per_frame() {
        let spec = |bits_per_pixel| VideoSpec {
            input: (1280, 720),
            input_format: PixelFormat::Yuv420p,
            output: (1280, 720),
            fps: 30,
            bits_per_pixel,
        };
        assert_eq!(spec(0.05).bitrate(), 1_382_400);
        assert_eq!(spec(0.1).bitrate(), 2_764_800);
        assert_eq!(spec(0.2).bitrate(), 5_529_600);
        let tiny = VideoSpec {
            output: (24, 24),
            ..spec(0.05)
        };
        assert_eq!(tiny.bitrate(), MIN_BITRATE);
    }

    #[test]
    fn a_gif_fallback_says_why() {
        assert!(
            fallback_reason(&FfmpegStatus::Downloading {
                downloaded: 1,
                total: 2
            })
            .contains("still downloading")
        );
        assert!(
            fallback_reason(&FfmpegStatus::Failed {
                message: "offline".into()
            })
            .contains("could not be set up")
        );
        assert!(
            fallback_reason(&FfmpegStatus::NotInstalled { install: None })
                .contains("not installed")
        );
    }

    #[test]
    fn statuses_serialize_for_the_frontend() {
        assert_eq!(
            serde_json::to_value(FfmpegStatus::Downloading {
                downloaded: 5,
                total: 10
            })
            .unwrap(),
            serde_json::json!({ "state": "downloading", "downloaded": 5, "total": 10 })
        );
        assert_eq!(
            serde_json::to_value(FfmpegStatus::Ready {
                path: "/usr/bin/ffmpeg".into(),
                encoder: "libopenh264".into()
            })
            .unwrap(),
            serde_json::json!({ "state": "ready", "path": "/usr/bin/ffmpeg", "encoder": "libopenh264" })
        );
    }

    #[test]
    fn starting_removes_what_a_download_cut_short_left() {
        let data = tempfile::tempdir().unwrap();
        let installed = installed_path(data.path());
        let dir = installed.parent().unwrap();
        fs::create_dir_all(dir).unwrap();
        fs::write(&installed, b"ffmpeg").unwrap();
        for name in [LINUX_X64.archive, WINDOWS_X64.archive, executable_name()] {
            fs::write(dir.join(format!("{name}.part-12-0")), b"cut short").unwrap();
        }
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        start(app.handle(), data.path().to_owned(), false);
        let left: Vec<_> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(left, [installed]);
    }

    fn release_server(replies: Vec<(&'static str, Vec<u8>)>) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            for _ in 0..replies.len() {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = [0; 4096];
                let read = stream.read(&mut request).unwrap();
                let request = String::from_utf8_lossy(&request[..read]);
                let path = request.split_whitespace().nth(1).unwrap_or("").to_owned();
                let body = replies
                    .iter()
                    .find(|(name, _)| path == format!("/{name}"))
                    .map(|(_, body)| body.clone());
                let reply = match body {
                    Some(body) => {
                        let mut reply = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                        .into_bytes();
                        reply.extend(body);
                        reply
                    }
                    None => {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    }
                };
                let _ = stream.write_all(&reply);
                let _ = stream.flush();
            }
        });
        (url, server)
    }

    fn tar_xz(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        for (path, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(bytes.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(&mut header, format!("ffmpeg-n8.1-lgpl/{path}"), *bytes)
                .unwrap();
        }
        let tar = tar.into_inner().unwrap();
        let mut xz =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        xz.write_all(&tar).unwrap();
        xz.finish().unwrap()
    }

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(Vec::new()));
        for (path, bytes) in files {
            zip.start_file(
                format!("ffmpeg-n8.1-lgpl/{path}"),
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn sha256(bytes: &[u8]) -> String {
        format!("{:x}", Sha256::digest(bytes))
    }

    fn build_of(archive: &'static str, bytes: &[u8]) -> Build {
        Build {
            archive,
            sha256: Box::leak(sha256(bytes).into_boxed_str()),
        }
    }

    fn stalling_server(reply: &'static [u8]) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/ffmpeg.zip", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            let _ = stream.write_all(reply);
            let _ = stream.flush();
            stream
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let _ = stream.read(&mut request);
        });
        (url, server)
    }

    fn assert_stalled_download_fails(reply: &'static [u8]) {
        let (url, server) = stalling_server(reply);
        let dir = tempfile::TempDir::new().unwrap();
        let part = dir.path().join("ffmpeg.zip.part");
        let started = Instant::now();
        let result = download_hashed(
            &download_agent(Duration::from_millis(300)),
            &url,
            &part,
            &mut |_, _| {},
        );
        assert!(
            matches!(result, Err(FfmpegError::Download(_))),
            "got {result:?}"
        );
        assert!(started.elapsed() < Duration::from_secs(4));
        server.join().unwrap();
    }

    #[test]
    fn a_download_stalled_before_the_response_fails() {
        assert_stalled_download_fails(b"");
    }

    #[test]
    fn a_download_stalled_mid_body_fails() {
        assert_stalled_download_fails(
            b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\nonly a few bytes",
        );
    }

    fn download_served(
        build: Build,
        bytes: Vec<u8>,
        name: &str,
        to: &Path,
        progress: impl FnMut(u64, u64),
    ) -> FfmpegResult<()> {
        let (url, server) = release_server(vec![(build.archive, bytes)]);
        let result = download_from(
            &download_agent(Duration::from_secs(5)),
            &url,
            build,
            name,
            to,
            progress,
        );
        server.join().unwrap();
        result
    }

    const FAKE_FFMPEG: &[u8] = b"#!/bin/sh\necho ffmpeg\n";

    #[test]
    fn a_linux_build_matching_its_checksum_is_unpacked_into_place() {
        let archive = tar_xz(&[
            ("LICENSE.txt", b"LGPL"),
            ("bin/ffprobe", b"ffprobe"),
            ("bin/ffmpeg", FAKE_FFMPEG),
            ("doc/ffmpeg", b"not this one"),
        ]);
        let build = build_of("ffmpeg-linux64-lgpl-8.1.tar.xz", &archive);
        let dir = tempfile::tempdir().unwrap();
        let to = installed_path(dir.path());
        let mut seen = Vec::new();
        download_served(build, archive, "ffmpeg", &to, |done, total| {
            seen.push((done, total))
        })
        .unwrap();
        assert_eq!(fs::read(&to).unwrap(), FAKE_FFMPEG);
        assert_eq!(seen.last().map(|(done, total)| done == total), Some(true));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&to).unwrap().permissions().mode() & 0o111,
                0o111
            );
        }
        assert_eq!(fs::read_dir(to.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn a_windows_build_is_unpacked_from_its_zip() {
        let archive = zip(&[
            ("bin/ffplay.exe", b"ffplay"),
            ("bin/ffmpeg.exe", FAKE_FFMPEG),
        ]);
        let build = build_of("ffmpeg-win64-lgpl-8.1.zip", &archive);
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join(FFMPEG_DIR).join("ffmpeg.exe");
        download_served(build, archive, "ffmpeg.exe", &to, |_, _| {}).unwrap();
        assert_eq!(fs::read(&to).unwrap(), FAKE_FFMPEG);
        assert_eq!(fs::read_dir(to.parent().unwrap()).unwrap().count(), 1);
    }

    #[test]
    fn a_download_not_matching_its_checksum_is_thrown_away() {
        let archive = tar_xz(&[("bin/ffmpeg", b"tampered")]);
        let build = Build {
            archive: "ffmpeg-linux64-lgpl-8.1.tar.xz",
            sha256: LINUX_X64.sha256,
        };
        let dir = tempfile::tempdir().unwrap();
        let to = installed_path(dir.path());
        let result = download_served(build, archive, "ffmpeg", &to, |_, _| {});
        assert!(
            matches!(result, Err(FfmpegError::Checksum { .. })),
            "got {result:?}"
        );
        assert!(!to.exists());
        assert_eq!(fs::read_dir(to.parent().unwrap()).unwrap().count(), 0);
    }

    #[test]
    fn an_archive_without_ffmpeg_installs_nothing() {
        let archive = tar_xz(&[("ffmpeg", b"not in bin/"), ("bin/ffprobe", b"ffprobe")]);
        let build = build_of("ffmpeg-linux64-lgpl-8.1.tar.xz", &archive);
        let dir = tempfile::tempdir().unwrap();
        let to = installed_path(dir.path());
        let result = download_served(build, archive, "ffmpeg", &to, |_, _| {});
        assert!(
            matches!(&result, Err(FfmpegError::Download(err)) if err.contains("no bin/ffmpeg")),
            "got {result:?}"
        );
        assert!(!to.exists());
        assert_eq!(fs::read_dir(to.parent().unwrap()).unwrap().count(), 0);
    }

    #[test]
    fn a_missing_build_fails_to_download() {
        let (url, server) = release_server(vec![("nothing", Vec::new())]);
        let dir = tempfile::tempdir().unwrap();
        let to = installed_path(dir.path());
        let result = download_from(
            &download_agent(Duration::from_secs(5)),
            &url,
            LINUX_X64,
            "ffmpeg",
            &to,
            |_, _| {},
        );
        server.join().unwrap();
        assert!(
            matches!(result, Err(FfmpegError::Download(_))),
            "got {result:?}"
        );
        assert!(!to.exists());
    }

    #[test]
    fn real_ffmpeg_encodes_converted_yuv420p_and_nv12_with_accurate_colours() {
        let Some(ffmpeg_path) = find_in(
            &system_dirs(std::env::consts::OS, std::env::var_os("PATH"), |var| {
                std::env::var_os(var)
            }),
            executable_name(),
        )
        .into_iter()
        .next() else {
            return;
        };
        let Some(encoder) = choose_encoder(&ffmpeg_path) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        for target_rgb in [[220u8, 70, 40], [0, 255, 0], [255, 0, 0]] {
            let [red, green, blue] = target_rgb;
            let bgra_frame = crate::pixel_format::NativeFrame::from_raw(
                640,
                360,
                crate::pixel_format::ColorOrder::Bgra,
                [blue, green, red, 255].repeat(640 * 360),
            )
            .unwrap();
            for input_format in [PixelFormat::Yuv420p, PixelFormat::Nv12, PixelFormat::Rgba] {
                let name = input_format.ffmpeg_name();
                let output = dir.path().join(format!("{name}.mp4"));
                let out_size = (320, 180);
                let mut frame_bytes = Vec::new();
                if input_format == PixelFormat::Rgba {
                    frame_bytes = [red, green, blue, 255].repeat(320 * 180);
                } else {
                    crate::pixel_format::FrameConverter::new((640, 360), out_size, input_format)
                        .convert(&bgra_frame, &mut frame_bytes);
                }
                let spec = VideoSpec {
                    input: out_size,
                    input_format,
                    output: out_size,
                    fps: 30,
                    bits_per_pixel: 0.2,
                };
                let mut video = Video::start(&ffmpeg_path, encoder, &spec, &output).unwrap();
                for _ in 0..6 {
                    video.write_raw(&mut frame_bytes.clone()).unwrap();
                }
                video.finish().unwrap();

                let said = command(&ffmpeg_path)
                    .arg("-i")
                    .arg(&output)
                    .output()
                    .unwrap();
                let said = String::from_utf8_lossy(&said.stderr).into_owned();
                assert!(said.contains("(tv, bt709"), "{name}: {said}");
                let decoded = video_frame(&ffmpeg_path, &output, 0, out_size.0)
                    .unwrap()
                    .into_rgba8();
                assert_eq!(decoded.dimensions(), out_size);
                let pixel = decoded.get_pixel(160, 90).0;
                for c in 0..3 {
                    assert!(
                        pixel[c].abs_diff(target_rgb[c]) <= 6,
                        "{name} decoded {pixel:?} vs expected {target_rgb:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_small_area_uses_a_software_encoder_because_hardware_refuses_it() {
        for size in [(120, 800), (800, 120)] {
            assert_eq!(NVENC.for_size(size, || Some(X264)), X264);
            assert_eq!(NVENC.for_size(size, || None), NVENC);
        }
        assert_eq!(NVENC.for_size((256, 256), || panic!("not needed")), NVENC);
        assert_eq!(
            OPENH264.for_size((24, 24), || panic!("not needed")),
            OPENH264
        );
    }

    #[test]
    fn a_tiny_area_is_recorded_at_low_quality() {
        let Some((path, encoder)) = find_in(
            &system_dirs(std::env::consts::OS, std::env::var_os("PATH"), |var| {
                std::env::var_os(var)
            }),
            executable_name(),
        )
        .into_iter()
        .find_map(|path| software_encoder(&path).map(|encoder| (path, encoder))) else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("tiny.mp4");
        let spec = VideoSpec {
            input: (24, 24),
            input_format: PixelFormat::Yuv420p,
            output: (24, 24),
            fps: 30,
            bits_per_pixel: 0.05,
        };
        let mut video = Video::start(&path, encoder, &spec, &output).unwrap();
        for _ in 0..3 {
            video
                .write_raw(&mut vec![128; spec.input_format.frame_bytes(24, 24)])
                .unwrap();
        }
        video.finish().unwrap();
        assert_eq!(probe_file(&path, &output).size, Some((24, 24)));
    }

    #[cfg(unix)]
    #[test]
    fn a_download_that_fails_its_test_is_kept_until_another_replaces_it() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let installed = installed_path(dir.path());
        fs::create_dir_all(installed.parent().unwrap()).unwrap();
        fs::write(
            &installed,
            "#!/bin/sh\necho 'No space left on device' >&2\nexit 1\n",
        )
        .unwrap();
        fs::set_permissions(&installed, fs::Permissions::from_mode(0o755)).unwrap();
        let app = tauri::test::mock_app();
        app.manage(FfmpegState::new(dir.path().to_path_buf()));
        let source = Source::Search {
            found: vec![installed.clone()],
            download: None,
            install: None,
        };
        assert!(prepare(app.handle(), source).is_err());
        assert!(installed.is_file());
    }

    #[cfg(unix)]
    #[test]
    fn an_ffmpeg_without_the_sound_filters_is_not_used() {
        use std::os::unix::fs::PermissionsExt;
        let Some(real) = find_in(
            &system_dirs(std::env::consts::OS, std::env::var_os("PATH"), |var| {
                std::env::var_os(var)
            }),
            executable_name(),
        )
        .into_iter()
        .find(|path| choose_encoder(path).is_some()) else {
            return;
        };
        assert!(usable_encoder(&real).is_ok());

        let dir = tempfile::tempdir().unwrap();
        for missing in ["normalize=0", ":all=1"] {
            let old = dir.path().join("ffmpeg");
            fs::write(
                &old,
                format!(
                    "#!/bin/sh\ncase \"$*\" in *{missing}*) echo 'Option not found' >&2; exit 1;; esac\nexec '{}' \"$@\"\n",
                    real.display()
                ),
            )
            .unwrap();
            fs::set_permissions(&old, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(choose_encoder(&old).is_some());
            let refused = usable_encoder(&old).unwrap_err();
            assert!(refused.to_string().contains("4.4 or later"), "{refused}");
        }

        let unlucky = dir.path().join("ffmpeg");
        let failed = dir.path().join("failed");
        fs::write(
            &unlucky,
            format!(
                "#!/bin/sh\ncase \"$*\" in *normalize=0*) [ -f '{0}' ] || {{ : > '{0}'; exit 1; }};; esac\nexec '{1}' \"$@\"\n",
                failed.display(),
                real.display()
            ),
        )
        .unwrap();
        assert!(usable_encoder(&unlucky).is_ok(), "one failure is not proof");
        assert!(failed.exists());
    }

    #[test]
    fn a_still_recording_is_on_the_disk_when_its_ffmpeg_is_killed() {
        let Some(ready) = testing::installed() else {
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("still.mp4");
        let spec = VideoSpec {
            input: (256, 256),
            input_format: ready.encoder.pixel_format(),
            output: (256, 256),
            fps: 30,
            bits_per_pixel: 0.1,
        };
        let mut video = Video::start_recording(&ready.path, ready.encoder, &spec, &output).unwrap();
        let mut frame = vec![90; spec.input_format.frame_bytes(256, 256)];
        for _ in 0..600 {
            video.write_raw(&mut frame).unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        while fs::metadata(&output).map_or(0, |file| file.len()) == 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        end(&mut video.child);
        drop(video);
        assert!(crate::fragments::keep_whole(&output).unwrap() > 0);
    }

    #[cfg(unix)]
    fn frozen(dir: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let ffmpeg = dir.join("frozen");
        fs::write(&ffmpeg, "#!/bin/sh\nkill -STOP $$\n").unwrap();
        fs::set_permissions(&ffmpeg, fs::Permissions::from_mode(0o755)).unwrap();
        ffmpeg
    }

    #[cfg(unix)]
    #[test]
    fn a_frame_that_a_frozen_ffmpeg_never_takes_is_given_up() {
        let dir = tempfile::tempdir().unwrap();
        let spec = VideoSpec {
            input: (640, 480),
            input_format: PixelFormat::Yuv420p,
            output: (640, 480),
            fps: 30,
            bits_per_pixel: 0.05,
        };
        let start = || {
            let encoder = candidates(std::env::consts::OS)[0];
            Video::start(
                &frozen(dir.path()),
                encoder,
                &spec,
                &dir.path().join("a.mp4"),
            )
            .unwrap()
        };
        let mut frame = vec![0; spec.input_format.frame_bytes(640, 480)];

        let mut video = start();
        video.patience = Duration::from_millis(300);
        let refused = video.write_raw(&mut frame.clone()).unwrap_err();
        assert!(
            refused.to_string().contains("stopped making progress"),
            "{refused}"
        );

        let mut video = start();
        video.aborter().store(true, Ordering::SeqCst);
        let began = Instant::now();
        assert!(video.write_raw(&mut frame).is_err());
        drop(video);
        assert!(began.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_long_save_goes_on_while_its_file_changes_and_ends_once_it_stalls() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let written = |len, secs| FileState {
            len,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(secs)),
        };
        let mut progress = FileProgress::new(start, STALL_TIMEOUT);
        for step in 1..100 {
            assert!(!progress.stalled(written(step * 1000, step), at(step * 50)));
        }
        assert!(
            !progress.stalled(written(99_000, 500), at(5_000)),
            "rewriting a file in place is progress"
        );
        assert!(!progress.stalled(written(99_000, 500), at(5_059)));
        assert!(progress.stalled(written(99_000, 500), at(5_060)));
    }

    #[test]
    fn a_big_file_may_take_longer_to_rewrite_without_a_sign_of_progress() {
        let start = Instant::now();
        let big = FileState {
            len: 5_000_000_000,
            modified: None,
        };
        let mut progress = FileProgress::new(start, STALL_TIMEOUT);
        assert!(!progress.stalled(big, start));
        assert!(!progress.stalled(big, start + Duration::from_secs(600)));
        assert!(progress.stalled(big, start + Duration::from_secs(1310)));
    }

    #[test]
    fn a_file_that_never_appears_counts_as_stalled() {
        let start = Instant::now();
        let mut progress = FileProgress::new(start, STALL_TIMEOUT);
        let missing = FileState::of(&[Path::new("/no/such/file.mp4")]);
        assert!(!progress.stalled(missing, start + Duration::from_secs(59)));
        assert!(progress.stalled(missing, start + Duration::from_secs(60)));
    }

    #[test]
    fn pinned_builds_are_still_published() {
        let url = format!("{RELEASE_URL}/checksums.sha256");
        let checksums = download_agent(Duration::from_secs(30))
            .get(&url)
            .call()
            .unwrap_or_else(|err| panic!("{url}: {err}"))
            .into_body()
            .read_to_string()
            .unwrap();
        for build in BUILDS {
            let line = format!("{}  {}", build.sha256, build.archive);
            assert!(
                checksums
                    .lines()
                    .any(|published| published.trim_end() == line),
                "{url} does not list {line}"
            );
        }
    }
}
