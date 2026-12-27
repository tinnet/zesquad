use std::collections::HashMap;

use laravel::db;
use zesquad_core::Tag;
use zesquad_core::tags::Colour;

use super::Squad;

/// A colour picked for one of a squad's tags. The table's key is the squad and the tag together.
#[derive(Debug, db::FromRow)]
pub struct TagColour {
    pub tag_key: String,
    pub colour: String,
}

impl TagColour {
    /// The squad's picked colours by tag key.
    pub async fn of(squad: &Squad) -> laravel::Result<HashMap<String, Colour>> {
        let rows: Vec<Self> =
            db::query!("SELECT tag_key, colour FROM tag_colours WHERE squad_id = {squad.id}")
                .select_as()
                .await?;

        Ok(rows
            .into_iter()
            .filter_map(|row| Some((row.tag_key, Colour::parse(&row.colour).ok()?)))
            .collect())
    }

    /// Picks a tag's colour in a squad.
    pub async fn pick(squad: &Squad, tag: &Tag, colour: &Colour) -> laravel::Result<()> {
        let (key, colour) = (tag.key(), colour.as_str());

        db::query!(
            "INSERT INTO tag_colours (squad_id, tag_key, colour)
             VALUES ({squad.id}, {key}, {colour})
             ON CONFLICT (squad_id, tag_key) DO UPDATE SET colour = excluded.colour"
        )
        .insert()
        .await
        .map(drop)
    }

    /// Goes back to a tag's default colour.
    pub async fn reset(squad: &Squad, tag: &Tag) -> laravel::Result<()> {
        let key = tag.key();

        db::query!("DELETE FROM tag_colours WHERE squad_id = {squad.id} AND tag_key = {key}")
            .delete()
            .await
            .map(drop)
    }
}
