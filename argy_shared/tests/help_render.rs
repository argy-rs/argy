// Copyright (c) 2026 Google LLC All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

use argy_shared::{
    description_indent, write_description, CommandInfo, DESCRIPTION_PADDING, INDENT,
};

const fn command<'a>(name: &'a str, short: &'a char, description: &'a str) -> CommandInfo<'a> {
    CommandInfo { name, short, description, aliases: &[], hidden: false }
}

#[test]
fn writes_name_short_and_description() {
    let mut out = String::new();
    write_description(&mut out, &command("ls", &'s', "list stuff"), 10);
    assert_eq!(out, "\n  ls  s   list stuff");
}

#[test]
fn writes_name_without_short_or_description() {
    let mut out = String::new();
    write_description(&mut out, &command("cmd", &'\0', "desc"), 6);
    assert_eq!(out, "\n  cmd desc");

    let mut empty = String::new();
    write_description(&mut empty, &command("cmd", &'\0', ""), 6);
    assert_eq!(empty, "\n  cmd");
}

#[test]
fn wraps_description_only_past_the_width_boundary() {
    // Line starts at description_indent (4) with `  x `, then the first word
    // makes 34 chars; the 45-char second word lands at exactly 80 and must stay
    // on the same line, while the third word must wrap.
    let first = "a".repeat(30);
    let second = "b".repeat(45);
    let description = format!("{first} {second} z");

    let mut out = String::new();
    write_description(&mut out, &command("x", &'\0', &description), 4);

    let expected_line = format!("  x {first} {second}");
    assert_eq!(expected_line.chars().count(), 80);
    assert_eq!(out, format!("\n{expected_line}\n    z"));
}

#[test]
fn wraps_when_line_plus_word_is_exactly_width() {
    // Line before the second word is 30 chars and the word is 50 chars:
    // 30 + 50 = 80, and with the mandatory separating space the total is 81,
    // so the word must wrap.
    let first = "a".repeat(26);
    let second = "b".repeat(50);
    let description = format!("{first} {second}");

    let mut out = String::new();
    write_description(&mut out, &command("x", &'\0', &description), 4);
    assert_eq!(out, format!("\n  x {first}\n    {second}"));
}

#[test]
fn starts_description_on_new_line_when_name_fills_indent() {
    let mut out = String::new();
    write_description(&mut out, &command("cmd", &'\0', "desc"), 5);
    assert_eq!(out, "\n  cmd\n     desc");
}

#[test]
fn description_indent_uses_longest_name_and_short_alias() {
    let a = command("a", &'\0', "");
    let long = command("long", &'y', "");
    assert_eq!(description_indent(&[&a, &long]), 2 + 4 + 3 + DESCRIPTION_PADDING);
    assert_eq!(description_indent(&[&a]), INDENT.chars().count() + 1 + DESCRIPTION_PADDING);
    assert_eq!(description_indent(&[]), DESCRIPTION_PADDING);
}

#[test]
fn wraps_onto_new_line_when_name_exceeds_description_indent() {
    let mut out = String::new();
    write_description(&mut out, &command("verylongname", &'\0', "desc"), 4);
    assert_eq!(out, "\n  verylongname\n    desc");
}

#[test]
fn counts_unicode_names_by_characters() {
    let mut out = String::new();
    write_description(&mut out, &command("é", &'\0', "desc"), 5);
    assert_eq!(out, "\n  é  desc");

    let unicode = command("é", &'\0', "");
    assert_eq!(description_indent(&[&unicode]), 2 + 1 + DESCRIPTION_PADDING);
}
