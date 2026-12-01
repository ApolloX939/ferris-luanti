//! Node metadata: the text fields and inventory a node carries (a sign's
//! text, a chest's contents).
//!
//! Metadata arrives two ways, both verified against Luanti 5.18.0
//! (`nodemetadata.cpp`): inside every map block, after the bulk node data
//! (positions packed into the block), and in `TOCLIENT_NODEMETA_CHANGED`
//! (absolute positions). Both are a [`read_list`] over the same layout.

use std::collections::{BTreeMap, BTreeSet};

use crate::inventory::Inventory;
use crate::wire::{Reader, V3s16, WireError, Writer};

/// What one node carries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NodeMetadata {
    /// Text fields, such as a sign's `text` or a chest's `formspec`. Values
    /// are bytes: Luanti does not require UTF-8.
    pub fields: BTreeMap<String, Vec<u8>>,
    /// Names of fields the game marked private. The server does not send
    /// private fields to clients, so these names only appear for fields the
    /// server sent anyway (they are listed from format version 2 on, and the
    /// server writes none).
    pub private: BTreeSet<String>,
    /// The node's inventory, such as a chest's `main` list.
    pub inventory: Inventory,
}

impl NodeMetadata {
    /// A field's value.
    pub fn field(&self, name: &str) -> Option<&[u8]> {
        self.fields.get(name).map(Vec::as_slice)
    }

    /// A field's value as text, with invalid UTF-8 replaced.
    pub fn text(&self, name: &str) -> Option<String> {
        self.field(name)
            .map(|v| String::from_utf8_lossy(v).into_owned())
    }

    /// Whether there is nothing in it (`NodeMetadata::empty`).
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.inventory.lists().is_empty()
    }

    /// Reads one node's metadata (`NodeMetadata::deSerialize`); returns it
    /// and how many bytes it took.
    fn read(data: &[u8], version: u8) -> Result<(Self, usize), WireError> {
        let mut r = Reader::new(data);
        let mut meta = Self::default();
        for _ in 0..r.u32()? {
            let name = r.text()?;
            let value = r.long_string()?.to_vec();
            if version >= 2 && r.u8()? == 1 {
                meta.private.insert(name.clone());
            }
            meta.fields.insert(name, value);
        }
        let used = data.len() - r.remaining();
        let taken = meta.inventory.update_prefix(&data[used..])?;
        Ok((meta, used + taken))
    }

    fn write(&self, version: u8, w: &mut Writer) -> Result<(), WireError> {
        w.u32(u32::try_from(self.fields.len()).map_err(|_| WireError::TooMany)?);
        for (name, value) in &self.fields {
            w.string(name.as_bytes())?;
            w.long_string(value)?;
            if version >= 2 {
                w.u8(u8::from(self.private.contains(name)));
            }
        }
        w.raw(&self.inventory.serialize());
        Ok(())
    }
}

/// How positions are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum MetaPositions {
    /// Three `i16` node coordinates (`TOCLIENT_NODEMETA_CHANGED`).
    Absolute,
    /// One `u16` for the place in a block, `x + 16 * y + 256 * z` (map
    /// blocks).
    InBlock,
}

/// Reads a `NodeMetadataList` (`NodeMetadataList::deSerialize`): `u8
/// version` (0 is "nothing", above 2 is an error), `u16 count`, then per
/// entry a position and the metadata. A repeated position is ignored (the
/// first wins, as in Luanti), and so is an in-block position that is not in
/// the block (`z` over 15). Returns the entries and how many bytes it took.
pub fn read_list(
    data: &[u8],
    positions: MetaPositions,
) -> Result<(Vec<(V3s16, NodeMetadata)>, usize), WireError> {
    let mut r = Reader::new(data);
    let version = r.u8()?;
    if version == 0 {
        return Ok((Vec::new(), 1));
    }
    if version > 2 {
        return Err(WireError::UnsupportedVersion);
    }
    let count = r.u16()?;
    let mut entries: Vec<(V3s16, NodeMetadata)> = Vec::new();
    let mut seen = BTreeSet::new();
    let mut consumed = data.len() - r.remaining();
    let mut in_range = true;
    for _ in 0..count {
        let pos = match positions {
            MetaPositions::Absolute => r.v3s16()?,
            MetaPositions::InBlock => {
                let p = r.u16()?;
                if p >= 4096 {
                    in_range = false;
                }
                V3s16 {
                    x: (p & 15) as i16,
                    y: ((p >> 4) & 15) as i16,
                    z: (p >> 8) as i16,
                }
            }
        };
        consumed = data.len() - r.remaining();
        let (meta, used) = NodeMetadata::read(&data[consumed..], version)?;
        r.take(used)?;
        consumed += used;
        let keep = std::mem::replace(&mut in_range, true);
        if keep && seen.insert((pos.x, pos.y, pos.z)) {
            entries.push((pos, meta));
        }
    }
    Ok((entries, consumed))
}

/// Writes a list the way the server does (format version 2), for tests and
/// fake servers.
pub fn write_list(
    entries: &[(V3s16, NodeMetadata)],
    positions: MetaPositions,
) -> Result<Vec<u8>, WireError> {
    let mut w = Writer::new();
    if entries.is_empty() {
        w.u8(0);
        return Ok(w.into_bytes());
    }
    w.u8(2);
    w.u16(u16::try_from(entries.len()).map_err(|_| WireError::TooMany)?);
    for (pos, meta) in entries {
        match positions {
            MetaPositions::Absolute => w.v3s16(*pos),
            MetaPositions::InBlock => {
                if ![pos.x, pos.y, pos.z].iter().all(|c| (0..16).contains(c)) {
                    return Err(WireError::Invalid);
                }
                w.u16(((pos.z as u16 * 16) + pos.y as u16) * 16 + pos.x as u16);
            }
        }
        meta.write(2, &mut w)?;
    }
    Ok(w.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::{InventoryList, ItemStack};
    use crate::testutil::Rng;

    fn v(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    fn chest() -> NodeMetadata {
        let mut meta = NodeMetadata::default();
        meta.fields
            .insert("infotext".into(), b"Chest (owned)".to_vec());
        meta.fields.insert("formspec".into(), b"size[8,9]".to_vec());
        meta.inventory.set_list(InventoryList {
            name: "main".into(),
            width: 0,
            items: vec![
                ItemStack::new("default:dirt", 5),
                ItemStack::empty(),
                ItemStack::new("default:stick", 2),
            ],
        });
        meta
    }

    #[test]
    fn metadata_round_trips_with_either_kind_of_position() {
        let sign = {
            let mut m = NodeMetadata::default();
            m.fields.insert("text".into(), vec![0, 255, b'x']);
            m
        };
        let abs = vec![(v(-100, 5, 300), chest()), (v(1, 2, 3), sign.clone())];
        let bytes = write_list(&abs, MetaPositions::Absolute).unwrap();
        assert_eq!(
            read_list(&bytes, MetaPositions::Absolute).unwrap(),
            (abs, bytes.len())
        );
        let rel = vec![(v(0, 15, 7), chest()), (v(15, 0, 1), sign)];
        let bytes = write_list(&rel, MetaPositions::InBlock).unwrap();
        assert_eq!(
            read_list(&bytes, MetaPositions::InBlock).unwrap(),
            (rel, bytes.len())
        );
        assert_eq!(
            write_list(&[(v(16, 0, 0), chest())], MetaPositions::InBlock),
            Err(WireError::Invalid)
        );
    }

    #[test]
    fn nothing_is_a_zero_version() {
        assert_eq!(
            read_list(&[0], MetaPositions::InBlock).unwrap(),
            (vec![], 1)
        );
        assert_eq!(
            read_list(
                &write_list(&[], MetaPositions::Absolute).unwrap(),
                MetaPositions::Absolute
            )
            .unwrap()
            .0,
            vec![]
        );
        assert_eq!(
            read_list(&[3, 0, 0], MetaPositions::Absolute),
            Err(WireError::UnsupportedVersion)
        );
    }

    #[test]
    fn version_one_has_no_private_flags() {
        let mut w = Writer::new();
        w.u8(1);
        w.u16(1);
        w.u16(0x0123); // x 3, y 2, z 1
        w.u32(1);
        w.string(b"k").unwrap();
        w.long_string(b"v").unwrap();
        w.raw(b"EndInventory\n");
        let (entries, used) = read_list(&w.into_bytes(), MetaPositions::InBlock).unwrap();
        assert_eq!(entries[0].0, v(3, 2, 1));
        assert_eq!(entries[0].1.field("k"), Some(&b"v"[..]));
        // version, count, position, field count, "k", "v", the inventory
        assert_eq!(used, 1 + 2 + 2 + 4 + (2 + 1) + (4 + 1) + 13);
    }

    #[test]
    fn private_flags_are_read_and_duplicates_and_stray_positions_ignored() {
        let mut first = NodeMetadata::default();
        first.fields.insert("a".into(), b"1".to_vec());
        first.private.insert("a".into());
        let mut second = NodeMetadata::default();
        second.fields.insert("a".into(), b"2".to_vec());
        let bytes = write_list(
            &[(v(1, 1, 1), first.clone()), (v(1, 1, 1), second)],
            MetaPositions::InBlock,
        )
        .unwrap();
        let (entries, _) = read_list(&bytes, MetaPositions::InBlock).unwrap();
        assert_eq!(entries, vec![(v(1, 1, 1), first)]);
        // a position past the end of the block is dropped
        let mut w = Writer::new();
        w.u8(2);
        w.u16(1);
        w.u16(5000);
        w.u32(0);
        w.raw(b"EndInventory\n");
        assert_eq!(
            read_list(&w.into_bytes(), MetaPositions::InBlock)
                .unwrap()
                .0,
            vec![]
        );
    }

    #[test]
    fn every_truncation_is_an_error() {
        let bytes = write_list(&[(v(1, 2, 3), chest())], MetaPositions::Absolute).unwrap();
        // (the last newline is optional: a final line needs none)
        for cut in 1..bytes.len() - 1 {
            assert!(
                read_list(&bytes[..cut], MetaPositions::Absolute).is_err(),
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn damaged_metadata_never_panics() {
        let mut rng = Rng::new(0x0e7a_da7a_0000_0005);
        let good = write_list(&[(v(1, 2, 3), chest())], MetaPositions::Absolute).unwrap();
        for _ in 0..3000 {
            let mut data = good.clone();
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(data.len());
                data[at] = rng.next() as u8;
            }
            if rng.below(3) == 0 {
                data.truncate(rng.below(data.len() + 1));
            }
            let _ = read_list(&data, MetaPositions::Absolute);
            let _ = read_list(&data, MetaPositions::InBlock);
        }
    }
}
