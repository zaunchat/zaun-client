//! Attachment files on this side: staging an upload inside the SimpleX folder (it only sends
//! files from there), measuring, and delivering a checked download under a safe name.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use zaun_community_protocol::command::object::Attachment;
use zaun_community_protocol::crypto::Sha3Hasher;

use crate::error::{Error, Result};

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
    let folder = dir.join(UPLOADS);
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&folder).map_err(store)?;
    let name = zaun_community_protocol::ids::AttachmentId::random()
        .map_err(|_| Error::Protocol("no randomness".into()))?;
    let staged = folder.join(name.to_b64());
    fs::copy(from, &staged).map_err(store)?;
    match measure(&staged) {
        Ok((size, hash)) => Ok((staged, size, hash)),
        Err(e) => {
            discard(&staged);
            Err(store(e))
        }
    }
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
    use zaun_community_protocol::command::object::Availability;
    use zaun_community_protocol::crypto::content_hash;
    use zaun_community_protocol::ids::AttachmentId;

    fn attachment(name: &str, bytes: &[u8]) -> Attachment {
        Attachment {
            attachment_id: AttachmentId::from_bytes([3; 16]),
            name: name.into(),
            size: bytes.len() as u64,
            mime: "text/plain".into(),
            sha3_256: content_hash(bytes).to_vec(),
            availability: Availability::Stored,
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
    }
}
