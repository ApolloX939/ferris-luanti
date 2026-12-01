//! Map data: nodes, map blocks, and positions.
//!
//! The world is a grid of nodes. The server sends it in cubes of 16 by 16 by
//! 16 nodes called map blocks (`TOCLIENT_BLOCKDATA`). A node is a content id
//! (which node type it is, see [`NodeDefinitions`](crate::content::NodeDefinitions)
//! for what the ids mean) plus two parameters whose meaning depends on the
//! type.
//!
//! The layouts are read from Luanti 5.18.0 (`mapblock.cpp`, `mapnode.cpp`,
//! `mapblock.h`, `clientpackethandler.cpp`); see `PROTOCOL.md` at the repository root. Only
//! serialization version 29, the one protocol 54 uses, is handled.

use std::collections::BTreeMap;

use crate::compress::zstd_decompress;
use crate::nodemeta::{MetaPositions, NodeMetadata, read_list, write_list};
use crate::wire::{Reader, V3s16, WireError, Writer};

/// Nodes along each side of a map block (`MAP_BLOCKSIZE`).
pub const BLOCK_SIZE: i16 = 16;

/// Nodes in a map block.
pub const BLOCK_NODES: usize = 16 * 16 * 16;

/// The largest block coordinate a client accepts: `MAX_MAP_GENERATION_LIMIT`
/// (31007) divided by the block size (`blockpos_over_max_limit` in
/// `mapblock.h`, verified). Blocks beyond it are ignored.
pub const MAX_BLOCK_COORD: i16 = 31007 / BLOCK_SIZE;

/// The most a decoded block may expand to. A block is about 16 KB of nodes
/// plus metadata, so this is generous; it is Ferris Luanti's own cap against
/// decompression bombs.
const MAX_DECOMPRESSED_BLOCK: usize = 8 * 1024 * 1024;

/// One node: its type and two parameters (`MapNode`).
///
/// What `param1` and `param2` mean depends on the node type's
/// `param_type` and `param_type_2` (see
/// [`ContentFeatures`](crate::content::ContentFeatures)); `param1` is
/// usually the light level, and `param2` things like rotation or liquid
/// level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Node {
    /// The content id: which node type this is.
    pub content: u16,
    /// First parameter, often light.
    pub param1: u8,
    /// Second parameter, such as rotation or level.
    pub param2: u8,
}

impl Node {
    /// A node of the given type with both parameters 0.
    pub fn new(content: u16) -> Self {
        Self {
            content,
            param1: 0,
            param2: 0,
        }
    }
}

/// The position of the map block that contains the node at `p`.
pub fn block_pos_of(p: V3s16) -> V3s16 {
    V3s16 {
        x: p.x.div_euclid(BLOCK_SIZE),
        y: p.y.div_euclid(BLOCK_SIZE),
        z: p.z.div_euclid(BLOCK_SIZE),
    }
}

/// Where the node at `p` is stored inside its block: `x + 16 y + 256 z` of its
/// position within the block (`MapBlock::getNodeNoEx`, `ystride` and
/// `zstride` in `mapblock.h`, verified).
pub fn index_in_block(p: V3s16) -> usize {
    let x = p.x.rem_euclid(BLOCK_SIZE) as usize;
    let y = p.y.rem_euclid(BLOCK_SIZE) as usize;
    let z = p.z.rem_euclid(BLOCK_SIZE) as usize;
    x + y * 16 + z * 256
}

/// The position of a block's first node (its lowest corner), or `None` if
/// the block is beyond the world limit and so not representable.
pub fn block_origin(block: V3s16) -> Option<V3s16> {
    if block_over_limit(block) {
        return None;
    }
    Some(V3s16 {
        x: block.x * BLOCK_SIZE,
        y: block.y * BLOCK_SIZE,
        z: block.z * BLOCK_SIZE,
    })
}

/// Whether a block position is beyond what a client accepts
/// ([`MAX_BLOCK_COORD`]).
pub fn block_over_limit(block: V3s16) -> bool {
    [block.x, block.y, block.z]
        .iter()
        .any(|c| !(-MAX_BLOCK_COORD..=MAX_BLOCK_COORD).contains(c))
}

/// A 16 by 16 by 16 block of nodes (`MapBlock`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MapBlock {
    /// Whether the block is below ground (a hint the server sets).
    pub underground: bool,
    /// Whether the map generator has finished with it. A block that is not
    /// generated holds placeholder nodes.
    pub generated: bool,
    /// Which sides have complete lighting, as the server's `lighting_complete`
    /// bit set.
    pub lighting_complete: u16,
    #[cfg_attr(feature = "serde", serde(deserialize_with = "all_nodes"))]
    nodes: Vec<Node>,
    metadata: BTreeMap<usize, NodeMetadata>,
}

/// Reads a block's nodes, refusing any number but [`BLOCK_NODES`], which the
/// methods that index them rely on.
#[cfg(feature = "serde")]
fn all_nodes<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<Vec<Node>, D::Error> {
    let nodes: Vec<Node> = serde::Deserialize::deserialize(deserializer)?;
    if nodes.len() != BLOCK_NODES {
        return Err(serde::de::Error::invalid_length(nodes.len(), &"4096 nodes"));
    }
    Ok(nodes)
}

impl MapBlock {
    /// A generated block filled with `node`.
    pub fn filled(node: Node) -> Self {
        Self {
            underground: false,
            generated: true,
            lighting_complete: 0,
            nodes: vec![node; BLOCK_NODES],
            metadata: BTreeMap::new(),
        }
    }

    /// All 4096 nodes, in storage order (`x + 16 y + 256 z`).
    pub fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    /// The node at `p`, taking only the position within the block into
    /// account (any block-aligned offset is ignored).
    pub fn node(&self, p: V3s16) -> Node {
        self.nodes[index_in_block(p)]
    }

    /// Replaces the node at `p` (position within the block only).
    pub fn set_node(&mut self, p: V3s16, node: Node) {
        self.nodes[index_in_block(p)] = node;
    }

    /// The metadata of the node at `p` (position within the block only), if
    /// it has any. The server sends metadata only for nodes that have some.
    pub fn metadata(&self, p: V3s16) -> Option<&NodeMetadata> {
        self.metadata.get(&index_in_block(p))
    }

    /// How many nodes in the block carry metadata.
    pub fn metadata_count(&self) -> usize {
        self.metadata.len()
    }

    /// Every node with metadata, as its index in [`nodes`](Self::nodes) and
    /// the metadata.
    pub fn all_metadata(&self) -> impl Iterator<Item = (usize, &NodeMetadata)> {
        self.metadata.iter().map(|(&i, m)| (i, m))
    }

    /// Sets the metadata of the node at `p` (position within the block
    /// only).
    pub fn set_metadata(&mut self, p: V3s16, metadata: NodeMetadata) {
        self.metadata.insert(index_in_block(p), metadata);
    }

    /// Removes the metadata of the node at `p`, as replacing the node does
    /// unless the server says to keep it.
    pub fn remove_metadata(&mut self, p: V3s16) -> Option<NodeMetadata> {
        self.metadata.remove(&index_in_block(p))
    }

    /// Decodes what follows the position in `TOCLIENT_BLOCKDATA`: the
    /// zstd-compressed block, then one version byte (`deSerializeNetworkSpecific`)
    /// that is ignored.
    ///
    /// The compressed part is, for serialization version 29: `u8 flags`
    /// (bit 0 underground, bit 3 *not* generated), `u16 lighting complete`,
    /// `u8 content width` (1 or 2), `u8 params width` (2), the bulk node
    /// data (all content ids, then all `param1`, then all `param2`), and the
    /// node metadata (see [`crate::nodemeta`]).
    pub fn decode_network(data: &[u8]) -> Result<Self, WireError> {
        let raw = zstd_decompress(data, MAX_DECOMPRESSED_BLOCK)?;
        let mut r = Reader::new(&raw);
        let flags = r.u8()?;
        let lighting_complete = r.u16()?;
        let content_width = r.u8()?;
        let params_width = r.u8()?;
        if !matches!(content_width, 1 | 2) || params_width != 2 {
            return Err(WireError::Invalid);
        }
        let width = usize::from(content_width);
        let contents = r.take(BLOCK_NODES * width)?;
        let param1 = r.take(BLOCK_NODES)?;
        let param2 = r.take(BLOCK_NODES)?;
        let mut nodes = Vec::with_capacity(BLOCK_NODES);
        for i in 0..BLOCK_NODES {
            let mut node = Node {
                content: if width == 2 {
                    u16::from_be_bytes([contents[2 * i], contents[2 * i + 1]])
                } else {
                    u16::from(contents[i])
                },
                param1: param1[i],
                param2: param2[i],
            };
            // 8-bit content ids above 0x7f borrow the top bits of param2
            // (`MapNode::deSerializeBulk`)
            if width == 1 && node.content > 0x7f {
                node.content = (node.content << 4) | u16::from((node.param2 & 0xf0) >> 4);
                node.param2 &= 0x0f;
            }
            nodes.push(node);
        }
        // the metadata of a damaged block is an error, as it is in Luanti
        let (entries, _) = read_list(r.peek_rest(), MetaPositions::InBlock)?;
        let metadata = entries
            .into_iter()
            .map(|(p, m)| (index_in_block(p), m))
            .collect();
        Ok(Self {
            underground: flags & 0x01 != 0,
            generated: flags & 0x08 == 0,
            lighting_complete,
            nodes,
            metadata,
        })
    }

    /// Encodes the block as a server sends it. For tests
    /// and fake servers.
    pub fn encode_network(&self) -> Vec<u8> {
        let mut w = Writer::new();
        let mut flags = 0u8;
        if self.underground {
            flags |= 0x01;
        }
        if !self.generated {
            flags |= 0x08;
        }
        w.u8(flags);
        w.u16(self.lighting_complete);
        w.u8(2); // content width
        w.u8(2); // params width
        for n in &self.nodes {
            w.u16(n.content);
        }
        for n in &self.nodes {
            w.u8(n.param1);
        }
        for n in &self.nodes {
            w.u8(n.param2);
        }
        let entries: Vec<_> = self
            .metadata
            .iter()
            .map(|(&i, m)| {
                let p = V3s16 {
                    x: (i % 16) as i16,
                    y: ((i / 16) % 16) as i16,
                    z: (i / 256) as i16,
                };
                (p, m.clone())
            })
            .collect();
        // positions are in the block by construction; a metadata too big for
        // the wire (never from a real server) is left out
        w.raw(&write_list(&entries, MetaPositions::InBlock).unwrap_or_else(|_| vec![0]));
        let mut out = crate::compress::zstd_compress(&w.into_bytes());
        out.push(2); // the network-specific version byte
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::Rng;

    fn v(x: i16, y: i16, z: i16) -> V3s16 {
        V3s16 { x, y, z }
    }

    #[test]
    fn block_positions_round_down() {
        assert_eq!(block_pos_of(v(0, 0, 0)), v(0, 0, 0));
        assert_eq!(block_pos_of(v(15, 15, 15)), v(0, 0, 0));
        assert_eq!(block_pos_of(v(16, 0, 0)), v(1, 0, 0));
        assert_eq!(block_pos_of(v(-1, -16, -17)), v(-1, -1, -2));
        assert_eq!(block_pos_of(v(-16, 31, 32)), v(-1, 1, 2));
        // the extremes of the world
        assert_eq!(block_pos_of(v(i16::MIN, i16::MAX, 0)), v(-2048, 2047, 0));
    }

    #[test]
    fn node_index_matches_luantis_strides() {
        assert_eq!(index_in_block(v(0, 0, 0)), 0);
        assert_eq!(index_in_block(v(1, 0, 0)), 1);
        assert_eq!(index_in_block(v(0, 1, 0)), 16);
        assert_eq!(index_in_block(v(0, 0, 1)), 256);
        assert_eq!(index_in_block(v(15, 15, 15)), 4095);
        // negatives wrap inside the block: -1 is the last node of the block
        // before 0
        assert_eq!(index_in_block(v(-1, -1, -1)), 4095);
        assert_eq!(index_in_block(v(-16, -16, -16)), 0);
        assert_eq!(index_in_block(v(17, 18, 19)), 1 + 2 * 16 + 3 * 256);
    }

    #[test]
    fn the_block_limit_is_luantis() {
        assert_eq!(MAX_BLOCK_COORD, 1937);
        assert!(!block_over_limit(v(1937, -1937, 0)));
        assert!(block_over_limit(v(1938, 0, 0)));
        assert!(block_over_limit(v(0, -1938, 0)));
        assert_eq!(block_origin(v(1, -2, 3)), Some(v(16, -32, 48)));
        assert_eq!(block_origin(v(1937, 0, 0)), Some(v(30992, 0, 0)));
        assert_eq!(block_origin(v(1938, 0, 0)), None);
    }

    /// A block the way `Server` would send it, written by hand: content width
    /// `width` (1 or 2).
    fn raw_block(flags: u8, width: u8, contents: &[u8], p1: u8, p2: &[u8]) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(flags);
        w.u16(0x1234);
        w.u8(width);
        w.u8(2);
        w.raw(contents);
        for _ in 0..BLOCK_NODES {
            w.u8(p1);
        }
        w.raw(p2);
        w.u8(0);
        let mut out = crate::compress::zstd_compress(&w.into_bytes());
        out.push(2);
        out
    }

    #[test]
    fn decodes_a_hand_built_block() {
        // node i has content i (so it needs 16-bit ids), param1 9, param2 i
        let contents: Vec<u8> = (0..BLOCK_NODES as u16)
            .flat_map(|i| i.to_be_bytes())
            .collect();
        let p2: Vec<u8> = (0..BLOCK_NODES).map(|i| i as u8).collect();
        let bytes = raw_block(0b0000_1001, 2, &contents, 9, &p2);
        let block = MapBlock::decode_network(&bytes).unwrap();
        assert!(block.underground);
        assert!(!block.generated, "bit 3 means not generated");
        assert_eq!(block.lighting_complete, 0x1234);
        assert_eq!(block.nodes().len(), BLOCK_NODES);
        assert_eq!(
            block.node(v(3, 2, 1)),
            Node {
                content: 3 + 2 * 16 + 256,
                param1: 9,
                param2: (3 + 2 * 16 + 256) as u8
            }
        );
        assert_eq!(block.nodes()[4095].content, 4095);
    }

    #[test]
    fn an_old_style_8_bit_block_borrows_bits_from_param2() {
        let mut contents = vec![5u8; BLOCK_NODES];
        let mut p2 = vec![0x07u8; BLOCK_NODES];
        // node 1: content 0x90 (above 0x7f), param2 0xa3: the top nibble of
        // param2 becomes the low nibble of the content id
        contents[1] = 0x90;
        p2[1] = 0xa3;
        let bytes = raw_block(0, 1, &contents, 0, &p2);
        let block = MapBlock::decode_network(&bytes).unwrap();
        assert_eq!(
            block.nodes()[0],
            Node {
                content: 5,
                param1: 0,
                param2: 7
            }
        );
        assert_eq!(
            block.nodes()[1],
            Node {
                content: (0x90 << 4) | 0x0a,
                param1: 0,
                param2: 0x03
            }
        );
        assert!(block.generated && !block.underground);
    }

    #[test]
    fn bad_blocks_are_errors() {
        // not compressed data
        assert_eq!(MapBlock::decode_network(b""), Err(WireError::Decompress));
        assert_eq!(
            MapBlock::decode_network(b"not zstd at all"),
            Err(WireError::Decompress)
        );
        // an invalid content width, and an invalid params width
        let ok = vec![0u8; BLOCK_NODES * 2];
        for (width, params) in [(3u8, 2u8), (0, 2), (2, 1)] {
            let mut w = Writer::new();
            w.u8(0);
            w.u16(0);
            w.u8(width);
            w.u8(params);
            w.raw(&ok);
            w.raw(&[0; BLOCK_NODES * 2]);
            let bytes = crate::compress::zstd_compress(&w.into_bytes());
            assert_eq!(
                MapBlock::decode_network(&bytes),
                Err(WireError::Invalid),
                "{width} {params}"
            );
        }
        // too little node data
        let mut w = Writer::new();
        w.u8(0);
        w.u16(0);
        w.u8(2);
        w.u8(2);
        w.raw(&[0; 100]);
        let bytes = crate::compress::zstd_compress(&w.into_bytes());
        assert_eq!(MapBlock::decode_network(&bytes), Err(WireError::Truncated));
    }

    #[test]
    fn random_blocks_round_trip() {
        let mut rng = Rng::new(0xb10c_0000_1234_5678);
        for _ in 0..40 {
            let mut block = MapBlock::filled(Node::new(rng.next() as u16));
            block.underground = rng.next() & 1 == 1;
            block.generated = rng.next() & 1 == 1;
            block.lighting_complete = rng.next() as u16;
            for _ in 0..rng.below(2000) {
                let p = v(
                    rng.below(16) as i16,
                    rng.below(16) as i16,
                    rng.below(16) as i16,
                );
                block.set_node(
                    p,
                    Node {
                        content: rng.next() as u16,
                        param1: rng.next() as u8,
                        param2: rng.next() as u8,
                    },
                );
            }
            let bytes = block.encode_network();
            assert_eq!(MapBlock::decode_network(&bytes).unwrap(), block);
        }
    }

    #[test]
    fn damaged_blocks_never_panic() {
        let mut block = MapBlock::filled(Node::new(126));
        block.set_node(v(1, 2, 3), Node::new(7));
        let original = block.encode_network();
        let mut rng = Rng::new(0xb10c_0002_dead_beef);
        for _ in 0..1500 {
            let mut bytes = original.clone();
            match rng.below(3) {
                0 => bytes.truncate(rng.below(bytes.len() + 1)),
                1 => {
                    for _ in 0..1 + rng.below(5) {
                        let i = rng.below(bytes.len());
                        bytes[i] ^= 1 << rng.below(8);
                    }
                }
                _ => {
                    let at = rng.below(bytes.len());
                    for b in &mut bytes[at..] {
                        *b = rng.next() as u8;
                    }
                }
            }
            let _ = MapBlock::decode_network(&bytes);
        }
    }
    #[test]
    fn metadata_survives_the_block_round_trip_and_is_editable() {
        let mut block = MapBlock::filled(Node::new(5));
        let mut meta = NodeMetadata::default();
        meta.fields.insert("infotext".into(), b"a chest".to_vec());
        block.set_metadata(v(3, 4, 5), meta.clone());
        let mut other = NodeMetadata::default();
        other.fields.insert("text".into(), b"sign".to_vec());
        block.set_metadata(v(15, 15, 15), other);
        let bytes = block.encode_network();
        let back = MapBlock::decode_network(&bytes[..bytes.len() - 1]).unwrap();
        assert_eq!(back, block);
        assert_eq!(back.metadata(v(3, 4, 5)), Some(&meta));
        assert_eq!(back.metadata_count(), 2);
        // positions are taken within the block, so absolute ones work too
        assert_eq!(back.metadata(v(19, 20, 21)), Some(&meta));
        assert_eq!(back.metadata(v(0, 0, 0)), None);
        let mut back = back;
        assert_eq!(back.remove_metadata(v(3, 4, 5)), Some(meta));
        assert_eq!(back.metadata_count(), 1);
    }
}
