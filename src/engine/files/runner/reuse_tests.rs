//! Transfers move several chunks at once, each on a connection of its own, and connections are kept between commands: the next chunk or file on a server dials nothing.
use std::sync::Arc;

use super::tests::Rig;
use super::work::CHUNKS_AT_ONCE;
use crate::crypto::random_vec;
use crate::engine::files::transfers::FileDone;
use crate::xftp::description::FileDescription;
use crate::xftp::tests::fake_server::Fake;

/// Puts up `len` bytes; the recipient's description.
fn put(rig: &mut Rig, fake: &Fake, len: usize) -> FileDescription {
    let content = random_vec(len).unwrap();
    let (done, _) = rig.upload(fake, &content, Arc::default());
    let FileDone::Uploaded {
        result: Ok(sent), ..
    } = done
    else {
        panic!("{done:?}")
    };
    FileDescription::parse_valid(&sent.description).unwrap()
}

fn dialled(rig: &Rig) -> usize {
    rig.wires.borrow().len()
}

#[test]
fn chunks_go_up_at_once_and_come_back_at_once_on_the_connections_the_upload_left() {
    let fake = Arc::new(Fake::new());
    let mut rig = Rig::new(&fake, 64 << 20);
    let fd = put(&mut rig, &fake, 3_000_000);
    assert!(
        fd.chunks.len() >= CHUNKS_AT_ONCE,
        "{} chunks",
        fd.chunks.len()
    );
    assert_eq!(
        dialled(&rig),
        CHUNKS_AT_ONCE,
        "the upload: one connection for each chunk out at once"
    );
    let FileDone::Downloaded { result: Ok(_), .. } = rig.download(fd) else {
        panic!()
    };
    assert_eq!(dialled(&rig), CHUNKS_AT_ONCE, "the download: the same ones");
}

#[test]
fn a_second_download_from_the_same_server_dials_nothing() {
    let fake = Arc::new(Fake::new());
    let mut rig = Rig::new(&fake, 64 << 20);
    let fd = put(&mut rig, &fake, 3_000_000);
    let FileDone::Downloaded { result: Ok(_), .. } = rig.download(fd.clone()) else {
        panic!()
    };
    let before = dialled(&rig);
    let FileDone::Downloaded { result: Ok(_), .. } = rig.download(fd) else {
        panic!()
    };
    assert_eq!(dialled(&rig), before, "every chunk on a kept connection");
}

#[test]
fn kept_connections_close_after_a_while_and_the_next_command_dials_again() {
    let fake = Arc::new(Fake::new());
    let mut rig = Rig::new(&fake, 64 << 20);
    let fd = put(&mut rig, &fake, 200_000);
    let idle = rig
        .runner
        .next_deadline()
        .expect("the upload's connection is kept");
    rig.runner.tick(idle + 1);
    assert!(rig.runner.next_deadline().is_none(), "and then closed");
    let before = dialled(&rig);
    let FileDone::Downloaded { result: Ok(_), .. } = rig.download(fd) else {
        panic!()
    };
    assert_eq!(dialled(&rig), before + 1);
}
