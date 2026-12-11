//! Behaviour tests for `source_map::SourceMap`.
//!
//! The unit tests in `src/source_map.rs` only probe offsets that start a
//! line.  These cover offsets inside a line, the newline byte itself,
//! multi-byte UTF-8 text (offsets are byte offsets, not character
//! indices) and the verbatim `source_code()` accessor.
//!
//! The recorder builds a `SourceMap` of the entry file and drops it
//! unused, so no recorded trace depends on this mapping: these tests are
//! the only ones that observe it.

use std::path::Path;

use codetracer_ton_recorder::source_map::SourceMap;

fn map(source: &str) -> SourceMap {
    SourceMap::from_source(Path::new("test.tolk"), source)
}

#[test]
fn offsets_inside_a_line_map_to_that_line() {
    let m = map("line1\nline2\nline3\n");
    for offset in 0..=4 {
        assert_eq!(m.byte_to_line(offset), 1, "offset {offset}");
    }
    for offset in 7..=10 {
        assert_eq!(m.byte_to_line(offset), 2, "offset {offset}");
    }
    assert_eq!(m.byte_to_line(14), 3);
}

#[test]
fn the_newline_byte_belongs_to_the_line_it_ends() {
    let m = map("ab\ncd\n");
    assert_eq!(m.byte_to_line(2), 1);
    assert_eq!(m.byte_to_line(3), 2);
    assert_eq!(m.byte_to_line(5), 2);
}

#[test]
fn offsets_are_utf8_byte_offsets() {
    // Each `é` is two bytes: the newline sits at byte 6 and line 2 starts
    // at byte 7, although they are the 4th and 5th characters.
    let source = "ééé\nx\n";
    assert_eq!(source.find('x'), Some(7));
    let m = map(source);
    assert_eq!(m.line_count(), 3);
    assert_eq!(m.byte_to_line(4), 1, "third `é` is on line 1");
    assert_eq!(m.byte_to_line(6), 1, "the newline is on line 1");
    assert_eq!(m.byte_to_line(7), 2, "`x` is on line 2");
}

#[test]
fn source_code_returns_the_text_verbatim() {
    let source = "  fun main(): int {\n    return 1;\n}\n\n";
    let m = map(source);
    assert_eq!(m.source_code(), source);
}
