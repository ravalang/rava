//! Original TOML locations, including implicit tables that have no own span.
//! This adapter implements the pinned toml/serde_spanned location protocol. Project
//! manifests and launch policies both use it.
use rava_source::{SourceSnapshot, Span};
use serde::de::{self, Deserialize, DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use std::{collections::BTreeMap, fmt, ops::Range};
const SPANNED: &str = "$__serde_spanned_private_Spanned";
const START: &str = "$__serde_spanned_private_start";
const END: &str = "$__serde_spanned_private_end";
const VALUE: &str = "$__serde_spanned_private_value";
const FIELDS: &[&str] = &[START, END, VALUE];
#[derive(Debug, Default, serde::Serialize)]
struct Node {
    children: BTreeMap<String, Located>,
    keys: BTreeMap<String, Range<usize>>,
}
#[derive(Debug, Default, serde::Serialize)]
struct Located {
    span: Option<Range<usize>>,
    node: Node,
}
struct Key {
    name: String,
    span: Option<Range<usize>>,
    synthetic: bool,
}
impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Keys;
        impl<'de> Visitor<'de> for Keys {
            type Value = Key;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a TOML key or location field")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Key, E> {
                Ok(Key {
                    name: s.into(),
                    span: None,
                    synthetic: false,
                })
            }
            fn visit_borrowed_str<E: de::Error>(self, s: &'de str) -> Result<Key, E> {
                // Only the parser's location wrapper uses borrowed field keys;
                // actual TOML keys are owned, even if they spell a protocol field.
                Ok(Key {
                    name: s.into(),
                    span: None,
                    synthetic: true,
                })
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Key, A::Error> {
                let mut start = None;
                let mut end = None;
                let mut name = None;
                while let Some(key) = a.next_key::<String>()? {
                    match key.as_str() {
                        START => start = Some(a.next_value()?),
                        END => end = Some(a.next_value()?),
                        VALUE => name = Some(a.next_value()?),
                        _ => {
                            let _: de::IgnoredAny = a.next_value()?;
                        }
                    }
                }
                Ok(Key {
                    name: name.ok_or_else(|| de::Error::custom("missing TOML key"))?,
                    span: start.zip(end).map(|(s, e)| s..e),
                    synthetic: false,
                })
            }
        }
        d.deserialize_struct(SPANNED, FIELDS, Keys)
    }
}
/// Only requested paths are retained. Adapter configuration may contain large
/// arrays; their values do not become a second location tree.
#[derive(Default)]
struct Selection(BTreeMap<String, Selection>);
impl Selection {
    fn from_paths(paths: &[Vec<String>]) -> Self {
        let mut root = Self::default();
        for path in paths {
            let mut current = &mut root;
            for part in path {
                current = current.0.entry(part.clone()).or_default();
            }
        }
        root
    }
}
struct LocatedSeed<'a>(&'a Selection);
struct NodeSeed<'a>(&'a Selection);
fn entry<'de, A: MapAccess<'de>>(
    node: &mut Node,
    selected: &Selection,
    key: Key,
    a: &mut A,
) -> Result<(), A::Error> {
    if let Some(child) = selected.0.get(&key.name) {
        if let Some(span) = key.span {
            node.keys.insert(key.name.clone(), span);
        }
        node.children
            .insert(key.name, a.next_value_seed(LocatedSeed(child))?);
    } else {
        let _: de::IgnoredAny = a.next_value()?;
    }
    Ok(())
}
impl<'de> DeserializeSeed<'de> for LocatedSeed<'_> {
    type Value = Located;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Located, D::Error> {
        struct Locations<'a>(&'a Selection);
        impl<'de> Visitor<'de> for Locations<'_> {
            type Value = Located;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a located TOML value")
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Located, E> {
                Ok(Located::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Located, A::Error> {
                let Some(first) = a.next_key::<Key>()? else {
                    return Ok(Located::default());
                };
                if first.synthetic && first.name == START {
                    let start = a.next_value::<usize>()?;
                    let mut end = None;
                    let mut node = None;
                    while let Some(key) = a.next_key::<String>()? {
                        match key.as_str() {
                            END => end = Some(a.next_value::<usize>()?),
                            VALUE => node = Some(a.next_value_seed(NodeSeed(self.0))?),
                            _ => {
                                let _: de::IgnoredAny = a.next_value()?;
                            }
                        }
                    }
                    return Ok(Located {
                        span: end.map(|end| start..end),
                        node: node.ok_or_else(|| de::Error::custom("missing TOML value"))?,
                    });
                }
                let mut node = Node::default();
                entry(&mut node, self.0, first, &mut a)?;
                while let Some(key) = a.next_key::<Key>()? {
                    entry(&mut node, self.0, key, &mut a)?;
                }
                Ok(Located { span: None, node })
            }
        }
        d.deserialize_struct(SPANNED, FIELDS, Locations(self.0))
    }
}
impl<'de> DeserializeSeed<'de> for NodeSeed<'_> {
    type Value = Node;
    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Node, D::Error> {
        struct Nodes<'a>(&'a Selection);
        impl<'de> Visitor<'de> for Nodes<'_> {
            type Value = Node;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a TOML value")
            }
            fn visit_str<E: de::Error>(self, _: &str) -> Result<Node, E> {
                Ok(Node::default())
            }
            fn visit_bool<E: de::Error>(self, _: bool) -> Result<Node, E> {
                Ok(Node::default())
            }
            fn visit_i64<E: de::Error>(self, _: i64) -> Result<Node, E> {
                Ok(Node::default())
            }
            fn visit_f64<E: de::Error>(self, _: f64) -> Result<Node, E> {
                Ok(Node::default())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Node, A::Error> {
                let mut node = Node::default();
                for index in 0usize.. {
                    let key = index.to_string();
                    if let Some(child) = self.0.0.get(&key) {
                        let Some(value) = a.next_element_seed(LocatedSeed(child))? else {
                            break;
                        };
                        node.children.insert(key, value);
                    } else if a.next_element::<de::IgnoredAny>()?.is_none() {
                        break;
                    }
                }
                Ok(node)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut a: A) -> Result<Node, A::Error> {
                let mut node = Node::default();
                while let Some(key) = a.next_key::<Key>()? {
                    entry(&mut node, self.0, key, &mut a)?;
                }
                Ok(node)
            }
        }
        d.deserialize_any(Nodes(self.0))
    }
}
#[derive(Debug, serde::Serialize)]
pub struct Locations {
    root: Option<Located>,
    pub unavailable: Option<String>,
}
impl Locations {
    pub fn storage_headers(&self) -> usize {
        fn node(value: &Located) -> usize {
            std::mem::size_of::<Located>()
                .saturating_add(
                    value
                        .node
                        .keys
                        .len()
                        .saturating_mul(std::mem::size_of::<(String, Range<usize>)>()),
                )
                .saturating_add(
                    value
                        .node
                        .children
                        .iter()
                        .fold(0usize, |total, (_, child)| {
                            total
                                .saturating_add(std::mem::size_of::<String>())
                                .saturating_add(node(child))
                        }),
                )
        }
        std::mem::size_of::<Self>().saturating_add(self.root.as_ref().map_or(0, node))
    }
    pub fn parse(source: &str, paths: &[Vec<String>]) -> Self {
        let selected = Selection::from_paths(paths);
        match LocatedSeed(&selected).deserialize(toml::Deserializer::new(source)) {
            Ok(root) => Self {
                root: Some(root),
                unavailable: None,
            },
            Err(error) => Self {
                root: None,
                unavailable: Some(error.message().into()),
            },
        }
    }
    /// Missing fields use the nearest explicit enclosing location. A missing
    /// location stays absent instead of assigning unrelated source byte zero.
    pub fn span(&self, source: &SourceSnapshot, path: &[String], key: bool) -> Option<Span> {
        source.span(self.range(path, key)?).ok()
    }
    /// The byte range `span` uses, for inputs that are not source snapshots.
    pub fn range(&self, path: &[String], key: bool) -> Option<Range<usize>> {
        let mut current = self.root.as_ref()?;
        let mut range = current.span.clone();
        for (i, part) in path.iter().enumerate() {
            if key
                && i + 1 == path.len()
                && let Some(at) = current.node.keys.get(part)
            {
                range = Some(at.clone());
                break;
            }
            let Some(child) = current.node.children.get(part) else {
                break;
            };
            current = child;
            if let Some(at) = &current.span {
                range = Some(at.clone());
            }
        }
        range
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use rava_source::{SourceLimit, SourceStore};
    #[test]
    fn quoted_keys_arrays_and_unicode_keep_original_toml_spans() {
        let text = "# café 🌱\r\n[modules]\r\n\"Shop.Main\" = 'main.rava'\r\n[grants.read]\r\nkind = 'file-read'\r\nitems = ['first', 'second']\r\n";
        let source = SourceStore::default()
            .add("rava.toml", text.as_bytes(), SourceLimit::default())
            .unwrap();

        for (path, key, expected) in [
            (vec!["modules", "Shop.Main"], false, "'main.rava'"),
            (vec!["modules", "Shop.Main"], true, "\"Shop.Main\""),
            (vec!["grants", "read", "items", "1"], false, "'second'"),
        ] {
            let path = path.into_iter().map(String::from).collect::<Vec<_>>();
            let spans = Locations::parse(text, std::slice::from_ref(&path));
            assert!(spans.unavailable.is_none());
            assert_eq!(
                &text[spans.span(&source, &path, key).unwrap().range()],
                expected
            );
        }
    }
    #[test]
    fn dates_inline_tables_and_protocol_shaped_user_keys_are_ordinary_data() {
        let text = "date = 2026-09-23\ninline = { nested = { number = 3 } }\n['$__serde_spanned_private_start']\n'$__serde_spanned_private_value' = 42\n";
        let source = SourceStore::default()
            .add("rava.toml", text.as_bytes(), SourceLimit::default())
            .unwrap();

        for (path, expected) in [
            (vec!["date"], "2026-09-23"),
            (vec!["inline", "nested", "number"], "3"),
            (vec![START, VALUE], "42"),
        ] {
            let path = path.into_iter().map(String::from).collect::<Vec<_>>();
            let spans = Locations::parse(text, std::slice::from_ref(&path));
            assert!(spans.unavailable.is_none());
            assert_eq!(
                &text[spans.span(&source, &path, false).unwrap().range()],
                expected
            );
        }
    }
    #[test]
    fn selected_paths_skip_configuration_arrays_and_retain_table_array_entries() {
        let text = format!(
            "ignored = [{}]\nsettings.timeout = 20\n[[routes]]\nname = 'one'\n[[routes]]\nname = 'two'\n",
            vec!["1"; 10_000].join(",")
        );
        let source = SourceStore::default()
            .add("rava.toml", text.as_bytes(), SourceLimit::default())
            .unwrap();
        let paths = vec![
            vec!["routes".into(), "1".into(), "name".into()],
            vec!["settings".into(), "timeout".into()],
        ];
        let spans = Locations::parse(&text, &paths);
        assert!(spans.unavailable.is_none(), "{:?}", spans.unavailable);
        let root = spans.root.as_ref().unwrap();
        assert!(!root.node.children.contains_key("ignored"));
        assert_eq!(root.node.children["routes"].node.children.len(), 1);
        assert_eq!(
            &text[spans.span(&source, &paths[0], false).unwrap().range()],
            "'two'"
        );
        assert_eq!(
            &text[spans.span(&source, &paths[1], false).unwrap().range()],
            "20"
        );
    }
    #[test]
    fn unavailable_location_does_not_point_at_byte_zero() {
        let source = SourceStore::default()
            .add("rava.toml", b"[", SourceLimit::default())
            .unwrap();
        let spans = Locations::parse(source.text(), &[]);
        assert!(spans.unavailable.is_some());
        assert!(spans.span(&source, &[], false).is_none());
    }
}
