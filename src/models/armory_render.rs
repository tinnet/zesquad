use laravel::model::{HasOne, model};
use laravel::time::Timestamp;

use super::RenderPicture;

/// How a character looked: a render is kept each time it's another picture.
#[model]
pub struct ArmoryRender {
    pub id: i64,
    pub armory_character_id: i64,
    pub level: Option<u64>,
    pub fetched_at: Timestamp,

    #[has_one]
    pub picture: HasOne<RenderPicture>,
}

impl ArmoryRender {
    /// The PNG of a character's newest render.
    pub async fn newest_png(armory_character_id: i64) -> laravel::Result<Option<Vec<u8>>> {
        let newest = Self::query()
            .filter(Self::armory_character_id.eq(armory_character_id))
            .order_by(Self::id.desc())
            .first()
            .await?;

        match newest {
            Some(render) => render.png().await,
            None => Ok(None),
        }
    }

    /// Its PNG.
    pub async fn png(&self) -> laravel::Result<Option<Vec<u8>>> {
        self.picture().value(RenderPicture::png).await
    }
}
