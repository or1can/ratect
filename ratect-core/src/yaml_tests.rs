// Copyright 2026 Orican Ltd.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     https://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

use super::*;
use serde::Deserialize;
use std::collections::HashMap;

/// The message `from_str` fails with — `noyalib`'s, location included.
fn error<T: DeserializeOwned + 'static>(yaml: &str) -> String {
    match from_str::<T>(yaml) {
        Ok(_) => panic!("expected {yaml:?} to be refused"),
        Err(e) => e.to_string(),
    }
}

#[derive(Debug, Deserialize)]
struct Text {
    value: String,
}

#[derive(Debug, Deserialize)]
struct MaybeText {
    value: Option<String>,
}

#[test]
fn an_unquoted_scalar_read_as_a_string_is_its_text_as_written() {
    for written in ["12.6000", "0x10", "010", "1e3", "+5", ".inf", "True", "yes"] {
        let Text { value } = from_str(&format!("value: {written}")).unwrap();
        assert_eq!(value, written);
    }
}

#[test]
fn a_quoted_scalar_is_its_contents_whatever_it_looks_like() {
    for (written, contents) in [("'12.6000'", "12.6000"), ("\"~\"", "~"), ("''", "")] {
        let Text { value } = from_str(&format!("value: {written}")).unwrap();
        assert_eq!(value, contents, "{written}");
    }
}

/// A target that isn't a string still gets the resolved value: only a
/// string read keeps the text.
#[test]
fn a_non_string_target_still_reads_the_resolved_value() {
    #[derive(Deserialize)]
    struct Typed {
        port: u16,
        ratio: f64,
        enabled: bool,
    }
    let typed: Typed = from_str("port: 0x50\nratio: 1.50\nenabled: true").unwrap();
    assert_eq!(typed.port, 80);
    assert_eq!(typed.ratio, 1.5);
    assert!(typed.enabled);
}

#[test]
fn every_spelling_of_a_null_is_refused_as_a_string_at_its_entry() {
    for null in ["", " ~", " null", " Null", " NULL"] {
        let message = error::<Text>(&format!("other: 1\nvalue:{null}\n"));
        assert!(
            message.contains("line 2, column ") && message.contains("value: "),
            "{null:?}: {message}"
        );
    }
}

#[test]
fn a_null_is_left_out_where_an_option_is_asked_for() {
    for null in ["", "~", "null"] {
        let MaybeText { value } = from_str(&format!("value: {null}")).unwrap();
        assert_eq!(value, None, "{null:?}");
    }
    let MaybeText { value } = from_str("value: 3.10").unwrap();
    assert_eq!(value.as_deref(), Some("3.10"));
    let entries: Vec<Option<String>> = from_str("[~, 1.0]").unwrap();
    assert_eq!(entries, [None, Some("1.0".to_string())]);
}

/// The wrapper reaches every place serde can ask for a string: a list
/// entry, a map value, a newtype, and each kind of enum variant. Each is
/// one of the paths `Refusing` forwards, so a forward that dropped the
/// wrapper would let that path's null through as text.
#[test]
fn a_null_is_refused_as_a_string_wherever_one_is_nested() {
    #[derive(Debug, Deserialize)]
    struct Name(#[allow(dead_code)] String);

    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    enum Shape {
        Newtype(String),
        Tuple(String, String),
        Struct { field: String },
    }

    assert!(error::<Vec<String>>("[a, ~]").contains("line 1"));
    assert!(error::<HashMap<String, String>>("key: ~").contains("key: "));
    assert!(error::<Name>("~").contains("line 1"));
    assert!(error::<Shape>("Newtype: ~").contains("line 1"));
    assert!(error::<Shape>("Tuple: [a, ~]").contains("line 1"));
    assert!(error::<Shape>("Struct: {field: ~}").contains("line 1"));

    // And the same paths still read a value as written.
    let Name(name) = from_str("1.0").unwrap();
    assert_eq!(name, "1.0");
    match from_str::<Shape>("Struct: {field: 0x10}").unwrap() {
        Shape::Struct { field } => assert_eq!(field, "0x10"),
        other => panic!("{other:?}"),
    }
    match from_str::<Shape>("Tuple: [True, 1e3]").unwrap() {
        Shape::Tuple(a, b) => assert_eq!((a.as_str(), b.as_str()), ("True", "1e3")),
        other => panic!("{other:?}"),
    }
}

/// A flag, a number and an enum are no more nullable than a string: a null
/// read as one is refused as a null, not as a mismatch or as a variant
/// named `~` — on both of `noyalib`'s paths. An `Option` of one still reads
/// a null as left out.
#[test]
fn a_null_is_refused_as_a_flag_number_or_enum() {
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    enum Unit {
        A,
    }
    for message in [
        error::<Vec<bool>>("[true, ~]"),
        error::<Vec<u16>>("[1, ~]"),
        error::<Vec<f64>>("[1.5, ~]"),
        error::<Vec<Unit>>("[A, ~]"),
        error::<Vec<Unit>>("[A, !!null ~]"),
    ] {
        assert!(
            message.contains("[1]: invalid type: null, expected "),
            "{message}"
        );
    }

    let flags: Vec<Option<bool>> = from_str("[~, true]").unwrap();
    assert_eq!(flags, [None, Some(true)]);
    let numbers: Vec<Option<u16>> = from_str("[~, 0x50]").unwrap();
    assert_eq!(numbers, [None, Some(80)]);
    let units: Vec<Option<Unit>> = from_str("[~, A]").unwrap();
    assert!(matches!(units[..], [None, Some(Unit::A)]));
}

/// A visitor that doesn't read a null is refused in the same words as a
/// string target; one that refuses a null in its own words keeps them.
#[test]
fn a_null_refused_by_a_visitor_says_null_unless_the_visitor_said_otherwise() {
    struct Silent;
    impl<'de> Deserialize<'de> for Silent {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Silent;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("a silent thing")
                }
            }
            deserializer.deserialize_any(V)
        }
    }
    struct Outspoken;
    impl<'de> Deserialize<'de> for Outspoken {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            struct V;
            impl<'de> Visitor<'de> for V {
                type Value = Outspoken;
                fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                    f.write_str("an outspoken thing")
                }
                fn visit_none<E: de::Error>(self) -> Result<Outspoken, E> {
                    Err(E::custom("no null here, thank you"))
                }
            }
            deserializer.deserialize_any(V)
        }
    }

    let message = error::<Vec<Silent>>("[~]");
    assert!(
        message.contains("[0]: invalid type: null, expected a silent thing"),
        "{message}"
    );
    let message = error::<Vec<Outspoken>>("[~]");
    assert!(
        message.contains("[0]: no null here, thank you"),
        "{message}"
    );
}

/// A null reached through an alias is refused too: `noyalib`'s streaming
/// path resolves the alias before the string read sees it. It is located
/// at the anchor, which is `noyalib`'s choice, not this module's.
#[test]
fn a_null_reached_through_an_alias_is_refused_as_a_string() {
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct Aliased {
        anchor: Option<String>,
        value: String,
    }
    let message = error::<Aliased>(
        "anchor: &nothing ~
value: *nothing
",
    );
    assert!(message.contains("null"), "{message}");
}

/// A tag anywhere sends the document down `noyalib`'s AST path. A null is
/// refused there too, still at its entry.
#[test]
fn a_null_is_refused_as_a_string_in_a_document_with_a_tag() {
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct Tagged {
        tagged: String,
        value: String,
    }
    let message = error::<Tagged>("tagged: !!str a\nvalue: ~\n");
    assert!(
        message.contains("line 2, column ") && message.contains("value: "),
        "{message}"
    );
}

/// A tag anywhere in a document sends it down `noyalib`'s AST path, which
/// re-formatted a resolved value (`3.10` to `3.1`) until `noyalib` 0.0.59
/// (sebastienrousseau/noyalib#494). The text as written is kept there too,
/// for each spelling a parse-then-reformat would change.
#[test]
fn a_document_with_a_tag_keeps_an_unquoted_scalar_as_written() {
    #[derive(Debug, Deserialize)]
    #[allow(dead_code)]
    struct Tagged {
        tagged: String,
        value: String,
    }
    for written in ["3.10", "12.6000", "1e3", "0x10", "True"] {
        let Tagged { value, .. } =
            from_str(&format!("tagged: !!str a\nvalue: {written}\n")).unwrap();
        assert_eq!(value, written);
    }
}

/// A key given twice in one mapping is refused, at any depth, naming the
/// key and where its second occurrence is — as kaml refuses it — rather
/// than the last value silently winning (#372).
#[test]
fn a_repeated_key_is_refused_naming_it_and_its_line() {
    let message = error::<HashMap<String, String>>("v: a\nv: b\n");
    assert!(
        message.contains("duplicate key \"v\"") && message.contains("line 2"),
        "{message}"
    );

    let message = error::<HashMap<String, HashMap<String, String>>>(
        "outer:\n  a: 1\n  inner: x\n  inner: y\n",
    );
    assert!(
        message.contains("duplicate key \"inner\"") && message.contains("line 4"),
        "{message}"
    );
}

/// The same key in two different mappings, and keys differing only in
/// case, are not repeats.
#[test]
fn a_key_is_repeated_only_within_one_mapping_and_spelling() {
    let read: HashMap<String, HashMap<String, String>> =
        from_str("one:\n  k: a\ntwo:\n  k: b\nOne:\n  k: c\n").unwrap();
    assert_eq!(read.len(), 3);
    assert_eq!(read["two"]["k"], "b");
}

/// A key set locally beside a merge key (`<<: *base`) overrides the merged
/// one rather than repeating it, as in kaml, and the local value is kept.
#[test]
fn a_key_overriding_a_merged_one_is_not_a_repeat() {
    let read: HashMap<String, HashMap<String, String>> =
        from_str("base: &base\n  k: merged\n  m: kept\nchild:\n  <<: *base\n  k: local\n").unwrap();
    assert_eq!(read["child"]["k"], "local");
    assert_eq!(read["child"]["m"], "kept");

    let read: HashMap<String, HashMap<String, String>> =
        from_str("base: &base\n  k: merged\nchild:\n  k: local\n  <<: *base\n").unwrap();
    assert_eq!(read["child"]["k"], "local");
}

/// A tag sends the document down `noyalib`'s AST path; a repeat is still
/// refused there.
#[test]
fn a_repeated_key_is_refused_in_a_document_with_a_tag() {
    let message = error::<HashMap<String, String>>("t: !!str a\nv: a\nv: b\n");
    assert!(message.contains("duplicate key \"v\""), "{message}");
}

/// A byte order mark inside a line is text, kept in an unquoted key, value
/// or comment as in a quoted one: kaml's snakeyaml-engine counts U+FEFF as
/// printable and skips one only where the stream opens, as here.
#[test]
fn a_byte_order_mark_inside_a_line_is_text() {
    let Text { value } = from_str("value: x\u{feff}y\n").unwrap();
    assert_eq!(value, "x\u{feff}y");

    let Text { value } = from_str("value: |\n  x\u{feff}y\n").unwrap();
    assert_eq!(value, "x\u{feff}y\n");

    let Text { value } = from_str("# a\u{feff}b\nvalue: v\n").unwrap();
    assert_eq!(value, "v");

    let Text { value } = from_str("value: \u{feff}b\n").unwrap();
    assert_eq!(value, "\u{feff}b");

    let read: HashMap<String, HashMap<String, String>> = from_str("a:\n  \u{feff}b: v\n").unwrap();
    assert_eq!(read["a"]["\u{feff}b"], "v");

    let Text { value } = from_str("\u{feff}value: v\n").unwrap();
    assert_eq!(value, "v");
}

/// Where `noyalib` still differs from Batect, which reads each as text:
/// a byte order mark at the very start of a later line, and one in an
/// anchor name, are refused.
#[test]
fn a_byte_order_mark_starting_a_line_or_in_an_anchor_is_refused() {
    for yaml in ["a: x\n\u{feff}b: y\n", "a: &x\u{feff}y v\nb: *x\u{feff}y\n"] {
        let message = error::<HashMap<String, String>>(yaml);
        assert!(message.contains("byte order mark"), "{yaml:?}: {message}");
    }
}

/// A byte order mark that opens a document prefix on a later line, such as
/// one before comment lines that run to the end of the file, is skipped;
/// Batect reads it as text or refuses the file.
#[test]
fn a_byte_order_mark_opening_a_later_document_prefix_is_skipped() {
    let Text { value } = from_str("value: x\n\u{feff}# c\n").unwrap();
    assert_eq!(value, "x");

    let Text { value } = from_str("# h\n\u{feff}value: v\n").unwrap();
    assert_eq!(value, "v");
}

/// A C0 control other than tab and the line breaks, DEL, a C1 control
/// other than NEL, U+FFFE or U+FFFF outside a quoted scalar — in a value, a
/// key, a comment or an anchor name — is refused, as snakeyaml-engine
/// refuses it.
#[test]
fn a_non_printable_character_outside_a_quoted_scalar_is_refused() {
    for character in [
        '\u{1}', '\u{7f}', '\u{80}', '\u{9f}', '\u{fffe}', '\u{ffff}',
    ] {
        for yaml in [
            format!("value: x{character}y\n"),
            format!("value: |\n  x{character}y\n"),
            format!("# a{character}b\nvalue: v\n"),
            format!("va{character}lue: v\n"),
            format!("value: &x{character}y v\nother: *x{character}y\n"),
        ] {
            let message = error::<HashMap<String, String>>(&yaml);
            assert!(
                message.contains("non-printable") || message.contains("control character"),
                "{yaml:?}: {message}"
            );
        }
    }

    let Text { value } = from_str("value: x\u{85}y\n").unwrap();
    assert_eq!(value, "x\u{85}y");
}

/// The refusal names the non-printable character's own line and column in a
/// plain value followed by a line break and in a comment.
#[test]
fn a_non_printable_character_in_a_value_ending_its_line_or_a_comment_is_reported_where_it_is() {
    let message = error::<HashMap<String, String>>("value: x\u{80}y\nother: z\n");
    assert!(message.contains("line 1, column 9:"), "{message}");

    let message = error::<HashMap<String, String>>("value: v\n# a\u{80}b\n");
    assert!(message.contains("line 2, column 4:"), "{message}");
}

/// A block scalar that ends the file with no line break of its own gains
/// none, as in snakeyaml-engine: clipping keeps only a break that's there.
#[test]
fn a_block_scalar_at_the_end_of_the_file_without_a_line_break_gains_none() {
    let Text { value } = from_str("value: |\n  line").unwrap();
    assert_eq!(value, "line");

    let Text { value } = from_str("value: |\n  line\n").unwrap();
    assert_eq!(value, "line\n");
}

/// A repeated key's path writes a sequence index in brackets, as every
/// other error's path does.
#[test]
fn a_repeated_key_inside_a_list_item_is_located_by_its_index() {
    let message =
        error::<HashMap<String, Vec<HashMap<String, String>>>>("items:\n  - a: 1\n    a: 2\n");
    assert!(message.contains("items[0].a"), "{message}");
}
