//! Playing audio into voice sessions, in the shape of discord.js's `@discordjs/voice`: an
//! [`AudioPlayer`] plays [`AudioResource`]s, and every [`VoiceSession`] subscribed to it sends
//! what it plays. One player can feed sessions in several communities at once.
//!
//! ```no_run
//! # use zaun_client::{AudioPlayer, AudioPlayerEvent, AudioResource, Client};
//! # fn demo(zaun: &Client, c: zaun_client::protocol::ids::CommunityId,
//! #         lounge: zaun_client::protocol::ids::ChannelId) -> zaun_client::Result<()> {
//! let voice = zaun.voice_channel(c, lounge)?.join()?;
//! let player = AudioPlayer::new()?;
//! voice.subscribe(&player);
//! player.play(AudioResource::ogg_file("intro.opus")?);           // Ogg Opus: no transcoding
//! player.enqueue(AudioResource::ffmpeg_file("song.flac", Default::default())?); // anything ffmpeg reads
//! for event in player.events() {
//!     if let AudioPlayerEvent::TrackEnd { .. } = event {
//!         // pick the next song
//!     }
//! }
//! # Ok(()) }
//! ```
//!
//! Packets are sent on absolute 20 ms (or whatever each packet holds) deadlines, so the
//! stream keeps real time; after a stall of more than [`LATE`] the schedule restarts instead
//! of bursting. A player with nobody able to send (no subscriber, or every one muted) pauses
//! itself instead of playing into nothing, and resumes when someone can hear it again.
//!
//! [`VoiceSession`]: super::VoiceSession

use std::collections::VecDeque;
use std::ffi::OsString;
use std::fmt;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, unbounded};
use zaun_community_protocol::ids::VoiceSessionId;

use super::media::Input;
use super::ogg::{OggOpus, packet_samples};
use crate::error::{Error, Result};

/// The largest Opus packet sent: str0m would split a larger one over several RTP packets,
/// which no receiver can decode. 1000 bytes is 400 kbit/s at 20 ms, far above any bitrate
/// [`FfmpegOptions`] allows.
pub const OPUS_PACKET_MAX: usize = 1_000;
/// How far behind schedule the player may fall before it restarts the schedule.
pub const LATE: Duration = Duration::from_millis(100);
/// Opus silence (RFC 6716 §3.1 TOC `0xf8`, 20 ms): sent a few times when playback stops, so
/// receivers' decoders do not interpolate the last sound.
const SILENCE: [u8; 3] = [0xf8, 0xff, 0xfe];
const SILENCE_FRAMES: u8 = 5;
/// Samples per second (Opus in WebRTC is always 48 kHz).
const RATE: u64 = 48_000;

#[allow(
    clippy::disallowed_methods,
    reason = "playback keeps real time; the player thread owns its schedule"
)]
fn now() -> Instant {
    Instant::now()
}

/// A voice session's way in, held by a player. It does not keep the session alive: once the
/// session ends, sending fails and the player drops it.
#[derive(Clone)]
pub(crate) struct Sink {
    pub(crate) session: VoiceSessionId,
    pub(crate) input: Sender<Input>,
    pub(crate) can_send: Arc<AtomicBool>,
}

/// What a player is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioPlayerStatus {
    /// Nothing to play.
    Idle,
    /// Sending a resource.
    Playing,
    /// Paused with [`AudioPlayer::pause`].
    Paused,
    /// Paused because no subscribed session can send (none subscribed, or all muted or
    /// without `SPEAK`); resumes by itself.
    AutoPaused,
}

/// What a player tells the application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioPlayerEvent {
    /// The status changed.
    StateChange {
        /// Before.
        from: AudioPlayerStatus,
        /// Now.
        to: AudioPlayerStatus,
    },
    /// A resource started playing.
    TrackStart {
        /// Its title, if it was given one.
        title: Option<String>,
    },
    /// A resource ended: played out, skipped, stopped or failed.
    TrackEnd {
        /// Its title, if it was given one.
        title: Option<String>,
    },
    /// A resource could not be read (the track ends), or a packet was skipped.
    Error {
        /// Its title, if it was given one.
        title: Option<String>,
        /// What happened; names no path or URL.
        error: String,
    },
}

/// How [`AudioResource::ffmpeg_file`] and its siblings transcode.
#[derive(Debug, Clone)]
pub struct FfmpegOptions {
    /// Opus bitrate in kbit/s, 8 to 256 (default 128).
    pub bitrate_kbps: u32,
    /// Gain, 0.0 to 4.0 (`None` leaves the volume alone).
    pub volume: Option<f32>,
    /// Start this far in.
    pub seek: Option<Duration>,
    /// The ffmpeg program (default `ffmpeg`, found on `PATH`).
    pub program: PathBuf,
}

impl Default for FfmpegOptions {
    fn default() -> Self {
        Self {
            bitrate_kbps: 128,
            volume: None,
            seek: None,
            program: PathBuf::from("ffmpeg"),
        }
    }
}

/// Where ffmpeg reads from.
enum FfmpegInput<'a> {
    File(&'a Path),
    Url(&'a str),
    Pipe,
    /// Raw PCM on stdin: signed 16-bit little-endian, 48 kHz, stereo.
    Pcm,
}

/// ffmpeg's arguments: one input, restricted to its kind's protocols, out as Ogg Opus at
/// 48 kHz in 20 ms packets, one per page, on stdout.
fn ffmpeg_args(input: &FfmpegInput<'_>, o: &FfmpegOptions) -> Result<Vec<OsString>> {
    if !(8..=256).contains(&o.bitrate_kbps) {
        return Err(Error::Audio("bitrate_kbps must be 8 to 256".into()));
    }
    let mut a: Vec<OsString> = ["-hide_banner", "-loglevel", "error"]
        .iter()
        .map(Into::into)
        .collect();
    if !matches!(input, FfmpegInput::Pipe | FfmpegInput::Pcm) {
        a.push("-nostdin".into());
    }
    if let Some(seek) = o.seek {
        a.push("-ss".into());
        a.push(format!("{:.3}", seek.as_secs_f64()).into());
    }
    let (protocols, source): (&str, OsString) = match input {
        // `file:` keeps a name that starts with `-` from being read as an option.
        FfmpegInput::File(p) => {
            let mut s = OsString::from("file:");
            s.push(p.as_os_str());
            ("file", s)
        }
        FfmpegInput::Url(u) => ("http,https,tls,tcp", (*u).into()),
        FfmpegInput::Pipe => ("pipe", "pipe:0".into()),
        FfmpegInput::Pcm => {
            for s in ["-f", "s16le", "-ar", "48000", "-ac", "2"] {
                a.push(s.into());
            }
            ("pipe", "pipe:0".into())
        }
    };
    a.extend([
        "-protocol_whitelist".into(),
        protocols.into(),
        "-i".into(),
        source,
    ]);
    for s in [
        "-vn",
        "-map",
        "0:a:0",
        "-ac",
        "2",
        "-ar",
        "48000",
        "-c:a",
        "libopus",
        "-application",
        "audio",
        "-frame_duration",
        "20",
        "-b:a",
    ] {
        a.push(s.into());
    }
    a.push(format!("{}k", o.bitrate_kbps).into());
    if let Some(v) = o.volume {
        if !(0.0..=4.0).contains(&v) {
            return Err(Error::Audio("volume must be 0.0 to 4.0".into()));
        }
        a.push("-af".into());
        a.push(format!("volume={v:.3}").into());
    }
    for s in [
        "-f",
        "ogg",
        "-page_duration",
        "20000",
        "-flush_packets",
        "1",
        "pipe:1",
    ] {
        a.push(s.into());
    }
    Ok(a)
}

/// Whether the file begins as an Ogg Opus stream: an Ogg page whose first packet is `OpusHead`.
fn is_ogg_opus(path: &Path) -> bool {
    let mut head = [0u8; 64];
    let Ok(mut f) = std::fs::File::open(path) else {
        return false;
    };
    if f.read_exact(&mut head).is_err() || &head[..4] != b"OggS" || head[5] & 0x02 == 0 {
        return false;
    }
    let body = 27 + usize::from(head[26]);
    head.get(body..body + 8) == Some(&b"OpusHead"[..])
}

enum Source {
    Ogg(OggOpus<Box<dyn Read + Send>>),
    Packets(Box<dyn Iterator<Item = Vec<u8>> + Send>),
    Ffmpeg {
        child: Child,
        ogg: OggOpus<ChildStdout>,
        feeder: Option<JoinHandle<()>>,
    },
}

/// Something to play: Opus packets, from an Ogg Opus file or stream, from ffmpeg (any format
/// it reads), or from the application.
pub struct AudioResource {
    title: Option<String>,
    source: Source,
}

impl fmt::Debug for AudioResource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let kind = match self.source {
            Source::Ogg(_) => "ogg",
            Source::Packets(_) => "packets",
            Source::Ffmpeg { .. } => "ffmpeg",
        };
        f.debug_struct("AudioResource")
            .field("title", &self.title)
            .field("source", &kind)
            .finish()
    }
}

impl AudioResource {
    /// An Ogg Opus stream (`.opus`, or `.ogg` holding Opus), sent as it is.
    pub fn ogg(reader: impl Read + Send + 'static) -> Self {
        Self {
            title: None,
            source: Source::Ogg(OggOpus::new(Box::new(reader))),
        }
    }

    /// An Ogg Opus file, sent as it is; titled with its file name.
    ///
    /// # Errors
    /// [`Error::Audio`] when the file cannot be opened.
    pub fn ogg_file(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let file = std::fs::File::open(path)
            .map_err(|e| Error::Audio(format!("cannot open the file: {}", e.kind())))?;
        Ok(Self::ogg(io::BufReader::new(file)).titled_from(path))
    }

    /// Opus packets the application made (each one 2.5 to 120 ms, as its TOC byte says).
    pub fn opus_packets(
        packets: impl IntoIterator<Item = Vec<u8>, IntoIter: Send + 'static>,
    ) -> Self {
        Self {
            title: None,
            source: Source::Packets(Box::new(packets.into_iter())),
        }
    }

    /// Any audio file ffmpeg reads (mp3, flac, wav, m4a, a video's sound…), transcoded to Opus.
    ///
    /// # Errors
    /// [`Error::Audio`] when the file is missing, an option is out of range, or ffmpeg is not
    /// installed.
    pub fn ffmpeg_file(path: impl AsRef<Path>, options: FfmpegOptions) -> Result<Self> {
        let path = path.as_ref();
        if !path.is_file() {
            return Err(Error::Audio("no such file".into()));
        }
        let path = std::path::absolute(path)
            .map_err(|e| Error::Audio(format!("cannot resolve the path: {}", e.kind())))?;
        Ok(Self::spawn(&FfmpegInput::File(&path), &options, None)?.titled_from(&path))
    }

    /// An `http://` or `https://` stream or file, fetched and transcoded by ffmpeg.
    ///
    /// # Errors
    /// [`Error::Audio`] for another scheme, an option out of range, or no ffmpeg.
    pub fn ffmpeg_url(url: &str, options: FfmpegOptions) -> Result<Self> {
        if !(url.starts_with("https://") || url.starts_with("http://")) {
            return Err(Error::Audio(
                "only http:// and https:// URLs are played".into(),
            ));
        }
        Self::spawn(&FfmpegInput::Url(url), &options, None)
    }

    /// Audio the application streams (another program's output, a download), transcoded by
    /// ffmpeg as it arrives.
    ///
    /// # Errors
    /// [`Error::Audio`] for an option out of range, or no ffmpeg.
    pub fn ffmpeg_reader(
        reader: impl Read + Send + 'static,
        options: FfmpegOptions,
    ) -> Result<Self> {
        Self::spawn(&FfmpegInput::Pipe, &options, Some(Box::new(reader)))
    }

    /// Raw PCM the application makes (text to speech, a synthesiser): signed 16-bit
    /// little-endian samples, 48 kHz, two channels interleaved. Encoded to Opus by ffmpeg.
    ///
    /// # Errors
    /// [`Error::Audio`] for an option out of range, or no ffmpeg.
    pub fn pcm(reader: impl Read + Send + 'static, options: FfmpegOptions) -> Result<Self> {
        Self::spawn(&FfmpegInput::Pcm, &options, Some(Box::new(reader)))
    }

    /// Any audio file: an Ogg Opus file is sent as it is (no ffmpeg, no quality lost, like
    /// discord.js's `demuxProbe`), anything else goes through ffmpeg. `options` apply only
    /// when ffmpeg runs; a volume or seek asks for it even for Ogg Opus.
    ///
    /// # Errors
    /// As [`ogg_file`](Self::ogg_file) and [`ffmpeg_file`](Self::ffmpeg_file).
    pub fn file(path: impl AsRef<Path>, options: FfmpegOptions) -> Result<Self> {
        let path = path.as_ref();
        if options.volume.is_none() && options.seek.is_none() && is_ogg_opus(path) {
            Self::ogg_file(path)
        } else {
            Self::ffmpeg_file(path, options)
        }
    }

    fn spawn(
        input: &FfmpegInput<'_>,
        options: &FfmpegOptions,
        feed: Option<Box<dyn Read + Send>>,
    ) -> Result<Self> {
        let args = ffmpeg_args(input, options)?;
        let mut child = Command::new(&options.program)
            .args(&args)
            .stdin(if feed.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            // Never read, so never full: a piped stderr could stall ffmpeg.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| match e.kind() {
                io::ErrorKind::NotFound => {
                    Error::Audio("ffmpeg is not installed (or not on PATH)".into())
                }
                k => Error::Audio(format!("ffmpeg did not start: {k}")),
            })?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| Error::Audio("ffmpeg: no stdout".into()))?;
        let feeder = match (feed, child.stdin.take()) {
            (Some(mut from), Some(mut to)) => Some(
                std::thread::Builder::new()
                    .name("zaun-audio-feed".into())
                    .spawn(move || {
                        // Ends when the input ends or ffmpeg is gone.
                        let _ = io::copy(&mut from, &mut to);
                    })
                    .map_err(|e| Error::Audio(format!("thread: {e}")))?,
            ),
            _ => None,
        };
        Ok(Self {
            title: None,
            source: Source::Ffmpeg {
                child,
                ogg: OggOpus::new(stdout),
                feeder,
            },
        })
    }

    /// Names the resource (the events carry it).
    #[must_use]
    pub fn with_title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    fn titled_from(mut self, path: &Path) -> Self {
        self.title = path.file_name().map(|n| n.to_string_lossy().into_owned());
        self
    }

    /// The title, if any.
    #[must_use]
    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    /// The next packet, `None` at the end.
    fn next_packet(&mut self) -> io::Result<Option<Vec<u8>>> {
        match &mut self.source {
            Source::Ogg(o) => o.next_packet(),
            Source::Packets(p) => Ok(p.next()),
            Source::Ffmpeg { ogg, .. } => ogg.next_packet(),
        }
    }
}

impl Drop for AudioResource {
    fn drop(&mut self) {
        if let Source::Ffmpeg { child, feeder, .. } = &mut self.source {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(f) = feeder.take() {
                // The feeder's writes fail once ffmpeg is gone; a reader blocked on its input
                // keeps the thread, not the player.
                if f.is_finished() {
                    let _ = f.join();
                }
            }
        }
    }
}

/// What the application asked for, picked up by the player thread.
struct State {
    status: AudioPlayerStatus,
    paused: bool,
    /// Replaces the current resource.
    play: Option<AudioResource>,
    queue: VecDeque<AudioResource>,
    /// Ends the current resource.
    end_current: bool,
    subs: Vec<Sink>,
    quit: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    events: Sender<AudioPlayerEvent>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Plays [`AudioResource`]s, one at a time, into every subscribed voice session.
pub struct AudioPlayer {
    shared: Arc<Shared>,
    events: Receiver<AudioPlayerEvent>,
    thread: Option<JoinHandle<()>>,
}

impl fmt::Debug for AudioPlayer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AudioPlayer")
            .field("status", &self.status())
            .finish_non_exhaustive()
    }
}

impl AudioPlayer {
    /// A player, idle, with its own thread.
    ///
    /// # Errors
    /// [`Error::Audio`] when the thread cannot start.
    pub fn new() -> Result<Self> {
        let (tx, events) = unbounded();
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                status: AudioPlayerStatus::Idle,
                paused: false,
                play: None,
                queue: VecDeque::new(),
                end_current: false,
                subs: Vec::new(),
                quit: false,
            }),
            wake: Condvar::new(),
            events: tx,
        });
        let run = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("zaun-audio-player".into())
            .spawn(move || Playback::new(run).run())
            .map_err(|e| Error::Audio(format!("thread: {e}")))?;
        Ok(Self {
            shared,
            events,
            thread: Some(thread),
        })
    }

    fn with(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.shared.lock());
        self.shared.wake.notify_all();
    }

    /// Plays `resource` now, ending the current one; the queue stays.
    pub fn play(&self, resource: AudioResource) {
        self.with(|s| {
            s.play = Some(resource);
            s.paused = false;
        });
    }

    /// Plays `resource` after the current one and those queued before it.
    pub fn enqueue(&self, resource: AudioResource) {
        self.with(|s| s.queue.push_back(resource));
    }

    /// Ends the current resource; the next queued one plays.
    pub fn skip(&self) {
        self.with(|s| s.end_current = true);
    }

    /// Ends the current resource and empties the queue: the player goes idle.
    pub fn stop(&self) {
        self.with(|s| {
            s.end_current = true;
            s.play = None;
            s.queue.clear();
            s.paused = false;
        });
    }

    /// Pauses; `false` when there was nothing playing.
    pub fn pause(&self) -> bool {
        let mut was = false;
        self.with(|s| {
            was = matches!(
                s.status,
                AudioPlayerStatus::Playing | AudioPlayerStatus::AutoPaused
            );
            s.paused = was || s.paused;
        });
        was
    }

    /// Resumes after [`pause`](Self::pause); `false` when it was not paused.
    pub fn unpause(&self) -> bool {
        let mut was = false;
        self.with(|s| {
            was = s.paused;
            s.paused = false;
        });
        was
    }

    /// What the player is doing.
    #[must_use]
    pub fn status(&self) -> AudioPlayerStatus {
        self.shared.lock().status
    }

    /// Resources waiting after the current one.
    #[must_use]
    pub fn queue_len(&self) -> usize {
        self.shared.lock().queue.len()
    }

    /// The next event, or `None` when none arrives within `timeout`.
    #[must_use]
    pub fn next_event(&self, timeout: Duration) -> Option<AudioPlayerEvent> {
        self.events.recv_timeout(timeout).ok()
    }

    /// The events, blocking; ends when the player is dropped.
    pub fn events(&self) -> impl Iterator<Item = AudioPlayerEvent> + Send + 'static {
        self.events.clone().into_iter()
    }

    pub(crate) fn subscribe(&self, sink: Sink) {
        self.with(|s| {
            s.subs.retain(|x| x.session != sink.session);
            s.subs.push(sink);
        });
    }

    pub(crate) fn unsubscribe(&self, session: VoiceSessionId) {
        self.with(|s| s.subs.retain(|x| x.session != session));
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.with(|s| s.quit = true);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The player thread's own state.
struct Playback {
    shared: Arc<Shared>,
    current: Option<AudioResource>,
    next_at: Instant,
    silence: u8,
    warned_large: bool,
}

impl Playback {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            current: None,
            next_at: now(),
            silence: 0,
            warned_large: false,
        }
    }

    fn emit(&self, e: AudioPlayerEvent) {
        let _ = self.shared.events.send(e);
    }

    fn set_status(&self, s: &mut State, to: AudioPlayerStatus) {
        if s.status != to {
            let from = std::mem::replace(&mut s.status, to);
            self.emit(AudioPlayerEvent::StateChange { from, to });
        }
    }

    fn end_track(&mut self) {
        if let Some(r) = self.current.take() {
            self.silence = SILENCE_FRAMES;
            let title = r.title.clone();
            drop(r);
            self.emit(AudioPlayerEvent::TrackEnd { title });
        }
    }

    fn start_track(&mut self, r: AudioResource) {
        self.end_track();
        self.warned_large = false;
        self.emit(AudioPlayerEvent::TrackStart {
            title: r.title.clone(),
        });
        self.current = Some(r);
        self.next_at = now();
    }

    fn run(mut self) {
        loop {
            let subs = {
                let shared = Arc::clone(&self.shared);
                let mut s = shared.lock();
                if s.quit {
                    break;
                }
                if std::mem::take(&mut s.end_current) {
                    self.end_track();
                }
                if let Some(r) = s.play.take() {
                    self.start_track(r);
                }
                if self.current.is_none()
                    && self.silence == 0
                    && let Some(r) = s.queue.pop_front()
                {
                    self.start_track(r);
                }
                let audible = s.subs.iter().any(|x| x.can_send.load(Ordering::Relaxed));
                let status = match (&self.current, s.paused, audible) {
                    (None, ..) => AudioPlayerStatus::Idle,
                    (Some(_), true, _) => AudioPlayerStatus::Paused,
                    (Some(_), false, false) => AudioPlayerStatus::AutoPaused,
                    (Some(_), false, true) => AudioPlayerStatus::Playing,
                };
                if s.status == AudioPlayerStatus::Playing && status != AudioPlayerStatus::Playing {
                    self.silence = self.silence.max(SILENCE_FRAMES);
                }
                self.set_status(&mut s, status);
                // Wait for the next deadline, or for something to do.
                let t = now();
                let busy = status == AudioPlayerStatus::Playing || self.silence > 0;
                if !busy || t < self.next_at {
                    let wait = if busy {
                        self.next_at - t
                    } else {
                        Duration::from_millis(250)
                    };
                    drop(shared.wake.wait_timeout(s, wait));
                    continue;
                }
                if t > self.next_at + LATE {
                    self.next_at = t;
                }
                s.subs.clone()
            };
            let packet = if self.silence > 0 {
                self.silence -= 1;
                Some(SILENCE.to_vec())
            } else {
                self.read()
            };
            let Some(packet) = packet else {
                continue;
            };
            let samples = packet_samples(&packet).unwrap_or(960);
            let mut gone = Vec::new();
            for sub in &subs {
                if sub.can_send.load(Ordering::Relaxed)
                    && sub
                        .input
                        .send(Input::Audio {
                            frame: packet.clone(),
                            samples,
                        })
                        .is_err()
                {
                    gone.push(sub.session);
                }
            }
            if !gone.is_empty() {
                self.shared
                    .lock()
                    .subs
                    .retain(|x| !gone.contains(&x.session));
            }
            self.next_at += Duration::from_micros(u64::from(samples) * 1_000_000 / RATE);
        }
        self.current = None;
    }

    /// The current resource's next packet to send, or `None` (ended, failed, or skipped).
    fn read(&mut self) -> Option<Vec<u8>> {
        let r = self.current.as_mut()?;
        match r.next_packet() {
            Ok(Some(p)) if packet_samples(&p).is_none() => {
                let title = r.title.clone();
                self.skipped(title, "a packet that is not Opus was skipped");
                None
            }
            Ok(Some(p)) if p.len() > OPUS_PACKET_MAX => {
                let title = r.title.clone();
                self.skipped(title, "an Opus packet too large to send was skipped");
                None
            }
            Ok(Some(p)) => Some(p),
            Ok(None) => {
                self.end_track();
                None
            }
            Err(e) => {
                let title = r.title.clone();
                self.emit(AudioPlayerEvent::Error {
                    title,
                    error: e.to_string(),
                });
                self.end_track();
                None
            }
        }
    }

    fn skipped(&mut self, title: Option<String>, why: &str) {
        if !std::mem::replace(&mut self.warned_large, true) {
            self.emit(AudioPlayerEvent::Error {
                title,
                error: why.into(),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sink(n: u8) -> (Sink, Receiver<Input>, Arc<AtomicBool>) {
        let (tx, rx) = unbounded();
        let can = Arc::new(AtomicBool::new(true));
        let s = Sink {
            session: VoiceSessionId::from_bytes([n; 16]),
            input: tx,
            can_send: Arc::clone(&can),
        };
        (s, rx, can)
    }

    fn frames(rx: &Receiver<Input>, within: Duration) -> Vec<(Vec<u8>, Instant)> {
        let end = now() + within;
        let mut out = Vec::new();
        while let Ok(i) = rx.recv_timeout(end.saturating_duration_since(now())) {
            if let Input::Audio { frame, .. } = i {
                out.push((frame, now()));
            }
        }
        out
    }

    fn numbered(n: u16) -> AudioResource {
        AudioResource::opus_packets((0..n).map(|i| {
            let [a, b] = i.to_be_bytes();
            vec![0xfc, a, b]
        }))
    }

    fn until(p: &AudioPlayer, want: impl Fn(&AudioPlayerEvent) -> bool) -> bool {
        while let Some(e) = p.next_event(Duration::from_secs(3)) {
            if want(&e) {
                return true;
            }
        }
        false
    }

    #[test]
    fn packets_go_out_in_order_in_real_time_then_silence_and_idle() {
        let player = AudioPlayer::new().unwrap();
        let (s, rx, _) = sink(1);
        player.subscribe(s);
        player.play(numbered(25).with_title("tone"));
        let got = frames(&rx, Duration::from_millis(900));
        let sound: Vec<_> = got.iter().filter(|(f, _)| f[0] == 0xfc).collect();
        assert_eq!(sound.len(), 25);
        for (i, (f, _)) in sound.iter().enumerate() {
            assert_eq!(u16::from_be_bytes([f[1], f[2]]), u16::try_from(i).unwrap());
        }
        // 24 intervals of 20 ms: about 480 ms, not a burst.
        let span = sound[24].1 - sound[0].1;
        assert!(
            span >= Duration::from_millis(440) && span <= Duration::from_millis(700),
            "{span:?}"
        );
        assert_eq!(got.iter().filter(|(f, _)| f[..] == SILENCE).count(), 5);
        assert!(until(
            &player,
            |e| matches!(e, AudioPlayerEvent::TrackEnd { title } if title.as_deref() == Some("tone"))
        ));
        assert!(until(&player, |e| *e
            == AudioPlayerEvent::StateChange {
                from: AudioPlayerStatus::Playing,
                to: AudioPlayerStatus::Idle
            }));
    }

    #[test]
    fn pause_and_muted_subscribers_hold_the_track_and_the_queue_plays_in_order() {
        let player = AudioPlayer::new().unwrap();
        let (s, rx, can) = sink(1);
        // Nobody can hear: auto-paused, nothing consumed.
        can.store(false, Ordering::Relaxed);
        player.subscribe(s);
        player.play(numbered(10).with_title("one"));
        player.enqueue(numbered(3).with_title("two"));
        assert!(until(&player, |e| matches!(
            e,
            AudioPlayerEvent::StateChange {
                to: AudioPlayerStatus::AutoPaused,
                ..
            }
        )));
        assert!(frames(&rx, Duration::from_millis(150)).is_empty());
        can.store(true, Ordering::Relaxed);
        assert!(player.pause());
        assert!(until(&player, |e| matches!(
            e,
            AudioPlayerEvent::StateChange {
                to: AudioPlayerStatus::Paused,
                ..
            }
        )));
        assert!(frames(&rx, Duration::from_millis(150)).is_empty());
        assert!(player.unpause());
        let got = frames(&rx, Duration::from_millis(800));
        let sound: Vec<u16> = got
            .iter()
            .filter(|(f, _)| f[0] == 0xfc)
            .map(|(f, _)| u16::from_be_bytes([f[1], f[2]]))
            .collect();
        assert_eq!(sound, [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0, 1, 2]);
        assert_eq!(player.queue_len(), 0);
    }

    #[test]
    fn stop_skip_and_a_gone_session_are_handled() {
        let player = AudioPlayer::new().unwrap();
        let (s, rx, _) = sink(1);
        player.subscribe(s);
        player.play(numbered(1_000));
        player.enqueue(numbered(1_000));
        assert!(!frames(&rx, Duration::from_millis(100)).is_empty());
        player.skip();
        assert!(until(&player, |e| matches!(
            e,
            AudioPlayerEvent::TrackStart { .. }
        )));
        player.stop();
        assert!(until(&player, |e| matches!(
            e,
            AudioPlayerEvent::StateChange {
                to: AudioPlayerStatus::Idle,
                ..
            }
        )));
        assert_eq!(player.queue_len(), 0);
        // The session ended: the player forgets it.
        drop(rx);
        player.play(numbered(5));
        std::thread::sleep(Duration::from_millis(200));
        assert!(player.shared.lock().subs.is_empty());
        // Oversized and non-Opus packets are skipped, with one error.
        let (s, rx, _) = sink(2);
        player.subscribe(s);
        player.play(AudioResource::opus_packets(vec![
            vec![0xfc; OPUS_PACKET_MAX + 1],
            vec![],
            vec![0xfc, 0, 7],
        ]));
        assert!(until(&player, |e| matches!(
            e,
            AudioPlayerEvent::Error { .. }
        )));
        let got = frames(&rx, Duration::from_millis(300));
        assert!(got.iter().any(|(f, _)| f[..] == [0xfc, 0, 7]));
        assert!(got.iter().all(|(f, _)| f.len() <= OPUS_PACKET_MAX));
    }

    #[test]
    fn ffmpeg_gets_a_fixed_argument_list_and_inputs_cannot_become_options() {
        let o = FfmpegOptions {
            volume: Some(0.5),
            seek: Some(Duration::from_millis(1_500)),
            ..FfmpegOptions::default()
        };
        let a = ffmpeg_args(&FfmpegInput::File(Path::new("-y")), &o).unwrap();
        let a: Vec<String> = a.iter().map(|s| s.to_string_lossy().into_owned()).collect();
        let at = a.iter().position(|s| s == "-i").unwrap();
        assert_eq!(a[at + 1], "file:-y");
        assert_eq!(a[at - 1], "file");
        assert!(a.contains(&"-nostdin".to_owned()) && a.contains(&"volume=0.500".to_owned()));
        assert!(a.contains(&"1.500".to_owned()) && a.contains(&"128k".to_owned()));
        assert_eq!(a.last().map(String::as_str), Some("pipe:1"));
        let u = ffmpeg_args(
            &FfmpegInput::Url("https://example.org/a.mp3"),
            &FfmpegOptions::default(),
        )
        .unwrap();
        assert!(u.iter().any(|s| s == "http,https,tls,tcp"));
        let p = ffmpeg_args(&FfmpegInput::Pipe, &FfmpegOptions::default()).unwrap();
        assert!(!p.iter().any(|s| s == "-nostdin") && p.iter().any(|s| s == "pipe:0"));
        for bad in [
            FfmpegOptions {
                bitrate_kbps: 0,
                ..FfmpegOptions::default()
            },
            FfmpegOptions {
                bitrate_kbps: 512,
                ..FfmpegOptions::default()
            },
            FfmpegOptions {
                volume: Some(9.0),
                ..FfmpegOptions::default()
            },
            FfmpegOptions {
                volume: Some(f32::NAN),
                ..FfmpegOptions::default()
            },
        ] {
            assert!(ffmpeg_args(&FfmpegInput::Pipe, &bad).is_err());
        }
        let pcm = ffmpeg_args(&FfmpegInput::Pcm, &FfmpegOptions::default()).unwrap();
        let pcm: Vec<String> = pcm
            .iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        let at = pcm.iter().position(|s| s == "-i").unwrap();
        assert_eq!(
            pcm[at - 8..at - 2],
            ["-f", "s16le", "-ar", "48000", "-ac", "2"]
        );
        assert!(AudioResource::ffmpeg_url("file:///etc/passwd", FfmpegOptions::default()).is_err());
        assert!(AudioResource::ffmpeg_file("/no/such/file.mp3", FfmpegOptions::default()).is_err());
        let missing = FfmpegOptions {
            program: PathBuf::from("/no/such/ffmpeg"),
            ..FfmpegOptions::default()
        };
        match AudioResource::ffmpeg_reader(io::empty(), missing) {
            Err(Error::Audio(t)) => assert!(t.contains("not installed"), "{t}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_file_is_probed_for_ogg_opus() {
        let dir = tempfile::tempdir().unwrap();
        let opus = dir.path().join("a.opus");
        std::fs::write(&opus, super::super::ogg::tests::stream(1, 40)).unwrap();
        let wav = dir.path().join("b.wav");
        std::fs::write(&wav, [b"RIFF".as_slice(), &[0; 60]].concat()).unwrap();
        assert!(is_ogg_opus(&opus));
        assert!(!is_ogg_opus(&wav));
        assert!(!is_ogg_opus(&dir.path().join("missing")));
        let r = AudioResource::file(&opus, FfmpegOptions::default()).unwrap();
        assert!(matches!(r.source, Source::Ogg(_)) && r.title() == Some("a.opus"));
    }

    #[test]
    fn an_ogg_resource_plays_its_packets() {
        let player = AudioPlayer::new().unwrap();
        let (s, rx, _) = sink(1);
        player.subscribe(s);
        player.play(AudioResource::ogg(io::Cursor::new(
            super::super::ogg::tests::stream(3, 4),
        )));
        let got = frames(&rx, Duration::from_millis(400));
        let sound: Vec<_> = got
            .iter()
            .filter(|(f, _)| f[0] == 0xfc)
            .map(|(f, _)| f[1])
            .collect();
        assert_eq!(sound, [0, 1, 2, 3]);
    }
}
