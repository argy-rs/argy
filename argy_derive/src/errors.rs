// Copyright (c) 2020 Google LLC All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

use {
    proc_macro2::{Span, TokenStream},
    quote::ToTokens,
    std::cell::RefCell,
};

/// A type for collecting procedural macro errors.
#[derive(Default)]
pub struct Errors {
    errors: RefCell<Vec<syn::Error>>,
}

/// Produce functions to expect particular literals in `syn::Expr`
macro_rules! expect_lit_fn {
    ($(($fn_name:ident, $syn_type:ident, $variant:ident, $lit_name:literal),)*) => {
        $(
            pub fn $fn_name<'a>(&self, e: &'a syn::Expr) -> Option<&'a syn::$syn_type> {
                if let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::$variant(inner), .. }) = e {
                    Some(inner)
                } else {
                    self.unexpected_lit($lit_name, e);
                    None
                }
            }
        )*
    }
}

/// Produce functions to expect particular variants of `syn::Meta`
macro_rules! expect_meta_fn {
    ($(($fn_name:ident, $syn_type:ident, $variant:ident, $meta_name:literal),)*) => {
        $(
            pub fn $fn_name<'a>(&self, meta: &'a syn::Meta) -> Option<&'a syn::$syn_type> {
                if let syn::Meta::$variant(inner) = meta {
                    Some(inner)
                } else {
                    self.unexpected_meta($meta_name, meta);
                    None
                }
            }
        )*
    }
}

impl Errors {
    /// Issue an error like:
    ///
    /// Duplicate foo attribute
    /// First foo attribute here
    pub fn duplicate_attrs(
        &self,
        attr_kind: &str,
        first: &impl syn::spanned::Spanned,
        second: &impl syn::spanned::Spanned,
    ) {
        self.duplicate_attrs_inner(attr_kind, first.span(), second.span());
    }

    fn duplicate_attrs_inner(&self, attr_kind: &str, first: Span, second: Span) {
        self.err_span(second, &["Duplicate ", attr_kind, " attribute"].concat());
        self.err_span(first, &["First ", attr_kind, " attribute here"].concat());
    }

    expect_lit_fn![
        (expect_lit_str, LitStr, Str, "string"),
        (expect_lit_char, LitChar, Char, "character"),
        (expect_lit_int, LitInt, Int, "integer"),
    ];

    expect_meta_fn![
        (expect_meta_word, Path, Path, "path"),
        (expect_meta_list, MetaList, List, "list"),
        (expect_meta_name_value, MetaNameValue, NameValue, "name-value pair"),
    ];

    fn unexpected_lit(&self, expected: &str, found: &syn::Expr) {
        const fn lit_kind(lit: &syn::Lit) -> &'static str {
            use syn::Lit::{Bool, Byte, ByteStr, Char, Float, Int, Str, Verbatim};
            match lit {
                Str(_) => "string",
                ByteStr(_) => "bytestring",
                Byte(_) => "byte",
                Char(_) => "character",
                Int(_) => "integer",
                Float(_) => "float",
                Bool(_) => "boolean",
                Verbatim(_) => "unknown (possibly extra-large integer)",
                _ => "unknown literal kind",
            }
        }

        if let syn::Expr::Lit(syn::ExprLit { lit, .. }) = found {
            self.err(
                found,
                &["Expected ", expected, " literal, found ", lit_kind(lit), " literal"].concat(),
            );
        } else {
            self.err(
                found,
                &["Expected ", expected, " literal, found non-literal expression."].concat(),
            );
        }
    }

    fn unexpected_meta(&self, expected: &str, found: &syn::Meta) {
        const fn meta_kind(meta: &syn::Meta) -> &'static str {
            use syn::Meta::{List, NameValue, Path};
            match meta {
                Path(_) => "path",
                List(_) => "list",
                NameValue(_) => "name-value pair",
            }
        }

        self.err(
            found,
            &["Expected ", expected, " attribute, found ", meta_kind(found), " attribute"].concat(),
        );
    }

    /// Issue an error relating to a particular `Spanned` structure.
    pub fn err(&self, spanned: &impl syn::spanned::Spanned, msg: &str) {
        self.err_span(spanned.span(), msg);
    }

    /// Issue an error relating to a particular `Span`.
    pub fn err_span(&self, span: Span, msg: &str) {
        self.push(syn::Error::new(span, msg));
    }

    /// Issue an error spanning over the given syntax tree node.
    pub fn err_span_tokens<T: ToTokens>(&self, tokens: T, msg: &str) {
        self.push(syn::Error::new_spanned(tokens, msg));
    }

    /// Push a `syn::Error` onto the list of errors to issue.
    pub fn push(&self, err: syn::Error) {
        self.errors.borrow_mut().push(err);
    }

    /// Convert a `syn::Result` to an `Option`, logging the error if present.
    pub fn ok<T>(&self, r: syn::Result<T>) -> Option<T> {
        match r {
            Ok(v) => Some(v),
            Err(e) => {
                self.push(e);
                None
            }
        }
    }
}

impl ToTokens for Errors {
    /// Convert the errors into tokens that, when emit, will cause
    /// the user of the macro to receive compiler errors.
    fn to_tokens(&self, tokens: &mut TokenStream) {
        tokens.extend(self.errors.borrow().iter().map(syn::Error::to_compile_error));
    }
}

#[cfg(test)]
pub fn error_messages(errors: &Errors) -> Vec<String> {
    errors.errors.borrow().iter().map(ToString::to_string).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use syn::parse_str;

    fn messages(errors: &Errors) -> Vec<String> {
        error_messages(errors)
    }

    #[test]
    fn duplicate_attrs_reports_both_locations() {
        let errors = Errors::default();
        let first = syn::LitStr::new("a", Span::call_site());
        let second = syn::LitStr::new("b", Span::call_site());
        errors.duplicate_attrs("short", &first, &second);
        assert_eq!(
            messages(&errors),
            vec!["Duplicate short attribute", "First short attribute here"]
        );
    }

    #[test]
    fn unexpected_literal_reports_found_kind() {
        let cases = [
            ("\"s\"", false, "Expected integer literal, found string literal"),
            ("b\"b\"", false, "Expected integer literal, found bytestring literal"),
            ("b'b'", false, "Expected integer literal, found byte literal"),
            ("'c'", false, "Expected integer literal, found character literal"),
            ("1", true, "Expected string literal, found integer literal"),
            ("1.5", true, "Expected string literal, found float literal"),
            ("true", true, "Expected string literal, found boolean literal"),
        ];
        for (src, expect_string, want) in cases {
            let expr: syn::Expr = parse_str(src).unwrap();
            let errors = Errors::default();
            if expect_string {
                assert!(errors.expect_lit_str(&expr).is_none());
            } else {
                assert!(errors.expect_lit_int(&expr).is_none());
            }
            assert_eq!(messages(&errors), vec![want.to_owned()], "case {src}");
        }

        let expr: syn::Expr = parse_str("x + 1").unwrap();
        let errors = Errors::default();
        assert!(errors.expect_lit_str(&expr).is_none());
        assert_eq!(
            messages(&errors),
            vec!["Expected string literal, found non-literal expression."]
        );

        let expr = syn::Expr::Lit(syn::ExprLit {
            attrs: Vec::new(),
            lit: syn::Lit::Verbatim(proc_macro2::Literal::string("raw")),
        });
        let errors = Errors::default();
        assert!(errors.expect_lit_str(&expr).is_none());
        assert_eq!(
            messages(&errors),
            vec!["Expected string literal, found unknown (possibly extra-large integer) literal"]
        );
    }

    #[test]
    fn expect_helpers_return_matching_values() {
        let errors = Errors::default();
        let str_expr: syn::Expr = parse_str("\"ok\"").unwrap();
        assert_eq!(errors.expect_lit_str(&str_expr).unwrap().value(), "ok");
        let char_expr: syn::Expr = parse_str("'x'").unwrap();
        assert_eq!(errors.expect_lit_char(&char_expr).unwrap().value(), 'x');
        let int_expr: syn::Expr = parse_str("42").unwrap();
        assert_eq!(errors.expect_lit_int(&int_expr).unwrap().base10_digits(), "42");
        let word_meta: syn::Meta = parse_str("foo").unwrap();
        assert!(errors.expect_meta_word(&word_meta).is_some());
        let list_meta: syn::Meta = parse_str("foo(bar)").unwrap();
        assert!(errors.expect_meta_list(&list_meta).is_some());
        let nv_meta: syn::Meta = parse_str("foo = \"bar\"").unwrap();
        assert!(errors.expect_meta_name_value(&nv_meta).is_some());
        assert_eq!(messages(&errors), Vec::<String>::new());

        let path: syn::Meta = parse_str("foo").unwrap();
        assert!(errors.expect_meta_list(&path).is_none());
        let list: syn::Meta = parse_str("foo(bar)").unwrap();
        assert!(errors.expect_meta_name_value(&list).is_none());
        let nv: syn::Meta = parse_str("foo = \"bar\"").unwrap();
        assert!(errors.expect_meta_list(&nv).is_none());
        assert_eq!(
            messages(&errors),
            vec![
                "Expected list attribute, found path attribute".to_owned(),
                "Expected name-value pair attribute, found list attribute".to_owned(),
                "Expected list attribute, found name-value pair attribute".to_owned(),
            ]
        );
    }

    #[test]
    fn error_helpers_collect_messages() {
        let errors = Errors::default();
        let lit = syn::LitStr::new("x", Span::call_site());
        errors.err(&lit, "first");
        errors.err_span_tokens(lit, "second");
        let pushed = errors.ok::<u8>(Err(syn::Error::new(Span::call_site(), "third")));
        assert_eq!(pushed, None);
        assert_eq!(errors.ok::<u8>(Ok(7)), Some(7));
        assert_eq!(messages(&errors), vec!["first", "second", "third"]);
    }
}
