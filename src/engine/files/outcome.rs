//! What a transfer posts back once it ran: the descriptions an upload made (Subscriber.hs `SFDONE`).
use super::transfers::{FileDone, FileKey, Sent, SentToMembers, SharedSent};
use crate::xftp::Uploaded;
use crate::xftp::description::encode_description;

/// A direct file is made for this many recipients, one of which is used (`roundedFDCount 1`).
const RECIPIENTS: usize = 4;

/// Internal.hs `roundedFDCount`: the next power of two, at least 4.
fn rounded_fd_count(n: usize) -> usize {
    n.max(1).next_power_of_two().max(RECIPIENTS)
}

/// The recipients an upload is made for: a friend's, or each of a group's members.
pub(super) fn recipients_for(members: Option<usize>) -> usize {
    members.map_or(RECIPIENTS, rounded_fd_count)
}

/// An upload's result for the engine: the friend's one description, one per member
/// (Subscriber.hs `SFDONE`), or for a file put up once its sender's and spare ones.
pub(super) fn upload_done(
    key: FileKey,
    job: u64,
    members: Option<usize>,
    up: Result<Uploaded, String>,
) -> FileDone {
    if key.is_shared() {
        let result = up.map(|u| SharedSent {
            sender: encode_description(&u.sender),
            descriptions: u.recipients.iter().map(encode_description).collect(),
            expires: u.expires,
        });
        return FileDone::SharedUploaded { key, job, result };
    }
    let all = up.map(|u| {
        let all: Vec<String> = u.recipients.iter().map(encode_description).collect();
        (all, u.expires)
    });
    match members {
        None => {
            let result = all.and_then(|(all, expires)| {
                let description =
                    (all.into_iter().next()).ok_or("no description for the friend")?;
                Ok(Sent {
                    description,
                    expires,
                })
            });
            FileDone::Uploaded { key, job, result }
        }
        Some(n) => {
            let result = all.and_then(|(mut all, expires)| {
                if all.len() < n {
                    return Err("not enough file descriptions for the members".to_owned());
                }
                all.truncate(n);
                Ok(SentToMembers {
                    descriptions: all,
                    expires,
                })
            });
            FileDone::UploadedForMembers { key, job, result }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_groups_file_is_made_for_a_power_of_two_of_at_least_four_members() {
        let counts: Vec<usize> = [0, 1, 4, 5, 9].into_iter().map(rounded_fd_count).collect();
        assert_eq!(counts, [4, 4, 4, 8, 16]);
        assert_eq!(recipients_for(None), 4);
    }
}
