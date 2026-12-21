// Copyright (c) 2026 Google LLC All rights reserved.
// Use of this source code is governed by a BSD-style
// license that can be found in the LICENSE file.

//! Process-level tests for `argy::cargo_from_env`, which reads the real argv
//! layout used by `cargo run` (`argv[1]` is the crate name).

use argy::FromArgs;

const CASE_ENV: &str = "ARGY_CARGO_FROM_ENV_CASE";

#[derive(FromArgs, Debug, PartialEq)]
/// No-argument command.
struct NoArgs {}

#[derive(FromArgs, Debug, PartialEq)]
/// Requires a value option.
struct RequiresValue {
    /// required value
    #[argy(option)]
    value: String,
}

#[derive(FromArgs, Debug, PartialEq)]
/// Treats the test filter name as a help trigger.
#[argy(help_triggers("cargo_from_env_crate_layout"))]
struct HelpByFilterName {
    /// required value
    #[argy(option)]
    value: String,
}

#[test]
fn cargo_from_env_crate_layout() {
    if let Ok(case) = std::env::var(CASE_ENV) {
        match case.as_str() {
            // argv has only the program name: cargo_from_env must reject it.
            "missing-crate" => {
                let _ = argy::cargo_from_env::<NoArgs>();
            }
            // argv is [program, crate_name]: valid empty CLI invocation.
            "crate-only" => {
                let parsed = argy::cargo_from_env::<NoArgs>();
                assert_eq!(parsed, NoArgs {});
            }
            // Help early exit with status Ok -> process exits 0.
            "help" => {
                let _ = argy::cargo_from_env::<HelpByFilterName>();
            }
            // Usage error early exit with status Err -> process exits 2.
            "usage-error" => {
                let _ = argy::cargo_from_env::<RequiresValue>();
            }
            other => panic!("unknown case {}", other),
        }
        return;
    }

    let exe = std::env::current_exe().unwrap();
    let run = |args: &[&str], case: &str| {
        std::process::Command::new(&exe).args(args).env(CASE_ENV, case).output().unwrap()
    };

    // argv length 1: no crate name argument -> exit 1.
    let out = run(&[], "missing-crate");
    assert_eq!(out.status.code(), Some(1), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    // argv length 2: the filter name doubles as the crate name, so
    // cargo_from_env parses an empty argument list and succeeds.
    let out = run(&["cargo_from_env_crate_layout"], "crate-only");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    // argv = [program, "--exact", <filter>, ...]: crate name is "--exact" and
    // the remaining args trigger help (status Ok -> exit 0) or usage error
    // (status Err -> exit 2).
    let out = run(&["--exact", "cargo_from_env_crate_layout"], "help");
    assert_eq!(out.status.code(), Some(0), "stderr: {}", String::from_utf8_lossy(&out.stderr));

    let out = run(&["--exact", "cargo_from_env_crate_layout"], "usage-error");
    assert_eq!(out.status.code(), Some(2), "stderr: {}", String::from_utf8_lossy(&out.stderr));
}
