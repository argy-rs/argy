// Copyright (c) 2026 Google LLC All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Regression tests covering runtime parsing branches targeted by mutation testing.

use argy::{EarlyExit, FromArgs, ParseFlag, ParseValueSlot, ParseValueSlotTy};

#[test]
fn default_redact_and_box_delegation() {
    struct Manual;

    impl FromArgs for Manual {
        fn from_args(_command_name: &[&str], _args: &[&str]) -> Result<Self, EarlyExit> {
            Ok(Self)
        }
    }

    #[derive(FromArgs, Debug, PartialEq)]
    /// Helper command.
    struct Cmd {
        /// message
        #[argy(option)]
        msg: Option<String>,
    }

    assert_eq!(Manual::redact_arg_values(&["cmd"], &["--x"]).unwrap(), vec!["<<REDACTED>>"]);
    assert_eq!(Box::<Manual>::redact_arg_values(&["cmd"], &[]).unwrap(), vec!["<<REDACTED>>"]);

    assert_eq!(
        Box::<Cmd>::redact_arg_values(&["prog"], &["--msg", "hi"]).unwrap(),
        vec!["prog", "--msg"]
    );

    assert_eq!(
        Cmd::from_args(&["prog"], &["--msg", "hi"]).unwrap(),
        Cmd { msg: Some("hi".to_owned()) }
    );
    assert_eq!(Box::<Cmd>::from_args(&["prog"], &[]).unwrap().msg, None);
}

#[test]
fn parse_flag_default_set_flag_value_rejects_a_value() {
    struct CustomFlag;

    impl ParseFlag for CustomFlag {
        fn set_flag(&mut self, _arg: &str) {}
    }

    let mut flag = CustomFlag;
    assert_eq!(
        flag.set_flag_value("--custom", "value"),
        Err("Option '--custom' does not take a value.\n".to_owned())
    );
}

#[test]
fn redact_switch_inline_value_keeps_flag_name() {
    #[derive(FromArgs, Debug)]
    #[allow(dead_code)]
    /// Switch command.
    struct Cmd {
        /// faster
        #[argy(switch)]
        faster: bool,
    }

    assert_eq!(
        Cmd::redact_arg_values(&["program-name"], &["--faster=true"]).unwrap(),
        vec!["program-name", "--faster"]
    );
}

#[test]
fn optional_repeating_slot_collects_delimited_values() {
    let mut slot = ParseValueSlotTy::<Option<Vec<u32>>, u32> {
        slot: None,
        parse_func: |_, value| value.parse::<u32>().map_err(|e| e.to_string()),
        value_delimiter: Some(','),
    };
    slot.fill_slot("--nums", "1,2").unwrap();
    assert_eq!(slot.slot, Some(vec![1, 2]));

    let mut no_delimiter = ParseValueSlotTy::<Option<Vec<u32>>, u32> {
        slot: Some(vec![3]),
        parse_func: |_, value| value.parse::<u32>().map_err(|e| e.to_string()),
        value_delimiter: None,
    };
    no_delimiter.fill_slot("--nums", "4").unwrap();
    assert_eq!(no_delimiter.slot, Some(vec![3, 4]));
}

#[test]
fn short_option_with_inline_equals_treats_remainder_as_value() {
    #[derive(FromArgs, Debug, PartialEq)]
    /// Short option command.
    struct Cmd {
        /// message
        #[argy(option, short = 'm')]
        msg: String,
    }

    assert_eq!(Cmd::from_args(&["prog"], &["-m=hello"]).unwrap(), Cmd { msg: "=hello".to_owned() });
}

#[test]
fn lone_dash_is_rejected_not_treated_as_cluster() {
    #[derive(FromArgs, Debug, PartialEq)]
    /// Dash command.
    struct Cmd {
        /// flag
        #[argy(switch)]
        flag: bool,
    }

    let err = Cmd::from_args(&["prog"], &["-"]).unwrap_err();
    assert!(err.status.is_err());
}

#[test]
fn optional_value_does_not_consume_following_flag() {
    #[derive(FromArgs, Debug, PartialEq)]
    /// Optional value command.
    struct Cmd {
        /// value
        #[argy(option, optional_value, default_missing_value = "d")]
        value: String,
        /// flag
        #[argy(switch)]
        flag: bool,
    }

    assert_eq!(
        Cmd::from_args(&["prog"], &["--value", "--flag"]).unwrap(),
        Cmd { value: "d".to_owned(), flag: true }
    );
    assert_eq!(
        Cmd::from_args(&["prog"], &["--value"]).unwrap(),
        Cmd { value: "d".to_owned(), flag: false }
    );
}

#[test]
fn short_cluster_optional_value_consumes_only_non_flag_next() {
    #[derive(FromArgs, Debug, PartialEq)]
    /// Cluster command.
    struct Cmd {
        /// switch
        #[argy(switch, short = 'a')]
        a: bool,
        /// optional value
        #[argy(option, short = 'v', optional_value, default_missing_value = "d")]
        value: String,
        /// other switch
        #[argy(switch, short = 'b')]
        b: bool,
    }

    assert_eq!(
        Cmd::from_args(&["prog"], &["-av", "foo"]).unwrap(),
        Cmd { a: true, value: "foo".to_owned(), b: false }
    );
    assert_eq!(
        Cmd::from_args(&["prog"], &["-av", "-b"]).unwrap(),
        Cmd { a: true, value: "d".to_owned(), b: true }
    );
}

#[test]
fn short_global_option_inline_equals_after_subcommand_is_not_recognized() {
    #[derive(FromArgs, Debug, PartialEq)]
    /// Global command.
    struct TopLevel {
        /// verbose name
        #[argy(option, global, short = 'v')]
        verbose: Option<String>,
        /// subcommand
        #[argy(subcommand)]
        nested: Sub,
    }

    #[derive(FromArgs, Debug, PartialEq)]
    #[argy(subcommand)]
    enum Sub {
        Atuin(Atuin),
    }

    #[derive(FromArgs, Debug, PartialEq)]
    /// Atuin command.
    #[argy(subcommand, name = "atuin")]
    struct Atuin {}

    let err = TopLevel::from_args(&["prog"], &["atuin", "-v=3"]).unwrap_err();
    assert!(err.status.is_err(), "unexpected output: {:?}", err.output);
}
