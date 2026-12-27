use laravel::db::{Decode, Nullable, Row, Value};
use laravel::time::Timestamp;
use serde::Serialize;

/// A time stored as whole seconds since the Unix epoch, which zesquad-core counts in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct UnixTime(pub i64);

impl UnixTime {
    pub fn now() -> Self {
        laravel::now().timestamp().into()
    }
}

impl From<Timestamp> for UnixTime {
    fn from(at: Timestamp) -> Self {
        Self(at.as_second())
    }
}

impl Decode for UnixTime {
    fn decode(row: &Row, index: usize) -> laravel::Result<Self> {
        row.try_get(index).map(Self)
    }
}

impl From<UnixTime> for Value<'_> {
    fn from(at: UnixTime) -> Self {
        at.0.into()
    }
}

impl From<&UnixTime> for Value<'_> {
    fn from(at: &UnixTime) -> Self {
        at.0.into()
    }
}

impl Nullable for UnixTime {
    fn null() -> Value<'static> {
        i64::null()
    }
}
