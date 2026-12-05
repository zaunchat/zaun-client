//! What the application was promised about the content (a Zaun attachment's `size` and `sha3_256`), checked by the stream itself: the length as soon as chunk 0 tells it, the hash with the whole-file verdict, so a failure stops every read whoever is watching.
use super::super::error::XftpError;
use super::machine::MemStream;
use super::verdict::Checked;

impl MemStream {
    /// The content must be `size` bytes with SHA3-256 `sha3_256`. A stream whose length or
    /// verdict already disagrees fails at once; one still downloading fails when it is known.
    pub fn expect(&mut self, size: u64, sha3_256: [u8; 32]) {
        self.promised = Some((size, sha3_256));
        if let Err(e) = self.length_kept() {
            self.fail(&e);
            return;
        }
        if let Some(Ok(c)) = &self.outcome
            && let Err(e) = self.kept(c.clone())
        {
            self.outcome = Some(Err((&e).into()));
            self.fail(&e);
        }
    }

    /// Whether the content's length, once known, is the promised one.
    pub(super) fn length_kept(&mut self) -> Result<(), XftpError> {
        match (self.promised, self.size()) {
            (Some((size, _)), Some(n)) if n != size => {
                Err(XftpError::Mismatch("the promised size"))
            }
            _ => Ok(()),
        }
    }

    /// The verdict, if it keeps the promise.
    pub(super) fn kept(&self, c: Checked) -> Result<Checked, XftpError> {
        match self.promised {
            Some((size, hash)) if c.size != size || c.sha3_256 != hash => {
                Err(XftpError::Mismatch("the promised size and hash"))
            }
            _ => Ok(c),
        }
    }
}
