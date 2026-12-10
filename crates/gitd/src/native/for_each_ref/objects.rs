//! Git 2.44+ recursively peels %(*objectname), as of Git commit 188782ecb1.

use gix::{ObjectId, Repository, objs::Kind};

pub(super) fn peeled(repo: &Repository, id: ObjectId, hint: Option<ObjectId>) -> Option<String> {
    let (mut current, mut expected_kind) = (id, None);
    // Bound work on malformed cycles, long chains and unusually large objects.
    for _ in 0..32 {
        let header = repo.try_find_header(current).ok()??;
        if header.size() > 16 * 1024 * 1024 {
            return None;
        }
        let object = repo.find_object(current).ok()?;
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
                object.try_into_commit().ok()?.decode().ok()?;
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
