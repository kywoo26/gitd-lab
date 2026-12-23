//! `%D`: the refs that point at each commit, as `log-tree.c` loads and
//! lists them with the default decoration filter.
//!
//! git decorates from the refs under `refs/heads`, `refs/tags`,
//! `refs/remotes` and `refs/stash`, in sorted order, then HEAD. A ref to a
//! tag decorates what the tag points to, as a tag. Each new decoration
//! goes before the earlier ones, so HEAD comes first and the refs follow
//! in reverse order. HEAD on a branch that decorates the same commit is
//! shown as `HEAD -> branch`, in place of both.
//!
//! git passes over a ref it cannot resolve; here that is a fallback.

use std::collections::{HashMap, HashSet};

use gix::ObjectId;
use gix::bstr::{BString, ByteSlice};

use crate::native::objects::Objects;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Head,
    /// Under `refs/heads/`.
    Branch,
    /// Under `refs/tags/`, or through a tag object.
    Tag,
    Other,
}

#[derive(Debug)]
struct Decoration {
    kind: Kind,
    /// The full ref name, or `HEAD`.
    name: BString,
}

#[derive(Debug, Default)]
pub(super) struct Decorations {
    /// Each commit's decorations, in the order they were added.
    by_commit: HashMap<ObjectId, Vec<Decoration>>,
    /// The branch HEAD is on.
    head_branch: Option<BString>,
    /// Everything but trees that the refs lead to.
    not_trees: HashSet<ObjectId>,
}

/// The refs the default filter keeps (`ref_namespace` entries with a
/// decoration: `normalize_glob_ref` makes each a prefix that ends at `/`).
/// HEAD is matched on its own; replace refs make `log` fall back earlier.
fn decorated(name: &[u8]) -> bool {
    ["refs/heads", "refs/tags", "refs/remotes", "refs/stash"]
        .iter()
        .any(|prefix| {
            name.strip_prefix(prefix.as_bytes())
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(b"/"))
        })
}

fn kind(name: &[u8]) -> Kind {
    if name.starts_with(b"refs/heads/") {
        Kind::Branch
    } else if name.starts_with(b"refs/tags/") {
        Kind::Tag
    } else {
        Kind::Other
    }
}

/// Loads the decorations, or `None` if a ref or what it points to cannot
/// be read.
pub(super) fn load(objects: Objects<'_>) -> Option<Decorations> {
    let repo = objects.repo();
    let mut refs = Vec::new();
    for reference in repo.references().ok()?.all().ok()? {
        let reference = reference.ok()?;
        if decorated(reference.name().as_bstr()) {
            refs.push(reference);
        }
    }
    refs.sort_by(|a, b| a.name().as_bstr().cmp(b.name().as_bstr()));
    let mut decorations = Decorations::default();
    for mut reference in refs {
        let name = reference.name().as_bstr().to_owned();
        let id = reference.follow_to_object().ok()?.detach();
        decorations.add(objects, kind(&name), name, id)?;
    }
    let mut head = repo.find_reference("HEAD").ok()?;
    if let gix::refs::TargetRef::Symbolic(branch) = head.target() {
        let branch = branch.as_bstr().to_owned();
        let target = repo.find_reference(branch.as_bstr()).ok()?;
        // git names the end of a chain of symbolic refs; this is the first.
        matches!(target.target(), gix::refs::TargetRef::Object(_)).then_some(())?;
        decorations.head_branch = Some(branch);
    }
    let id = head.follow_to_object().ok()?.detach();
    decorations.add(objects, Kind::Head, "HEAD".into(), id)?;
    Some(decorations)
}

impl Decorations {
    /// `add_ref_decoration`: the object the ref names, and through tags
    /// what they point to.
    fn add(
        &mut self,
        objects: Objects<'_>,
        mut kind: Kind,
        name: BString,
        mut id: ObjectId,
    ) -> Option<()> {
        loop {
            let header = objects.stat(id)?;
            if header.kind() != gix::object::Kind::Tree {
                self.not_trees.insert(id);
            }
            match header.kind() {
                gix::object::Kind::Commit => {
                    let decoration = Decoration { kind, name };
                    self.by_commit.entry(id).or_default().push(decoration);
                    return Some(());
                }
                gix::object::Kind::Tag => {
                    let tag = objects.find(id)?;
                    // git passes over a tag whose target it cannot read.
                    let Some((target, declared)) = tag_target(&tag.data) else {
                        return Some(());
                    };
                    let actual = objects.stat(target)?.kind();
                    (declared == actual.as_bytes()).then_some(())?;
                    id = target;
                    kind = Kind::Tag;
                }
                _ => return Some(()),
            }
        }
    }

    /// Whether git, having loaded these, refuses `id` as the tree of a commit.
    pub(super) fn not_a_tree(&self, id: &ObjectId) -> bool {
        self.not_trees.contains(id)
    }

    /// `format_decorations` with `%D`'s empty prefix and suffix.
    pub(super) fn write(&self, out: &mut Vec<u8>, id: &ObjectId) {
        let Some(list) = self.by_commit.get(id) else {
            return;
        };
        let has_head = list.iter().any(|d| d.kind == Kind::Head);
        let current = self
            .head_branch
            .as_ref()
            .filter(|_| has_head)
            .and_then(|branch| {
                list.iter()
                    .rposition(|d| d.kind == Kind::Branch && d.name == *branch)
            });
        let mut first = true;
        for (index, decoration) in list.iter().enumerate().rev() {
            if Some(index) == current {
                continue;
            }
            if !first {
                out.extend_from_slice(b", ");
            }
            first = false;
            if decoration.kind == Kind::Tag {
                out.extend_from_slice(b"tag: ");
            }
            out.extend_from_slice(short(&decoration.name));
            if let Some(current) = current.filter(|_| decoration.kind == Kind::Head) {
                out.extend_from_slice(b" -> ");
                out.extend_from_slice(short(&list[current].name));
            }
        }
    }
}

/// The object a tag points to and the type it declares, read as
/// `parse_tag_buffer` reads them. git gives up silently before it has both
/// (a tag shorter than 64 bytes, no `object <hex>` line, no `type` line
/// shorter than 20 bytes): `None`, and the ref decorates nothing. After
/// that it looks the target up as the declared type, and the rest of the
/// tag no longer matters. A declared type other than the target's makes it
/// report errors; the caller falls back on that.
fn tag_target(raw: &[u8]) -> Option<(ObjectId, &[u8])> {
    if raw.len() < 40 + 24 {
        return None;
    }
    let (object, rest) = raw.strip_prefix(b"object ")?.split_at_checked(40)?;
    let rest = rest.strip_prefix(b"\n")?;
    let (declared, _) = rest.strip_prefix(b"type ")?.split_once_str(b"\n")?;
    if declared.len() >= 20 {
        return None;
    }
    // git compares the type as a C string: up to the first NUL.
    let declared = declared.split(|&byte| byte == 0).next().unwrap_or_default();
    Some((ObjectId::from_hex(object).ok()?, declared))
}

/// `prettify_refname`.
fn short(name: &[u8]) -> &[u8] {
    ["refs/heads/", "refs/tags/", "refs/remotes/"]
        .iter()
        .find_map(|prefix| name.strip_prefix(prefix.as_bytes()))
        .unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> ObjectId {
        ObjectId::from_bytes_or_panic(&[n; 20])
    }

    fn decorations(list: &[(Kind, &str)], head_branch: Option<&str>) -> Decorations {
        let list = list
            .iter()
            .map(|&(kind, name)| Decoration {
                kind,
                name: name.into(),
            })
            .collect();
        Decorations {
            by_commit: HashMap::from([(id(1), list)]),
            head_branch: head_branch.map(BString::from),
            not_trees: HashSet::new(),
        }
    }

    fn written(decorations: &Decorations) -> String {
        let mut out = Vec::new();
        decorations.write(&mut out, &id(1));
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn newest_first_with_head_on_its_branch() {
        // Added in git's order: sorted refs, then HEAD.
        let list = [
            (Kind::Branch, "refs/heads/a"),
            (Kind::Branch, "refs/heads/main"),
            (Kind::Other, "refs/remotes/origin/HEAD"),
            (Kind::Other, "refs/remotes/origin/main"),
            (Kind::Other, "refs/stash"),
            (Kind::Tag, "refs/tags/ann"),
            (Kind::Tag, "refs/tags/light"),
            (Kind::Head, "HEAD"),
        ];
        assert_eq!(
            written(&decorations(&list, Some("refs/heads/main"))),
            "HEAD -> main, tag: light, tag: ann, refs/stash, origin/main, origin/HEAD, a"
        );
        assert_eq!(
            written(&decorations(&list, None)),
            "HEAD, tag: light, tag: ann, refs/stash, origin/main, origin/HEAD, main, a"
        );
        // HEAD on a branch that is elsewhere, or not a branch.
        for branch in ["refs/heads/other", "refs/remotes/origin/main"] {
            assert!(written(&decorations(&list, Some(branch))).starts_with("HEAD, tag: light"));
        }
        // The branch without HEAD on this commit.
        let list = [(Kind::Branch, "refs/heads/main")];
        assert_eq!(
            written(&decorations(&list, Some("refs/heads/main"))),
            "main"
        );
        assert_eq!(written(&Decorations::default()), "");
    }

    #[test]
    fn tags_as_git_parses_them() {
        let hex = "1".repeat(40);
        let target = |raw: &str| tag_target(raw.as_bytes()).map(|(id, kind)| (id, kind.to_vec()));
        let read = target(&format!("object {hex}\ntype commit\ntag v1\n\nmessage\n"));
        assert_eq!(read, Some((id(0x11), b"commit".to_vec())));
        // Past the type, git no longer looks; upper-case hex is hex.
        let upper = "A".repeat(40);
        for raw in [
            format!("object {hex}\ntype commit\n\nno tag line here\n"),
            format!("object {upper}\ntype commit\ntag v1\n\nmessage\n"),
            format!("object {hex}\ntype bogus\ntag v1\n\nmessage\n"),
            format!("object {hex}\ntype commitcommitcommitc\ntag v1\n\nm\n"),
        ] {
            assert!(target(&raw).is_some(), "{raw:?}");
        }
        for raw in [
            format!("object {hex}\ntype tag\ntag \n"),
            format!("object {hex}x\ntype commit\ntag v1\n\nmessage\n"),
            format!(
                "object {}\ntype commit\ntag v1\n\nmessage\n",
                "1".repeat(39)
            ),
            format!("object {hex}\ntype commitcommitcommitco\ntag v1\n\nm\n"),
            format!("type commit\nobject {hex}\ntag v1\n\nmessage\n"),
            format!("object {hex}\ntype commit"),
        ] {
            assert_eq!(target(&raw), None, "{raw:?}");
        }
    }

    #[test]
    fn the_default_filter_and_short_names() {
        for name in [
            "refs/heads/x",
            "refs/tags/v1",
            "refs/remotes/o/x",
            "refs/stash",
        ] {
            assert!(decorated(name.as_bytes()), "{name}");
        }
        for name in [
            "refs/notes/commits",
            "refs/headsx/y",
            "refs/stashed",
            "refs/prefetch/remotes/o/x",
            "refs/bisect/bad",
        ] {
            assert!(!decorated(name.as_bytes()), "{name}");
        }
        assert_eq!(short(b"refs/heads/refs/tags/x"), b"refs/tags/x");
        assert_eq!(short(b"refs/stash"), b"refs/stash");
        assert_eq!(short(b"HEAD"), b"HEAD");
    }
}
