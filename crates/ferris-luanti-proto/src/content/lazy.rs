//! Definitions that are indexed when they arrive and parsed only on demand.
//!
//! A big server can define tens of thousands of items and nodes (one live
//! server sent 26 517 and 24 778). A bot that only chats needs none of them,
//! and one that needs a few should not pay to parse the rest. These types
//! keep the decompressed bytes and, per item or node, only its name and where
//! its bytes sit. Looking one up parses just that entry.
//!
//! What the index checks when it is built is structure: the version bytes,
//! the counts, and that every entry's length-prefixed wrapper and name can be
//! read. Whether each entry's *contents* parse is only known when it is
//! asked for. [`LazyItemDefinitions::parse_all`] and
//! [`LazyNodeDefinitions::parse_all`] check everything at once, which is what
//! Luanti's own client always does.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use super::{
    CONTENT_AIR, CONTENT_IGNORE, CONTENT_UNKNOWN, ContentFeatures, ItemDefinition, ItemDefinitions,
    NodeDefinitions, unsupported_below,
};
use crate::message::LATEST_PROTOCOL_VERSION;
use crate::wire::{Reader, WireError};

/// The range of `inner` within `outer`, where `inner` was taken from `outer`.
fn range_of(outer: &[u8], rest_after: usize, inner_len: usize) -> Range<usize> {
    let end = outer.len() - rest_after;
    end - inner_len..end
}

/// Item definitions, indexed by name and parsed on demand.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LazyItemDefinitions {
    data: Vec<u8>,
    items: BTreeMap<String, Range<usize>>,
    aliases: BTreeMap<String, String>,
    /// The protocol the bytes are written for.
    protocol: u16,
}

impl LazyItemDefinitions {
    /// The bytes that were indexed.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Indexes the decompressed body of `TOCLIENT_ITEMDEF`, as a server of
    /// the latest protocol writes it.
    pub fn index(data: Vec<u8>) -> Result<Self, WireError> {
        Self::index_for(data, LATEST_PROTOCOL_VERSION)
    }

    /// The same for a server speaking `protocol`.
    pub fn index_for(data: Vec<u8>, protocol: u16) -> Result<Self, WireError> {
        let mut items = BTreeMap::new();
        let mut aliases = BTreeMap::new();
        {
            let mut r = Reader::new(&data);
            if r.u8()? != 0 {
                return Err(WireError::UnsupportedVersion);
            }
            for _ in 0..r.u16()? {
                let entry = r.string()?;
                let range = range_of(&data, r.remaining(), entry.len());
                items.insert(ItemDefinition::peek_name(entry)?, range);
            }
            for _ in 0..r.u16()? {
                let alias = r.text()?;
                aliases.insert(alias, r.text()?);
            }
        }
        Ok(Self {
            data,
            items,
            aliases,
            protocol,
        })
    }

    /// Number of items.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether there are no items.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Every item name, in order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.items.keys().map(String::as_str)
    }

    /// Every alias as `(alias, target)`.
    pub fn aliases(&self) -> impl Iterator<Item = (&str, &str)> {
        self.aliases.iter().map(|(a, t)| (a.as_str(), t.as_str()))
    }

    /// Whether an item (or an alias of one) exists. Costs no parsing.
    pub fn contains(&self, name: &str) -> bool {
        self.items.contains_key(self.resolve(name))
    }

    fn resolve<'a>(&'a self, name: &'a str) -> &'a str {
        self.aliases.get(name).map_or(name, String::as_str)
    }

    /// Parses one item, following one level of alias. `Ok(None)` if there is
    /// no such item, an error if its bytes do not parse.
    pub fn get(&self, name: &str) -> Result<Option<ItemDefinition>, WireError> {
        match self.items.get(self.resolve(name)) {
            Some(range) => {
                ItemDefinition::decode(&self.data[range.clone()], self.protocol).map(Some)
            }
            None => Ok(None),
        }
    }

    /// Parses everything, failing on the first entry that does not parse, as
    /// Luanti's client does on receipt.
    pub fn parse_all(&self) -> Result<ItemDefinitions, WireError> {
        ItemDefinitions::decode_for(&self.data, self.protocol)
    }

    /// The decompressed bytes as the server sent them.
    pub fn raw(&self) -> &[u8] {
        &self.data
    }
}

/// Node definitions, indexed by id and name and parsed on demand.
///
/// As with [`NodeDefinitions`], the three built-in nodes have ids and names
/// but no features, and entries Luanti would skip are skipped.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LazyNodeDefinitions {
    data: Vec<u8>,
    nodes: BTreeMap<u16, (String, Range<usize>)>,
    ids: HashMap<String, u16>,
}

impl LazyNodeDefinitions {
    /// The bytes that were indexed.
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// Indexes the decompressed body of `TOCLIENT_NODEDEF`.
    pub fn index(data: Vec<u8>) -> Result<Self, WireError> {
        let mut nodes = BTreeMap::new();
        let mut ids: HashMap<String, u16> = HashMap::new();
        {
            let mut r = Reader::new(&data);
            unsupported_below(r.u8()?, 1)?;
            let count = r.u16()?;
            let body = r.long_string()?;
            let body_range = range_of(&data, r.remaining(), body.len());
            let mut r = Reader::new(body);
            for _ in 0..count {
                let id = r.u16()?;
                let entry = r.string()?;
                // offset of the entry inside `data`
                let range = {
                    let within = range_of(body, r.remaining(), entry.len());
                    body_range.start + within.start..body_range.start + within.end
                };
                let name = ContentFeatures::peek_name(entry)?;
                if matches!(id, CONTENT_UNKNOWN | CONTENT_AIR | CONTENT_IGNORE) || name.is_empty() {
                    continue;
                }
                if ids.get(&name).is_some_and(|&existing| existing != id) {
                    continue;
                }
                ids.insert(name.clone(), id);
                nodes.insert(id, (name, range));
            }
        }
        Ok(Self { data, nodes, ids })
    }

    /// Number of node definitions sent (not counting the built-ins).
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Whether none were sent.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The content id of a node name, including the built-ins `air`,
    /// `ignore` and `unknown`. Costs no parsing.
    pub fn id_of(&self, name: &str) -> Option<u16> {
        match name {
            "air" => Some(CONTENT_AIR),
            "ignore" => Some(CONTENT_IGNORE),
            "unknown" => Some(CONTENT_UNKNOWN),
            _ => self.ids.get(name).copied(),
        }
    }

    /// The name of a content id, including the built-ins. Costs no parsing.
    pub fn name_of(&self, id: u16) -> Option<&str> {
        match id {
            CONTENT_AIR => Some("air"),
            CONTENT_IGNORE => Some("ignore"),
            CONTENT_UNKNOWN => Some("unknown"),
            _ => self.nodes.get(&id).map(|(name, _)| name.as_str()),
        }
    }

    /// Every sent node as `(id, name)`, ordered by id.
    pub fn names(&self) -> impl Iterator<Item = (u16, &str)> {
        self.nodes
            .iter()
            .map(|(&id, (name, _))| (id, name.as_str()))
    }

    /// Parses one node's definition. The built-in `air`, `ignore` and
    /// `unknown` come from [`ContentFeatures::builtin`], since the server
    /// does not send them. `Ok(None)` for an id with no definition, an error
    /// if its bytes do not parse.
    pub fn get(&self, id: u16) -> Result<Option<ContentFeatures>, WireError> {
        match self.nodes.get(&id) {
            Some((_, range)) => ContentFeatures::decode(&self.data[range.clone()]).map(Some),
            None => Ok(ContentFeatures::builtin(id)),
        }
    }

    /// Parses one node's definition by name.
    pub fn get_by_name(&self, name: &str) -> Result<Option<ContentFeatures>, WireError> {
        match self.ids.get(name) {
            Some(&id) => self.get(id),
            None => Ok(None),
        }
    }

    /// Parses everything, failing on the first entry that does not parse, as
    /// Luanti's client does on receipt.
    pub fn parse_all(&self) -> Result<NodeDefinitions, WireError> {
        NodeDefinitions::decode(&self.data)
    }

    /// The decompressed bytes as the server sent them.
    pub fn raw(&self) -> &[u8] {
        &self.data
    }
}
