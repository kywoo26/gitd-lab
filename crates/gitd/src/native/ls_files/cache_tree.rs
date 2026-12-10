//! The `TREE` extension (the cache tree) as git reads it (`read_one`).
//!
//! git ignores a body it cannot parse, and dies (`cache-tree: internal
//! error`) when a tree has the same subtree twice. A body is let through
//! when it parses to its end and the subtrees of each tree are in the order
//! git writes them (by length, then bytes), which has no twice.

/// How deep a tree may go; git goes as deep as the body does.
const DEPTH: usize = 512;

pub(super) fn check(data: &[u8]) -> Option<()> {
    let rest = node(data, 0)?;
    rest.is_empty().then_some(())
}

/// A tree: its name, NUL, `<entries> <subtrees>\n`, the id of the tree
/// unless entries is negative, and each subtree. Returns what follows.
fn node(data: &[u8], depth: usize) -> Option<&[u8]> {
    if depth > DEPTH {
        return None;
    }
    let name = data.iter().position(|&byte| byte == 0)?;
    let mut rest = &data[name + 1..];
    let (entries, after) = number(rest)?;
    rest = after.strip_prefix(b" ")?;
    let (subtrees, after) = number(rest)?;
    rest = after.strip_prefix(b"\n")?;
    if subtrees < 0 {
        return None;
    }
    if entries >= 0 {
        rest = rest.get(20..)?;
    }
    let mut before: Option<&[u8]> = None;
    for _ in 0..subtrees {
        let name = rest.get(..rest.iter().position(|&byte| byte == 0)?)?;
        if before.is_some_and(|before| (before.len(), before) >= (name.len(), name)) {
            return None;
        }
        before = Some(name);
        rest = node(rest, depth + 1)?;
    }
    Some(rest)
}

/// An optional minus and at most nine digits.
fn number(data: &[u8]) -> Option<(i64, &[u8])> {
    let (negative, digits) = match data.strip_prefix(b"-") {
        Some(rest) => (true, rest),
        None => (false, data),
    };
    let length = digits
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if length == 0 || length > 9 {
        return None;
    }
    let value: i64 = std::str::from_utf8(&digits[..length]).ok()?.parse().ok()?;
    Some((if negative { -value } else { value }, &digits[length..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(name: &str, entries: i32, subtrees: &[Vec<u8>]) -> Vec<u8> {
        let mut bytes = name.as_bytes().to_vec();
        bytes.extend(format!("\0{entries} {}\n", subtrees.len()).bytes());
        if entries >= 0 {
            bytes.extend([7; 20]);
        }
        for subtree in subtrees {
            bytes.extend_from_slice(subtree);
        }
        bytes
    }

    #[test]
    fn a_cache_tree_is_let_through_when_git_reads_it_whole() {
        let leaf = |name| tree(name, 1, &[]);
        let good = tree(
            "",
            3,
            &[leaf("b"), leaf("aa"), tree("cc", -1, &[leaf("d")])],
        );
        assert!(check(&good).is_some());
        assert!(check(&tree("", -1, &[])).is_some());
        for bad in [
            tree("", 3, &[leaf("aa"), leaf("b")]),
            tree("", 3, &[leaf("a"), leaf("a")]),
            tree("", 3, &[leaf("b"), leaf("a")]),
            good[..good.len() - 1].to_vec(),
            [good.clone(), vec![0]].concat(),
            b"\0x 0\n".to_vec(),
            b"\0-1 -1\n".to_vec(),
            b"\x001 0".to_vec(),
            b"".to_vec(),
        ] {
            assert!(check(&bad).is_none(), "{bad:?}");
        }
    }
}
