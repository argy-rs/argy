// Copyright (c) 2020 Google LLC All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

use syn::{parse::Parser, punctuated::Punctuated, spanned::Spanned};

use {
    crate::errors::Errors,
    proc_macro2::Span,
    std::collections::hash_map::{Entry, HashMap},
};

/// Attributes applied to a field of a `#![derive(FromArgs)]` struct.
#[derive(Default)]
// Allow: many boolean config flags on this struct; refactoring would hurt readability.
#[allow(clippy::struct_excessive_bools)]
pub struct FieldAttrs {
    /// Whether this field's nested `FromArgs` struct is inlined (flattened)
    /// into the enclosing command's option/switch/positional table.
    pub flatten: bool,
    pub default: Option<syn::LitStr>,
    pub description: Option<Description>,
    pub from_str_fn: Option<syn::ExprPath>,
    pub field_type: Option<FieldType>,
    pub long: Option<syn::LitStr>,
    pub short: Option<syn::LitChar>,
    pub arg_name: Option<syn::LitStr>,
    pub greedy: Option<syn::Path>,
    /// Whether this positional is a `last` trailing variadic: it matches only
    /// the trailing arguments after all options are consumed, and never
    /// swallows option-looking tokens (unlike `greedy`). Only valid on the
    /// final `#[argy(positional)]` `Vec` field (clap `last` parity).
    pub last: bool,
    /// Environment variable that supplies the value when the option/switch is
    /// not provided on the command line. Only valid on `#[argy(option)]` and
    /// `#[argy(switch)]` fields.
    pub env: Option<syn::LitStr>,
    /// Whether the option may appear bare (without a value), falling back to
    /// `default_missing_value`. Only valid on `#[argy(option)]` fields.
    pub optional_value: bool,
    /// The value used when an `optional_value` option is provided without an
    /// explicit value. Requires `optional_value`.
    pub default_missing_value: Option<syn::LitStr>,
    /// Whether a greedy positional must be provided at least once.
    /// Only valid on `#[argy(positional, greedy)]` fields.
    pub required: bool,
    pub hidden_help: bool,
    pub usage: bool,
    /// Whether the option or switch is global, i.e. also accepted after a
    /// subcommand is parsed. Only valid on `#[argy(option)]` and `#[argy(switch)]`.
    pub global: bool,
    /// Alternative long names for an option or switch.
    pub aliases: Vec<syn::LitStr>,
    /// Long names of other options/switches with which this one is mutually
    /// exclusive. Passing both is a parse error. Only valid on
    /// `#[argy(option)]` and `#[argy(switch)]` fields.
    pub conflicts_with: Vec<syn::LitStr>,
    /// Long names of other options/switches that must also be present whenever
    /// this one is provided. Violating a requirement is a usage error. Only
    /// valid on `#[argy(option)]` and `#[argy(switch)]` fields.
    pub requires: Vec<syn::LitStr>,
    /// A single character that splits one supplied value into several. When
    /// set on a repeating `#[argy(option)]` `Vec` field, a value like `a,b,c`
    /// is parsed as three values `a`, `b`, `c` (clap `value_delimiter` parity).
    pub value_delimiter: Option<syn::LitChar>,
}

/// The purpose of a particular field on a `#![derive(FromArgs)]` struct.
#[derive(Copy, Clone, Eq, PartialEq)]
pub enum FieldKind {
    /// Switches are booleans that are set to "true" by passing the flag.
    Switch,
    /// Options are `--key value`. They may be optional (using `Option`),
    /// or repeating (using `Vec`), or required (neither `Option` nor `Vec`)
    Option,
    /// Subcommand fields (of which there can be at most one) refer to enums
    /// containing one of several potential subcommands. They may be optional
    /// (using `Option`) or required (no `Option`).
    SubCommand,
    /// Positional arguments are parsed literally if the input
    /// does not begin with `-` or `--` and is not a subcommand.
    /// They are parsed in declaration order, and only the last positional
    /// argument in a type may be an `Option`, `Vec`, or have a default value.
    Positional,
    /// A field whose nested `FromArgs` struct's fields are inlined (flattened)
    /// into the enclosing command. Only valid with `#[argy(flatten)]`.
    Flatten,
}
/// The type of a field on a `#![derive(FromArgs)]` struct.
///
/// This is a simple wrapper around `FieldKind` which includes the `syn::Ident`
/// of the attribute containing the field kind.
pub struct FieldType {
    pub kind: FieldKind,
    pub ident: syn::Ident,
}

/// A description of a `#![derive(FromArgs)]` struct.
///
/// Defaults to the docstring if one is present, or `#[argy(description = "...")]`
/// if one is provided.
pub struct Description {
    /// Whether the description was an explicit annotation or whether it was a doc string.
    pub explicit: bool,
    pub content: syn::LitStr,
}

impl FieldAttrs {
    // Allow: this parse fn must handle every field-level argy attribute.
    #[allow(clippy::too_many_lines)]
    pub fn parse(errors: &Errors, field: &syn::Field) -> Self {
        let mut this = Self::default();
        let mut global_span = None;
        let mut required_span = None;

        for attr in &field.attrs {
            if is_doc_attr(attr) {
                parse_attr_doc(errors, attr, &mut this.description);
                continue;
            }

            let Some(ml) = argy_attr_to_meta_list(errors, attr) else {
                continue;
            };

            for meta in ml {
                let name = meta.path();
                if name.is_ident("alias") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        parse_attr_multi_string(errors, m, &mut this.aliases);
                    }
                } else if name.is_ident("conflicts_with") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        parse_attr_multi_string(errors, m, &mut this.conflicts_with);
                    }
                } else if name.is_ident("requires") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        parse_attr_requires(errors, m, &mut this.requires);
                    }
                } else if name.is_ident("arg_name") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_arg_name(errors, m);
                    }
                } else if name.is_ident("default") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_default(errors, m);
                    }
                } else if name.is_ident("description") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        parse_attr_description(errors, m, &mut this.description);
                    }
                } else if name.is_ident("optional_value") {
                    if errors.expect_meta_word(&meta).is_some() {
                        this.optional_value = true;
                    }
                } else if name.is_ident("default_missing_value") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        parse_attr_single_string(
                            errors,
                            m,
                            "default_missing_value",
                            &mut this.default_missing_value,
                        );
                    }
                } else if name.is_ident("env") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_env(errors, m);
                    }
                } else if name.is_ident("from_str_fn") {
                    if let Some(m) = errors.expect_meta_list(&meta) {
                        this.parse_attr_from_str_fn(errors, m);
                    }
                } else if name.is_ident("long") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_long(errors, m);
                    }
                } else if name.is_ident("option") {
                    parse_attr_field_type(errors, &meta, FieldKind::Option, &mut this.field_type);
                } else if name.is_ident("short") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_short(errors, m);
                    }
                } else if name.is_ident("subcommand") {
                    parse_attr_field_type(
                        errors,
                        &meta,
                        FieldKind::SubCommand,
                        &mut this.field_type,
                    );
                } else if name.is_ident("switch") {
                    parse_attr_field_type(errors, &meta, FieldKind::Switch, &mut this.field_type);
                } else if name.is_ident("positional") {
                    parse_attr_field_type(
                        errors,
                        &meta,
                        FieldKind::Positional,
                        &mut this.field_type,
                    );
                } else if name.is_ident("greedy") {
                    this.greedy = Some(name.clone());
                } else if name.is_ident("last") {
                    this.last = true;
                } else if name.is_ident("required") {
                    this.required = true;
                    required_span = Some(meta.span());
                } else if name.is_ident("global") {
                    this.global = true;
                    global_span = Some(meta.span());
                } else if name.is_ident("hidden_help") {
                    this.hidden_help = true;
                } else if name.is_ident("usage") {
                    this.usage = true;
                } else if name.is_ident("flatten") {
                    this.flatten = true;
                } else if name.is_ident("value_delimiter") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_value_delimiter(errors, m);
                    }
                } else {
                    errors.err(
                        &meta,
                        concat!(
                            "Invalid field-level `argy` attribute\n",
                            "Expected one of: `alias`, `arg_name`, `conflicts_with`, `default`, `default_missing_value`, `description`, `env`, `flatten`, `from_str_fn`, `global`, ",
                            "`greedy`, `last`, `long`, `option`, `optional_value`, `required`, `requires`, `short`, `subcommand`, `switch`, `hidden_help`, `usage`, `value_delimiter`",
                        ),
                    );
                }
            }
        }

        if this.optional_value {
            match this.field_type.as_ref().map(|f| f.kind) {
                Some(FieldKind::Option) => {}
                _ => {
                    errors.err(
                        field,
                        "`optional_value` may only be specified on `#[argy(option)]` fields",
                    );
                }
            }
        }

        if let Some(dmv) = &this.default_missing_value {
            if !this.optional_value {
                errors.err(
                    dmv,
                    "`default_missing_value` requires `optional_value` and may only be \
                     specified on `#[argy(option)]` fields",
                );
            }
        }

        if this.optional_value && this.default_missing_value.is_none() {
            errors.err(
                field,
                "`optional_value` requires a `default_missing_value` to use when the option \
                 is provided without a value",
            );
        }

        if !this.aliases.is_empty() {
            match this.field_type.as_ref().map(|f| f.kind) {
                Some(FieldKind::Option | FieldKind::Switch) => {
                    for alias in &this.aliases {
                        check_long_name(errors, alias, &alias.value());
                    }
                }
                _ => {
                    for alias in &this.aliases {
                        errors.err(
                            alias,
                            "`alias` may only be specified on `#[argy(option)]` \
                             or `#[argy(switch)]` fields",
                        );
                    }
                }
            }
        }

        match (&this.greedy, this.field_type.as_ref().map(|f| f.kind)) {
            (Some(_), Some(FieldKind::Positional)) => {}
            (Some(greedy), Some(_)) => errors.err(
                &greedy,
                "`greedy` may only be specified on `#[argy(positional)]` \
                    fields",
            ),
            _ => {}
        }

        if this.last {
            match this.field_type.as_ref().map(|f| f.kind) {
                Some(FieldKind::Positional) => {}
                _ => {
                    errors
                        .err(field, "`last` may only be specified on `#[argy(positional)]` fields");
                }
            }
        }

        if this.required {
            let is_greedy_positional = matches!(
                (this.field_type.as_ref().map(|f| f.kind), this.greedy.is_some()),
                (Some(FieldKind::Positional), true)
            );
            if !is_greedy_positional {
                if let Some(span) = required_span {
                    errors.err_span(
                        span,
                        "`required` may only be specified on `#[argy(positional, greedy)]` \
                            fields",
                    );
                }
            }
        }
        if this.flatten {
            let mut invalid = Vec::new();
            if this.field_type.is_some() {
                invalid.push("a field kind (`option`/`switch`/`subcommand`/`positional`)");
            }
            for (present, name) in [
                (this.long.is_some(), "`long`"),
                (this.short.is_some(), "`short`"),
                (this.default.is_some(), "`default`"),
                (this.env.is_some(), "`env`"),
                (this.from_str_fn.is_some(), "`from_str_fn`"),
                (this.arg_name.is_some(), "`arg_name`"),
                (this.greedy.is_some(), "`greedy`"),
                (this.last, "`last`"),
                (this.optional_value, "`optional_value`"),
                (this.default_missing_value.is_some(), "`default_missing_value`"),
                (this.required, "`required`"),
                (this.hidden_help, "`hidden_help`"),
                (this.usage, "`usage`"),
                (this.global, "`global`"),
                (!this.aliases.is_empty(), "`alias`"),
                (!this.conflicts_with.is_empty(), "`conflicts_with`"),
                (!this.requires.is_empty(), "`requires`"),
            ] {
                if present {
                    invalid.push(name);
                }
            }
            if !invalid.is_empty() {
                errors.err(
                    field,
                    &format!("`flatten` may not be combined with {}", invalid.join(", ")),
                );
            }
        }

        if this.global {
            match this.field_type.as_ref().map(|f| f.kind) {
                Some(FieldKind::Option | FieldKind::Switch) => {}
                _ => {
                    if let Some(span) = global_span {
                        errors.err_span(span, "`global` may only be specified on `#[argy(option)]` or `#[argy(switch)]` fields");
                    }
                }
            }
        }

        if !this.conflicts_with.is_empty() {
            match this.field_type.as_ref().map(|f| f.kind) {
                Some(FieldKind::Option | FieldKind::Switch) => {}
                _ => {
                    for conflict in &this.conflicts_with {
                        errors.err(
                            conflict,
                            "`conflicts_with` may only be specified on `#[argy(option)]` \
                             or `#[argy(switch)]` fields",
                        );
                    }
                }
            }
        }

        if !this.requires.is_empty() {
            match this.field_type.as_ref().map(|f| f.kind) {
                Some(FieldKind::Option | FieldKind::Switch) => {}
                _ => {
                    for req in &this.requires {
                        errors.err(
                            req,
                            "`requires` may only be specified on `#[argy(option)]` \
                             or `#[argy(switch)]` fields",
                        );
                    }
                }
            }
        }

        if let Some(vd) = &this.value_delimiter {
            match this.field_type.as_ref().map(|f| f.kind) {
                Some(FieldKind::Option) => {}
                _ => errors
                    .err(vd, "`value_delimiter` may only be specified on `#[argy(option)]` fields"),
            }
        }

        if let Some(env) = &this.env {
            match this.field_type.as_ref().map(|f| f.kind) {
                Some(FieldKind::Option | FieldKind::Switch) => {}
                _ => errors.err(
                    env,
                    "`env` may only be specified on `#[argy(option)]` \
                     or `#[argy(switch)]` fields",
                ),
            }
        }

        if let Some(d) = &this.description {
            check_option_description(errors, d.content.value().trim(), d.content.span());
        }

        this
    }

    fn parse_attr_from_str_fn(&mut self, errors: &Errors, m: &syn::MetaList) {
        parse_attr_fn_name(errors, m, "from_str_fn", &mut self.from_str_fn);
    }

    fn parse_attr_default(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        parse_attr_single_string(errors, m, "default", &mut self.default);
    }

    fn parse_attr_env(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        parse_attr_single_string(errors, m, "env", &mut self.env);
    }

    fn parse_attr_arg_name(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        parse_attr_single_string(errors, m, "arg_name", &mut self.arg_name);
    }

    fn parse_attr_long(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        parse_attr_single_string(errors, m, "long", &mut self.long);
        let long = self.long.as_ref().unwrap();
        let value = long.value();
        check_long_name(errors, long, &value);
    }

    fn parse_attr_short(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        if let Some(first) = &self.short {
            errors.duplicate_attrs("short", first, m);
        } else if let Some(lit_char) = errors.expect_lit_char(&m.value) {
            self.short = Some(lit_char.clone());
            if !lit_char.value().is_ascii() {
                errors.err(lit_char, "Short names must be ASCII");
            }
        }
    }

    fn parse_attr_value_delimiter(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        if let Some(first) = &self.value_delimiter {
            errors.duplicate_attrs("value_delimiter", first, m);
        } else if let Some(lit_char) = errors.expect_lit_char(&m.value) {
            self.value_delimiter = Some(lit_char.clone());
        }
    }
}

pub fn check_long_name(errors: &Errors, spanned: &impl syn::spanned::Spanned, value: &str) {
    if !value.is_ascii() {
        errors.err(spanned, "Long names must be ASCII");
    }
    if !value.chars().all(|c| c.is_lowercase() || c == '-' || c.is_ascii_digit()) {
        errors.err(spanned, "Long names may only contain lowercase letters, digits, and dashes");
    }
}

fn parse_attr_fn_name(
    errors: &Errors,
    m: &syn::MetaList,
    attr_name: &str,
    slot: &mut Option<syn::ExprPath>,
) {
    if let Some(first) = slot {
        errors.duplicate_attrs(attr_name, first, m);
    }

    *slot = errors.ok(m.parse_args());
}

fn parse_attr_field_type(
    errors: &Errors,
    meta: &syn::Meta,
    kind: FieldKind,
    slot: &mut Option<FieldType>,
) {
    if let Some(path) = errors.expect_meta_word(meta) {
        if let Some(first) = slot {
            errors.duplicate_attrs("field kind", &first.ident, path);
        } else if let Some(word) = path.get_ident() {
            *slot = Some(FieldType { kind, ident: word.clone() });
        }
    }
}

// Whether the attribute is one like `#[<name> ...]`
fn is_matching_attr(name: &str, attr: &syn::Attribute) -> bool {
    attr.path().segments.len() == 1 && attr.path().segments[0].ident == name
}

/// Checks for `#[doc ...]`, which is generated by doc comments.
fn is_doc_attr(attr: &syn::Attribute) -> bool {
    is_matching_attr("doc", attr)
}

/// Checks for `#[argy ...]`
fn is_argy_attr(attr: &syn::Attribute) -> bool {
    is_matching_attr("argy", attr)
}

/// Filters out non-`#[argy(...)]` attributes and converts to a sequence of `syn::Meta`.
fn argy_attr_to_meta_list(
    errors: &Errors,
    attr: &syn::Attribute,
) -> Option<impl IntoIterator<Item = syn::Meta>> {
    if !is_argy_attr(attr) {
        return None;
    }
    let ml = errors.expect_meta_list(&attr.meta)?;
    errors.ok(ml.parse_args_with(
        syn::punctuated::Punctuated::<syn::Meta, syn::Token![,]>::parse_terminated,
    ))
}

/// Returns `true` if there are any `#[argy(...)]` attributes in the list.
pub fn has_argy_attrs(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(is_argy_attr)
}

/// Represents a `#[derive(FromArgs)]` type's top-level attributes.
#[derive(Default)]
pub struct TypeAttrs {
    pub is_subcommand: Option<syn::Ident>,
    pub repository: Option<syn::Ident>,
    pub homepage: Option<syn::Ident>,
    pub author: Option<syn::Ident>,
    pub name: Option<syn::LitStr>,
    pub short: Option<syn::LitChar>,
    pub description: Option<Description>,
    pub examples: Vec<syn::LitStr>,
    pub notes: Vec<syn::LitStr>,
    pub error_codes: Vec<(syn::LitInt, syn::LitStr)>,
    /// Arguments that trigger printing of the help message
    pub help_triggers: Option<Vec<syn::LitStr>>,
    /// Arguments that trigger printing of the crate name and version
    pub version_triggers: Option<Vec<syn::LitStr>>,
    pub usage: Option<syn::LitStr>,
    /// Alternative names for a subcommand.
    pub aliases: Vec<syn::LitStr>,
    /// Whether this subcommand should be hidden from help and completion output.
    pub hidden: bool,
}

impl TypeAttrs {
    /// Parse top-level `#[argy(...)]` attributes
    pub fn parse(errors: &Errors, derive_input: &syn::DeriveInput) -> Self {
        let mut this = Self::default();

        for attr in &derive_input.attrs {
            if is_doc_attr(attr) {
                parse_attr_doc(errors, attr, &mut this.description);
                continue;
            }

            let Some(ml) = argy_attr_to_meta_list(errors, attr) else {
                continue;
            };

            for meta in ml {
                let name = meta.path();
                if name.is_ident("alias") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        parse_attr_multi_string(errors, m, &mut this.aliases);
                    }
                } else if name.is_ident("description") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        parse_attr_description(errors, m, &mut this.description);
                    }
                } else if name.is_ident("error_code") {
                    if let Some(m) = errors.expect_meta_list(&meta) {
                        this.parse_attr_error_code(errors, m);
                    }
                } else if name.is_ident("example") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_example(errors, m);
                    }
                } else if name.is_ident("name") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_name(errors, m);
                    }
                } else if name.is_ident("short") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_short(errors, m);
                    }
                } else if name.is_ident("note") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_note(errors, m);
                    }
                } else if name.is_ident("repository") {
                    if let Some(ident) = errors.expect_meta_word(&meta).and_then(|p| p.get_ident())
                    {
                        this.parse_attr_repository(errors, ident);
                    }
                } else if name.is_ident("homepage") {
                    if let Some(ident) = errors.expect_meta_word(&meta).and_then(|p| p.get_ident())
                    {
                        this.parse_attr_homepage(errors, ident);
                    }
                } else if name.is_ident("author") {
                    if let Some(ident) = errors.expect_meta_word(&meta).and_then(|p| p.get_ident())
                    {
                        this.parse_attr_author(errors, ident);
                    }
                } else if name.is_ident("subcommand") {
                    if let Some(ident) = errors.expect_meta_word(&meta).and_then(|p| p.get_ident())
                    {
                        this.parse_attr_subcommand(errors, ident);
                    }
                } else if name.is_ident("help_triggers") {
                    if let Some(m) = errors.expect_meta_list(&meta) {
                        Self::parse_help_triggers(m, errors, &mut this);
                    }
                } else if name.is_ident("version_triggers") {
                    if let Some(m) = errors.expect_meta_list(&meta) {
                        Self::parse_version_triggers(m, errors, &mut this);
                    }
                } else if name.is_ident("usage") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        this.parse_attr_usage(errors, m);
                    }
                } else if name.is_ident("hidden") {
                    if errors.expect_meta_word(&meta).is_some() {
                        this.hidden = true;
                    }
                } else {
                    errors.err(
                        &meta,
                        concat!(
                            "Invalid type-level `argy` attribute\n",
                            "Expected one of: `alias`, `author`, `description`, `error_code`, `example`, `hidden`, `homepage`, ",
                            "`name`, `note`, `repository`, `short`, `subcommand`, `usage`, ",
                            "`help_triggers`, `version_triggers`",
                        ),
                    );
                }
            }
        }

        this.check_error_codes(errors);
        this
    }

    /// Checks that error codes are within range for `i32` and that they are
    /// never duplicated.
    fn check_error_codes(&self, errors: &Errors) {
        // map from error code to index
        let mut map: HashMap<u64, usize> = HashMap::new();
        for (index, (lit_int, _lit_str)) in self.error_codes.iter().enumerate() {
            let value = match lit_int.base10_parse::<u64>() {
                Ok(v) => v,
                Err(e) => {
                    errors.push(e);
                    continue;
                }
            };
            if value > (i32::MAX as u64) {
                errors.err(lit_int, "Error code out of range for `i32`");
            }
            match map.entry(value) {
                Entry::Occupied(previous) => {
                    let previous_index = *previous.get();
                    let (previous_lit_int, _previous_lit_str) = &self.error_codes[previous_index];
                    errors.err(lit_int, &format!("Duplicate error code {value}"));
                    errors.err(
                        previous_lit_int,
                        &format!("Error code {value} previously defined here"),
                    );
                }
                Entry::Vacant(slot) => {
                    slot.insert(index);
                }
            }
        }
    }

    fn parse_attr_error_code(&mut self, errors: &Errors, ml: &syn::MetaList) {
        errors.ok(ml.parse_args_with(|input: syn::parse::ParseStream| {
            let err_code = input.parse()?;
            input.parse::<syn::Token![,]>()?;
            let err_msg = input.parse()?;
            if let (Some(err_code), Some(err_msg)) =
                (errors.expect_lit_int(&err_code), errors.expect_lit_str(&err_msg))
            {
                self.error_codes.push((err_code.clone(), err_msg.clone()));
            }
            Ok(())
        }));
    }

    fn parse_attr_example(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        parse_attr_multi_string(errors, m, &mut self.examples);
    }

    fn parse_attr_name(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        parse_attr_single_string(errors, m, "name", &mut self.name);
        if let Some(name) = &self.name {
            if name.value() == "help" {
                errors.err(name, "Custom `help` commands are not supported.");
            }
        }
    }

    fn parse_attr_short(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        if let Some(first) = &self.short {
            errors.duplicate_attrs("short", first, m);
        } else if let Some(lit_char) = errors.expect_lit_char(&m.value) {
            self.short = Some(lit_char.clone());
            if !lit_char.value().is_ascii() {
                errors.err(lit_char, "Short names must be ASCII");
            }
        }
    }

    fn parse_attr_note(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        parse_attr_multi_string(errors, m, &mut self.notes);
    }

    fn parse_attr_subcommand(&mut self, errors: &Errors, ident: &syn::Ident) {
        if let Some(first) = &self.is_subcommand {
            errors.duplicate_attrs("subcommand", first, ident);
        } else {
            self.is_subcommand = Some(ident.clone());
        }
    }

    fn parse_attr_repository(&mut self, errors: &Errors, ident: &syn::Ident) {
        if let Some(first) = &self.repository {
            errors.duplicate_attrs("repository", first, ident);
        } else {
            self.repository = Some(ident.clone());
        }
    }

    fn parse_attr_homepage(&mut self, errors: &Errors, ident: &syn::Ident) {
        if let Some(first) = &self.homepage {
            errors.duplicate_attrs("homepage", first, ident);
        } else {
            self.homepage = Some(ident.clone());
        }
    }

    fn parse_attr_author(&mut self, errors: &Errors, ident: &syn::Ident) {
        if let Some(first) = &self.author {
            errors.duplicate_attrs("author", first, ident);
        } else {
            self.author = Some(ident.clone());
        }
    }

    // get the list of arguments that trigger printing of the help message as a vector of strings (help_arguments("-h", "--help", "help"))
    fn parse_help_triggers(m: &syn::MetaList, errors: &Errors, this: &mut Self) {
        let parser = Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        match parser.parse2(m.tokens.clone()) {
            Ok(args) => {
                let mut triggers = Vec::new();
                for arg in args {
                    if let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(lit_str), .. }) = arg {
                        triggers.push(lit_str);
                    }
                }

                this.help_triggers = Some(triggers);
            }
            Err(err) => errors.push(err),
        }
    }

    // get the list of arguments that trigger printing of the crate name and version as a vector of strings
    fn parse_version_triggers(m: &syn::MetaList, errors: &Errors, this: &mut Self) {
        let parser = Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
        match parser.parse2(m.tokens.clone()) {
            Ok(args) => {
                let mut triggers = Vec::new();
                for arg in args {
                    if let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(lit_str), .. }) = arg {
                        triggers.push(lit_str);
                    }
                }

                this.version_triggers = Some(triggers);
            }
            Err(err) => errors.push(err),
        }
    }

    fn parse_attr_usage(&mut self, errors: &Errors, m: &syn::MetaNameValue) {
        parse_attr_single_string(errors, m, "usage", &mut self.usage);
    }
}

/// Represents a `FromArgs` enum variant's attributes.
#[derive(Default)]
pub struct VariantAttrs {
    pub is_dynamic: Option<syn::Path>,
}

impl VariantAttrs {
    /// Parse enum variant `#[argy(...)]` attributes
    pub fn parse(errors: &Errors, variant: &syn::Variant) -> Self {
        let mut this = Self::default();

        let fields = match &variant.fields {
            syn::Fields::Named(fields) => Some(&fields.named),
            syn::Fields::Unnamed(fields) => Some(&fields.unnamed),
            syn::Fields::Unit => None,
        };

        for field in fields.into_iter().flatten() {
            for attr in &field.attrs {
                if is_argy_attr(attr) {
                    err_unused_enum_attr(errors, attr);
                }
            }
        }

        for attr in &variant.attrs {
            let Some(ml) = argy_attr_to_meta_list(errors, attr) else {
                continue;
            };

            for meta in ml {
                let name = meta.path();
                if name.is_ident("dynamic") {
                    if let Some(prev) = this.is_dynamic.as_ref() {
                        errors.duplicate_attrs("dynamic", prev, &meta);
                    } else {
                        this.is_dynamic = errors.expect_meta_word(&meta).cloned();
                    }
                } else {
                    errors.err(
                        &meta,
                        "Invalid variant-level `argy` attribute\n\
                         Subcommand variants can only have the #[argy(dynamic)] attribute.",
                    );
                }
            }
        }

        this
    }
}

/// Represents the attributes of a variant in a choice enum (an enum with `#[derive(FromArgValue)]`).
#[derive(Default)]
pub struct ChoiceVariantAttrs {
    pub name_override: Option<syn::LitStr>,
    /// Alternative string values that map to this variant.
    pub aliases: Vec<syn::LitStr>,
}

impl ChoiceVariantAttrs {
    /// Parse choice enum variant `#[argy(...)]` attributes
    pub fn parse(errors: &Errors, variant: &syn::Variant) -> Self {
        let mut this = Self::default();

        for attr in &variant.attrs {
            let Some(ml) = argy_attr_to_meta_list(errors, attr) else {
                continue;
            };

            for meta in ml {
                let name = meta.path();
                if name.is_ident("alias") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        parse_attr_multi_string(errors, m, &mut this.aliases);
                    }
                } else if name.is_ident("name") {
                    if let Some(m) = errors.expect_meta_name_value(&meta) {
                        parse_attr_single_string(errors, m, "name", &mut this.name_override);
                    }
                } else {
                    errors.err(
                        &meta,
                        "Invalid variant-level `argy` attribute\n\
                         Choice variants can only have the `name` or `alias` attribute.",
                    );
                }
            }
        }

        this
    }
}

/// The case used to render a `#[derive(ValueEnum)]` variant ident as its
/// string form.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ValueCase {
    /// `FooBar` becomes `foo-bar` (the default, for clap parity).
    #[default]
    Kebab,
    /// `FooBar` becomes `foo_bar`.
    Snake,
}
impl ValueCase {
    pub const fn separator(self) -> &'static str {
        match self {
            Self::Kebab => "-",
            Self::Snake => "_",
        }
    }

    fn from_str(s: &str) -> Option<Self> {
        match s {
            "kebab_case" => Some(Self::Kebab),
            "snake_case" => Some(Self::Snake),
            _ => None,
        }
    }
}

/// Parse the optional `#[argy(rename_all = "snake_case"|"kebab_case")]`
/// attribute on a `#[derive(ValueEnum)]` enum. Unknown values produce an error
/// and fall back to the default (`kebab_case`).
pub fn parse_value_enum_rename_all(errors: &Errors, derive_input: &syn::DeriveInput) -> ValueCase {
    let mut value_case = ValueCase::default();
    for attr in &derive_input.attrs {
        let Some(ml) = argy_attr_to_meta_list(errors, attr) else {
            continue;
        };
        for meta in ml {
            if !meta.path().is_ident("rename_all") {
                continue;
            }
            let Some(m) = errors.expect_meta_name_value(&meta) else {
                continue;
            };
            let Some(lit) = errors.expect_lit_str(&m.value) else {
                continue;
            };
            match ValueCase::from_str(&lit.value()) {
                Some(c) => value_case = c,
                None => {
                    errors
                        .err(&m.value, "`rename_all` must be one of `snake_case` or `kebab_case`");
                }
            }
        }
    }
    value_case
}

fn check_option_description(errors: &Errors, desc: &str, span: Span) {
    let chars = &mut desc.trim().chars();
    match (chars.next(), chars.next()) {
        (Some(x), _) if x.is_lowercase() => {}
        // If both the first and second letter are not lowercase,
        // this is likely an initialism which should be allowed.
        (Some(x), Some(y)) if !x.is_lowercase() && (y.is_alphanumeric() && !y.is_lowercase()) => {}
        _ => {
            errors.err_span(span, "Descriptions must begin with a lowercase letter");
        }
    }
}

#[test]
fn test_initialisms() {
    use proc_macro2::TokenStream;
    use quote::ToTokens;
    use std::panic::Location;

    #[track_caller]
    fn check(s: &str, should_succeed: bool) {
        let errors = Errors::default();
        check_option_description(&errors, s, Span::call_site());

        let description_accepted = {
            let mut stream = TokenStream::new();
            errors.to_tokens(&mut stream);
            stream.is_empty()
        };

        assert!(
            description_accepted == should_succeed,
            "Assertion at {} failed",
            Location::caller(),
        );
    }

    check("Descriptions can't begin with an uppercase letter", false);
    check("descriptions must begin with a lowercase letter unless it's an initialism", true);
    check("HTTP is OK", true);
    check("I2C is OK", true);
    check("A sentence starting with a single-letter uppercase letter is bad even though it looks like an initialism", false);
    check("a sentence starting with a lowercase letter is good", true);
    check("非ラテン文字は常に受け入れられるべきです", true);

    // NOTE: Not so clear what should be done with this one, but I don't think anyone will ever
    // want to use I as the first word of a description anyway
    check(
        "I don't think 'I' should be accepted even though it's always grammatically expected to be
uppercase, like an initialism",
        false,
    );
}

#[test]
fn test_check_enum_type_attrs_span_by_value() {
    use proc_macro2::TokenStream;
    use quote::ToTokens;

    #[track_caller]
    fn produces_error(type_attrs: &TypeAttrs) -> bool {
        let errors = Errors::default();
        // `Span` is `Copy`; the function takes it by value. Passing a fresh
        // `call_site()` span directly would not compile if the signature
        // regressed back to `&Span`.
        check_enum_type_attrs(&errors, type_attrs, Span::call_site());

        let mut stream = TokenStream::new();
        errors.to_tokens(&mut stream);
        !stream.is_empty()
    }

    // An enum without `#[argy(subcommand)]` must report an error.
    assert!(produces_error(&TypeAttrs::default()));

    // An enum declaring `is_subcommand` must not report an error.
    let ok = TypeAttrs {
        is_subcommand: Some(syn::Ident::new("subcommand", Span::call_site())),
        ..Default::default()
    };
    assert!(!produces_error(&ok));
}

fn parse_attr_single_string(
    errors: &Errors,
    m: &syn::MetaNameValue,
    name: &str,
    slot: &mut Option<syn::LitStr>,
) {
    if let Some(first) = slot {
        errors.duplicate_attrs(name, first, m);
    } else if let Some(lit_str) = errors.expect_lit_str(&m.value) {
        *slot = Some(lit_str.clone());
    }
}

fn parse_attr_multi_string(errors: &Errors, m: &syn::MetaNameValue, list: &mut Vec<syn::LitStr>) {
    if let Some(lit_str) = errors.expect_lit_str(&m.value) {
        list.push(lit_str.clone());
    }
}

/// Parse `requires = "name"` (single form) or `requires = ["a", "b"]` (list
/// form), pushing each referenced option long name onto `list`.
fn parse_attr_requires(errors: &Errors, m: &syn::MetaNameValue, list: &mut Vec<syn::LitStr>) {
    match &m.value {
        syn::Expr::Array(arr) => {
            for elem in &arr.elems {
                match elem {
                    syn::Expr::Lit(el) if matches!(el.lit, syn::Lit::Str(_)) => {
                        if let syn::Lit::Str(s) = &el.lit {
                            list.push(s.clone());
                        }
                    }
                    _ => errors.err(
                        elem,
                        "`requires` list entries must be string literals naming options",
                    ),
                }
            }
        }
        _ => parse_attr_multi_string(errors, m, list),
    }
}

fn parse_attr_doc(errors: &Errors, attr: &syn::Attribute, slot: &mut Option<Description>) {
    let Some(nv) = errors.expect_meta_name_value(&attr.meta) else {
        return;
    };

    // Don't replace an existing explicit description.
    if slot.as_ref().is_some_and(|d| d.explicit) {
        return;
    }

    if let Some(lit_str) = errors.expect_lit_str(&nv.value) {
        let lit_str = if let Some(previous) = slot {
            let previous = &previous.content;
            let previous_span = previous.span();
            syn::LitStr::new(&(previous.value() + &unescape_doc(&lit_str.value())), previous_span)
        } else {
            syn::LitStr::new(&unescape_doc(&lit_str.value()), lit_str.span())
        };
        *slot = Some(Description { explicit: false, content: lit_str });
    }
}

/// Replaces escape sequences in doc-comments with the characters they represent.
///
/// Rustdoc understands `CommonMark` escape sequences consisting of a backslash followed by an ASCII
/// punctuation character. Any other backslash is treated as a literal backslash.
fn unescape_doc(s: &str) -> String {
    let mut result = String::with_capacity(s.len());

    let mut characters = s.chars().peekable();
    while let Some(mut character) = characters.next() {
        if character == '\\' {
            if let Some(next_character) = characters.peek() {
                if next_character.is_ascii_punctuation() {
                    character = *next_character;
                    characters.next();
                }
            }
        }

        // Braces must be escaped as this string will be used as a format string
        if character == '{' || character == '}' {
            result.push(character);
        }

        result.push(character);
    }

    result
}

fn parse_attr_description(errors: &Errors, m: &syn::MetaNameValue, slot: &mut Option<Description>) {
    let Some(lit_str) = errors.expect_lit_str(&m.value) else {
        return;
    };

    // Don't allow multiple explicit (non doc-comment) descriptions
    if let Some(description) = slot {
        if description.explicit {
            errors.duplicate_attrs("description", &description.content, lit_str);
        }
    }

    *slot = Some(Description { explicit: true, content: lit_str.clone() });
}

/// Checks that a `#![derive(FromArgs)]` enum has an `#[argy(subcommand)]`
/// attribute and that it does not have any other type-level `#[argy(...)]` attributes.
pub fn check_enum_type_attrs(errors: &Errors, type_attrs: &TypeAttrs, type_span: Span) {
    let TypeAttrs {
        is_subcommand,
        repository,
        homepage,
        author,
        name,
        short,
        description,
        examples,
        notes,
        error_codes,
        help_triggers,
        version_triggers,
        usage,
        aliases,
        hidden: _,
    } = type_attrs;

    // Ensure that `#[argy(subcommand)]` is present.
    if is_subcommand.is_none() {
        errors.err_span(
            type_span,
            concat!(
                "`#![derive(FromArgs)]` on `enum`s can only be used to enumerate subcommands.\n",
                "To enumerate subcommands, add `#[argy(subcommand)]` to the `enum` declaration.\n",
                "To declare a choice `enum` instead, use `#![derive(FromArgValue)]`."
            ),
        );
    }

    // Error on all other type-level attributes.
    if let Some(repository) = repository {
        err_unused_enum_attr(errors, repository);
    }
    if let Some(homepage) = homepage {
        err_unused_enum_attr(errors, homepage);
    }
    if let Some(author) = author {
        err_unused_enum_attr(errors, author);
    }
    if let Some(name) = name {
        err_unused_enum_attr(errors, name);
    }
    if let Some(short) = short {
        err_unused_enum_attr(errors, short);
    }
    if let Some(description) = description {
        if description.explicit {
            err_unused_enum_attr(errors, &description.content);
        }
    }
    if let Some(example) = examples.first() {
        err_unused_enum_attr(errors, example);
    }
    if let Some(note) = notes.first() {
        err_unused_enum_attr(errors, note);
    }
    if let Some(err_code) = error_codes.first() {
        err_unused_enum_attr(errors, &err_code.0);
    }
    if let Some(triggers) = help_triggers {
        if let Some(trigger) = triggers.first() {
            err_unused_enum_attr(errors, trigger);
        }
    }
    if let Some(triggers) = version_triggers {
        if let Some(trigger) = triggers.first() {
            err_unused_enum_attr(errors, trigger);
        }
    }
    if let Some(usage) = usage {
        err_unused_enum_attr(errors, usage);
    }
    if let Some(alias) = aliases.first() {
        err_unused_enum_attr(errors, alias);
    }
}

fn err_unused_enum_attr(errors: &Errors, location: &impl syn::spanned::Spanned) {
    errors.err(
        location,
        concat!(
            "Unused `argy` attribute on `#![derive(FromArgs)]` enum. ",
            "Such `enum`s can only be used to dispatch to subcommands, ",
            "and should only contain the #[argy(subcommand)] attribute.",
        ),
    );
}

#[cfg(test)]
#[allow(clippy::needless_raw_string_hashes)]
mod tests {
    use super::*;
    use crate::errors::error_messages;
    use quote::ToTokens;

    fn parse_field(src: &str) -> syn::Field {
        let input = format!("struct TestField {{ {src} }}");
        let di: syn::DeriveInput = syn::parse_str(&input).unwrap();
        let syn::Data::Struct(ds) = di.data else { panic!("not a struct") };
        let syn::Fields::Named(named) = ds.fields else { panic!("not named fields") };
        named.named.into_iter().next().unwrap()
    }

    fn field_attrs(src: &str) -> (FieldAttrs, Vec<String>) {
        let field = parse_field(src);
        let errors = Errors::default();
        let attrs = FieldAttrs::parse(&errors, &field);
        (attrs, error_messages(&errors))
    }

    fn parse_derive(src: &str) -> syn::DeriveInput {
        syn::parse_str(src).unwrap()
    }

    fn type_attrs(src: &str) -> (TypeAttrs, Vec<String>) {
        let di = parse_derive(src);
        let errors = Errors::default();
        let attrs = TypeAttrs::parse(&errors, &di);
        (attrs, error_messages(&errors))
    }

    fn variants(src: &str) -> Vec<syn::Variant> {
        let di = parse_derive(src);
        let syn::Data::Enum(de) = di.data else { panic!("not an enum") };
        de.variants.into_iter().collect()
    }

    fn has_error(msgs: &[String], needle: &str) {
        assert!(
            msgs.iter().any(|m| m.contains(needle)),
            "missing error containing {:?}; got {:?}",
            needle,
            msgs
        );
    }

    #[test]
    fn field_attr_parsing_populates_every_field() {
        let (attrs, msgs) = field_attrs(
            r#"#[doc = "doc desc"] #[argy(option, default = "42", description = "explicit desc", env = "MY_ENV", from_str_fn(parse_it), long = "custom", short = 'c', arg_name = "val", alias = "alias-one", conflicts_with = "other", requires = "required-one", value_delimiter = ',')] field: Option<u32>"#,
        );
        assert_eq!(msgs, Vec::<String>::new());
        let ft = attrs.field_type.unwrap();
        assert!(ft.kind == FieldKind::Option);
        assert_eq!(ft.ident.to_string(), "option");
        assert_eq!(attrs.default.unwrap().value(), "42");
        let desc = attrs.description.unwrap();
        assert!(desc.explicit);
        assert_eq!(desc.content.value(), "explicit desc");
        assert_eq!(attrs.env.unwrap().value(), "MY_ENV");
        assert_eq!(attrs.from_str_fn.unwrap().to_token_stream().to_string(), "parse_it");
        assert_eq!(attrs.long.unwrap().value(), "custom");
        assert_eq!(attrs.short.unwrap().value(), 'c');
        assert_eq!(attrs.arg_name.unwrap().value(), "val");
        assert_eq!(attrs.aliases.len(), 1);
        assert_eq!(attrs.aliases[0].value(), "alias-one");
        assert_eq!(attrs.conflicts_with.len(), 1);
        assert_eq!(attrs.conflicts_with[0].value(), "other");
        assert_eq!(attrs.requires.len(), 1);
        assert_eq!(attrs.requires[0].value(), "required-one");
        assert_eq!(attrs.value_delimiter.unwrap().value(), ',');
    }

    #[test]
    fn doc_attributes_join_and_keep_explicit_description() {
        let (attrs, msgs) =
            field_attrs(r#"#[doc = "hello"] #[doc = " world"] #[argy(option)] x: Option<String>"#);
        assert_eq!(msgs, Vec::<String>::new());
        let desc = attrs.description.unwrap();
        assert!(!desc.explicit);
        assert_eq!(desc.content.value(), "hello world");

        let (attrs, msgs) = field_attrs(
            r#"#[argy(option, description = "explicit")] #[doc = "ignored"] x: Option<String>"#,
        );
        assert_eq!(msgs, Vec::<String>::new());
        let desc = attrs.description.unwrap();
        assert!(desc.explicit);
        assert_eq!(desc.content.value(), "explicit");
    }

    #[test]
    fn duplicate_explicit_description_reports_error() {
        let (_, msgs) = field_attrs(
            r#"#[argy(option, description = "first", description = "second")] x: Option<String>"#,
        );
        has_error(&msgs, "Duplicate description attribute");
        has_error(&msgs, "First description attribute here");
    }

    #[test]
    fn optional_value_and_default_missing_value_validation() {
        let (_, msgs) = field_attrs(r#"#[argy(option)] x: Option<String>"#);
        assert_eq!(msgs, Vec::<String>::new());

        let (_, msgs) = field_attrs(
            r#"#[argy(option, optional_value, default_missing_value = "d")] x: Option<String>"#,
        );
        assert_eq!(msgs, Vec::<String>::new());

        let (_, msgs) = field_attrs(r#"#[argy(option, optional_value)] x: Option<String>"#);
        has_error(&msgs, "`optional_value` requires a `default_missing_value`");

        let (_, msgs) =
            field_attrs(r#"#[argy(option, default_missing_value = "d")] x: Option<String>"#);
        has_error(&msgs, "`default_missing_value` requires `optional_value`");

        let (_, msgs) =
            field_attrs(r#"#[argy(switch, optional_value, default_missing_value = "d")] sw: bool"#);
        has_error(&msgs, "`optional_value` may only be specified on `#[argy(option)]`");
    }

    #[test]
    fn alias_validation_for_options_and_other_kinds() {
        let (_, msgs) = field_attrs(r#"#[argy(option, alias = "alias-one")] x: Option<String>"#);
        assert_eq!(msgs, Vec::<String>::new());

        let (_, msgs) = field_attrs(r#"#[argy(option, alias = "Bad")] x: Option<String>"#);
        has_error(&msgs, "Long names may only contain lowercase letters, digits, and dashes");

        let (_, msgs) = field_attrs(r#"#[argy(positional, alias = "alias-one")] p: String"#);
        has_error(&msgs, "`alias` may only be specified on `#[argy(option)]`");
    }

    #[test]
    fn greedy_and_last_validation() {
        let (_, msgs) = field_attrs(r#"#[argy(positional, greedy)] g: Vec<String>"#);
        assert_eq!(msgs, Vec::<String>::new());

        let (_, msgs) = field_attrs(r#"#[argy(option, greedy)] g: Option<String>"#);
        has_error(&msgs, "`greedy` may only be specified on `#[argy(positional)]`");

        let (_, msgs) = field_attrs(r#"#[argy(positional, last)] l: Vec<String>"#);
        assert_eq!(msgs, Vec::<String>::new());

        let (_, msgs) = field_attrs(r#"#[argy(option, last)] l: Option<String>"#);
        has_error(&msgs, "`last` may only be specified on `#[argy(positional)]`");
    }

    #[test]
    fn required_validation_requires_greedy_positional() {
        let (_, msgs) = field_attrs(r#"#[argy(positional, greedy, required)] r: Vec<String>"#);
        assert_eq!(msgs, Vec::<String>::new());

        let (_, msgs) = field_attrs(r#"#[argy(option, required)] r: Option<String>"#);
        has_error(&msgs, "`required` may only be specified on `#[argy(positional, greedy)]`");

        let (_, msgs) = field_attrs(r#"#[argy(positional, required)] r: String"#);
        has_error(&msgs, "`required` may only be specified on `#[argy(positional, greedy)]`");
    }

    #[test]
    fn flatten_validation_reports_combinations() {
        let (attrs, msgs) = field_attrs(r#"#[argy(flatten)] nested: Nested"#);
        assert_eq!(msgs, Vec::<String>::new());
        assert!(attrs.flatten);

        let (_, msgs) = field_attrs(
            r#"#[argy(flatten, option, alias = "a", conflicts_with = "c", requires = "r")] f: Nested"#,
        );
        assert!(msgs.len() == 1, "unexpected errors: {:?}", msgs);
        assert!(msgs[0].contains("a field kind (`option`/`switch`/`subcommand`/`positional`)"));
        assert!(msgs[0].contains("`alias`"));
        assert!(msgs[0].contains("`conflicts_with`"));
        assert!(msgs[0].contains("`requires`"));
    }

    #[test]
    fn global_conflicts_requires_env_and_delimiter_validation() {
        let (_, msgs) = field_attrs(r#"#[argy(option, global)] g: Option<String>"#);
        assert_eq!(msgs, Vec::<String>::new());
        let (_, msgs) = field_attrs(r#"#[argy(positional, global)] g: String"#);
        has_error(
            &msgs,
            "`global` may only be specified on `#[argy(option)]` or `#[argy(switch)]`",
        );

        let (_, msgs) =
            field_attrs(r#"#[argy(option, conflicts_with = "other")] c: Option<String>"#);
        assert_eq!(msgs, Vec::<String>::new());
        let (_, msgs) = field_attrs(r#"#[argy(positional, conflicts_with = "other")] c: String"#);
        has_error(&msgs, "`conflicts_with` may only be specified on `#[argy(option)]`");

        let (_, msgs) = field_attrs(r#"#[argy(option, requires = "other")] r: Option<String>"#);
        assert_eq!(msgs, Vec::<String>::new());
        let (_, msgs) = field_attrs(r#"#[argy(positional, requires = "other")] r: String"#);
        has_error(&msgs, "`requires` may only be specified on `#[argy(option)]`");

        let (_, msgs) = field_attrs(r#"#[argy(option, value_delimiter = ',')] v: Vec<String>"#);
        assert_eq!(msgs, Vec::<String>::new());
        let (_, msgs) = field_attrs(r#"#[argy(switch, value_delimiter = ',')] v: bool"#);
        has_error(&msgs, "`value_delimiter` may only be specified on `#[argy(option)]` fields");

        let (_, msgs) = field_attrs(r#"#[argy(option, env = "FOO")] e: Option<String>"#);
        assert_eq!(msgs, Vec::<String>::new());
        let (_, msgs) = field_attrs(r#"#[argy(positional, env = "FOO")] e: String"#);
        has_error(&msgs, "`env` may only be specified on `#[argy(option)]`");
    }

    #[test]
    fn short_names_must_be_ascii_and_unique() {
        let (attrs, msgs) = field_attrs(r#"#[argy(option, short = 'x')] x: Option<String>"#);
        assert_eq!(msgs, Vec::<String>::new());
        assert_eq!(attrs.short.unwrap().value(), 'x');

        let (_, msgs) = field_attrs(r#"#[argy(option, short = 'é')] x: Option<String>"#);
        has_error(&msgs, "Short names must be ASCII");

        let (_, msgs) =
            field_attrs(r#"#[argy(option, short = 'a', short = 'b')] x: Option<String>"#);
        has_error(&msgs, "Duplicate short attribute");
    }

    #[test]
    fn requires_supports_scalar_and_list_forms() {
        let (attrs, msgs) =
            field_attrs(r#"#[argy(option, requires = ["a", "b"])] r: Option<String>"#);
        assert_eq!(msgs, Vec::<String>::new());
        assert_eq!(attrs.requires.len(), 2);
        assert_eq!(attrs.requires[0].value(), "a");
        assert_eq!(attrs.requires[1].value(), "b");

        let (attrs, msgs) = field_attrs(r#"#[argy(option, requires = [1])] r: Option<String>"#);
        assert!(attrs.requires.is_empty());
        has_error(&msgs, "`requires` list entries must be string literals naming options");
    }

    #[test]
    fn long_name_rules() {
        for valid in ["a", "abc", "a-b", "a1", "9"] {
            let errors = Errors::default();
            check_long_name(&errors, &syn::LitStr::new(valid, Span::call_site()), valid);
            assert_eq!(error_messages(&errors), Vec::<String>::new(), "valid name {valid}");
        }
        for (invalid, needle) in [
            ("é", "Long names must be ASCII"),
            ("Bad", "Long names may only contain lowercase letters, digits, and dashes"),
            ("a_b", "Long names may only contain lowercase letters, digits, and dashes"),
        ] {
            let errors = Errors::default();
            check_long_name(&errors, &syn::LitStr::new(invalid, Span::call_site()), invalid);
            has_error(&error_messages(&errors), needle);
        }
    }

    #[test]
    fn attribute_predicates_and_meta_parsing() {
        let field = parse_field(r#"#[doc = "d"] #[argy(option)] x: Option<String>"#);
        let doc_attr = &field.attrs[0];
        let argy_attr = &field.attrs[1];
        assert!(is_doc_attr(doc_attr));
        assert!(!is_doc_attr(argy_attr));
        assert!(is_argy_attr(argy_attr));
        assert!(!is_argy_attr(doc_attr));
        assert!(is_matching_attr("doc", doc_attr));
        assert!(!is_matching_attr("argy", doc_attr));
        assert!(is_matching_attr("argy", argy_attr));
        assert!(has_argy_attrs(&field.attrs));
        assert!(!has_argy_attrs(&field.attrs[..1]));
        assert!(!has_argy_attrs(&[]));

        let field_multi = parse_field(r#"#[argy::foo] __x: u8"#);
        assert!(!is_matching_attr("argy", &field_multi.attrs[0]));

        let errors = Errors::default();
        let metas: Vec<_> =
            argy_attr_to_meta_list(&errors, argy_attr).unwrap().into_iter().collect();
        assert_eq!(metas.len(), 1);
        assert!(metas[0].path().is_ident("option"));
        assert_eq!(error_messages(&errors), Vec::<String>::new());

        let none = argy_attr_to_meta_list(&errors, doc_attr);
        assert!(none.is_none());
        assert_eq!(error_messages(&errors), Vec::<String>::new());

        let bare = parse_field(r#"#[argy] __x: u8"#);
        let errors = Errors::default();
        assert!(argy_attr_to_meta_list(&errors, &bare.attrs[0]).is_none());
        has_error(&error_messages(&errors), "Expected list attribute, found path attribute");
    }

    #[test]
    fn unescape_doc_handles_punctuation_braces_and_literal_backslashes() {
        assert_eq!(unescape_doc("plain"), "plain");
        assert_eq!(unescape_doc(r"a\*b"), "a*b");
        assert_eq!(unescape_doc(r"a\nb"), r"a\nb");
        assert_eq!(unescape_doc(r"a{b}"), "a{{b}}");
        assert_eq!(unescape_doc(r"a}b"), "a}}b");
        assert_eq!(unescape_doc(r"a\"), r"a\");
    }

    #[test]
    fn type_attr_parsing_populates_every_field() {
        let (attrs, msgs) = type_attrs(
            r#"#[argy(subcommand, repository, homepage, author, name = "custom-name", short = 'c', description = "explicit type", example = "ex1", note = "note1", error_code(2, "bad usage"), help_triggers("h1", "h2"), version_triggers("v1", "v2"), usage = "custom usage", alias = "alias1", hidden)] enum Cmd {}"#,
        );
        assert_eq!(msgs, Vec::<String>::new());
        assert!(attrs.is_subcommand.is_some());
        assert!(attrs.repository.is_some());
        assert!(attrs.homepage.is_some());
        assert!(attrs.author.is_some());
        assert_eq!(attrs.name.unwrap().value(), "custom-name");
        assert_eq!(attrs.short.unwrap().value(), 'c');
        let desc = attrs.description.unwrap();
        assert!(desc.explicit);
        assert_eq!(desc.content.value(), "explicit type");
        assert_eq!(attrs.examples.len(), 1);
        assert_eq!(attrs.examples[0].value(), "ex1");
        assert_eq!(attrs.notes.len(), 1);
        assert_eq!(attrs.notes[0].value(), "note1");
        assert_eq!(attrs.error_codes.len(), 1);
        assert_eq!(attrs.error_codes[0].0.base10_digits(), "2");
        assert_eq!(attrs.error_codes[0].1.value(), "bad usage");
        let ht = attrs.help_triggers.unwrap();
        assert_eq!(ht.iter().map(syn::LitStr::value).collect::<Vec<_>>(), vec!["h1", "h2"]);
        let vt = attrs.version_triggers.unwrap();
        assert_eq!(vt.iter().map(syn::LitStr::value).collect::<Vec<_>>(), vec!["v1", "v2"]);
        assert_eq!(attrs.usage.unwrap().value(), "custom usage");
        assert_eq!(attrs.aliases.len(), 1);
        assert_eq!(attrs.aliases[0].value(), "alias1");
        assert!(attrs.hidden);
    }

    #[test]
    fn type_name_validation_and_short_ascii() {
        let (_, msgs) = type_attrs(r#"#[argy(name = "ok")] struct Cmd;"#);
        assert_eq!(msgs, Vec::<String>::new());
        let (_, msgs) = type_attrs(r#"#[argy(name = "help")] struct Cmd;"#);
        has_error(&msgs, "Custom `help` commands are not supported.");
        let (_, msgs) = type_attrs(r#"#[argy(short = 'é')] struct Cmd;"#);
        has_error(&msgs, "Short names must be ASCII");
    }

    #[test]
    fn error_code_range_and_duplicate_checks() {
        let (_, msgs) = type_attrs(r#"#[argy(error_code(2147483647, "max"))] struct Cmd;"#);
        assert_eq!(msgs, Vec::<String>::new());

        let (_, msgs) = type_attrs(r#"#[argy(error_code(2147483648, "over"))] struct Cmd;"#);
        assert!(msgs.len() == 1, "unexpected errors: {:?}", msgs);
        assert!(msgs[0].contains("Error code out of range for `i32`"));

        let (_, msgs) =
            type_attrs(r#"#[argy(error_code(2, "first"), error_code(2, "second"))] struct Cmd;"#);
        assert!(msgs.len() == 2, "unexpected errors: {:?}", msgs);
        assert!(msgs[0].contains("Duplicate error code 2"));
        assert!(msgs[1].contains("Error code 2 previously defined here"));
    }

    #[test]
    fn variant_attrs_parse_dynamic_and_reject_other_attrs() {
        let vs = variants(
            r#"enum E { #[argy(dynamic)] Dyn(D), #[argy(name = "bad")] Bad(B), V(#[argy(option)] String) }"#,
        );
        let errors = Errors::default();
        let dyn_attrs = VariantAttrs::parse(&errors, &vs[0]);
        assert!(dyn_attrs.is_dynamic.is_some());
        assert_eq!(error_messages(&errors), Vec::<String>::new());

        let errors = Errors::default();
        let bad_attrs = VariantAttrs::parse(&errors, &vs[1]);
        assert!(bad_attrs.is_dynamic.is_none());
        has_error(&error_messages(&errors), "Invalid variant-level `argy` attribute");

        let errors = Errors::default();
        let field_attrs = VariantAttrs::parse(&errors, &vs[2]);
        assert!(field_attrs.is_dynamic.is_none());
        has_error(
            &error_messages(&errors),
            "Unused `argy` attribute on `#![derive(FromArgs)]` enum",
        );
    }

    #[test]
    fn choice_variant_attrs_parse_name_alias_and_reject_other() {
        let vs = variants(
            r#"enum E { #[argy(name = "custom", alias = "a1")] Good, #[argy(bogus)] Bad }"#,
        );
        let errors = Errors::default();
        let good = ChoiceVariantAttrs::parse(&errors, &vs[0]);
        assert_eq!(good.name_override.unwrap().value(), "custom");
        assert_eq!(good.aliases.len(), 1);
        assert_eq!(good.aliases[0].value(), "a1");
        assert_eq!(error_messages(&errors), Vec::<String>::new());

        let errors = Errors::default();
        let bad = ChoiceVariantAttrs::parse(&errors, &vs[1]);
        assert!(bad.name_override.is_none());
        assert!(bad.aliases.is_empty());
        has_error(&error_messages(&errors), "Invalid variant-level `argy` attribute");
    }

    #[test]
    fn value_case_separator_and_from_str() {
        assert_eq!(ValueCase::Kebab.separator(), "-");
        assert_eq!(ValueCase::Snake.separator(), "_");
        assert_eq!(ValueCase::from_str("kebab_case"), Some(ValueCase::Kebab));
        assert_eq!(ValueCase::from_str("snake_case"), Some(ValueCase::Snake));
        assert_eq!(ValueCase::from_str("other"), None);
    }

    #[test]
    fn parse_value_enum_rename_all_handles_values_and_default() {
        let snake = parse_derive(r#"#[argy(rename_all = "snake_case")] enum E { FooBar }"#);
        let errors = Errors::default();
        assert_eq!(parse_value_enum_rename_all(&errors, &snake), ValueCase::Snake);
        assert_eq!(error_messages(&errors), Vec::<String>::new());

        let kebab = parse_derive(r#"#[argy(rename_all = "kebab_case")] enum E { FooBar }"#);
        let errors = Errors::default();
        assert_eq!(parse_value_enum_rename_all(&errors, &kebab), ValueCase::Kebab);

        let default = parse_derive(r#"enum E { FooBar }"#);
        let errors = Errors::default();
        assert_eq!(parse_value_enum_rename_all(&errors, &default), ValueCase::Kebab);

        let invalid = parse_derive(r#"#[argy(rename_all = "bad")] enum E { FooBar }"#);
        let errors = Errors::default();
        assert_eq!(parse_value_enum_rename_all(&errors, &invalid), ValueCase::Kebab);
        has_error(
            &error_messages(&errors),
            "`rename_all` must be one of `snake_case` or `kebab_case`",
        );
    }

    #[test]
    fn check_enum_type_attrs_reports_unused_attributes() {
        let errors = Errors::default();
        let ta = TypeAttrs {
            is_subcommand: Some(syn::Ident::new("subcommand", Span::call_site())),
            repository: Some(syn::Ident::new("repository", Span::call_site())),
            ..TypeAttrs::default()
        };
        check_enum_type_attrs(&errors, &ta, Span::call_site());
        let msgs = error_messages(&errors);
        assert!(msgs.len() == 1, "unexpected errors: {:?}", msgs);
        assert!(msgs[0].contains("Unused `argy` attribute on `#![derive(FromArgs)]` enum"));
    }
}
