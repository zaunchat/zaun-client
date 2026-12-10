//! Uploading a custom emoji or sticker (specification §8.16): the image's pieces and the
//! `expression.create` go to the host together, and the answers are read in order.

use std::time::Duration;

use crossbeam_channel::bounded;
use zaun_community_protocol::client::Response;
use zaun_community_protocol::command::Body;
use zaun_community_protocol::command::expression::{self, Upload};
use zaun_community_protocol::command::object::Expression;
use zaun_community_protocol::expression::UPLOAD_CHUNK_MAX;
use zaun_community_protocol::ids::CommunityId;

use crate::client::Client;
use crate::driver::{Request, SendFn};
use crate::error::{Error, Result};
use crate::expressions::Prepared;

impl Client {
    /// Sends every body at once, then waits for each answer in order: the host runs them in
    /// order, and they travel packed together (specification §5.4).
    pub(crate) fn pipelined(
        &self,
        community: CommunityId,
        sends: Vec<(SendFn, &'static str)>,
    ) -> Result<Vec<Response>> {
        let mut waits = Vec::with_capacity(sends.len());
        for (send, what) in sends {
            let (reply, answer) = bounded(1);
            self.tell(Request::Command {
                community,
                kind: what,
                channel: None,
                send,
                reply,
            })?;
            waits.push((answer, what));
        }
        let wait = self.command_timeout();
        waits
            .into_iter()
            .map(|(answer, what)| {
                answer
                    .recv_timeout(wait + Duration::from_secs(30))
                    .map_err(|e| match e {
                        crossbeam_channel::RecvTimeoutError::Timeout => Error::Timeout(what),
                        crossbeam_channel::RecvTimeoutError::Disconnected => Error::Closed,
                    })?
            })
            .collect()
    }

    /// Uploads `image` in pieces and creates `create` from it, all sent together.
    pub(crate) fn create_expression(
        &self,
        community: CommunityId,
        image: &Prepared,
        create: expression::Create,
    ) -> Result<Expression> {
        let mut sends: Vec<(SendFn, &'static str)> = Vec::new();
        for (i, piece) in image.bytes.chunks(UPLOAD_CHUNK_MAX).enumerate() {
            let body = Upload {
                sha3_256: image.sha3_256.to_vec(),
                size: image.bytes.len() as u64,
                offset: (i * UPLOAD_CHUNK_MAX) as u64,
                data: piece.to_vec(),
            };
            sends.push((
                Box::new(
                    move |s: &mut zaun_community_protocol::client::Session, now: u64| {
                        s.send(&body, Some(community), None, now)
                    },
                ),
                Upload::NAME,
            ));
        }
        sends.push((
            Box::new(
                move |s: &mut zaun_community_protocol::client::Session, now: u64| {
                    s.send(&create, Some(community), None, now)
                },
            ),
            expression::Create::NAME,
        ));
        let mut answers = self.pipelined(community, sends)?;
        let created = answers.pop().ok_or(Error::Closed)?;
        for upload in answers {
            upload
                .decode::<Upload>()
                .map_err(|e| crate::error::refused(Upload::NAME, e))?;
        }
        created
            .decode::<expression::Create>()
            .map_err(|e| crate::error::refused(expression::Create::NAME, e))
    }
}
