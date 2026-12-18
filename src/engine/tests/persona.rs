//! Personas: a friend who knows the user by a name and picture made for them only, as an
//! incognito friend knows a random name (zaun direct messages, one profile per contact).

use crate::types::Request;
use crate::types::model::{ChatProfile, Persona, Picture};

use super::{Call, T, x_info};
use crate::engine::agent_port::AgentEvent;
use crate::engine::profile::{picture_of, received_profile};

const LINK: &str = "simplex:/invitation#/?v=2-7&smp=smp%3A%2F%2Fu2dS9sG8nMNURyZwqASV4yROM28Er0luVTx5X1CsMrU%3D%40smp4.simplex.im%2FabcdefghijklmnopqrstuvwxyzAB%23%2F%3Fv%3D1-3%26dh%3DMCowBQYDK2VuAyEAjiswwI3O_NlS8Fk3HJUW870EY2bAwmttMBsvRB9eV3o%253D&e2e=v%3D2-3%26x3dh%3DMEIwBQYDK2VvAzkAmKuSYeQ_m0SixPDS8Wq8VBaTS1cW-Lp0n0h4Diu-kUpR-qXx4SDJ32YGEFoGFGSbGPry5Ly7_5Y%3D%2CMEIwBQYDK2VvAzkA4XnaVNd5AeCqkd_kRrz6hNEbMhfbG_V5CfKm9Mh4lFFGa3tiKLJyB8a0JrWb4dO0NC5ALg0_SO4%3D";

fn picture() -> Picture {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend_from_slice(&[7; 40]);
    Picture {
        bytes,
        mime: "image/png".into(),
    }
}

fn persona() -> Persona {
    Persona {
        name: "Ada at Kestrel".into(),
        picture: Some(picture()),
        label: Some("zaun-dm:1".into()),
    }
}

#[test]
fn an_invitation_made_as_a_persona_answers_by_it_and_keeps_it() {
    let mut t = T::started();
    t.req(Request::CreateInviteAs(persona()));
    let conn = t.e.state.inviting.unwrap();
    t.agent(AgentEvent::Invitation {
        conn,
        full: "simplex:/invitation#/?v=2-7&name=x".into(),
        short: None,
    });
    t.agent(AgentEvent::Conf {
        conn,
        conn_info: x_info("bob"),
    });
    let info = t.e.agent.calls.iter().rev().find_map(|c| match c {
        Call::Allow { conn_info, .. } => Some(conn_info.clone()),
        _ => None,
    });
    let sent = received_profile(&info.unwrap()).unwrap();
    assert_eq!(sent.display_name, "Ada at Kestrel");
    assert_eq!(picture_of(&sent.image.unwrap().0), Some(picture()));
    assert!(sent.short_descr.is_none(), "no line about the user");
    assert!(sent.contact_link.is_none(), "no address");
    let bob = t.e.state.friend_of(&conn).unwrap();
    let f = &t.e.state.friends[&bob];
    assert_eq!(f.incognito.as_deref(), Some("Ada at Kestrel"));
    assert_eq!(f.incognito_picture, Some(picture()));
    assert_eq!(
        f.label.as_deref(),
        Some("zaun-dm:1"),
        "the label is kept, never sent"
    );
    t.agent(AgentEvent::Con { conn });
    let before = t.e.agent.sent().len();
    t.req(Request::SetProfile(ChatProfile {
        name: "alice2".into(),
        ..ChatProfile::default()
    }));
    assert_eq!(
        t.e.agent.sent().len(),
        before,
        "the user's own profile never goes to them"
    );
}

#[test]
fn connecting_as_a_persona_joins_by_it() {
    let mut t = T::started();
    t.req(Request::ConnectNewAs {
        link: LINK.into(),
        persona: persona(),
    });
    let joined = t.e.agent.calls.iter().find_map(|c| match c {
        Call::Join { conn_info, .. } => Some(conn_info.clone()),
        _ => None,
    });
    let Some(info) = joined else {
        let failed = t.out();
        panic!("not joined: {failed:?}")
    };
    let sent = received_profile(&info).unwrap();
    assert_eq!(sent.display_name, "Ada at Kestrel");
    assert!(sent.image.is_some());
    let f = t.e.state.friends.values().next().unwrap();
    assert_eq!(f.incognito.as_deref(), Some("Ada at Kestrel"));
}

#[test]
fn a_persona_needs_a_name_and_a_real_picture() {
    let mut t = T::started();
    t.req(Request::ConnectNewAs {
        link: LINK.into(),
        persona: Persona {
            name: "  ".into(),
            picture: None,
            label: None,
        },
    });
    assert!(t.e.state.friends.is_empty());
    t.req(Request::ConnectNewAs {
        link: LINK.into(),
        persona: Persona {
            name: "Ada".into(),
            picture: Some(Picture {
                bytes: b"GIF89a".to_vec(),
                mime: "image/gif".into(),
            }),
            label: None,
        },
    });
    assert!(t.e.state.friends.is_empty());
}
