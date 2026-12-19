//! rustfmt는 매크로가 선언한 `mod`를 따라가지 않는다. 등록표에서 진입 파일만
//! 받아 cargo fmt에 더하면 그 아래 일반 모듈은 rustfmt가 찾아간다.

use std::io;
use std::path::Path;
use std::process::Command;

// xtask를 실행할 때 gitd-proto 전체를 먼저 빌드하지 않도록 등록 매크로만 쓴다.
#[path = "../../../crates/gitd-proto/src/form/commands.rs"]
mod commands;

macro_rules! module_names {
    ($bindings:tt
     $($module:ident $name:literal => $parse:expr;
       $variant:ident $(($($fields:tt)*))? => $answer:expr;
       $(| $more:ident $more_fields:tt => $more_answer:expr;)*)*) => {
        fn modules() -> impl Iterator<Item = &'static str> {
            // `mod r#ref;`의 파일명은 ref.rs다.
            [$(stringify!($module)),*].into_iter().map(|name| name.trim_start_matches("r#"))
        }
    };
}
crate::gitd_commands!(module_names);

pub(super) fn add_modules(fmt: &mut Command, root: &Path) -> io::Result<()> {
    fmt.arg("--");
    for dir in ["crates/gitd-proto/src/form", "crates/gitd/src/native"] {
        // 훅 시험의 작은 workspace에는 명령 모듈이 없다.
        if !root.join(dir).try_exists()? {
            continue;
        }
        for name in modules() {
            let module = Path::new(dir).join(name);
            let file = module.with_extension("rs");
            if root.join(&file).try_exists()? {
                fmt.arg(file);
            } else {
                fmt.arg(module.join("mod.rs"));
            }
        }
    }
    Ok(())
}

#[test]
fn raw_identifier_uses_the_plain_file_name() {
    module_names! { () r#ref "ref" => (); Ref => (); }
    assert_eq!(modules().collect::<Vec<_>>(), ["ref"]);
}

#[test]
fn checks_and_formats_registered_modules_and_their_children() -> io::Result<()> {
    use std::fs;
    use testkit::{Fixture, Repo};

    let repo = Repo::new(Fixture::Clean)?;
    let root = repo.path();
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\n[package]\nname = 'probe'\nversion = '0.1.0'\nedition = '2024'\n",
    )?;
    fs::create_dir(root.join("src"))?;
    fs::write(root.join("src/lib.rs"), "pub fn library() {}\n")?;

    let form = root.join("crates/gitd-proto/src/form");
    fs::create_dir_all(&form)?;
    let mut paths = Vec::new();
    for name in modules() {
        let native = root.join("crates/gitd/src/native").join(name);
        fs::create_dir_all(&native)?;
        fs::write(native.join("mod.rs"), "mod child;\n")?;
        paths.push(form.join(format!("{name}.rs")));
        paths.push(native.join("child.rs"));
    }
    let bad = "pub  fn probe( ){}\n";
    let unrelated = form.join("not-registered.rs");
    fs::write(&unrelated, bad)?;
    for path in &paths {
        fs::write(path, bad)?;
    }
    assert!(super::check("fmt-check", root).is_err());
    for path in &paths {
        assert_eq!(fs::read_to_string(path)?, bad);
    }
    assert!(super::check("fmt", root).is_ok());
    for path in &paths {
        assert_eq!(fs::read_to_string(path)?, "pub fn probe() {}\n", "{path:?}");
    }
    assert_eq!(fs::read_to_string(unrelated)?, bad);
    assert!(super::check("fmt-check", root).is_ok());
    Ok(())
}
