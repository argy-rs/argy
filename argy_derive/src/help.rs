// Copyright (c) 2020 Google LLC All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

use std::fmt::Write;
use {
    crate::{
        errors::Errors,
        parse_attrs::{Description, FieldKind, TypeAttrs},
        ty_is_option_bool, Optionality, StructField,
    },
    argy_shared::{DESCRIPTION_PADDING, INDENT},
    proc_macro2::{Span, TokenStream},
    quote::quote,
};

const SECTION_SEPARATOR: &str = "\n\n";

/// The column at which a description should start so that a name of
/// `max_name_len` characters is followed by a [`DESCRIPTION_PADDING`]-space
/// separator, matching the longest name in the group.
fn indent_for(max_name_len: usize) -> usize {
    max_name_len + INDENT.chars().count() + DESCRIPTION_PADDING
}

/// Returns a `TokenStream` generating a `String` help message.
///
/// Note: `fields` entries with `is_subcommand.is_some()` will be ignored
#[allow(clippy::too_many_lines)] // Help assembly is one cohesive routine; splitting would harm readability.
#[allow(clippy::literal_string_with_formatting_args)] // `{metadata}` is a deliberate runtime `format!` placeholder.
#[allow(clippy::needless_pass_by_value)] // Signature matches lib.rs callers that pass the ident by value.
pub fn help(
    errors: &Errors,
    cmd_name_str_array_ident: syn::Ident,
    ty_attrs: &TypeAttrs,
    fields: &[StructField<'_>],
    flatten_fields: &[StructField<'_>],
    subcommand: Option<&StructField<'_>>,
    help_triggers: &[String],
) -> TokenStream {
    let mut format_lit = "Usage: {command_name}".to_string();

    let positional = fields.iter().filter(|f| {
        f.kind == FieldKind::Positional && f.attrs.greedy.is_none() && !f.attrs.hidden_help
    });
    let has_positional = positional.clone().next().is_some();
    let has_plain_positional = positional.clone().any(|f| !f.attrs.last);
    let options = fields.iter().filter(|f| f.long_name.is_some() && !f.attrs.hidden_help);

    if let Some(usage) = &ty_attrs.usage {
        format_lit.push(' ');
        format_lit.push_str(&usage.value());
    } else {
        let has_explicit_usage = std::iter::empty()
            .chain(positional.clone())
            .chain(options.clone())
            .any(|p| p.attrs.usage);
        let positional = positional.clone().filter(|p| !has_explicit_usage || p.attrs.usage);
        let options = options.clone().filter(|p| !has_explicit_usage || p.attrs.usage);

        for option in options.clone() {
            format_lit.push(' ');
            option_usage(&mut format_lit, option);
        }

        if has_plain_positional && subcommand.is_none() {
            format_lit.push_str(" [--]");
        }

        for arg in positional.clone() {
            format_lit.push(' ');
            positional_usage(&mut format_lit, arg);
        }

        let remain = fields.iter().filter(|f| {
            f.kind == FieldKind::Positional && f.attrs.greedy.is_some() && !f.attrs.hidden_help
        });
        for arg in remain {
            format_lit.push(' ');
            positional_usage(&mut format_lit, arg);
        }

        if let Some(subcommand) = subcommand {
            format_lit.push(' ');
            if !subcommand.optionality.is_required() {
                format_lit.push('[');
            }
            format_lit.push_str("<command>");
            if !subcommand.optionality.is_required() {
                format_lit.push(']');
            }
            format_lit.push_str(" [<args>]");
        }
    }

    format_lit.push_str(SECTION_SEPARATOR);

    let description = require_description(errors, Span::call_site(), &ty_attrs.description, "type");
    format_lit.push_str(&description);

    // Render `repository`/`homepage` from Cargo.toml metadata into help when the
    // corresponding `#[argy(...)]` attribute is present. The `{metadata}`
    // placeholder is filled at runtime with the non-empty `CARGO_PKG_*` values.
    format_lit.push_str("{metadata}");

    if has_positional {
        format_lit.push_str(SECTION_SEPARATOR);
        format_lit.push_str("Positional Arguments:");
        let positional_indent = indent_for(
            positional.clone().map(|p| p.positional_arg_name().chars().count()).max().unwrap_or(0),
        );
        for arg in positional {
            positional_description(&mut format_lit, arg, positional_indent);
        }
    }

    format_lit.push_str(SECTION_SEPARATOR);
    format_lit.push_str("Options:");
    let option_indent = indent_for(
        options
            .clone()
            .map(|o| {
                let long = o.long_name.as_ref().expect("missing long name for option");
                option_name(o.attrs.short.as_ref().map(syn::LitChar::value), long).chars().count()
            })
            .chain(std::iter::once(help_triggers.join(", ").chars().count()))
            .max()
            .unwrap_or(0),
    );
    for option in options {
        option_description(errors, &mut format_lit, option, option_indent);
    }
    option_description_format(
        &mut format_lit,
        None,
        &help_triggers.join(", "),
        "display usage information",
        option_indent,
    );
    // Render flattened (`#[argy(flatten)]`) fields' options inline at parent scope.
    let (flattened_calculation, flattened_format_arg) = if flatten_fields.is_empty() {
        (TokenStream::new(), TokenStream::new())
    } else {
        format_lit.push_str("{flattened}");
        let fragments = flatten_fields.iter().map(|f| {
            let ty = f.ty_without_wrapper;
            quote! { <#ty as argy::FlattenFromArgs>::flatten_help_fragment() }
        });
        (
            quote! {
                let __flattened = [#( #fragments ),*].concat();
            },
            quote! { , flattened = __flattened },
        )
    };

    let subcommand_calculation: TokenStream;
    let subcommand_format_arg: TokenStream;
    if let Some(subcommand) = subcommand {
        format_lit.push_str(SECTION_SEPARATOR);
        format_lit.push_str("Commands:{subcommands}");
        let subcommand_ty = subcommand.ty_without_wrapper;
        subcommand_format_arg = quote! { , subcommands = subcommands };
        subcommand_calculation = quote! {
            let subcommands = argy::print_subcommands(
                <#subcommand_ty as argy::SubCommands>::COMMANDS,
                <#subcommand_ty as argy::SubCommands>::dynamic_commands(),
            );
        };
    } else {
        subcommand_calculation = TokenStream::new();
        subcommand_format_arg = TokenStream::new();
    }

    lits_section(&mut format_lit, "Examples:", &ty_attrs.examples);

    lits_section(&mut format_lit, "Notes:", &ty_attrs.notes);

    if !ty_attrs.error_codes.is_empty() {
        format_lit.push_str(SECTION_SEPARATOR);
        format_lit.push_str("Error codes:");
        for (code, text) in &ty_attrs.error_codes {
            format_lit.push('\n');
            format_lit.push_str(INDENT);
            write!(format_lit, "{} {}", code, text.value()).unwrap();
        }
    }

    format_lit.push('\n');

    // Build runtime statements that fill `{metadata}` from `CARGO_PKG_REPOSITORY`
    // and `CARGO_PKG_HOMEPAGE`, but only for the attributes that are present and
    // only when the corresponding Cargo.toml field is non-empty.
    let mut metadata_stmts = Vec::new();
    for (present, env, label) in [
        (ty_attrs.repository.is_some(), "CARGO_PKG_REPOSITORY", "Repository:"),
        (ty_attrs.homepage.is_some(), "CARGO_PKG_HOMEPAGE", "Homepage:"),
        (ty_attrs.author.is_some(), "CARGO_PKG_AUTHORS", "Author:"),
    ] {
        if present {
            metadata_stmts.push(quote! {
                if let Some(v) = ::core::option_env!(#env) {
                    if !v.is_empty() {
                        if __first_metadata {
                            s.push_str("\n\n");
                            __first_metadata = false;
                        } else {
                            s.push('\n');
                        }
                        s.push_str(#label);
                        s.push(' ');
                        s.push_str(v);
                    }
                }
            });
        }
    }

    let metadata = quote! {
        let __metadata = {
            let mut s = ::std::string::String::new();
            let mut __first_metadata = true;
            #(#metadata_stmts)*
            s
        };
    };

    quote! { {
        #subcommand_calculation
        #flattened_calculation
        #metadata
        format!(#format_lit, metadata = __metadata, command_name = #cmd_name_str_array_ident.join(" ") #flattened_format_arg #subcommand_format_arg)
    } }
}

/// A section composed of exactly just the literals provided to the program.
fn lits_section(out: &mut String, heading: &str, lits: &[syn::LitStr]) {
    if !lits.is_empty() {
        out.push_str(SECTION_SEPARATOR);
        out.push_str(heading);
        for lit in lits {
            let value = lit.value();
            for line in value.split('\n') {
                out.push('\n');
                out.push_str(INDENT);
                out.push_str(line);
            }
        }
    }
}

/// Add positional arguments like `[<foo>...]` to a help format string.
/// A `last` positional is rendered like `[-- <foo>...]` (clap `last` parity).
fn positional_usage(out: &mut String, field: &StructField<'_>) {
    let required =
        field.optionality.is_required() || (field.attrs.greedy.is_some() && field.attrs.required);
    if !required {
        out.push('[');
    }
    if field.attrs.last {
        out.push_str("-- ");
    }
    if field.attrs.greedy.is_none() {
        out.push('<');
    }
    let name = field.positional_arg_name();
    out.push_str(&name);
    if matches!(field.optionality, Optionality::Repeating | Optionality::DefaultedRepeating(_)) {
        out.push_str("...");
    }
    if field.attrs.greedy.is_none() {
        out.push('>');
    }
    if !required {
        out.push(']');
    }
}

/// Add options like `[-f <foo>]` to a help format string.
/// This function must only be called on options (things with `long_name.is_some()`)
fn option_usage(out: &mut String, field: &StructField<'_>) {
    // bookend with `[` and `]` if optional
    if !field.optionality.is_required() {
        out.push('[');
    }

    let long_name = field.long_name.as_ref().expect("missing long name for option");
    if let Some(short) = field.attrs.short.as_ref() {
        out.push('-');
        out.push(short.value());
    } else {
        out.push_str(long_name);
    }

    match field.kind {
        FieldKind::SubCommand | FieldKind::Positional | FieldKind::Flatten => unreachable!(), // don't have long_name
        FieldKind::Switch => {
            // An `Option<bool>` switch accepts an optional inline value,
            // so render it as `[--flag[=<bool>]]`.
            if ty_is_option_bool(&field.field.ty) {
                out.push_str("[=<bool>]");
            }
        }
        FieldKind::Option => {
            if field.attrs.optional_value {
                // An optional-value option accepts a bare occurrence or an
                // explicit value, so render the value part as `[=<name>]`.
                out.push_str("[=");
                if let Some(arg_name) = &field.attrs.arg_name {
                    out.push_str(&arg_name.value());
                } else {
                    out.push_str(long_name.trim_start_matches("--"));
                }
                out.push(']');
            } else {
                out.push_str(" <");
                if let Some(arg_name) = &field.attrs.arg_name {
                    out.push_str(&arg_name.value());
                } else {
                    out.push_str(long_name.trim_start_matches("--"));
                }
                if matches!(
                    field.optionality,
                    Optionality::Repeating | Optionality::DefaultedRepeating(_)
                ) {
                    out.push_str("...");
                }
                out.push('>');
            }
        }
    }

    if !field.optionality.is_required() {
        out.push(']');
    }
}

#[allow(clippy::ref_option)] // Signature shared with lib.rs and args_info.rs callers passing `&Option`.
pub fn require_description(
    errors: &Errors,
    err_span: Span,
    desc: &Option<Description>,
    kind: &str, // the thing being described ("type" or "field"),
) -> String {
    desc.as_ref().map_or_else(
        || {
            errors.err_span(
                err_span,
                &format!(
                    "#[derive(FromArgs)] {kind} with no description.
Add a doc comment or an `#[argy(description = \"...\")]` attribute."
                ),
            );
            String::new()
        },
        |d| d.content.value().trim().to_owned(),
    )
}

/// Describes a positional argument like this:
///  hello       positional argument description
fn positional_description(out: &mut String, field: &StructField<'_>, description_indent: usize) {
    let field_name = field.positional_arg_name();

    let description =
        field.attrs.description.as_ref().map_or_default(|d| d.content.value().trim().to_owned());
    positional_description_format(out, &field_name, &description, description_indent);
}

fn positional_description_format(
    out: &mut String,
    name: &str,
    description: &str,
    description_indent: usize,
) {
    let info =
        argy_shared::CommandInfo { name, description, short: &'\0', aliases: &[], hidden: false };
    argy_shared::write_description(out, &info, description_indent);
}

/// Describes an option like this:
///  -f, --force       force, ignore minor errors. This description
///                    is so long that it wraps to the next line.
fn option_description(
    errors: &Errors,
    out: &mut String,
    field: &StructField<'_>,
    description_indent: usize,
) {
    let short = field.attrs.short.as_ref().map(syn::LitChar::value);
    let long_with_leading_dashes = field.long_name.as_ref().expect("missing long name for option");
    let description =
        require_description(errors, field.name.span(), &field.attrs.description, "field");

    option_description_format(
        out,
        short,
        long_with_leading_dashes,
        &description,
        description_indent,
    );
}

/// Builds the displayed name for an option, e.g. `-f, --force` (short first)
/// or just `--force` when no short form exists.
fn option_name(short: Option<char>, long_with_leading_dashes: &str) -> String {
    let mut name = String::new();
    if let Some(short) = short {
        name.push('-');
        name.push(short);
        name.push_str(", ");
    }
    name.push_str(long_with_leading_dashes);
    name
}

fn option_description_format(
    out: &mut String,
    short: Option<char>,
    long_with_leading_dashes: &str,
    description: &str,
    description_indent: usize,
) {
    let name = option_name(short, long_with_leading_dashes);

    let info = argy_shared::CommandInfo {
        name: &name,
        description,
        short: &'\0',
        aliases: &[],
        hidden: false,
    };
    argy_shared::write_description(out, &info, description_indent);
}

/// Build a static help fragment (option and positional description lines) for a
/// flattened struct's fields, rendered inline at the parent command's scope.
/// Called at the flattened type's own derive site; recursive flattening is
/// handled by appending the nested fragments at runtime.
pub fn flatten_help_fragment(errors: &Errors, fields: &[StructField<'_>]) -> String {
    let mut out = String::new();
    let options: Vec<_> =
        fields.iter().filter(|f| f.long_name.is_some() && !f.attrs.hidden_help).collect();
    if !options.is_empty() {
        let option_indent = indent_for(
            options
                .iter()
                .map(|o| {
                    let long = o.long_name.as_ref().expect("missing long name for option");
                    option_name(o.attrs.short.as_ref().map(syn::LitChar::value), long)
                        .chars()
                        .count()
                })
                .max()
                .unwrap_or(0),
        );
        for option in options {
            option_description(errors, &mut out, option, option_indent);
        }
    }
    let positionals: Vec<_> =
        fields.iter().filter(|f| f.kind == FieldKind::Positional && !f.attrs.hidden_help).collect();
    if !positionals.is_empty() {
        let positional_indent = indent_for(
            positionals.iter().map(|p| p.positional_arg_name().chars().count()).max().unwrap_or(0),
        );
        for p in positionals {
            positional_description(&mut out, p, positional_indent);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        errors::Errors,
        get_help_triggers,
        parse_attrs::{Description, FieldAttrs},
        StructField,
    };
    use proc_macro2::{TokenStream, TokenTree};
    use quote::ToTokens;

    fn parse_field(src: &str) -> syn::Field {
        let input = format!("struct TestField {{ {src} }}");
        let di: syn::DeriveInput = syn::parse_str(&input).unwrap();
        let syn::Data::Struct(ds) = di.data else { panic!("not a struct") };
        let syn::Fields::Named(named) = ds.fields else { panic!("not named fields") };
        named.named.into_iter().next().unwrap()
    }

    fn build<'a>(errors: &Errors, fields: &'a [syn::Field]) -> Vec<StructField<'a>> {
        fields
            .iter()
            .filter_map(|f| StructField::new(errors, f, FieldAttrs::parse(errors, f)))
            .collect()
    }

    fn type_attrs(desc: &str) -> TypeAttrs {
        TypeAttrs {
            description: Some(Description {
                explicit: true,
                content: syn::LitStr::new(desc, Span::call_site()),
            }),
            ..TypeAttrs::default()
        }
    }

    fn error_tokens(errors: &Errors) -> TokenStream {
        let mut ts = TokenStream::new();
        errors.to_tokens(&mut ts);
        ts
    }

    fn find_usage_lit(ts: &TokenStream) -> Option<String> {
        fn walk(ts: &TokenStream, out: &mut Vec<String>) {
            for tt in ts.clone() {
                match tt {
                    TokenTree::Literal(lit) => {
                        if let Ok(s) = syn::parse_str::<syn::LitStr>(&lit.to_string()) {
                            out.push(s.value());
                        }
                    }
                    TokenTree::Group(group) => walk(&group.stream(), out),
                    _ => {}
                }
            }
        }
        let mut lits = Vec::new();
        walk(ts, &mut lits);
        lits.into_iter().find(|s| s.starts_with("Usage: "))
    }

    #[test]
    fn indent_for_adds_indent_and_padding() {
        assert_eq!(indent_for(5), 9);
        assert_eq!(indent_for(0), 4);
    }

    #[test]
    fn lits_section_renders_only_non_empty_lists() {
        let mut out = String::new();
        lits_section(&mut out, "Examples:", &[]);
        assert_eq!(out, "");

        let lits = [
            syn::LitStr::new("first", Span::call_site()),
            syn::LitStr::new("two\nlines", Span::call_site()),
        ];
        lits_section(&mut out, "Examples:", &lits);
        assert_eq!(out, "\n\nExamples:\n  first\n  two\n  lines");
    }

    #[test]
    fn positional_usage_covers_required_optional_greedy_and_last() {
        let errors = Errors::default();
        let raw = [
            parse_field(r#"#[doc = "a"] #[argy(positional)] a: String"#),
            parse_field(r#"#[doc = "b"] #[argy(positional)] b: Option<String>"#),
            parse_field(r#"#[doc = "c"] #[argy(positional, greedy, required)] c: Vec<String>"#),
            parse_field(r#"#[doc = "d"] #[argy(positional, last)] d: Vec<String>"#),
        ];
        let fields = build(&errors, &raw);
        assert!(error_tokens(&errors).is_empty());

        let mut required = String::new();
        positional_usage(&mut required, &fields[0]);
        assert_eq!(required, "<a>");

        let mut optional = String::new();
        positional_usage(&mut optional, &fields[1]);
        assert_eq!(optional, "[<b>]");

        let mut greedy_required = String::new();
        positional_usage(&mut greedy_required, &fields[2]);
        assert_eq!(greedy_required, "c...");

        let mut last = String::new();
        positional_usage(&mut last, &fields[3]);
        assert_eq!(last, "[-- <d...>]");

        // A greedy positional with repeating optionality but no `required`
        // flag is optional.
        let raw_opt_greedy =
            [parse_field(r#"#[doc = "g"] #[argy(positional, greedy)] g: Vec<String>"#)];
        let opt_greedy = build(&errors, &raw_opt_greedy);
        let mut out = String::new();
        positional_usage(&mut out, &opt_greedy[0]);
        assert_eq!(out, "[g...]");
    }

    #[test]
    fn option_usage_covers_required_optional_switch_and_value_forms() {
        let errors = Errors::default();
        let raw = [
            parse_field(r#"#[doc = "req"] #[argy(option, short = 'r')] req: String"#),
            parse_field(r#"#[doc = "opt"] #[argy(option)] opt: Option<String>"#),
            parse_field(r#"#[doc = "sw"] #[argy(switch)] sw: bool"#),
            parse_field(r#"#[doc = "osw"] #[argy(switch)] osw: Option<bool>"#),
            parse_field(
                r#"#[doc = "ov"] #[argy(option, optional_value, default_missing_value = "d")] ov: Option<String>"#,
            ),
            parse_field(
                r#"#[doc = "rep"] #[argy(option, value_delimiter = ',')] rep: Vec<String>"#,
            ),
        ];
        let fields = build(&errors, &raw);
        assert!(error_tokens(&errors).is_empty());

        let mut out = String::new();
        option_usage(&mut out, &fields[0]);
        assert_eq!(out, "-r <req>");

        let mut out = String::new();
        option_usage(&mut out, &fields[1]);
        assert_eq!(out, "[--opt <opt>]");

        let mut out = String::new();
        option_usage(&mut out, &fields[2]);
        assert_eq!(out, "[--sw]");

        let mut out = String::new();
        option_usage(&mut out, &fields[3]);
        assert_eq!(out, "[--osw[=<bool>]]");

        let mut out = String::new();
        option_usage(&mut out, &fields[4]);
        assert_eq!(out, "[--ov[=ov]]");

        let mut out = String::new();
        option_usage(&mut out, &fields[5]);
        assert_eq!(out, "[--rep <rep...>]");
    }

    #[test]
    fn require_description_trims_explicit_and_reports_missing() {
        let errors = Errors::default();
        let desc = Some(Description {
            explicit: true,
            content: syn::LitStr::new("  padded  ", Span::call_site()),
        });
        assert_eq!(require_description(&errors, Span::call_site(), &desc, "type"), "padded");
        assert!(error_tokens(&errors).is_empty());

        let errors = Errors::default();
        assert_eq!(require_description(&errors, Span::call_site(), &None, "field"), "");
        let tokens = error_tokens(&errors).to_string();
        assert!(tokens.contains("field with no description"), "tokens: {}", tokens);
    }

    #[test]
    fn description_formatters_render_name_and_description() {
        let errors = Errors::default();
        let raw = [
            parse_field(r#"#[doc = "pos desc"] #[argy(positional)] arg: String"#),
            parse_field(r#"#[doc = "force desc"] #[argy(option, short = 'f')] force: bool"#),
        ];
        let fields = build(&errors, &raw);
        assert!(error_tokens(&errors).is_empty());

        let mut out = String::new();
        positional_description(&mut out, &fields[0], 8);
        assert_eq!(out, "\n  arg   pos desc");

        let mut out = String::new();
        positional_description_format(&mut out, "x", "d", 6);
        assert_eq!(out, "\n  x   d");

        let mut out = String::new();
        option_description(&errors, &mut out, &fields[1], 16);
        assert_eq!(out, "\n  -f, --force   force desc");

        let mut out = String::new();
        option_description_format(&mut out, None, "--long", "desc", 10);
        assert_eq!(out, "\n  --long  desc");
    }

    #[test]
    fn option_name_combines_short_and_long() {
        assert_eq!(option_name(Some('f'), "--force"), "-f, --force");
        assert_eq!(option_name(None, "--force"), "--force");
    }

    #[test]
    fn help_renders_usage_sections_and_skips_hidden_fields() {
        let errors = Errors::default();
        let raw = [
            parse_field(r#"#[doc = "the name"] #[argy(positional)] name: String"#),
            parse_field(
                r#"#[doc = "force it"] #[argy(option, short = 'f')] force: Option<String>"#,
            ),
            parse_field(
                r#"#[doc = "hidden opt"] #[argy(option, hidden_help)] secret: Option<String>"#,
            ),
            parse_field(
                r#"#[doc = "hidden pos"] #[argy(positional, hidden_help)] hidden: Option<String>"#,
            ),
        ];
        let fields = build(&errors, &raw);
        assert!(error_tokens(&errors).is_empty());
        let ta = type_attrs("Help description");
        let ts = help(
            &errors,
            syn::Ident::new("__cmd_name", Span::call_site()),
            &ta,
            &fields,
            &[],
            None,
            &get_help_triggers(&ta),
        );
        let lit = find_usage_lit(&ts).expect("usage literal");
        assert_eq!(
            lit,
            "Usage: {command_name} [-f <force>] [--] <name>\n\nHelp description{metadata}\n\nPositional Arguments:\n  name  the name\n\nOptions:\n  -f, --force   force it\n  --help, help  display usage information\n"
        );
        let all = ts.to_string();
        assert!(!all.contains("hidden opt"), "hidden option leaked: {}", all);
        assert!(!all.contains("secret"), "hidden option leaked: {}", all);
    }

    #[test]
    fn help_renders_greedy_and_last_positionals_and_usage_markers() {
        let errors = Errors::default();
        let raw = [
            parse_field(r#"#[doc = "a"] #[argy(positional)] a: String"#),
            parse_field(r#"#[doc = "g"] #[argy(positional, greedy)] g: Vec<String>"#),
            parse_field(
                r#"#[doc = "hg"] #[argy(positional, greedy, hidden_help)] hg: Vec<String>"#,
            ),
        ];
        let fields = build(&errors, &raw);
        let ta = type_attrs("Greedy");
        let ts = help(
            &errors,
            syn::Ident::new("__cmd_name", Span::call_site()),
            &ta,
            &fields,
            &[],
            None,
            &get_help_triggers(&ta),
        );
        let lit = find_usage_lit(&ts).unwrap();
        assert!(
            lit.starts_with("Usage: {command_name} [--] <a> [g...]"),
            "unexpected usage: {}",
            lit
        );

        let raw_last =
            [parse_field(r#"#[doc = "items"] #[argy(positional, last)] items: Vec<String>"#)];
        let last = build(&errors, &raw_last);
        let ts = help(
            &errors,
            syn::Ident::new("__cmd_name", Span::call_site()),
            &ta,
            &last,
            &[],
            None,
            &get_help_triggers(&ta),
        );
        let lit = find_usage_lit(&ts).unwrap();
        assert_eq!(
            lit,
            "Usage: {command_name} [-- <items...>]\n\nGreedy{metadata}\n\nPositional Arguments:\n  items  items\n\nOptions:\n  --help, help  display usage information\n"
        );
    }

    #[test]
    fn help_filters_to_usage_marked_fields_when_any_marked() {
        let errors = Errors::default();
        let raw = [
            parse_field(r#"#[doc = "only positional"] #[argy(positional, usage)] p: String"#),
            parse_field(r#"#[doc = "omitted positional"] #[argy(positional)] q: String"#),
            parse_field(r#"#[doc = "only option"] #[argy(option, usage)] a: Option<String>"#),
            parse_field(r#"#[doc = "omitted option"] #[argy(option)] b: Option<String>"#),
        ];
        let fields = build(&errors, &raw);
        let ta = type_attrs("Usage attrs");
        let ts = help(
            &errors,
            syn::Ident::new("__cmd_name", Span::call_site()),
            &ta,
            &fields,
            &[],
            None,
            &get_help_triggers(&ta),
        );
        let lit = find_usage_lit(&ts).unwrap();
        let usage = lit.split("\n\n").next().unwrap();
        assert!(usage.contains(" <p>"), "usage missing p: {}", lit);
        assert!(usage.contains("--a"), "usage missing a: {}", lit);
        assert!(!usage.contains(" <q>"), "usage leaked q: {}", lit);
        assert!(!usage.contains("--b <"), "usage leaked b: {}", lit);
        // Descriptions still list all fields; only the usage line is filtered.
        assert!(lit.contains("only positional"));
        assert!(lit.contains("omitted positional"));
        assert!(lit.contains("only option"));
        assert!(lit.contains("omitted option"));
    }

    #[test]
    fn help_renders_required_and_optional_subcommands_and_commands_section() {
        let errors = Errors::default();
        let raw_req = [parse_field(r#"#[doc = "sub"] #[argy(subcommand)] sub: Sub"#)];
        let req = build(&errors, &raw_req);
        let ta = type_attrs("Sub");
        let ts = help(
            &errors,
            syn::Ident::new("__cmd_name", Span::call_site()),
            &ta,
            &req,
            &[],
            Some(&req[0]),
            &get_help_triggers(&ta),
        );
        let lit = find_usage_lit(&ts).unwrap();
        assert_eq!(
            lit,
            "Usage: {command_name} <command> [<args>]\n\nSub{metadata}\n\nOptions:\n  --help, help  display usage information\n\nCommands:{subcommands}\n"
        );
        assert!(ts.to_string().contains("print_subcommands"));

        let raw_opt = [parse_field(r#"#[doc = "sub"] #[argy(subcommand)] sub: Option<Sub>"#)];
        let opt = build(&errors, &raw_opt);
        let ts = help(
            &errors,
            syn::Ident::new("__cmd_name", Span::call_site()),
            &ta,
            &opt,
            &[],
            Some(&opt[0]),
            &get_help_triggers(&ta),
        );
        let lit = find_usage_lit(&ts).unwrap();
        assert!(
            lit.starts_with("Usage: {command_name} [<command>] [<args>]\n\n"),
            "usage: {}",
            lit
        );
    }

    #[test]
    fn help_renders_examples_notes_and_error_codes() {
        let errors = Errors::default();
        let ta = TypeAttrs {
            description: Some(Description {
                explicit: true,
                content: syn::LitStr::new("Meta", Span::call_site()),
            }),
            examples: vec![syn::LitStr::new("cmd foo", Span::call_site())],
            notes: vec![syn::LitStr::new("note one", Span::call_site())],
            error_codes: vec![(
                syn::LitInt::new("2", Span::call_site()),
                syn::LitStr::new("bad usage", Span::call_site()),
            )],
            ..TypeAttrs::default()
        };
        let ts = help(
            &errors,
            syn::Ident::new("__cmd_name", Span::call_site()),
            &ta,
            &[],
            &[],
            None,
            &get_help_triggers(&ta),
        );
        let lit = find_usage_lit(&ts).unwrap();
        assert_eq!(
            lit,
            "Usage: {command_name}\n\nMeta{metadata}\n\nOptions:\n  --help, help  display usage information\n\nExamples:\n  cmd foo\n\nNotes:\n  note one\n\nError codes:\n  2 bad usage\n"
        );
    }

    #[test]
    fn flatten_help_fragment_handles_visible_and_hidden_fields_and_empties() {
        let errors = Errors::default();
        let empty = build(&errors, &[]);
        assert_eq!(flatten_help_fragment(&errors, &empty), "");

        let raw = [
            parse_field(r#"#[doc = "visible pos"] #[argy(positional)] p: String"#),
            parse_field(
                r#"#[doc = "hidden pos"] #[argy(positional, hidden_help)] hp: Option<String>"#,
            ),
            parse_field(
                r#"#[doc = "visible opt"] #[argy(option, short = 'v')] opt: Option<String>"#,
            ),
            parse_field(
                r#"#[doc = "hidden opt"] #[argy(option, hidden_help)] hopt: Option<String>"#,
            ),
        ];
        let fields = build(&errors, &raw);
        let frag = flatten_help_fragment(&errors, &fields);
        assert_eq!(frag, "\n  -v, --opt  visible opt\n  p  visible pos");
        assert!(!frag.contains("hidden"));
    }
}
