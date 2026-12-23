//! Git 2.44+ recursively peels %(*objectname), as of Git commit 188782ecb1.

use gix::{ObjectId, objs::Kind};

use super::check_kind;
use crate::native::objects::{self, Objects};

pub(super) fn peeled(odb: Objects<'_>, id: ObjectId, hint: Option<ObjectId>) -> Option<String> {
    let (mut current, mut expected_kind) = (id, None);
    // Bound work on malformed cycles, long chains and unusually large objects.
    for _ in 0..32 {
        let header = odb.stored(current)?;
        if header.size() > 16 * 1024 * 1024 {
            return None;
        }
        let object = odb.find(current)?;
        if expected_kind.is_some_and(|kind| kind != object.kind) {
            return None;
        }
        match object.kind {
            Kind::Tag => {
                let tag = object.try_into_tag().ok()?;
                let tag = tag.decode().ok()?;
                current = tag.target();
                expected_kind = Some(tag.target_kind);
                continue;
            }
            Kind::Commit => {
                let commit = objects::header(&object.data)?;
                gix::objs::CommitRef::from_bytes(&object.data, id.kind()).ok()?;
                // Git 2.44 and 2.56 disagree when a blob is declared as a tree.
                // Check the on-disk kinds before Git's object-cache order matters.
                check_kind(odb, commit.tree, Kind::Tree)?;
                for parent in commit.parents {
                    check_kind(odb, parent, Kind::Commit)?;
                }
            }
            Kind::Tree => {
                object.try_into_tree().ok()?.decode().ok()?;
            }
            Kind::Blob => {}
        }
        if hint.is_some_and(|packed| packed != current || id == current) {
            return None;
        }
        return Some(if id == current {
            String::new()
        } else {
            current.to_string()
        });
    }
    None
}
