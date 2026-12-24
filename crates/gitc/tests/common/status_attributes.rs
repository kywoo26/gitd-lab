//! What decides whether a file still has the content of the index: the
//! attributes, by which file has the last word, and what they make of the
//! file. To cover a state, add a line.

use std::fs;

use super::cases::{DIFF, QUIET, git};
use super::common::{Expect, Harness};

/// The steps that make a state, then what the daemon does with `status` and
/// with `diff` there: `N` for native, `F` for fallback. `name=text` writes:
/// `f`, `dir/deep/f`; `user`, `top`, `dir`, `deep` and `info`, the attribute
/// files that can apply to it; `big`, `f` with the text over and over;
/// `many`, files enough for threads; any other name, one at the top.
/// `core.autocrlf` is off, `core.eol` is `lf` and the filter `lower` makes
/// `ONE` `one`.
const STATES: &[&str] = &[
    // `info/attributes` has the last word, then the deepest directory.
    r"dir=f -text; f=a\nb\n; commit; info=f text; f=a\r\nb\r\n => F F",
    r"dir=f text; f=a\nb\n; commit; info=f -text; f=a\r\nb\r\n => N N",
    r"dir=f -text; deep=f text; f=a\nb\n; commit; f=a\r\nb\r\n => F F",
    r"dir=f text; deep=f -text; f=a\nb\n; commit; f=a\r\nb\r\n => N N",
    r"user=f text; top=f -text; f=a\nb\n; commit; f=a\r\nb\r\n => N N",
    r"top=f text; f=a\nb\n; commit; dir=f !text; f=a\r\nb\r\n => N N",
    r"dir=f -filter; f=one\n; commit; info=f filter=lower; f=ONE\n => F F",
    r"user=F text; f=a\n; commit; git config core.ignoreCase true; f=a\r\n => F F",
    r"dir=f -text; DIR/.gitattributes=f text; DIR/f=a\n; f=a\n; commit; git config core.ignoreCase true; DIR/f=a\r\n; f=b\n => F F",
    r"DIR/.gitattributes=f text; DIR/X/a=a\n; f=a\n; commit; git config core.ignoreCase true; DIR/X/a=b\n; f=a\r\n => N N",
    r"DIR/.gitattributes=f text; DIR/a=a\n; DIRX/b=a\n; f=a\n; commit; git config core.ignoreCase true; DIR/a=b\n; DIRX/b=b\n; f=a\r\n => N N",
    // A macro means what the file with the last word on it says.
    r"top=[attr]binary text\nf binary; f=a\nb\n; commit; f=a\r\nb\r\n => F F",
    r"user=[attr]a text; top=[attr]a -text\nf a; f=a\nb\n; commit; f=a\r\nb\r\n => N N",
    r"user=[attr]a -filter; top=[attr]a filter=lower\nf a; f=one\n; commit; f=ONE\n => F F",
    r"user=[attr]a -ident; top=[attr]a ident\nf a; f=$Id$\n; commit; f=$Id: 0 $\n => F F",
    r"dir=[attr]a -text\nf a; f=a\nb\n; commit; f=a\r\nb\r\n => F F",
    // Without a file in the work tree the index has it, whatever its mode.
    r"top=f text; f=a\nb\n; commit; rm top; f=a\r\nb\r\n => F F",
    r"top=f text; f=a\nb\n; commit; rm top; f=a\nb\nc\n => N N",
    r"top=f text; f=a\n; commit; git update-index --chmod=+x .gitattributes; rm top; f=a\r\n => F F",
    r"top=f eol=lf; f=a\n; commit; git update-index --chmod=+x .gitattributes; rm top; f=b\nc\n => N N",
    r"deep=f filter=lower; f=one\n; commit; git update-index --chmod=+x dir/deep/.gitattributes; rm deep; f=ONE\n => F F",
    r"deep=f ident; f=$Id$\n; commit; git update-index --chmod=+x dir/deep/.gitattributes; rm deep; f=$Id: 0 $\n => F F",
    // An empty tree in its place, and a link to the text of `other`, `f text`.
    r"git write-tree; f=a\n; commit; git update-index --add --cacheinfo 100644,4b825dc642cb6eb9a060e54bf8d69288fbee4904,.gitattributes; f=b\n => F F",
    r"other=f text; f=a\n; commit; git update-index --add --cacheinfo 120000,430939484c4ce02b76d7f7789b92f3023c9e9171,.gitattributes; f=a\r\n => F F",
    r"other=f text; f=a\n; commit; git update-index --add --cacheinfo 120000,430939484c4ce02b76d7f7789b92f3023c9e9171,.gitattributes; f=b\nc\n => F F",
    // A filter or `ident` that only gix's stack finds is left to git as well.
    r"dir=f filter=lower; f=one\n; commit; info=f -filter; f=ONE\n => F F",
    r"user=[attr]a filter=lower; top=[attr]a -filter\nf a; f=one\n; commit; f=ONE\n => F F",
    r"user=f filter=lower; deep=f -filter; f=one\n; commit; git update-index --chmod=+x dir/deep/.gitattributes; rm deep; f=ONE\n => F F",
    r"git config core.autocrlf true; dir=x ident; info=x -ident; dir/x=one\r\n; f=z1\n; commit; spoil; dir/x=ONE\r\n; f=z2\n => F F",
    r"dir=f -text; info=f !text; f=one\n; commit; git config core.safecrlf true; f=two\n => N N",
    // What converts the line endings, and what does not.
    r"f=a\n; commit; git config core.autocrlf true; f=a\r\n => F F",
    r"top=f crlf=input; f=a\nb\n; commit; f=a\r\nb\r\n => F F",
    r"top=f text -crlf; f=a\nb\n; commit; f=a\r\nb\r\n => F F",
    r"top=f -text eol=lf; f=a\nb\n; commit; f=a\r\nb\r\n => N N",
    r"top=f text=auto eol=crlf; f=a\n; commit; git config core.safecrlf warn; f=b\n => N F",
    r"top=f text=auto eol=crlf; f=a\n; commit; f=b\n; chmod 755 f => N N",
    r"git config core.eol crlf; top=f text; f=a\n; commit; f=b\n => N F",
    r"top=f eol=lf; f=a\nb\n; commit; f=a\r\nb\r\n => F F",
    r"top=f text=auto eol=lf; f=a\0\nb\n; commit; f=a\0\r\nb\r\n => N N",
    r"git config core.autocrlf true; f=a\r\nb\r\n; commit; git config core.autocrlf false; f=a\nb\n => N F",
    r"git config core.autocrlf true; f=a\nb\n; commit; f=a\r\nb\n; chmod 755 f => N N",
    r"git config core.autocrlf true; many=a\r\n; commit; many=b\r\n => N N",
    r"many=a\n; commit; many=b\n; chmod 0 f9 => F F",
    // CRLF in the index keeps git from converting where it guesses.
    r"info=f working-tree-encoding=UTF-16LE; big=a\0\r\0\n\0; commit; info=; git config core.autocrlf true; big=a\r\n => F F",
    r"info=f working-tree-encoding=UTF-16LE; f=a\0\r\0\n\0; commit; info=; f=a\r\n => N F",
    r"f=a\r\n; commit; git config core.autocrlf input; f=a\r\nb\r\n => N N",
    r"f=a\n; commit; git config core.autocrlf input; f=a\r\nb\r\n => N F",
    r"f=a\r\n; commit; git config core.autocrlf true; touch f => N F",
    r"f=a\r\n; commit; git config core.autocrlf true; touch f; spoil => F F",
    r"git config core.safecrlf false; git config core.autocrlf true; f=a\r\nb\r\n; commit; spoil; f=A\r\nb\r\n => F F",
    // With `core.safecrlf` on, a checkout has to give the line endings back.
    r"top=f text=auto eol=crlf; f=a\n; commit; git config core.safecrlf true; spoil; f=b\n => F F",
    r"top=f text=auto eol=crlf; f=a\n; commit; git config core.safecrlf true; touch f => F F",
    r"top=f text=auto eol=crlf; f=a\n; commit; git config core.safecrlf true; f=b\nc\n => N F",
    // The file is read if its size is the same, and objects may be then.
    r"f=a\n; commit; chmod 100 f => F F",
    r"f=a\n; commit; info=f -text; git config core.autocrlf true; git config diff.autoRefreshIndex false; git replace HEAD HEAD~1; f=b\n => F F",
    r"top=f text=other; f=a\n; commit; git config diff.autoRefreshIndex false; git replace HEAD HEAD~1; f=b\n => F F",
    // A large file, whose length is looked at first.
    r"top=f text; big=\0\nb\n; commit; big=\0\r\nb\n => F F",
    r"git config core.autocrlf true; big=a\r\n; commit; big=a\r\nb\r\n => N N",
    r"git config core.autocrlf true; big=a\0\r\n; commit; big=b\0\r\n\n => N N",
    r"git config core.autocrlf true; big=a\r\n; commit; spoil; big=a\n => F F",
    // A size of zero is no size, but for an empty file.
    r"top=f text; f=a\nb\n; commit; git read-tree HEAD; f=a\r\nb\r\n => N F",
    r"git config core.autocrlf true; f=; commit; f=a\r\n; chmod 0 f => N F",
    // A link is not converted, but a file that stands for one is.
    r"link a; commit; info=f ident; spoil; link b => F F",
    r"link a; commit; deep=!f text; spoil; link a => F F",
    r"top=!f text; link a; commit; git rm -q .gitattributes; git commit -qm x; git config attr.tree HEAD~1; link b => N F",
    r"top=!f text; link a; commit; git rm -q .gitattributes; git commit -qm x; git config attr.tree HEAD~1; git config core.symlinks false; link b => F F",
    r"git config core.autocrlf true; link a; commit; git config core.symlinks false; link longer; dir/deep/longer=a => N N",
    r"git config core.autocrlf true; link a; commit; git config core.symlinks false; rm f; f=longer\n => N F",
    r"git config core.autocrlf true; link a\nb\n; commit; git config core.symlinks false; rm f; f=a\r\nb\r\n => F F",
];

#[test]
fn the_content_is_compared_as_git_converts_it() {
    for state in STATES {
        let step = |step: &&str| state.contains(*step);
        if cfg!(windows) && ["link ", "chmod ", "DIR/"].iter().any(step) {
            continue;
        }
        let h = Harness::new(testkit::Fixture::Clean);
        let (steps, expect) = state.split_once(" => ").unwrap();
        make(&h, steps);
        // git would write the index it refreshed, and find another state.
        fs::write(h.repo.path().join(".git/index.lock"), "").unwrap();
        (*state).clone_into(&mut h.case.borrow_mut());
        for (args, route) in [QUIET, DIFF].iter().zip(expect.split(' ')) {
            let expect = [Expect::Fallback, Expect::Native][usize::from(route == "N")];
            h.assert(args, expect);
        }
    }
}

fn make(h: &Harness, steps: &str) {
    let root = h.repo.path();
    let path = |name: &str| match name {
        "user" => root.join(".git/user"),
        "info" => root.join(".git/info/attributes"),
        "top" => root.join(".gitattributes"),
        "dir" => root.join("dir/.gitattributes"),
        "deep" => root.join("dir/deep/.gitattributes"),
        "f" | "big" => root.join("dir/deep/f"),
        _ => root.join(name),
    };
    let file = path("f");
    // git may compare what is as new as the index, so there is nothing else.
    git(h, &["rm", "-qr", "."]);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    for (key, value) in [
        ("core.autocrlf", "false"),
        ("core.eol", "lf"),
        ("core.attributesFile", path("user").to_str().unwrap()),
        ("filter.lower.clean", "sed s/ONE/one/"),
    ] {
        git(h, &["config", key, value]);
    }
    for step in steps.split("; ") {
        let (word, rest) = step.split_once(' ').unwrap_or((step, ""));
        match word {
            "git" => git(h, &rest.split(' ').collect::<Vec<_>>()),
            "commit" => {
                git(h, &["add", "-A"]);
                git(h, &["commit", "-q", "--no-gpg-sign", "-m", "state"]);
            }
            "rm" => fs::remove_file(path(rest)).unwrap(),
            "touch" => {
                let file = fs::File::options().write(true).open(path(rest)).unwrap();
                file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1))
                    .unwrap();
            }
            "spoil" => {
                let id = h.git(&["rev-parse", ":dir/deep/f"]).stdout;
                let id = String::from_utf8(id).unwrap();
                let (dir, name) = id.trim().split_at(2);
                let object = root.join(".git/objects").join(dir).join(name);
                fs::rename(&object, root.join(".git/moved")).unwrap();
                fs::write(object, "invalid\n").unwrap();
            }
            #[cfg(unix)]
            "link" => {
                let _ = fs::remove_file(&file);
                std::os::unix::fs::symlink(text(rest), &file).unwrap();
            }
            #[cfg(unix)]
            "chmod" => {
                use std::os::unix::fs::PermissionsExt as _;
                let (mode, name) = rest.split_once(' ').unwrap();
                let mode = u32::from_str_radix(mode, 8).unwrap();
                fs::set_permissions(path(name), fs::Permissions::from_mode(mode)).unwrap();
            }
            _ => {
                let (name, content) = step.split_once('=').unwrap();
                let names = match name {
                    "many" => (0..80).map(|n| root.join(format!("f{n}"))).collect(),
                    _ => vec![path(name)],
                };
                let times = if name == "big" { 1 << 19 } else { 1 };
                for file in names {
                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(file, text(content).repeat(times)).unwrap();
                }
            }
        }
    }
}

fn text(escaped: &str) -> String {
    let text = escaped.replace(r"\r", "\r").replace(r"\n", "\n");
    text.replace(r"\0", "\0")
}
