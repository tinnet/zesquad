use laravel::auth::{Access, policy};
use serde::Serialize;
use zesquad_core::access::{Action, allows};

use crate::models::{Squad, SquadMember, User};

/// Who may do what with a squad. The rule itself is `zesquad_core::access`: a squad you can't
/// see is a 404, the same as one that doesn't exist; one you can see but not change this way is
/// a 403.
pub struct SquadPolicy;

#[policy]
impl SquadPolicy {
    /// See the squad and its characters.
    pub async fn view(user: Option<&User>, squad: &Squad) -> laravel::Result<Access> {
        Self::check(user, squad, |access| access.view).await
    }

    /// Change its roster: characters, tags and their colours.
    pub async fn edit(user: Option<&User>, squad: &Squad) -> laravel::Result<Access> {
        Self::check(user, squad, |access| access.edit).await
    }

    /// Rename it and point it at a Discord channel.
    pub async fn configure(user: Option<&User>, squad: &Squad) -> laravel::Result<Access> {
        Self::check(user, squad, |access| access.configure).await
    }

    /// Open its settings: there's nothing on them for anyone who can't do one of these.
    pub async fn open_settings(user: Option<&User>, squad: &Squad) -> laravel::Result<Access> {
        Self::check(user, squad, |access| access.settings).await
    }

    /// Leave it: members can, the owner can only delete it.
    pub async fn leave(user: Option<&User>, squad: &Squad) -> laravel::Result<Access> {
        Self::check(user, squad, |access| access.see_members && !access.own).await
    }

    /// Own it: who can see it, its invite link, its members, deleting it.
    pub async fn own(user: Option<&User>, squad: &Squad) -> laravel::Result<Access> {
        Self::check(user, squad, |access| access.own).await
    }
}

impl SquadPolicy {
    async fn check(
        user: Option<&User>,
        squad: &Squad,
        allowed: impl Fn(SquadAccess) -> bool,
    ) -> laravel::Result<Access> {
        let access = SquadAccess::of(user, squad).await?;

        Ok(if !access.view {
            Access::deny_as_not_found()
        } else if allowed(access) {
            Access::allow()
        } else {
            Access::deny("Only members can change this squad")
        })
    }
}

/// Everything someone may do with a squad, for pages to show only what they can use.
#[derive(Clone, Copy, Debug, Serialize)]
// One yes or no for each thing.
#[allow(clippy::struct_excessive_bools)]
pub struct SquadAccess {
    pub view: bool,
    pub edit: bool,
    pub configure: bool,
    pub see_members: bool,
    pub own: bool,
    /// There's something on the settings page for them.
    pub settings: bool,
}

impl SquadAccess {
    /// `user` is `None` for guests, and for everyone with logins off (see `Users`).
    pub async fn of(user: Option<&User>, squad: &Squad) -> laravel::Result<Self> {
        let role = match user {
            Some(user) => SquadMember::role(squad, user).await?,
            None => None,
        };
        let can = |action| allows(*squad.visibility, role, action);

        Ok(Self {
            view: can(Action::View),
            edit: can(Action::Edit),
            configure: can(Action::Configure),
            see_members: can(Action::SeeMembers),
            own: can(Action::Own),
            settings: can(Action::Configure) || can(Action::SeeMembers),
        })
    }
}
