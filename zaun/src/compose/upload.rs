//! How a post's files go up: relay-only unless kept, each with the media hints given for it.

use std::path::PathBuf;

use zaun_community_protocol::command::object::MediaHints;

use super::embed::Picture;
use super::options::MessageOptions;
use crate::upload::UploadOptions;

impl MessageOptions {
    /// Keeps the message's files and pictures on the host for good (`KEEP_FILES` in the
    /// channel, and a host that keeps files). By default (`false`, even for an administrator)
    /// they are relay-only: on the file servers until those drop them, the host holding only
    /// their descriptions.
    #[must_use]
    pub const fn keep_files(mut self, keep: bool) -> Self {
        self.keep = keep;
        self
    }

    /// Attaches the file at `path` with media hints for readers' placeholders (its size in
    /// pixels, length, and a ThumbHash `preview` the application computed).
    #[must_use]
    pub fn file_with(mut self, path: impl Into<PathBuf>, hints: MediaHints) -> Self {
        let file = Picture::File(path.into());
        self.hints.push((file.clone(), hints));
        self.files.push(file);
        self
    }

    /// Attaches `data` as a file named `name`, with media hints.
    #[must_use]
    pub fn file_bytes_with(
        mut self,
        name: impl Into<String>,
        data: impl Into<Vec<u8>>,
        hints: MediaHints,
    ) -> Self {
        let file = Picture::bytes(name, data);
        self.hints.push((file.clone(), hints));
        self.files.push(file);
        self
    }

    /// Media hints for `picture`, a file of this message or an embed's picture to upload.
    #[must_use]
    pub fn hints(mut self, picture: impl Into<Picture>, hints: MediaHints) -> Self {
        self.hints.push((picture.into(), hints));
        self
    }

    /// How `source` is uploaded: this message's `keep`, and the first hints given for it.
    pub(crate) fn upload_options(&self, source: &Picture) -> UploadOptions {
        let media = (self.hints.iter())
            .find(|(p, _)| p == source)
            .map(|(_, h)| h.clone())
            .unwrap_or_default();
        UploadOptions::new().keep(self.keep).media(media)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hinted(width: u32) -> MediaHints {
        MediaHints {
            width: Some(width),
            height: Some(1),
            ..MediaHints::default()
        }
    }

    #[test]
    fn files_are_relay_only_unless_kept_and_carry_their_own_hints() {
        let o = MessageOptions::new()
            .file_with("cat.png", hinted(640))
            .file_bytes_with("dog.png", vec![1], hinted(320))
            .file("notes.pdf");
        let cat = o.upload_options(&Picture::file("cat.png"));
        assert!(!cat.keeps());
        assert_eq!(cat.hints().width, Some(640));
        let dog = o.upload_options(&Picture::bytes("dog.png", vec![1]));
        assert_eq!(dog.hints().width, Some(320));
        assert_eq!(
            o.upload_options(&Picture::file("notes.pdf")).hints(),
            &MediaHints::default()
        );
        assert_eq!(o.files.len(), 3, "a hinted file is attached once");

        let kept = o.keep_files(true);
        assert!(kept.upload_options(&Picture::file("notes.pdf")).keeps());
        let pic = MessageOptions::new().hints(Picture::file("map.png"), hinted(10));
        assert_eq!(
            pic.upload_options(&Picture::file("map.png")).hints().width,
            Some(10)
        );
    }
}
