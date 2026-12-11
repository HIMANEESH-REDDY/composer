//! Cheap admission bounds on reviewed bundle headers before Git imports bytes.
//! This is not a decompression, disk, memory or subprocess deadline guarantee.
const MAX_HEADER_BYTES: usize = 1024 * 1024;
const MAX_PACK_OBJECTS: u32 = 100_000;

pub(crate) fn check_pack_header(bytes: &[u8]) -> Result<u32, &'static str> {
    if !bytes.starts_with(b"# v2 git bundle\n") && !bytes.starts_with(b"# v3 git bundle\n") {
        return Err("unsupported offline bundle header");
    }
    // A bundle header is terminated by an empty LF-delimited line.
    let offset = bytes[..bytes.len().min(MAX_HEADER_BYTES)]
        .windows(2)
        .position(|pair| pair == b"\n\n")
        .ok_or("offline bundle header exceeds budget or lacks terminator")?
        + 2;
    let pack = &bytes[offset..];
    // The repository importer accepts SHA-1 Git objects only. A pack has a
    // 12-byte header and a checksum trailer of at least 20 bytes.
    if pack.len() < 32 || !pack.starts_with(b"PACK") {
        return Err("invalid offline bundle pack header");
    }
    let version = u32::from_be_bytes(pack[4..8].try_into().unwrap());
    let objects = u32::from_be_bytes(pack[8..12].try_into().unwrap());
    if !matches!(version, 2 | 3) {
        return Err("unsupported offline bundle pack version");
    }
    if !(1..=MAX_PACK_OBJECTS).contains(&objects) {
        return Err("offline bundle pack object count exceeds budget");
    }
    Ok(objects)
}

// Conservative admission policy for the logical sizes reported by Git.
// These bounds do not constrain pack expansion during the earlier import.
pub(crate) const MAX_OBJECT_BYTES: u64 = 32 * 1024 * 1024;
const MAX_LOGICAL_BYTES: u64 = 512 * 1024 * 1024;

pub(crate) fn check_object_inventory(
    inventory: &str,
    declared_objects: u32,
) -> Result<(), &'static str> {
    if !(1..=MAX_PACK_OBJECTS).contains(&declared_objects) {
        return Err("invalid declared offline object count");
    }
    let mut count = 0_u32;
    let mut total = 0_u64;
    for line in inventory.lines() {
        count += 1;
        if count > declared_objects {
            return Err("offline object inventory exceeds declared count");
        }
        let mut fields = line.split_ascii_whitespace();
        let oid = fields.next().ok_or("invalid offline object inventory")?;
        let kind = fields.next().ok_or("invalid offline object inventory")?;
        let size = fields.next().ok_or("invalid offline object inventory")?;
        if fields.next().is_some()
            || oid.len() != 40
            || !oid
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            || !matches!(kind, "blob" | "tree" | "commit" | "tag")
            || size.is_empty()
            || !size.bytes().all(|b| b.is_ascii_digit())
        {
            return Err("invalid offline object inventory");
        }
        let size: u64 = size.parse().map_err(|_| "invalid offline object size")?;
        if size > MAX_OBJECT_BYTES {
            return Err("offline Git object exceeds logical size budget");
        }
        total = total
            .checked_add(size)
            .ok_or("offline Git logical size overflow")?;
        if total > MAX_LOGICAL_BYTES {
            return Err("offline Git objects exceed aggregate logical size budget");
        }
    }
    if count == 0 {
        return Err("empty offline object inventory");
    }
    Ok(())
}

// Count every expanded path, including duplicate references to the same blob
// and repeated subtrees. No filename is parsed or captured. The logical byte
// bound is not a disk quota (checkout filters, metadata and filesystem overhead
// are outside this count).
const MAX_TREE_ENTRIES: usize = 20_000;
const MAX_TREE_OUTPUT: u64 = 1024 * 1024;

fn check_checkout_inventory(inventory: &str) -> Result<(), &'static str> {
    let mut total = 0_u64;
    for (index, line) in inventory.lines().enumerate() {
        if index >= MAX_TREE_ENTRIES {
            return Err("offline checkout exceeds tree entry budget");
        }
        let mut fields = line.split_ascii_whitespace();
        let mode = fields.next().ok_or("invalid offline checkout inventory")?;
        let kind = fields.next().ok_or("invalid offline checkout inventory")?;
        let size = fields.next().ok_or("invalid offline checkout inventory")?;
        if fields.next().is_some() {
            return Err("invalid offline checkout inventory");
        }
        match (mode, kind) {
            ("040000", "tree") | ("160000", "commit") if size == "-" => {}
            ("100644" | "100755" | "120000", "blob") => {
                if size.is_empty() || !size.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("invalid offline checkout size");
                }
                let size: u64 = size.parse().map_err(|_| "invalid offline checkout size")?;
                if size > MAX_OBJECT_BYTES {
                    return Err("offline checkout blob exceeds logical size budget");
                }
                total = total
                    .checked_add(size)
                    .ok_or("offline checkout size overflow")?;
                if total > MAX_LOGICAL_BYTES {
                    return Err("offline checkout exceeds aggregate blob size budget");
                }
            }
            _ => return Err("invalid offline checkout inventory"),
        }
    }
    Ok(())
}

pub(crate) fn check_checkout_tree(
    checkout: &std::path::Path,
    revision: &str,
) -> Result<(), crate::RepositoryError> {
    use crate::{RepositoryError, hardened_git_command};
    let mut command = hardened_git_command();
    command.arg("-C").arg(checkout).args([
        "ls-tree",
        "-r",
        "-t",
        "--format=%(objectmode) %(objecttype) %(objectsize)",
        revision,
    ]);
    let output = crate::git_process::run(
        &mut command,
        std::time::Duration::from_secs(120),
        MAX_TREE_OUTPUT as usize,
    )
    .map_err(RepositoryError::GitUnavailable)?;
    if !output.status.success() {
        return Err(RepositoryError::CloneFailed(
            "offline checkout inventory failed".into(),
        ));
    }
    let inventory = std::str::from_utf8(&output.stdout).map_err(|_| {
        RepositoryError::CloneFailed("invalid offline checkout inventory encoding".into())
    })?;
    check_checkout_inventory(inventory)
        .map_err(|message| RepositoryError::CloneFailed(message.into()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(version: u32, count: u32) -> Vec<u8> {
        let mut bytes =
            b"# v2 git bundle\n0123456789012345678901234567890123456789 HEAD\n\nPACK".to_vec();
        bytes.extend(version.to_be_bytes());
        bytes.extend(count.to_be_bytes());
        bytes.extend([0; 20]);
        bytes
    }

    #[test]
    fn rejects_excessive_counts_before_import() {
        for count in [1, 252, 429, MAX_PACK_OBJECTS] {
            assert_eq!(check_pack_header(&header(2, count)), Ok(count));
        }
        for count in [0, MAX_PACK_OBJECTS + 1, u32::MAX] {
            assert!(check_pack_header(&header(2, count)).is_err());
        }
    }

    #[test]
    fn rejects_invalid_or_truncated_headers() {
        let good = header(3, 10);
        assert_eq!(check_pack_header(&good), Ok(10));
        for len in 0..good.len() {
            assert!(check_pack_header(&good[..len]).is_err());
        }
        assert!(check_pack_header(&header(1, 10)).is_err());
        let mut bad = good;
        let offset = bad.windows(2).position(|p| p == b"\n\n").unwrap() + 2;
        bad[offset] = b'X';
        assert!(check_pack_header(&bad).is_err());
    }

    #[test]
    fn validates_logical_object_budget_and_inventory_shape() {
        let oid = "a".repeat(40);
        let row = |size| format!("{oid} blob {size}");
        assert!(check_object_inventory(&row(MAX_OBJECT_BYTES), 1).is_ok());
        assert!(check_object_inventory(&row(MAX_OBJECT_BYTES + 1), 1).is_err());
        let at_limit = (0..16)
            .map(|_| row(MAX_OBJECT_BYTES))
            .collect::<Vec<_>>()
            .join("\n");
        assert!(check_object_inventory(&at_limit, 16).is_ok());
        assert!(check_object_inventory(&format!("{at_limit}\n{}", row(1)), 17).is_err());
        assert!(check_object_inventory(&at_limit, 15).is_err());
        for bad in [
            "",
            "missing",
            "a blob 0",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa blob +1",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa other 1",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa blob 18446744073709551616",
        ] {
            assert!(check_object_inventory(bad, 1).is_err(), "{bad}");
        }
    }

    #[test]
    fn checkout_counts_each_path_and_bounds_entry_inventory() {
        let row = format!("100644 blob {MAX_OBJECT_BYTES}");
        let limit = std::iter::repeat_n(row.as_str(), 16)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(check_checkout_inventory(&limit).is_ok());
        assert!(check_checkout_inventory(&format!("{limit}\n{row}")).is_err());
        assert!(check_checkout_inventory("040000 tree -\n160000 commit -\n120000 blob 1").is_ok());
        assert!(check_checkout_inventory(&"100644 blob 0\n".repeat(MAX_TREE_ENTRIES)).is_ok());
        assert!(check_checkout_inventory(&"100644 blob 0\n".repeat(MAX_TREE_ENTRIES + 1)).is_err());
        for bad in [
            "100644 blob -",
            "040000 tree 1",
            "100644 blob 1 extra",
            "100644 blob +1",
            "100644 blob 18446744073709551616",
        ] {
            assert!(check_checkout_inventory(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn rejects_unbounded_bundle_metadata() {
        let mut large = b"# v3 git bundle\n".to_vec();
        large.resize(MAX_HEADER_BYTES, b'x');
        large.extend(b"\n\nPACK");
        large.extend(2_u32.to_be_bytes());
        large.extend(1_u32.to_be_bytes());
        large.extend([0; 20]);
        assert!(check_pack_header(&large).is_err());
    }
}
