// SPDX-License-Identifier: GPL-3.0-only
//! A relocatable EXE may borrow the one approved APEX5 image from the local
//! Space Station. No traversal, archive extraction, network lookup or writes.
use super::{LOCAL_APEX5_LEN, flydigi_catalog, validate_local_apex5_art};
use axum::body::Bytes;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};

const MEMBER: &str = ".vite/renderer/main_window/images/products/legacy/k5/128/main.png";

pub(crate) fn installed() -> Option<Bytes> {
    let path = flydigi_catalog::known_flydigi_install_root()
        .ok()?
        .join(r"resources\app.asar");
    flydigi_catalog::safe_components(&path).ok()?;
    let mut file = std::fs::File::open(&path).ok()?;
    flydigi_catalog::checked_final_name(&file, &path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || super::is_reparse_or_symlink(&meta) {
        return None;
    }
    let bytes = member(&mut file)?;
    validate_local_apex5_art(&bytes).then(|| Bytes::from(bytes))
}

fn member(reader: &mut (impl Read + Seek)) -> Option<Vec<u8>> {
    let total = reader.seek(SeekFrom::End(0)).ok()?;
    reader.rewind().ok()?;
    let mut header = [0u8; 16];
    reader.read_exact(&mut header).ok()?;
    let word = |i| u32::from_le_bytes(header[i..i + 4].try_into().unwrap());
    let size = word(4);
    let n = word(12);
    if word(0) != 4
        || !(12..=1_048_576).contains(&size)
        || word(8) != size - 4
        || n == 0
        || n > size - 8
        || size - 8 - n > 3
    {
        return None;
    }
    let base = u64::from(size) + 8;
    let available = total.checked_sub(base)?;
    let mut index = vec![0u8; n as usize];
    reader.read_exact(&mut index).ok()?;
    let root: Value = serde_json::from_slice(&index).ok()?;
    let mut entry = &root;
    for name in MEMBER.split('/') {
        entry = entry.get("files")?.get(name)?;
        if entry.get("link").is_some()
            || entry
                .get("unpacked")
                .is_some_and(|v| v.as_bool() != Some(false))
        {
            return None;
        }
    }
    if entry.get("size")?.as_u64()? != LOCAL_APEX5_LEN as u64 {
        return None;
    }
    let raw_offset = entry.get("offset")?.as_str()?;
    if raw_offset.is_empty()
        || raw_offset.len() > 20
        || !raw_offset.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let offset = raw_offset.parse::<u64>().ok()?;
    if offset.checked_add(LOCAL_APEX5_LEN as u64)? > available {
        return None;
    }
    reader
        .seek(SeekFrom::Start(base.checked_add(offset)?))
        .ok()?;
    let mut bytes = vec![0; LOCAL_APEX5_LEN];
    reader.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;
    fn archive(path: &str, entry: Value, data: &[u8]) -> Vec<u8> {
        let mut v = entry;
        for key in path.split('/').rev() {
            v = json!({"files":{(key):v}});
        }
        let index = serde_json::to_vec(&v).unwrap();
        let n = index.len() as u32;
        let size = 8 + n.next_multiple_of(4);
        let mut out = [4, size, size - 4, n]
            .into_iter()
            .flat_map(u32::to_le_bytes)
            .collect::<Vec<_>>();
        out.extend(index);
        out.resize((size + 8) as usize, 0);
        out.extend(data);
        out
    }
    #[test]
    fn only_fixed_model_member_with_bounded_offset_and_verified_image() {
        let raw = vec![42u8; LOCAL_APEX5_LEN];
        let good = json!({"size":LOCAL_APEX5_LEN,"offset":"0"});
        let read = |p: &str, e: Value, b: &[u8]| member(&mut Cursor::new(archive(p, e, b)));
        let wrong = read(MEMBER, good.clone(), &raw).unwrap();
        assert_eq!(wrong, raw);
        assert!(!validate_local_apex5_art(&wrong));
        assert!(read(&MEMBER.replace("/k5/", "/f5/"), good.clone(), &raw).is_none());
        assert!(read(MEMBER, good.clone(), &raw[..raw.len() - 1]).is_none());
        for e in [
            json!({"size":LOCAL_APEX5_LEN,"offset":"18446744073709551615"}),
            json!({"size":LOCAL_APEX5_LEN,"offset":"0","link":"another.png"}),
            json!({"size":LOCAL_APEX5_LEN,"offset":"0","unpacked":true}),
            json!({"size":LOCAL_APEX5_LEN+1,"offset":"0"}),
        ] {
            assert!(read(MEMBER, e, &raw).is_none());
        }
        let mut huge = archive(MEMBER, good, &raw);
        huge[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(member(&mut Cursor::new(huge)).is_none());
    }
    #[test]
    #[ignore = "requires the user's installed supported Space Station; reads only the approved exact PNG"]
    fn installed_copy_works_without_a_sidecar() {
        let bytes = installed().expect("installed, verified local APEX 5 image");
        assert!(validate_local_apex5_art(&bytes));
    }
}
