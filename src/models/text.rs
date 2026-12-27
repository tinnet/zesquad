use std::fmt::Display;
use std::ops::Deref;

use laravel::db::{Decode, Nullable, Row, Value};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};

/// A column or route parameter holding one of zesquad-core's types (a region, a role) as its
/// text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Text<T>(pub T);

impl<T> Deref for Text<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> Decode for Text<T>
where
    T: TryFrom<String, Error: std::error::Error + Send + Sync + 'static>,
{
    fn decode(row: &Row, index: usize) -> laravel::Result<Self> {
        Ok(Self(T::try_from(row.try_get::<String>(index)?)?))
    }
}

impl<T: Display> From<Text<T>> for Value<'_> {
    fn from(text: Text<T>) -> Self {
        text.0.to_string().into()
    }
}

impl<T: Display> From<&Text<T>> for Value<'_> {
    fn from(text: &Text<T>) -> Self {
        text.0.to_string().into()
    }
}

impl<T: Display> Nullable for Text<T> {
    fn null() -> Value<'static> {
        String::null()
    }
}

impl<T: Display> Serialize for Text<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0)
    }
}

impl<'de, T> Deserialize<'de> for Text<T>
where
    T: TryFrom<String, Error: Display>,
{
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;

        T::try_from(text).map(Self).map_err(de::Error::custom)
    }
}
