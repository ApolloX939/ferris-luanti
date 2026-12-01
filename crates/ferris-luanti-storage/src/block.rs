//! A map block as it is remembered.
//!
//! A server may give its nodes other numbers after a restart or a change of
//! mods, so a remembered block names them.

use std::collections::{BTreeMap, HashMap};

use ferris_luanti_proto::compress::{zlib_compress, zlib_decompress};
use ferris_luanti_proto::content::CONTENT_UNKNOWN;
use ferris_luanti_proto::map::{BLOCK_NODES, MapBlock, Node};
use ferris_luanti_proto::nodemeta::NodeMetadata;
use ferris_luanti_proto::wire::{Reader, V3s16, WireError, Writer};

/// The first byte of the stored form.
const FORMAT: u8 = 1;

/// The most a stored block may decompress to.
const MAX_SIZE: usize = 16 * 1024 * 1024;

/// A map block with its nodes by name, and when it was last seen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredBlock {
    /// When a bot last saw it, in Unix seconds. An old time means the block
    /// may have changed since.
    pub last_seen: u64,
    underground: bool,
    generated: bool,
    lighting_complete: u16,
    /// The names of the nodes in the block, each once.
    names: Vec<String>,
    /// For each node in storage order, its name's index and its parameters.
    nodes: Vec<(u16, u8, u8)>,
    /// Node metadata by place in storage order.
    metadata: BTreeMap<usize, NodeMetadata>,
}

/// The place in storage order of a node within its block.
fn index(p: V3s16) -> usize {
    let c = |v: i16| usize::from(v.rem_euclid(16).unsigned_abs());
    c(p.x) + 16 * c(p.y) + 256 * c(p.z)
}

/// The position within its block of a place in storage order.
fn position(index: usize) -> V3s16 {
    let c = |v: usize| (v % 16) as i16;
    V3s16 {
        x: c(index),
        y: c(index / 16),
        z: c(index / 256),
    }
}

impl StoredBlock {
    /// Remembers `block`, naming its nodes with `name_of`. An id it has no
    /// name for is stored as `unknown`.
    pub fn capture<'a>(
        block: &MapBlock,
        name_of: impl Fn(u16) -> Option<&'a str>,
        last_seen: u64,
    ) -> Self {
        let mut names = Vec::new();
        let mut indexes = HashMap::new();
        let nodes = block
            .nodes()
            .iter()
            .map(|node| {
                let i = *indexes.entry(node.content).or_insert_with(|| {
                    names.push(name_of(node.content).unwrap_or("unknown").to_string());
                    (names.len() - 1) as u16
                });
                (i, node.param1, node.param2)
            })
            .collect();
        let metadata = (0..BLOCK_NODES)
            .filter_map(|i| Some((i, block.metadata(position(i))?.clone())))
            .collect();
        Self {
            last_seen,
            underground: block.underground,
            generated: block.generated,
            lighting_complete: block.lighting_complete,
            names,
            nodes,
            metadata,
        }
    }

    /// The block with the ids `id_of` gives the names now. A name it does not
    /// know becomes the unknown node.
    pub fn to_map_block(&self, id_of: impl Fn(&str) -> Option<u16>) -> MapBlock {
        let ids: Vec<u16> = self
            .names
            .iter()
            .map(|name| id_of(name).unwrap_or(CONTENT_UNKNOWN))
            .collect();
        let mut block = MapBlock::filled(Node::new(CONTENT_UNKNOWN));
        block.underground = self.underground;
        block.generated = self.generated;
        block.lighting_complete = self.lighting_complete;
        for (i, &(name, param1, param2)) in self.nodes.iter().enumerate() {
            let content = ids
                .get(usize::from(name))
                .copied()
                .unwrap_or(CONTENT_UNKNOWN);
            let node = Node {
                content,
                param1,
                param2,
            };
            block.set_node(position(i), node);
        }
        for (&i, metadata) in &self.metadata {
            block.set_metadata(position(i), metadata.clone());
        }
        block
    }

    /// The name of the node at `p` (a node position, in this block or taken
    /// as within it).
    pub fn node_name(&self, p: V3s16) -> &str {
        self.nodes
            .get(index(p))
            .and_then(|&(name, ..)| self.names.get(usize::from(name)))
            .map_or("unknown", String::as_str)
    }

    /// The nodes that have metadata, with their positions within the block.
    pub fn metadata(&self) -> impl Iterator<Item = (V3s16, &NodeMetadata)> {
        self.metadata.iter().map(|(&i, m)| (position(i), m))
    }

    /// The bytes to store, without [`last_seen`](Self::last_seen).
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::default();
        w.u8(u8::from(self.underground) | u8::from(self.generated) << 1);
        w.u16(self.lighting_complete);
        w.u16(self.names.len() as u16);
        for name in &self.names {
            // names come from definitions, which hold them in this form
            let _ = w.string(name.as_bytes());
        }
        for &(name, param1, param2) in &self.nodes {
            w.u16(name);
            w.u8(param1);
            w.u8(param2);
        }
        let metadata = serde_json::to_vec(&self.metadata).unwrap_or_default();
        let _ = w.long_string(&metadata);
        let mut bytes = vec![FORMAT];
        bytes.extend(zlib_compress(&w.into_bytes()));
        bytes
    }

    /// Reads what [`encode`](Self::encode) wrote.
    pub fn decode(bytes: &[u8], last_seen: u64) -> Result<Self, WireError> {
        let Some((&FORMAT, packed)) = bytes.split_first() else {
            return Err(WireError::Decompress);
        };
        let body = zlib_decompress(packed, MAX_SIZE)?;
        let mut r = Reader::new(&body);
        let flags = r.u8()?;
        let lighting_complete = r.u16()?;
        let names = (0..r.u16()?)
            .map(|_| Ok(String::from_utf8_lossy(r.string()?).into_owned()))
            .collect::<Result<_, WireError>>()?;
        let nodes = (0..BLOCK_NODES)
            .map(|_| Ok((r.u16()?, r.u8()?, r.u8()?)))
            .collect::<Result<_, WireError>>()?;
        let metadata =
            serde_json::from_slice(r.long_string()?).map_err(|_| WireError::Decompress)?;
        Ok(Self {
            last_seen,
            underground: flags & 1 != 0,
            generated: flags & 2 != 0,
            lighting_complete,
            names,
            nodes,
            metadata,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferris_luanti_proto::content::{CONTENT_AIR, CONTENT_UNKNOWN};

    const AT: V3s16 = V3s16 { x: 1, y: 2, z: 3 };

    fn names(id: u16) -> Option<&'static str> {
        match id {
            CONTENT_AIR => Some("air"),
            7 => Some("default:stone"),
            9 => Some("default:chest"),
            _ => None,
        }
    }

    /// A block of air with a stone and a chest with something written on it.
    fn block() -> MapBlock {
        let mut block = MapBlock::filled(Node::new(CONTENT_AIR));
        block.set_node(V3s16 { x: 0, y: 0, z: 0 }, Node::new(7));
        let chest = Node {
            content: 9,
            param1: 3,
            param2: 2,
        };
        block.set_node(AT, chest);
        let mut metadata = NodeMetadata::default();
        metadata.fields.insert("infotext".into(), b"Chest".to_vec());
        block.set_metadata(AT, metadata);
        block
    }

    #[test]
    fn a_block_comes_back_under_the_ids_the_server_uses_now() {
        let stored = StoredBlock::capture(&block(), names, 1000);
        assert_eq!(stored.last_seen, 1000);
        // after a restart the same names have other ids
        let ids = |name: &str| match name {
            "air" => Some(CONTENT_AIR),
            "default:stone" => Some(70),
            "default:chest" => Some(90),
            _ => None,
        };
        let back = stored.to_map_block(ids);
        assert_eq!(back.node(V3s16 { x: 0, y: 0, z: 0 }).content, 70);
        assert_eq!(
            back.node(AT),
            Node {
                content: 90,
                param1: 3,
                param2: 2
            }
        );
        assert_eq!(back.metadata(AT), block().metadata(AT));
        assert_eq!(back.metadata_count(), 1);
    }

    #[test]
    fn a_node_nobody_knows_is_unknown() {
        let stored = StoredBlock::capture(&block(), names, 0);
        let back = stored.to_map_block(|name| (name == "air").then_some(CONTENT_AIR));
        assert_eq!(back.node(AT).content, CONTENT_UNKNOWN);
        assert_eq!(stored.node_name(AT), "default:chest");
        let unnamed = StoredBlock::capture(&MapBlock::filled(Node::new(500)), names, 0);
        assert_eq!(unnamed.node_name(AT), "unknown");
    }

    #[test]
    fn the_bytes_hold_everything_and_are_small() {
        let stored = StoredBlock::capture(&block(), names, 1000);
        let bytes = stored.encode();
        assert!(bytes.len() < 600, "{} bytes", bytes.len());
        assert_eq!(StoredBlock::decode(&bytes, 1000), Ok(stored));
    }

    #[test]
    fn damaged_bytes_are_refused() {
        let bytes = StoredBlock::capture(&block(), names, 0).encode();
        assert!(StoredBlock::decode(&[], 0).is_err());
        assert!(StoredBlock::decode(&bytes[..bytes.len() / 2], 0).is_err());
        let mut other = bytes.clone();
        other[0] = 200;
        assert!(StoredBlock::decode(&other, 0).is_err());
    }
}
