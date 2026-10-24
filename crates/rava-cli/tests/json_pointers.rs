//! The same pointer traversal and exact-number results on both engines.
#[allow(dead_code)]
#[path = "support/strings.rs"]
mod strings;

#[test]
fn pointers_cover_rfc_escapes_indices_and_exact_integers_on_both_engines() {
    let fixture = strings::Fixture::new().with_profile(rava_core::LanguageProfile::V0_3);
    let source = r#"domain App
import Rava.Json as Jsons
def selected(pointer of String, in document of Json) ret Option of DataNode =
  return call Jsons.node at(pointer: pointer, in: document)
def main() ret List of Bool =
  let through function be function Jsons.node at
  let document be json"""{"":0,"a/b":1,"~1":2,"m~n":3,"list":[true,false],"whole":-42.0,"exponent":1e2,"fraction":1.25,"bad~x":4,"01":5,"+1":6,"-0":7,"+0x1":8,"1_0":9,"ten":[0,1,2,3,4,5,6,7,8,9,10],"large":9007199254740993,"large decimal":9007199254740993.0,"large exponent":9007199254740993e0,"nearby fraction":9007199254740993.5}"""
  return [
    (call Jsons.integer at(pointer: "/", in: document)) == (present with 0),
    (call Jsons.integer at(pointer: "/a~1b", in: document)) == (present with 1),
    (call Jsons.integer at(pointer: "/~01", in: document)) == (present with 2),
    (call Jsons.integer at(pointer: "/m~0n", in: document)) == (present with 3),
    (call Jsons.boolean at(pointer: "/list/0", in: document)) == (present with true),
    (call Jsons.boolean at(pointer: "/list/1", in: document)) == (present with false),
    (call Jsons.node at(pointer: "/list/2", in: document)) == absent,
    (call Jsons.node at(pointer: "/list/01", in: document)) == absent,
    (call Jsons.node at(pointer: "/list/-", in: document)) == absent,
    (call Jsons.integer at(pointer: "/whole", in: document)) == (present with -42),
    (call Jsons.integer at(pointer: "/exponent", in: document)) == (present with 100),
    (call Jsons.integer at(pointer: "/fraction", in: document)) == absent,
    (call Jsons.integer at(pointer: "/list/0", in: document)) == absent,
    (call Jsons.integer at(pointer: "/missing", in: document)) == absent,
    (call Jsons.integer at(pointer: "/01", in: document)) == (present with 5),
    (call selected(pointer: "/bad~x", in: document)) == absent,
    (call through function(pointer: "/bad~x", in: document)) == absent,
    (call selected(pointer: "/~~10", in: document)) == absent,
    (call selected(pointer: "missing", in: document)) == absent,
    (call Jsons.node at(pointer: "/list/+1", in: document)) == absent,
    (call Jsons.node at(pointer: "/list/-0", in: document)) == absent,
    (call Jsons.node at(pointer: "/list/+0x1", in: document)) == absent,
    (call Jsons.node at(pointer: "/ten/1_0", in: document)) == absent,
    (call Jsons.integer at(pointer: "/+1", in: document)) == (present with 6),
    (call Jsons.integer at(pointer: "/-0", in: document)) == (present with 7),
    (call Jsons.integer at(pointer: "/+0x1", in: document)) == (present with 8),
    (call Jsons.integer at(pointer: "/1_0", in: document)) == (present with 9),
    (call Jsons.integer at(pointer: "/large", in: document)) == (present with 9007199254740993),
    (call Jsons.integer at(pointer: "/large decimal", in: document)) == (present with 9007199254740993),
    (call Jsons.integer at(pointer: "/large exponent", in: document)) == (present with 9007199254740993),
    (call Jsons.integer at(pointer: "/nearby fraction", in: document)) == absent,
    (call Jsons.node at(pointer: "", in: document)) == (present with (call Jsons.json tree(from: document)).root)
  ]
"#;
    for result in fixture.both(source, Default::default(), &[]) {
        assert_eq!(
            result.unwrap(),
            format!("[{}]\n", vec!["true"; 32].join(", "))
        );
    }
}
