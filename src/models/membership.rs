use laravel::model::join_row;
use laravel::time::Timestamp;
use zesquad_core::access::Role;

use super::Text;

/// Someone's place in a squad.
#[join_row(table = "squad_members")]
pub struct Membership {
    pub id: i64,
    pub role: Text<Role>,
    /// When they joined.
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}
