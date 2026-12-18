//! Who the user is to one friend: a name, and a picture, kept for that friend only.

use serde::{Deserialize, Serialize};

use super::Picture;

/// A profile for one connection (`create_invite_as`, `connect_new_as`, `accept_as`): the
/// friend made through it knows the user only by this name and picture, as an incognito
/// friend knows a random name. The user's own profile, line about them, address and
/// preferences never reach that friend.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Persona {
    /// 1 to 100 characters, as a profile name.
    pub name: String,
    /// A JPEG or PNG, small enough for a profile.
    pub picture: Option<Picture>,
    /// The caller's own label for the friend made this way, kept on it (`Friend::label`) and
    /// never sent: how an application tells its own connections apart.
    #[serde(default)]
    pub label: Option<String>,
}
