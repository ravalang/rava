//! Stack-owned JSON projections measured before their owned tree is allocated.
use serde::{
    Serialize, Serializer,
    ser::{SerializeMap, SerializeSeq},
};

pub(super) struct Object<F>(pub F);
pub(super) struct Field<T, F> {
    pub key: &'static str,
    pub value: T,
    pub rest: F,
}
pub(super) trait Fields {
    fn count(&self) -> usize;
    fn write<S: SerializeMap>(&self, map: &mut S) -> Result<(), S::Error>;
}
impl Fields for () {
    fn count(&self) -> usize {
        0
    }
    fn write<S: SerializeMap>(&self, _: &mut S) -> Result<(), S::Error> {
        Ok(())
    }
}
impl<T: Serialize, F: Fields> Fields for Field<T, F> {
    fn count(&self) -> usize {
        1 + self.rest.count()
    }
    fn write<S: SerializeMap>(&self, map: &mut S) -> Result<(), S::Error> {
        map.serialize_entry(self.key, &self.value)?;
        self.rest.write(map)
    }
}
impl<F: Fields> Serialize for Object<F> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.count()))?;
        self.0.write(&mut map)?;
        map.end()
    }
}
pub(super) struct Sequence<I>(pub I);
impl<I: Iterator + Clone> Serialize for Sequence<I>
where
    I::Item: Serialize,
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let length = self.0.size_hint();
        let mut sequence =
            serializer.serialize_seq((Some(length.0) == length.1).then_some(length.0))?;
        for value in self.0.clone() {
            sequence.serialize_element(&value)?;
        }
        sequence.end()
    }
}
macro_rules! fields {
    () => { () };
    ($key:literal : $value:expr $(, $next:literal : $rest:expr)* $(,)?) => {
        $crate::metadata::export::borrowed::Field { key: $key, value: $value, rest: fields!($($next : $rest),*) }
    };
}
macro_rules! object {
    ($($key:literal : $value:expr),* $(,)?) => {
        $crate::metadata::export::borrowed::Object(fields!($($key : $value),*))
    };
}
pub(super) use {fields, object};
