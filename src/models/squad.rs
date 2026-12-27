use laravel::db;
use laravel::model::{Faker, IntoCreate, create, factory, model, update};
use laravel::str;
use zesquad_core::access::{Role, Visibility};
use zesquad_core::discord::Webhook;
use zesquad_core::{Region, SquadName, items, squad_id};

use super::{SquadMember, Text, UnixTime, User};

/// A named list of characters, reached by its random id.
#[model]
pub struct Squad {
    pub id: String,
    pub name: String,
    pub region: Text<Region>,
    pub visibility: Text<Visibility>,
    /// The secret in its `/join/<token>` link; `None` for squads nobody owns yet.
    #[serde(skip)]
    pub invite_token: Option<String>,
    /// The path of the Discord webhook its news goes to.
    #[serde(skip)]
    pub discord_webhook: Option<String>,
    pub created_at: UnixTime,
}

/// Makes unlisted squads, with nobody in them.
#[must_use = "a factory makes nothing before `create`"]
#[factory(Squad)]
pub struct SquadFactory;

impl SquadFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<Squad> {
        create!(Squad {
            id: squad_id::encode(str::uuid().as_u128()),
            name: fake.words(2),
            region: Text(Region::Eu),
            visibility: Text(Visibility::Unlisted),
            invite_token: invite_token(),
            discord_webhook: None,
            created_at: UnixTime::now(),
        })
    }

    pub fn named(self, name: &str) -> Self {
        let name = name.to_owned();

        self.state(move |squad, _| squad.name(&name))
    }

    pub fn owned_by(self, owner: &User) -> Self {
        let owner = owner.id;

        self.after_creating(move |squad| async move {
            SquadMember::add(&squad.id, owner, Role::Owner).await
        })
    }

    /// As squads were before accounts: nobody's, for anyone to edit.
    pub fn open(self) -> Self {
        self.visible(Visibility::Open)
            .state(|squad, _| squad.invite_token(None::<String>))
    }

    pub fn visible(self, visibility: Visibility) -> Self {
        self.state(move |squad, _| squad.visibility(Text(visibility)))
    }
}

/// A squad as a list shows it.
#[derive(Debug, db::FromRow, serde::Serialize)]
pub struct SquadSummary {
    pub id: String,
    pub name: String,
    pub region: Text<Region>,
    pub visibility: Text<Visibility>,
    pub characters: i64,
    /// Your role in it, for the squads you're in.
    pub role: Option<Text<Role>>,
}

impl Squad {
    /// Starts a squad. With an `owner` (accounts on), it's theirs, unlisted, with an invite
    /// link; without, it's `open` as squads were before accounts.
    pub async fn start(
        name: &SquadName,
        region: Region,
        owner: Option<&User>,
    ) -> laravel::Result<Self> {
        let visibility = if owner.is_some() {
            Visibility::Unlisted
        } else {
            Visibility::Open
        };

        db::transaction(async |_| {
            let squad = create!(Squad {
                id: squad_id::encode(str::uuid().as_u128()),
                name: name.as_str(),
                region: Text(region),
                visibility: Text(visibility),
                invite_token: owner.map(|_| invite_token()),
                discord_webhook: None,
                created_at: UnixTime::now(),
            })
            .await?;
            if let Some(owner) = owner {
                SquadMember::add(&squad.id, owner.id, Role::Owner).await?;
            }

            Ok(squad)
        })
        .await
    }

    /// Makes `user` the owner of an `open` squad (one from before accounts): it turns unlisted
    /// and gets an invite token. `false` when it isn't open (any more): someone was first.
    pub async fn claim(id: &str, user: &User) -> laravel::Result<bool> {
        db::transaction(async |_| {
            let token = invite_token();
            let claimed = db::query!(
                "UPDATE squads SET visibility = 'unlisted', invite_token = {token}
                 WHERE id = {id} AND visibility = 'open'"
            )
            .update()
            .await?
                == 1;
            if claimed {
                SquadMember::add(id, user.id, Role::Owner).await?;
            }

            Ok(claimed)
        })
        .await
    }

    /// Gives the squad a new invite token; the old one stops working.
    pub async fn reset_invite(&mut self) -> laravel::Result<()> {
        update!(self {
            invite_token: invite_token()
        })
        .await
        .map(drop)
    }

    /// Where the squad's news goes on Discord, if anywhere.
    pub fn webhook(&self) -> Option<Webhook> {
        Webhook::from_path(self.discord_webhook.as_deref()?).ok()
    }

    /// Link previews and titles may name it: not when it's private, in case one is ever made
    /// with a member's cookies.
    pub fn is_private(&self) -> bool {
        *self.visibility == Visibility::Private
    }

    /// The squads `user` is in, the latest joined first.
    pub async fn of_member(user: &User) -> laravel::Result<Vec<SquadSummary>> {
        db::query!(
            "SELECT s.id, s.name, s.region, s.visibility, m.role,
                    (SELECT COUNT(*) FROM characters c WHERE c.squad_id = s.id) AS characters
             FROM squad_members m JOIN squads s ON s.id = m.squad_id
             WHERE m.user_id = {user.id} ORDER BY m.joined_at DESC, s.name"
        )
        .select_as()
        .await
    }

    /// The squads with these ids that exist, in the order given.
    pub async fn summaries(ids: &[String]) -> laravel::Result<Vec<SquadSummary>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }

        let mut found: Vec<SquadSummary> = db::query!(
            "SELECT s.id, s.name, s.region, s.visibility, NULL AS role,
                    (SELECT COUNT(*) FROM characters c WHERE c.squad_id = s.id) AS characters
             FROM squads s WHERE s.id IN ({...ids})"
        )
        .select_as()
        .await?;
        found.sort_by_key(|s| ids.iter().position(|id| *id == s.id));

        Ok(found)
    }

    /// How many public squads have a name with `search` in it (all of them when it's empty).
    pub async fn count_public(search: &str) -> laravel::Result<i64> {
        // `query!` takes a backslash in SQL quotes for MySQL's escape.
        let (pattern, escape) = (items::contains_pattern(search), "\\");
        let count: Option<i64> = db::query!(
            "SELECT COUNT(*) FROM squads
              WHERE visibility = 'public' AND name LIKE {pattern} ESCAPE {escape}"
        )
        .scalar()
        .await?;

        Ok(count.unwrap_or_default())
    }

    /// The public squads [`Squad::count_public`] counts, by name: `limit` of them after
    /// skipping `offset`.
    pub async fn public(
        search: &str,
        limit: u32,
        offset: u64,
    ) -> laravel::Result<Vec<SquadSummary>> {
        // `query!` takes a backslash in SQL quotes for MySQL's escape.
        let (pattern, escape) = (items::contains_pattern(search), "\\");
        let offset = i64::try_from(offset).unwrap_or(i64::MAX);

        db::query!(
            "SELECT s.id, s.name, s.region, s.visibility, NULL AS role,
                     (SELECT COUNT(*) FROM characters c WHERE c.squad_id = s.id) AS characters
              FROM squads s WHERE s.visibility = 'public' AND s.name LIKE {pattern} ESCAPE {escape}
              ORDER BY s.name COLLATE NOCASE, s.id LIMIT {limit} OFFSET {offset}"
        )
        .select_as()
        .await
    }
}

/// As random as a session token, and as long.
fn invite_token() -> String {
    str::random(64)
}
