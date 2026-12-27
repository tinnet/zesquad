use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use serde_json::{Value, json};
use zesquad_core::armory::Endpoint;

use super::{ArmoryCharacter, Text};

/// What the Armory last said about a character at one endpoint. Tens of KB, so nothing loads
/// these along with a character; `services::profiles` keeps them parsed.
#[model]
pub struct ArmoryDocument {
    pub id: i64,
    pub armory_character_id: i64,
    pub endpoint: Text<Endpoint>,
    pub body: Value,

    #[belongs_to]
    pub armory_character: BelongsTo<ArmoryCharacter>,
}

/// Makes summaries.
#[must_use = "a factory makes nothing before `create`"]
#[factory(ArmoryDocument)]
pub struct ArmoryDocumentFactory;

impl ArmoryDocumentFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<ArmoryDocument> {
        create!(ArmoryDocument {
            armory_character: ArmoryCharacter::factory(),
            endpoint: Text(Endpoint::Summary),
            body: json!({ "level": fake.number(1..=60) }),
        })
    }

    pub fn with_level(self, level: u64) -> Self {
        self.state(move |document, _| document.body(json!({ "level": level })))
    }
}
