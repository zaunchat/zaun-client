//! Attachment files on this side: staging an upload inside the SimpleX folder (it only sends
//! files from there), measuring, and delivering a checked download under a safe name.
#![cfg_attr(
    target_arch = "wasm32",
    allow(dead_code, reason = "attachments are native-only for now")
)]

use simplex_client::types::model::ChunkPlan;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use simplex_client::types::has_file_servers;
use simplex_client::xftp::{XftpServer, preset_servers};
use zaun_community_protocol::command::object::{Attachment, UploadFailure};
use zaun_community_protocol::command::session::HostAttachments;
use zaun_community_protocol::crypto::{Sha3Hasher, content_hash};

use crate::error::{Error, Result};

/// The XFTP servers `simplex-client` uploads to for `relays`: the `xftp://` ones, else the
/// official ones when no `smp://` relay is named, else none (its `servers_of`).
#[must_use]
pub(crate) fn upload_servers(relays: &[String]) -> Vec<XftpServer> {
    let own: Vec<XftpServer> = relays
        .iter()
        .filter(|r| r.starts_with("xftp://"))
        .filter_map(|r| r.parse().ok())
        .collect();
    if own.is_empty() && has_file_servers(relays) {
        preset_servers()
    } else {
        own
    }
}

/// Refuses an upload the host would never take: larger than it takes, to be kept by a host
/// that keeps no files, or bound for a file server it does not download from. Each chunk goes
/// to any of `ours`, so every one of them must be in the host's list (compared as file
/// descriptions name them: no password).
pub(crate) fn check_upload(
    ours: &[XftpServer],
    host: &HostAttachments,
    size: u64,
    keep: bool,
) -> Result<()> {
    if size > host.max_bytes {
        return Err(Error::Transfer("the file is larger than the host takes"));
    }
    if keep && !host.keep {
        return Err(Error::Transfer("the host keeps no files"));
    }
    let theirs: Vec<XftpServer> = host
        .file_servers
        .iter()
        .filter_map(|s| s.parse::<XftpServer>().ok())
        .map(|s| s.without_auth())
        .collect();
    if ours.is_empty() || !ours.iter().all(|s| theirs.contains(&s.without_auth())) {
        return Err(Error::Transfer(
            "this client uploads to file servers the host does not download from",
        ));
    }
    Ok(())
}

/// What an upload's `failure` means for the uploader.
#[must_use]
pub(crate) const fn failure_text(failure: Option<UploadFailure>) -> &'static str {
    match failure {
        Some(UploadFailure::FileServer) => {
            "the host does not download from the file server the upload went to"
        }
        Some(UploadFailure::Transfer) => "the host could not fetch the file",
        Some(UploadFailure::Mismatch) => "the host received different bytes than declared",
        Some(UploadFailure::NotReceived) => "the file did not reach the host in time",
        None => "the host did not keep the file",
    }
}

/// The staging folder under the client's directory.
pub(crate) const UPLOADS: &str = "zaun-uploads";

/// The size and SHA3-256 of the file at `path`.
///
/// # Errors
/// I/O errors.
pub fn measure(path: &Path) -> io::Result<(u64, [u8; 32])> {
    let mut file = File::open(path)?;
    let mut hasher = Sha3Hasher::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut size = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        size += n as u64;
    }
    Ok((size, hasher.finalize()))
}

/// Copies `from` into `<dir>/zaun-uploads/` (mode 0700) and measures the copy, so what is
/// declared is exactly what is sent.
pub(crate) fn stage(dir: &Path, from: &Path) -> Result<(PathBuf, u64, [u8; 32])> {
    let staged = staging_path(dir)?;
    fs::copy(from, &staged).map_err(store)?;
    match measure(&staged) {
        Ok((size, hash)) => Ok((staged, size, hash)),
        Err(e) => {
            discard(&staged);
            Err(store(e))
        }
    }
}

/// Writes `data` into `<dir>/zaun-uploads/` (mode 0700) and measures it, as [`stage`] does
/// for a file.
pub(crate) fn stage_bytes(dir: &Path, data: &[u8]) -> Result<(PathBuf, u64, [u8; 32])> {
    let staged = staging_path(dir)?;
    fs::write(&staged, data).map_err(store)?;
    Ok((staged, data.len() as u64, content_hash(data)))
}

/// A fresh path in `<dir>/zaun-uploads/`, the folder made (mode 0700) when missing.
fn staging_path(dir: &Path) -> Result<PathBuf> {
    let folder = dir.join(UPLOADS);
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&folder).map_err(store)?;
    let name = zaun_community_protocol::ids::AttachmentId::random()
        .map_err(|_| Error::Protocol("no randomness".into()))?;
    Ok(folder.join(name.to_b64()))
}

/// Deletes a staged or received file; gone already is fine.
pub(crate) fn discard(path: &Path) {
    let _ = fs::remove_file(path);
}

fn store(e: io::Error) -> Error {
    Error::Store(format!("attachment file: {}", e.kind()))
}

/// A name for `name` that is safe as one path component: no separators, no control
/// characters, no leading dots; `attachment` when nothing is left.
#[must_use]
pub fn safe_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '/' | '\\' | ':'))
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.');
    if trimmed.is_empty() {
        "attachment".to_owned()
    } else {
        trimmed.chars().take(200).collect()
    }
}

/// Checks a received file against its attachment and moves it into `dest` under its safe
/// name (prefixed with the attachment id when that name is taken). The received file never
/// stays where it arrived.
pub(crate) fn deliver(received: &Path, a: &Attachment, dest: &Path) -> Result<PathBuf> {
    let checked = match measure(received) {
        Ok((size, hash)) if size == a.size && hash.as_slice() == a.sha3_256.as_slice() => Ok(()),
        Ok(_) => Err(Error::Transfer(
            "the file does not match the attachment's size and hash",
        )),
        Err(e) => Err(store(e)),
    };
    if let Err(e) = checked {
        discard(received);
        return Err(e);
    }
    let name = safe_name(&a.name);
    let mut to = dest.join(&name);
    if to.exists() {
        to = dest.join(format!("{}-{name}", a.attachment_id.to_b64()));
    }
    let moved = fs::rename(received, &to).or_else(|_| fs::copy(received, &to).map(|_| ()));
    discard(received);
    moved.map_err(store)?;
    Ok(to)
}

/// How a relay upload of `mime` is cut into chunks: audio and video for reading while they
/// download (a reader has nothing of a chunk until all of it arrived), the rest as the apps
/// cut files.
#[must_use]
pub(crate) fn chunk_plan(mime: &str) -> ChunkPlan {
    let kind = mime.split('/').next().unwrap_or_default();
    if kind.eq_ignore_ascii_case("video") || kind.eq_ignore_ascii_case("audio") {
        ChunkPlan::Streaming
    } else {
        ChunkPlan::Default
    }
}

/// A media type from a file name's extension; `application/octet-stream` otherwise.
#[must_use]
pub fn guess_mime(name: &str) -> &'static str {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "json" => "application/json",
        "txt" | "md" | "log" => "text/plain",
        _ => "application/octet-stream",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XFTP_A: &str = "xftp://LcJUMfVhwD8yxjAiSaDzzGF3-kLG4Uh0Fl_ZIjrRwjI=@a.example.org:5443";
    const XFTP_B: &str = "xftp://hpq7_4gGJiilmz5Rf-CswuU5kZGkm_zOIooSw6yALRg=@b.example.org";
    const SMP: &str = "smp://hpq7_4gGJiilmz5Rf-CswuU5kZGkm_zOIooSw6yALRg=@smp.example.org";

    fn host(servers: &[&str]) -> HostAttachments {
        HostAttachments {
            max_bytes: 100,
            file_servers: servers.iter().map(|s| (*s).to_owned()).collect(),
            relay_ttl_s: 86_400,
            keep: true,
        }
    }

    #[test]
    fn audio_and_video_go_up_cut_for_streaming_and_the_rest_as_the_apps_cut_files() {
        for mime in ["video/mp4", "audio/ogg", "Video/WebM", "AUDIO/mpeg"] {
            assert_eq!(chunk_plan(mime), ChunkPlan::Streaming, "{mime}");
        }
        for mime in [
            "image/png",
            "application/octet-stream",
            "videos/x",
            "text/video",
            "",
        ] {
            assert_eq!(chunk_plan(mime), ChunkPlan::Default, "{mime}");
        }
    }

    #[test]
    fn uploads_go_to_the_named_file_servers_else_the_presets_else_none() {
        assert_eq!(upload_servers(&[]), preset_servers());
        assert_eq!(upload_servers(&[SMP.to_owned()]), []);
        let named = upload_servers(&[SMP.to_owned(), XFTP_A.to_owned()]);
        assert_eq!(named, [XFTP_A.parse::<XftpServer>().unwrap()]);
    }

    #[test]
    fn an_upload_is_checked_against_the_hosts_servers_and_size() {
        let ours = upload_servers(&[XFTP_A.to_owned()]);
        assert!(check_upload(&ours, &host(&[XFTP_A, XFTP_B]), 100, false).is_ok());
        assert!(check_upload(&ours, &host(&[XFTP_A]), 101, false).is_err());
        assert!(check_upload(&ours, &host(&[XFTP_B]), 1, false).is_err());
        assert!(check_upload(&[], &host(&[XFTP_A]), 1, false).is_err());
        // A password on our side is for creating files; the host compares without it.
        let with_auth =
            "xftp://LcJUMfVhwD8yxjAiSaDzzGF3-kLG4Uh0Fl_ZIjrRwjI=:secret@a.example.org:5443";
        let ours = upload_servers(&[with_auth.to_owned()]);
        assert!(check_upload(&ours, &host(&[XFTP_A]), 1, false).is_ok());
        // The official servers on both sides: every preset is listed.
        let presets: Vec<String> = preset_servers().iter().map(ToString::to_string).collect();
        let theirs = HostAttachments {
            max_bytes: 100,
            file_servers: presets,
            relay_ttl_s: 86_400,
            keep: true,
        };
        assert!(check_upload(&upload_servers(&[]), &theirs, 1, false).is_ok());
        // A kept upload needs a host that keeps files.
        let ours = upload_servers(&[XFTP_A.to_owned()]);
        assert!(check_upload(&ours, &host(&[XFTP_A]), 1, true).is_ok());
        let no_storage = HostAttachments {
            keep: false,
            ..host(&[XFTP_A])
        };
        assert!(check_upload(&ours, &no_storage, 1, true).is_err());
        assert!(check_upload(&ours, &no_storage, 1, false).is_ok());
        // Only some presets on the host's side: one of ours could be refused.
        assert!(check_upload(&upload_servers(&[]), &host(&[XFTP_A]), 1, false).is_err());
    }

    use zaun_community_protocol::command::object::Availability;
    use zaun_community_protocol::ids::AttachmentId;

    fn attachment(name: &str, bytes: &[u8]) -> Attachment {
        Attachment {
            attachment_id: AttachmentId::from_bytes([3; 16]),
            name: name.into(),
            size: bytes.len() as u64,
            mime: "text/plain".into(),
            sha3_256: content_hash(bytes).to_vec(),
            availability: Availability::Stored,
            expires_at: None,
            failure: None,
            media: zaun_community_protocol::command::object::MediaHints::default(),
        }
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(safe_name("../../etc/passwd"), "etcpasswd");
        assert_eq!(safe_name("..."), "attachment");
        assert_eq!(safe_name("a\u{0}b.txt"), "ab.txt");
        assert_eq!(safe_name(" cat.png "), "cat.png");
    }

    #[test]
    fn a_matching_download_is_delivered_and_a_wrong_one_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let got = dir.path().join("in");
        fs::write(&got, b"hello").unwrap();
        let out = deliver(&got, &attachment("../hi.txt", b"hello"), dir.path()).unwrap();
        assert_eq!(out, dir.path().join("hi.txt"));
        assert_eq!(fs::read(&out).unwrap(), b"hello");
        assert!(!got.exists());

        fs::write(&got, b"hello").unwrap();
        let again = deliver(&got, &attachment("hi.txt", b"hello"), dir.path()).unwrap();
        assert!(
            again
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .ends_with("-hi.txt")
        );

        fs::write(&got, b"tampered").unwrap();
        let bad = deliver(&got, &attachment("x.txt", b"hello"), dir.path());
        assert!(matches!(bad, Err(Error::Transfer(_))));
        assert!(!got.exists());
        assert!(!dir.path().join("x.txt").exists());
    }

    #[test]
    fn staging_copies_and_measures() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("cat.png");
        fs::write(&src, b"meow").unwrap();
        let (staged, size, hash) = stage(dir.path(), &src).unwrap();
        assert!(staged.starts_with(dir.path().join(UPLOADS)));
        assert_eq!((size, hash), (4, content_hash(b"meow")));
        assert!(src.exists());
        assert_eq!(guess_mime("CAT.PNG"), "image/png");
        assert_eq!(guess_mime("noext"), "application/octet-stream");
        let (staged, size, hash) = stage_bytes(dir.path(), b"purr").unwrap();
        assert!(staged.starts_with(dir.path().join(UPLOADS)));
        assert_eq!((size, hash), (4, content_hash(b"purr")));
        assert_eq!(fs::read(&staged).unwrap(), b"purr");
    }
}
