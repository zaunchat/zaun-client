//! SendUploaded: an ordinary file message to a friend from a file put up once; it takes a spare recipient description, or waits while more are added.

use crate::types::FileKind;
use crate::types::model::ChatRef;

use super::send::FileMeta;
use super::shared::{Phase, SharedUpload};
use super::transfers::FileKey;
use crate::engine::agent_port::AgentPort;
use crate::engine::error::{Code, Result, fail};
use crate::engine::machine::Engine;
use crate::xftp::MAX_ADDED;

impl<A: AgentPort> Engine<A> {
    pub(crate) fn send_uploaded(
        &mut self,
        chat: ChatRef,
        name: &str,
        kind: FileKind,
        meta: FileMeta<'_>,
    ) -> Result<()> {
        let ChatRef::Direct(friend) = chat else {
            return Err(fail(Code::RequestFailed, "an upload goes to a friend only"));
        };
        let rec = self
            .shared_upload(name)?
            .ok_or_else(|| fail(Code::RequestFailed, "no upload of that name"))?;
        let now = self.clock.wall_ms();
        match &rec.phase {
            Phase::Failed(detail) => {
                return Err(fail(
                    Code::RequestFailed,
                    format!("the upload failed: {detail}"),
                ));
            }
            Phase::Uploading if !self.files.runs(rec.id) => {
                return Err(fail(Code::RequestFailed, "the upload was cut short"));
            }
            Phase::Ready { .. } if !rec.usable(now) => {
                self.shared_failed(name, rec, "the upload expired")?;
                return Err(fail(Code::RequestFailed, "the upload expired"));
            }
            Phase::Uploading | Phase::Ready { .. } => {}
        }
        let needs_more = matches!(
            &rec.phase,
            Phase::Ready { spare, adding: false, .. } if spare.is_empty()
        );
        if needs_more {
            self.room_for_transfer()?;
        }
        self.may_send_file(chat, kind)?;
        let (source, file_name, size) = (rec.source.clone(), rec.file_name.clone(), rec.size);
        let local = (!rec.adopted).then_some(source.as_path());
        let (item, _) = self.offer_file(chat, local, &file_name, size, kind, meta)?;
        let mut rec = rec;
        rec.waiting.push((friend, item));
        self.serve_waiting(name, rec)
    }

    /// Gives spare descriptions to the messages waiting, oldest first, and asks for more
    /// recipients when some still wait. The record is saved before anything goes, so a
    /// description is never given twice.
    pub(super) fn serve_waiting(&mut self, name: &str, mut rec: SharedUpload) -> Result<()> {
        let Phase::Ready {
            spare,
            expires,
            adding,
            sender,
        } = &mut rec.phase
        else {
            return self.save_shared(name, &rec);
        };
        let expires = *expires;
        let n = rec.waiting.len().min(spare.len());
        let served: Vec<_> = rec.waiting.drain(..n).zip(spare.drain(..n)).collect();
        let more = (!rec.waiting.is_empty() && !*adding).then(|| sender.clone());
        if more.is_some() {
            *adding = true;
        }
        let waiting = rec.waiting.len();
        self.save_shared(name, &rec)?;
        for ((friend, item), description) in served {
            let key = FileKey::of(ChatRef::Direct(friend), item);
            if let Err(e) = self.settle(key, Ok((vec![description], expires))) {
                self.log
                    .line(format_args!("a file description not sent: {}", e.detail));
            }
        }
        match more {
            Some(sender) => self.add_shared_recipients(name, rec, &sender, count(waiting)),
            None => Ok(()),
        }
    }

    /// Messages that will get no description: each fails, told against its tag if it has one.
    pub(super) fn fail_waiting(&mut self, waiting: &[(i64, i64)], detail: &str) {
        for (friend, item) in waiting {
            let key = FileKey::of(ChatRef::Direct(*friend), *item);
            if let Err(e) = self.settle(key, Err(detail.to_owned())) {
                self.log.line(format_args!("a file message: {}", e.detail));
            }
        }
    }
}

/// Recipients to add for `waiting` messages: a power of two, at least 4 (as `roundedFDCount`
/// makes them), at most what one call adds.
fn count(waiting: usize) -> usize {
    waiting.max(1).next_power_of_two().clamp(4, MAX_ADDED)
}

#[cfg(test)]
mod tests {
    use super::count;

    #[test]
    fn recipients_are_added_in_powers_of_two_from_four_to_two_hundred() {
        let got: Vec<usize> = [1, 4, 5, 100, 129, 5000].into_iter().map(count).collect();
        assert_eq!(got, [4, 4, 8, 128, 200, 200]);
    }
}
