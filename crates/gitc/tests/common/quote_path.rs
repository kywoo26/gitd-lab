//! A command-line core.quotePath applies only to the current request.

use super::cases::{config, git, write};
use super::common::{Expect, Harness};
use testkit::Fixture;

use Expect::{Fallback, Native};

#[test]
fn quote_path_is_accepted_before_every_registered_form() {
    let h = Harness::new(Fixture::Merges);
    for (_, args) in gitd_proto::form::examples() {
        h.assert(
            &[&["-c", "core.quotepath=false"][..], args].concat(),
            Native,
        );
    }
}

#[test]
fn quote_path_overrides_the_repository_for_one_request() {
    let h = Harness::new(Fixture::Clean);
    for path in [
        "한.txt",
        // Without -z, Git escapes quotes and tabs even with quotePath=false.
        // Windows disallows both in names.
        #[cfg(unix)]
        "한\"줄.txt",
        #[cfg(unix)]
        "한\t줄.txt",
    ] {
        write(&h, path, "staged\n");
        git(&h, &["add", path]);
    }
    write(&h, "새 파일.txt", "untracked\n");
    let forms: &[&[&str]] = &[
        &["status", "--porcelain=v1"],
        &[
            "status",
            "--porcelain=v1",
            "--untracked-files=all",
            "--ignore-submodules=dirty",
        ],
        &[
            "status",
            "--porcelain=v2",
            "-uall",
            "--ignore-submodules=none",
        ],
        &["diff", "--cached", "--name-only", "HEAD", "--"],
        &["diff", "--name-status", "--no-renames", "HEAD", "--"],
        &["ls-files", "--stage", "--", "한.txt"],
    ];
    for (file, setting) in [
        ("true", "core.quotepath=false"),
        ("false", "core.quotePath=true"),
    ] {
        config(&h, "core.quotePath", file);
        for form in forms {
            for nul in [false, true] {
                let mut argv = vec!["-c", setting, form[0]];
                argv.extend(nul.then_some("-z"));
                argv.extend_from_slice(&form[1..]);
                h.assert(&argv, Native);
            }
            h.assert(form, Native);
        }
        h.assert(
            &["-c", setting, "config", "--get", "CORE.quotepath"],
            Native,
        );
    }
}

#[test]
fn quote_path_does_not_hide_unsupported_settings() {
    let h = Harness::new(Fixture::Clean);
    for prefix in [
        &["-c", "core.quotepath=bogus"][..],
        &["-c", "core.quotepath=FALSE"],
        &["-c", "core.quotepath=off"],
        &["-c", "core.quotepath=0"],
        &["-c", "core.quotepath=no"],
        &["-c", "core.quotepath=true", "-c", "core.quotepath=false"],
        &["-c", "core.quotepath=false", "-c", "status.showStash=true"],
    ] {
        h.assert(&[prefix, &["status", "--porcelain"]].concat(), Fallback);
    }
    config(&h, "core.quotePath", "bogus");
    h.assert(
        &["-c", "core.quotepath=false", "status", "--porcelain"],
        Fallback,
    );
}
